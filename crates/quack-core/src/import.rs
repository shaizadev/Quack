//! Import of untrusted `.csv`, `.xlsx`, `.xls` and `.ods` files.
//!
//! Every format is read so that memory stays bounded by [`Limits`], not by
//! what the file declares:
//!
//! * CSV is decoded (UTF-8, UTF-16 with BOM, else Windows-1252), its delimiter
//!   sniffed, and records are checked one at a time.
//! * XLSX/ODS packages are pre-scanned before calamine sees them: every XML
//!   part is inflated once in a streaming pass (total capped by
//!   `max_xml_bytes`), no single XML token or cell element may exceed
//!   [`MAX_XML_SPAN`], DTDs are refused, and the parts calamine holds in memory
//!   (shared strings, styles, workbook, relationships) are costed against
//!   `max_text_bytes`. XLSX cells are then streamed with calamine's cell
//!   reader, so a lone far-away cell never allocates a dense grid.
//! * ODS has no streaming reader in calamine (it expands every sheet when the
//!   file is opened), so the pre-scan replays `content.xml` and refuses files
//!   whose expanded cell count or repeated text would exceed the budgets.
//! * XLS is opened with calamine's own `max_cells` cap, after a scan of the
//!   BIFF stream bounds the text that shared-string cells would copy.

use std::fs::File;
use std::io::{BufReader, Read, Seek};
use std::path::Path;

use crate::{Error, Result, Sheet};

/// Hard limits for untrusted spreadsheets.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub max_bytes: u64,
    pub max_rows: usize,
    pub max_cols: usize,
    pub max_cell_chars: usize,
    /// Cells read from the file (empty ones included) and cells in the padded
    /// result grid. Also caps the cells calamine may expand for `.xls`/`.ods`.
    pub max_cells: usize,
    /// Bytes of cell text kept, and the in-memory cost of a workbook's string
    /// table and metadata parts.
    pub max_text_bytes: u64,
    /// Total decompressed XML in an `.xlsx`/`.ods` package.
    pub max_xml_bytes: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_bytes: 50 * 1024 * 1024,
            max_rows: 100_000,
            max_cols: 256,
            max_cell_chars: 32_768,
            max_cells: 2_000_000,
            max_text_bytes: 64 * 1024 * 1024,
            max_xml_bytes: 512 * 1024 * 1024,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct LoadOptions {
    /// Worksheet to read. When `None`: the first one with an ID and a result
    /// column (so a cover page is passed over), else the first. Ignored for CSV.
    pub sheet: Option<String>,
    pub limits: Limits,
}

/// Read a `.csv`, `.xlsx`, `.xls` or `.ods` file. The header is the first
/// row that looks like one, so title and banner rows above it are skipped
/// (see `header_index`; [`Sheet::header_row`] says where it was). Fully empty
/// trailing rows are dropped; short rows are padded.
pub fn load(path: &Path, opts: &LoadOptions) -> Result<Sheet> {
    let (first, tabs) = load_one(path, opts)?;
    if opts.sheet.is_some() || tabs.len() < 2 || first.as_ref().is_ok_and(is_plan) {
        return first;
    }
    // shortcut: looks at 20 more tabs, each re-reading the file; raise it if a real plan sits deeper.
    tabs.into_iter()
        .skip(1)
        .take(20)
        .filter_map(|n| load_one(path, &LoadOptions { sheet: Some(n), ..opts.clone() }).and_then(|(s, _)| s).ok())
        .find(is_plan)
        .map_or(first, Ok)
}

/// The worksheets of a workbook, in order; none for a CSV.
pub fn tabs(path: &Path) -> Result<Vec<String>> {
    Ok(load_one(path, &LoadOptions::default())?.1)
}

/// Looks like test cases: rows with an ID and a result to fill.
fn is_plan(s: &Sheet) -> bool {
    let schema = crate::infer_schema(s);
    !s.rows.is_empty() && schema.id_column().is_some() && crate::results::result_column(&schema).is_some()
}

/// One worksheet, and the names of all of them.
fn load_one(path: &Path, opts: &LoadOptions) -> Result<(Result<Sheet>, Vec<String>)> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    let kind = match ext.as_str() {
        "csv" => Kind::Csv,
        "xlsx" | "xls" | "ods" => Kind::Book,
        other => return Err(Error::Unsupported(format!(".{other}"))),
    };
    let lim = opts.limits;
    let size = std::fs::metadata(path)?.len();
    if size > lim.max_bytes {
        return Err(Error::TooLarge(format!("{size} bytes exceeds limit of {}", lim.max_bytes)));
    }
    let (raw, sheet_name, tabs) = match kind {
        Kind::Csv => (read_csv(path, &lim)?, None, Vec::new()),
        Kind::Book => {
            let (raw, name, tabs) = read_book(path, opts)?;
            (raw, Some(name), tabs)
        }
    };
    Ok((build(path, raw, sheet_name, &lim), tabs))
}

enum Kind {
    Csv,
    Book,
}

/// Longest single XML token (tag, text run, comment...) or cell element
/// (`<c>`, `<si>`, `<table:table-cell>`) accepted in a package part. Excel
/// caps a cell at 32,767 characters, so real files stay far below this.
pub const MAX_XML_SPAN: u64 = 4 * 1024 * 1024;
const MAX_ZIP_ENTRIES: usize = 10_000;

fn too_many_rows(lim: &Limits) -> Error {
    Error::TooLarge(format!("more than {} rows", lim.max_rows))
}

fn too_many_cols(lim: &Limits) -> Error {
    Error::TooLarge(format!("more than {} columns", lim.max_cols))
}

fn too_many_cells(lim: &Limits) -> Error {
    Error::TooLarge(format!("more than {} cells", lim.max_cells))
}

fn too_much_text(lim: &Limits) -> Error {
    Error::TooLarge(format!("more than {} bytes of text", lim.max_text_bytes))
}

fn sp(e: impl std::fmt::Display) -> Error {
    Error::Spreadsheet(e.to_string())
}

/// First `max` chars of `s`, allocating only what is kept.
fn clip(s: &str, max: usize) -> String {
    match s.char_indices().nth(max) {
        Some((i, _)) => s[..i].to_string(),
        None => s.to_string(),
    }
}

// ---------- result accumulation ----------

/// Rows arriving in order (CSV, calamine ranges). Leading blank rows are
/// dropped, blank rows after the header are held back until a non-blank row
/// follows, so trailing blank rows never count against the limits.
struct Rows<'a> {
    lim: &'a Limits,
    out: Vec<Vec<String>>,
    /// Source row of each kept row, for the first [`MAPPED_ROWS`] (CSV skips
    /// blank lines, so record order is not line order).
    src: Vec<usize>,
    pending_src: Vec<usize>,
    pending: Vec<Vec<String>>,
    seen: usize,
    text: u64,
    width: usize,
}

impl<'a> Rows<'a> {
    fn new(lim: &'a Limits) -> Self {
        Self { lim, out: Vec::new(), src: Vec::new(), pending_src: Vec::new(), pending: Vec::new(), seen: 0, text: 0, width: 0 }
    }

    /// Account for `n` cells read from the file, before any is kept.
    fn see(&mut self, n: usize) -> Result<()> {
        self.seen = self.seen.saturating_add(n);
        if self.seen > self.lim.max_cells {
            return Err(too_many_cells(self.lim));
        }
        Ok(())
    }

    /// `row` must already have its trailing empty cells removed.
    /// `src` is the row's 0-based row (line) in the source.
    fn push(&mut self, row: Vec<String>, src: usize) -> Result<()> {
        let blank = row.iter().all(|c| c.trim().is_empty());
        if blank && self.out.is_empty() {
            return Ok(());
        }
        if self.out.len() + self.pending.len() < MAPPED_ROWS {
            self.pending_src.push(src);
        }
        self.text += row.iter().map(|c| c.len() as u64).sum::<u64>();
        if self.text > self.lim.max_text_bytes {
            return Err(too_much_text(self.lim));
        }
        if blank {
            self.pending.push(row);
            return Ok(());
        }
        let rows = self.out.len() + self.pending.len() + 1;
        if rows - 1 > self.lim.max_rows {
            return Err(too_many_rows(self.lim));
        }
        self.width = self.width.max(row.len());
        if self.width > self.lim.max_cols {
            return Err(too_many_cols(self.lim));
        }
        if rows.saturating_mul(self.width) > self.lim.max_cells {
            return Err(too_many_cells(self.lim));
        }
        self.out.append(&mut self.pending);
        self.src.append(&mut self.pending_src);
        self.out.push(row);
        Ok(())
    }
}

/// Cells arriving in any order (XLSX stream). Only non-empty cells are kept;
/// the bounding box is checked as it grows, so one cell at row 1,048,576 is
/// refused without ever allocating the rows in between.
struct Sparse<'a> {
    lim: &'a Limits,
    cells: Vec<(u32, u32, String)>,
    seen: usize,
    text: u64,
    rows: Option<(u32, u32)>,
    cols: Option<(u32, u32)>,
}

impl<'a> Sparse<'a> {
    fn new(lim: &'a Limits) -> Self {
        Self { lim, cells: Vec::new(), seen: 0, text: 0, rows: None, cols: None }
    }

    fn push(&mut self, r: u32, c: u32, s: String) -> Result<()> {
        let lim = self.lim;
        self.seen += 1;
        if self.seen > lim.max_cells {
            return Err(too_many_cells(lim));
        }
        if s.is_empty() {
            return Ok(());
        }
        self.text += s.len() as u64;
        if self.text > lim.max_text_bytes {
            return Err(too_much_text(lim));
        }
        let grow = |b: Option<(u32, u32)>, v: u32| b.map_or((v, v), |(lo, hi)| (lo.min(v), hi.max(v)));
        self.cols = Some(grow(self.cols, c));
        if !s.trim().is_empty() {
            self.rows = Some(grow(self.rows, r));
        }
        let (c0, c1) = self.cols.unwrap_or_default();
        let width = (c1 - c0) as usize + 1;
        if width > lim.max_cols {
            return Err(too_many_cols(lim));
        }
        if let Some((r0, r1)) = self.rows {
            let data_rows = (r1 - r0) as usize;
            if data_rows > lim.max_rows {
                return Err(too_many_rows(lim));
            }
            if (data_rows + 1).saturating_mul(width) > lim.max_cells {
                return Err(too_many_cells(lim));
            }
        }
        self.cells.push((r, c, s));
        Ok(())
    }

    fn into_rows(self) -> Raw {
        let (Some((r0, r1)), Some((c0, _))) = (self.rows, self.cols) else {
            return (Vec::new(), Vec::new());
        };
        let mut out = vec![Vec::new(); (r1 - r0) as usize + 1];
        for (r, c, s) in self.cells {
            if r < r0 || r > r1 {
                continue;
            }
            let row: &mut Vec<String> = &mut out[(r - r0) as usize];
            let i = (c - c0) as usize;
            if row.len() <= i {
                row.resize(i + 1, String::new());
            }
            row[i] = s;
        }
        let src = (r0 as usize..).take(out.len().min(MAPPED_ROWS)).collect();
        (out, src)
    }
}

fn trim_trailing_empty(row: &mut Vec<String>) {
    while row.last().is_some_and(|c| c.is_empty()) {
        row.pop();
    }
}

// ---------- CSV ----------

fn read_csv(path: &Path, lim: &Limits) -> Result<Raw> {
    let text = decode_text(std::fs::read(path)?);
    let delim = sniff_delimiter(&text);
    let mut rdr = csv::ReaderBuilder::new()
        .has_headers(false)
        .flexible(true)
        .delimiter(delim)
        .from_reader(text.as_bytes());
    let mut rows = Rows::new(lim);
    let mut rec = csv::StringRecord::new();
    let (mut newlines, mut counted) = (0usize, 0usize);
    while rdr.read_record(&mut rec)? {
        rows.see(rec.len())?;
        let keep = (0..rec.len()).rposition(|i| !rec[i].is_empty()).map_or(0, |i| i + 1);
        // The record's first line. csv skips blank lines (a record's own
        // position is where that began), so count newlines up to its end.
        let end = (rdr.position().byte() as usize).min(text.len());
        let body = text.as_bytes()[..end].strip_suffix(b"\n").unwrap_or(&text.as_bytes()[..end]);
        let body = body.strip_suffix(b"\r").unwrap_or(body);
        newlines += body[counted.min(body.len())..].iter().filter(|&&b| b == b'\n').count();
        counted = counted.max(body.len());
        let inner: usize = rec.iter().map(|f| f.matches('\n').count()).sum();
        let line = newlines.saturating_sub(inner);
        rows.push(rec.iter().take(keep).map(|c| clip(c, lim.max_cell_chars)).collect(), line)?;
    }
    Ok((rows.out, rows.src))
}

/// UTF-8 (BOM optional), UTF-16 LE/BE with BOM, else Windows-1252 (what Excel
/// writes for "CSV" on Western Windows).
fn decode_text(mut bytes: Vec<u8>) -> String {
    use encoding_rs::{UTF_16BE, UTF_16LE, WINDOWS_1252};
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        return UTF_16LE.decode_without_bom_handling(rest).0.into_owned();
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        return UTF_16BE.decode_without_bom_handling(rest).0.into_owned();
    }
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        bytes.drain(..3);
    }
    match String::from_utf8(bytes) {
        Ok(s) => s,
        Err(e) => WINDOWS_1252.decode_without_bom_handling(e.as_bytes()).0.into_owned(),
    }
}

/// Pick ',', ';' or tab from the first non-empty lines, ignoring delimiters
/// inside double quotes. Among the candidates present on the first line, the
/// winner is the one whose header split looks like real headers (no `[hint]`
/// cut in half), then whose field count repeats on the most lines, then the
/// earlier candidate (',' before ';' before tab).
fn sniff_delimiter(text: &str) -> u8 {
    const CANDIDATES: [u8; 3] = *b",;\t";
    const SAMPLE: usize = 64 * 1024;
    const LINES: usize = 20;
    let truncated = text.len() > SAMPLE;
    let mut lines: Vec<[usize; 3]> = Vec::new();
    let mut cur = [0usize; 3];
    let mut has_content = false;
    let mut quoted = false;
    let mut start = 0;
    let mut header = None;
    for (i, &b) in text.as_bytes().iter().take(SAMPLE).enumerate() {
        match b {
            b'"' => {
                quoted = !quoted;
                has_content = true;
            }
            b'\n' | b'\r' if !quoted => {
                if has_content {
                    header.get_or_insert(start..i);
                    lines.push(cur);
                    if lines.len() == LINES {
                        break;
                    }
                }
                cur = [0; 3];
                has_content = false;
                start = i + 1;
            }
            _ if quoted => {}
            _ => {
                if let Some(i) = CANDIDATES.iter().position(|&d| d == b) {
                    cur[i] += 1;
                }
                if !b.is_ascii_whitespace() {
                    has_content = true;
                }
            }
        }
    }
    // A final line cut off by the sample size is not trustworthy.
    if has_content && !truncated && lines.len() < LINES {
        header.get_or_insert(start..text.len());
        lines.push(cur);
    }
    let (Some(first), Some(header)) = (lines.first(), header) else { return b',' };
    let header = &text.as_bytes()[header];
    (0..CANDIDATES.len())
        .filter(|&i| first[i] > 0)
        .max_by_key(|&i| {
            let agree = lines.iter().filter(|l| l[i] == first[i]).count();
            (balanced_fields(header, CANDIDATES[i]), agree, std::cmp::Reverse(i))
        })
        .map_or(b',', |i| CANDIDATES[i])
}

/// Whether splitting `line` on `delim` (outside quotes) leaves every field's
/// square brackets balanced, as in `Checks [checklist: a;b]`.
fn balanced_fields(line: &[u8], delim: u8) -> bool {
    let mut depth = 0i32;
    let mut quoted = false;
    for &b in line {
        match b {
            b'"' => quoted = !quoted,
            _ if quoted => {}
            b'[' => depth += 1,
            b']' => {
                depth -= 1;
                if depth < 0 {
                    return false;
                }
            }
            _ if b == delim && depth != 0 => return false,
            _ => {}
        }
    }
    depth == 0
}

// ---------- workbooks ----------

/// A worksheet's cells, its name, and the names of all the workbook's worksheets.
type Book = (Raw, String, Vec<String>);

/// Rows as read (leading blank rows dropped) and the 0-based source row of
/// each of the first [`MAPPED_ROWS`] of them.
type Raw = (Vec<Vec<String>>, Vec<usize>);

/// Rows whose source row is remembered: enough to place any header import picks.
const MAPPED_ROWS: usize = 4096;

fn read_book(path: &Path, opts: &LoadOptions) -> Result<Book> {
    let mut magic = Vec::with_capacity(8);
    File::open(path)?.take(8).read_to_end(&mut magic)?;
    if magic.starts_with(b"PK\x03\x04") {
        let ods = scan_package(path, &opts.limits)?;
        if ods { read_ods(path, opts) } else { read_xlsx(path, opts) }
    } else if magic.starts_with(&[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1]) {
        read_xls(path, opts)
    } else {
        Err(Error::Spreadsheet("not an xlsx, xls or ods workbook".into()))
    }
}

fn pick_sheet(names: Vec<String>, want: &Option<String>) -> Result<(String, Vec<String>)> {
    let name = match want {
        Some(n) if names.contains(n) => n.clone(),
        Some(n) => return Err(Error::NoSuchSheet(n.clone())),
        None => names.first().cloned().ok_or(Error::Empty)?,
    };
    Ok((name, names))
}

fn read_xlsx(path: &Path, opts: &LoadOptions) -> Result<Book> {
    use calamine::Reader;
    let lim = &opts.limits;
    let mut wb: calamine::Xlsx<_> = calamine::open_workbook(path).map_err(sp)?;
    let (name, tabs) = pick_sheet(wb.sheet_names(), &opts.sheet)?;
    let mut cells = wb.worksheet_cells_reader(&name).map_err(sp)?;
    let mut sparse = Sparse::new(lim);
    while let Some(cell) = cells.next_cell().map_err(sp)? {
        let (r, c) = cell.get_position();
        sparse.push(r, c, render_ref(cell.get_value(), lim.max_cell_chars))?;
    }
    Ok((sparse.into_rows(), name, tabs))
}

fn read_ods(path: &Path, opts: &LoadOptions) -> Result<Book> {
    use calamine::Reader;
    let mut wb: calamine::Ods<_> = calamine::open_workbook(path).map_err(sp)?;
    let (name, tabs) = pick_sheet(wb.sheet_names(), &opts.sheet)?;
    let range = wb.worksheet_range(&name).map_err(sp)?;
    Ok((range_rows(&range, &opts.limits)?, name, tabs))
}

fn read_xls(path: &Path, opts: &LoadOptions) -> Result<Book> {
    use calamine::Reader;
    let lim = &opts.limits;
    check_biff(path, lim)?;
    let mut xo = calamine::XlsOptions::default();
    xo.max_cells = lim.max_cells;
    let mut wb = calamine::Xls::new_with_options(BufReader::new(File::open(path)?), xo).map_err(|e| match e {
        calamine::XlsError::CellLimitExceeded { .. } => too_many_cells(lim),
        e => sp(e),
    })?;
    let (name, tabs) = pick_sheet(wb.sheet_names(), &opts.sheet)?;
    let range = wb.worksheet_range(&name).map_err(sp)?;
    Ok((range_rows(&range, lim)?, name, tabs))
}

fn range_rows(range: &calamine::Range<calamine::Data>, lim: &Limits) -> Result<Raw> {
    let mut rows = Rows::new(lim);
    let start = range.start().map_or(0, |(r, _)| r as usize);
    for (i, r) in range.rows().enumerate() {
        rows.see(r.len())?;
        let mut row: Vec<String> = r.iter().map(|d| render(d, lim.max_cell_chars)).collect();
        trim_trailing_empty(&mut row);
        rows.push(row, start + i)?;
    }
    Ok((rows.out, rows.src))
}

// ---------- cell rendering ----------

enum View<'a> {
    Empty,
    Str(&'a str),
    Int(i64),
    Float(f64),
    Bool(bool),
    Date(&'a calamine::ExcelDateTime),
}

fn render(d: &calamine::Data, max: usize) -> String {
    use calamine::Data;
    render_view(
        match d {
            Data::Empty | Data::Error(_) => View::Empty,
            Data::String(s) | Data::DateTimeIso(s) | Data::DurationIso(s) => View::Str(s),
            Data::Int(i) => View::Int(*i),
            Data::Float(f) => View::Float(*f),
            Data::Bool(b) => View::Bool(*b),
            Data::DateTime(dt) => View::Date(dt),
        },
        max,
    )
}

fn render_ref(d: &calamine::DataRef<'_>, max: usize) -> String {
    use calamine::DataRef;
    render_view(
        match d {
            DataRef::Empty | DataRef::Error(_) => View::Empty,
            DataRef::String(s) | DataRef::DateTimeIso(s) | DataRef::DurationIso(s) => View::Str(s),
            DataRef::SharedString(s) => View::Str(s),
            DataRef::Int(i) => View::Int(*i),
            DataRef::Float(f) => View::Float(*f),
            DataRef::Bool(b) => View::Bool(*b),
            DataRef::DateTime(dt) => View::Date(dt),
        },
        max,
    )
}

fn render_view(v: View<'_>, max: usize) -> String {
    let s = match v {
        View::Empty => String::new(),
        View::Str(s) => return clip(s, max),
        View::Int(i) => i.to_string(),
        View::Float(f) => num(f),
        View::Bool(b) => if b { "TRUE" } else { "FALSE" }.to_string(),
        View::Date(dt) => date(dt),
    };
    clip(&s, max)
}

/// Excel's displayable serials end at 9999-12-31 (2958465 in the 1900
/// system). calamine does not expose the 1904 flag, so 1904 workbooks get the
/// same bound (their last 1,462 serials would still clamp to 9999-12-31).
const LAST_SERIAL: f64 = 2_958_466.0;

/// Dates outside Excel's displayable range, and negative or absurd
/// durations, are shown as the stored number instead of a clamped date.
fn date(dt: &calamine::ExcelDateTime) -> String {
    let v = dt.as_f64();
    if !v.is_finite() {
        return num(v);
    }
    if dt.is_datetime() {
        if !(0.0..LAST_SERIAL).contains(&v) {
            return num(v);
        }
        let (y, mo, d, h, mi, s, _) = dt.to_ymd_hms_milli();
        if v < 1.0 {
            // Time-only value: there is no real day 0 in the 1900 system.
            return format!("{h:02}:{mi:02}:{s:02}");
        }
        if (h, mi, s) == (0, 0, 0) {
            format!("{y:04}-{mo:02}-{d:02}")
        } else {
            format!("{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}:{s:02}")
        }
    } else {
        let secs = v * 86_400.0;
        if !(0.0..1e12).contains(&secs) {
            return num(v);
        }
        let secs = secs.round() as i64;
        format!("{:02}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60)
    }
}

fn num(f: f64) -> String {
    if f.is_finite() && f.fract() == 0.0 && f.abs() < 1e15 { format!("{}", f as i64) } else { f.to_string() }
}

fn build(path: &Path, raw: Raw, sheet_name: Option<String>, lim: &Limits) -> Result<Sheet> {
    let (mut raw, src) = raw;
    let blank = |r: &Vec<String>| r.iter().all(|c| c.trim().is_empty());
    let first = raw.iter().position(|r| !blank(r)).ok_or(Error::Empty)?;
    let head = first + header_index(&raw[first..]);
    raw.drain(..head);
    while raw.last().is_some_and(blank) {
        raw.pop();
    }
    if raw.len() - 1 > lim.max_rows {
        return Err(too_many_rows(lim));
    }
    // Width: up to the last non-empty cell anywhere, so no data is dropped.
    let width = raw
        .iter()
        .map(|r| r.iter().rposition(|c| !c.is_empty()).map_or(0, |i| i + 1))
        .max()
        .unwrap_or(0);
    if width > lim.max_cols {
        return Err(too_many_cols(lim));
    }
    if raw.len().saturating_mul(width) > lim.max_cells {
        return Err(too_many_cells(lim));
    }
    for r in &mut raw {
        r.resize(width, String::new());
    }
    let headers = raw.remove(0);
    Ok(Sheet { source: path.to_path_buf(), sheet_name, headers, rows: raw, header_row: src.get(head).copied().unwrap_or(head) })
}

// ---------- header row ----------

/// How many non-blank rows from the top may hold titles before the header.
const HEADER_SCAN: usize = 15;

/// Words that name test-case columns. A cell of at most three words with one
/// of them reads as a header cell (`Test ID`, `Expected result`, `Steps`).
const HEADER_WORDS: [&str; 17] = [
    "id", "tc", "result", "results", "status", "outcome", "expected", "actual", "step", "steps", "scenario", "notes",
    "note", "description", "precondition", "preconditions", "priority",
];

fn header_like(cell: &str) -> bool {
    let (name, hint) = crate::parse_header_hint(cell);
    if hint.is_some() {
        return true;
    }
    let name = name.to_lowercase();
    let words: Vec<&str> = name.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    words.len() <= 3 && words.iter().any(|w| HEADER_WORDS.contains(w))
}

/// Which of `rows` (the first one non-blank) is the header, skipping titles
/// and banners above it ("Checkout regression - Sprint 12", "Prepared by |
/// Sam", blank lines). Among the first [`HEADER_SCAN`] non-blank rows, a
/// header has at least two cells and is, in order of preference:
/// 1. the first row, when it is as wide as each of the 5 non-blank rows below
///    (a sheet that starts with its header, or has none: unchanged);
/// 2. the first row with a hinted cell (`Result [enum: ...]`) or two cells
///    that read as header words (ID, Result, Steps...; see [`HEADER_WORDS`]);
/// 3. the first row with rows below it and at least half as many cells as
///    the widest of the 5 non-blank rows below it.
///
/// Otherwise the first non-blank row, as before. A merged title is one cell
/// (the others are empty), so it never qualifies.
fn header_index(rows: &[Vec<String>]) -> usize {
    let filled = |r: &[String]| r.iter().filter(|c| !c.trim().is_empty()).count();
    let non_blank: Vec<usize> = (0..rows.len()).filter(|&i| filled(&rows[i]) > 0).collect();
    let window = &non_blank[..non_blank.len().min(HEADER_SCAN)];
    let below = |k: usize| non_blank[k + 1..].iter().take(5).map(|&i| filled(&rows[i])).max().unwrap_or(0);
    let n = |k: usize| filled(&rows[window[k]]);
    if !window.is_empty() && n(0) >= 2 && n(0) >= below(0) {
        return window[0];
    }
    let words = |k: usize| {
        let r = &rows[window[k]];
        r.iter().any(|c| crate::parse_header_hint(c).1.is_some()) || r.iter().filter(|c| header_like(c)).count() >= 2
    };
    (0..window.len())
        .find(|&k| n(k) >= 2 && words(k))
        .or_else(|| (0..window.len()).find(|&k| n(k) >= 2 && below(k) > 0 && n(k) * 2 >= below(k)))
        .map_or(0, |k| window[k])
}

// ---------- package (xlsx / ods) pre-scan ----------

/// Inflate every XML part once, streaming, and refuse packages whose parts
/// would make calamine allocate beyond the limits. Returns whether the
/// package is an OpenDocument file.
///
/// Every `.xml`/`.rels` part, and every part the workbook relationships point
/// at whatever its extension, counts towards `max_xml_bytes` and must pass
/// the token/DTD checks. Only the parts calamine keeps in memory when it
/// opens a workbook are costed against `max_text_bytes`; pivot caches,
/// charts, drawings, comments and the like are never loaded.
fn scan_package(path: &Path, lim: &Limits) -> Result<bool> {
    let mut zip = zip::ZipArchive::new(BufReader::new(File::open(path)?)).map_err(sp)?;
    if zip.len() > MAX_ZIP_ENTRIES {
        return Err(Error::TooLarge(format!("more than {MAX_ZIP_ENTRIES} parts in the package")));
    }
    let ods = zip.index_for_name("mimetype").is_some();
    // calamine looks parts up by lower-cased path with '/' separators.
    let names: Vec<Option<String>> = (0..zip.len())
        .map(|i| {
            let n = zip.name_for_index(i).ok_or_else(|| sp("missing zip entry"))?.map_err(sp)?;
            Ok((!n.ends_with('/')).then(|| norm_part(&n)))
        })
        .collect::<Result<_>>()?;
    let find = |want: &str| names.iter().position(|n| n.as_deref() == Some(want));
    let mut scanner = PartScanner { lim, total: 0, buf: vec![0u8; 64 * 1024] };
    let mut parts: Vec<(usize, XmlScan)> = Vec::new();
    for (i, name) in names.iter().enumerate() {
        let Some(name) = name else { continue };
        if name.ends_with(".xml") || name.ends_with(".rels") {
            parts.push((i, scanner.scan(&mut zip, i, name)?));
        }
    }
    if ods {
        // calamine reads meta.xml into memory and content.xml (costed by
        // replaying it); the manifest is only streamed.
        let meta = parts.iter().filter(|(i, _)| names[*i].as_deref() == Some("meta.xml"));
        let meta_cost = meta.map(|(_, sc)| sc.pos + 32 * sc.elements).sum();
        check_meta(meta_cost, lim)?;
        check_ods_content(&mut zip, lim)?;
        return Ok(true);
    }

    // xlsx: find the workbook the way calamine does, then the parts it opens.
    let (mut dir, mut book) = ("xl/".to_string(), "workbook.xml".to_string());
    if let Some(i) = find("_rels/.rels")
        && let Some(target) = relationships(&mut zip, i, |t| t.ends_with("/relationships/officeDocument"))?
            .into_iter()
            .next()
    {
        let target = unescape_attr(&target);
        let (d, n) = target.split_at(target.rfind('/').map_or(0, |i| i + 1));
        dir = norm_part(d.strip_prefix('/').unwrap_or(d));
        if !n.is_empty() {
            book = norm_part(n);
        }
    }
    let book_path = format!("{dir}{book}");
    let book_rels = format!("{dir}_rels/{book}.rels");
    // Worksheets (and the workbook itself) are opened by whatever name the
    // relationships give; scan any that the extension filter skipped.
    let mut opened = vec![book_path.clone()];
    if let Some(i) = find(&book_rels) {
        for t in relationships(&mut zip, i, |_| true)? {
            opened.push(norm_part(&match t.strip_prefix('/') {
                Some(abs) => abs.to_string(),
                None => format!("{dir}{t}"),
            }));
        }
    }
    for want in &opened {
        if let Some(i) = find(want)
            && !parts.iter().any(|(j, _)| *j == i)
        {
            parts.push((i, scanner.scan(&mut zip, i, want)?));
        }
    }

    let (mut strings_text, mut strings_count, mut meta_cost) = (0u64, 0u64, 0u64);
    let styles_path = format!("{dir}styles.xml");
    let strings_path = format!("{dir}sharedstrings.xml");
    for (i, sc) in &parts {
        let name = names[*i].as_deref().unwrap_or_default();
        if name == strings_path {
            strings_text += sc.text;
            strings_count += sc.si;
        } else if name == styles_path {
            meta_cost = meta_cost.saturating_add(style_cost(&mut zip, *i, sc)?);
        } else if name == book_path || name == book_rels || name == "_rels/.rels" {
            meta_cost = meta_cost.saturating_add(sc.pos + 32 * sc.elements);
        }
    }
    if strings_text > lim.max_text_bytes {
        return Err(Error::TooLarge(format!("shared strings exceed {} bytes", lim.max_text_bytes)));
    }
    if strings_count > lim.max_cells as u64 {
        return Err(Error::TooLarge(format!("more than {} shared strings", lim.max_cells)));
    }
    check_meta(meta_cost, lim)?;
    Ok(false)
}

fn check_meta(cost: u64, lim: &Limits) -> Result<()> {
    if cost > lim.max_text_bytes {
        return Err(Error::TooLarge(format!("workbook metadata needs more than {} bytes", lim.max_text_bytes)));
    }
    Ok(())
}

/// A zip entry name as calamine matches it.
fn norm_part(name: &str) -> String {
    name.replace('\\', "/").to_ascii_lowercase()
}

fn unescape_attr(v: &str) -> String {
    quick_xml::escape::unescape(v).map_or_else(|_| v.to_string(), |c| c.into_owned())
}

/// Streams parts through [`XmlScan`], keeping the package-wide inflated total.
struct PartScanner<'a> {
    lim: &'a Limits,
    total: u64,
    buf: Vec<u8>,
}

impl PartScanner<'_> {
    fn scan<R: Read + Seek>(&mut self, zip: &mut zip::ZipArchive<R>, i: usize, name: &str) -> Result<XmlScan> {
        let mut f = zip.by_index(i).map_err(sp)?;
        let mut sc = XmlScan::default();
        loop {
            let n = f.read(&mut self.buf).map_err(sp)?;
            if n == 0 {
                return Ok(sc);
            }
            self.total += n as u64;
            if self.total > self.lim.max_xml_bytes {
                return Err(Error::TooLarge(format!(
                    "package inflates to more than {} bytes of XML",
                    self.lim.max_xml_bytes
                )));
            }
            for &b in &self.buf[..n] {
                sc.feed(b).map_err(|why| why.into_error(name))?;
            }
        }
    }
}

/// Raw `Target`s of the `Relationship`s in an already scanned `.rels` part
/// whose `Type` passes `keep`. At most [`MAX_ZIP_ENTRIES`] are kept: more
/// could not name distinct parts anyway.
fn relationships<R: Read + Seek>(
    zip: &mut zip::ZipArchive<R>,
    i: usize,
    keep: impl Fn(&str) -> bool,
) -> Result<Vec<String>> {
    use quick_xml::events::Event;
    let mut x = quick_xml::Reader::from_reader(BufReader::new(zip.by_index(i).map_err(sp)?));
    let mut buf = Vec::new();
    let mut out: Vec<String> = Vec::new();
    loop {
        buf.clear();
        match x.read_event_into(&mut buf).map_err(sp)? {
            Event::Start(e) | Event::Empty(e) if e.local_name().as_ref() == "Relationship" => {
                let attr = |k: &str| {
                    e.try_get_attribute(k)
                        .ok()
                        .flatten()
                        .map(|a| a.value.into_owned())
                };
                if let Some(t) = attr("Target")
                    && keep(&attr("Type").unwrap_or_default())
                    && out.len() < MAX_ZIP_ENTRIES
                    && !out.contains(&t)
                {
                    out.push(t);
                }
            }
            Event::Eof => return Ok(out),
            _ => {}
        }
    }
}

/// What calamine keeps from `styles.xml`: small fixed records for fonts,
/// fills, borders and number formats (bounded by the part size), and one
/// ~150-byte `Style` per `<xf>` that clones its font name and number-format
/// code. Those clones are what can amplify, so each `<xf>` is charged the
/// longest name and format code in the part.
fn style_cost<R: Read + Seek>(zip: &mut zip::ZipArchive<R>, i: usize, sc: &XmlScan) -> Result<u64> {
    use quick_xml::events::Event;
    const STYLE_BYTES: u64 = 256;
    const BUILTIN_FORMAT: u64 = 64;
    let mut x = quick_xml::Reader::from_reader(BufReader::new(zip.by_index(i).map_err(sp)?));
    let mut buf = Vec::new();
    let (mut xfs, mut name, mut code) = (0u64, 0u64, BUILTIN_FORMAT);
    loop {
        buf.clear();
        match x.read_event_into(&mut buf).map_err(sp)? {
            Event::Start(e) | Event::Empty(e) => {
                let len = |k: &str| e.try_get_attribute(k).ok().flatten().map_or(0, |a| a.value.len() as u64);
                match e.local_name().as_ref() {
                    "xf" => xfs += 1,
                    "name" => name = name.max(len("val")),
                    "numFmt" => code = code.max(len("formatCode")),
                    _ => {}
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    let per_xf = STYLE_BYTES + name + code;
    Ok((sc.pos + 64 * sc.elements).saturating_add(xfs.saturating_mul(per_xf)))
}

enum ScanError {
    TooLong,
    Dtd,
}

impl ScanError {
    fn into_error(self, part: &str) -> Error {
        match self {
            ScanError::TooLong => {
                Error::TooLarge(format!("{part}: an XML token or cell exceeds {MAX_XML_SPAN} bytes"))
            }
            ScanError::Dtd => Error::Spreadsheet(format!("{part}: DTDs are not allowed")),
        }
    }
}

#[derive(Default, Clone, Copy, PartialEq)]
enum Mode {
    #[default]
    Text,
    /// Just read `<`.
    Open,
    /// Read `<!`, matching the rest of `<!--` or `<![CDATA[`.
    Bang { cdata: bool, i: u8 },
    Tag,
    Comment,
    CData,
    Pi,
}

/// Byte-level XML tokenizer that only measures: token lengths, the span of
/// cell-like elements, element counts. It never buffers the document.
#[derive(Default)]
struct XmlScan {
    pos: u64,
    mode: Mode,
    tok_start: u64,
    quote: u8,
    end_tag: bool,
    name: [u8; 24],
    name_len: usize,
    name_done: bool,
    prev: u8,
    prev2: u8,
    elements: u64,
    si: u64,
    /// Character data bytes (text runs and CDATA), markup excluded.
    text: u64,
    depth: u32,
    span_start: u64,
}

impl XmlScan {
    fn feed(&mut self, b: u8) -> std::result::Result<(), ScanError> {
        let pos = self.pos;
        self.pos += 1;
        if pos - self.tok_start > MAX_XML_SPAN || (self.depth > 0 && pos - self.span_start > MAX_XML_SPAN) {
            return Err(ScanError::TooLong);
        }
        match self.mode {
            Mode::Text => {
                if b == b'<' {
                    self.tok_start = pos;
                    self.mode = Mode::Open;
                } else {
                    self.text += 1;
                }
            }
            Mode::Open => {
                self.quote = 0;
                self.name_len = 0;
                self.name_done = false;
                self.end_tag = false;
                self.mode = match b {
                    b'?' => Mode::Pi,
                    b'!' => Mode::Bang { cdata: false, i: 0 },
                    b'/' => {
                        self.end_tag = true;
                        Mode::Tag
                    }
                    _ => {
                        self.mode = Mode::Tag;
                        return self.tag_byte(b);
                    }
                };
                self.prev = 0;
                self.prev2 = 0;
            }
            Mode::Bang { cdata, i } => {
                const COMMENT: &[u8] = b"--";
                const CDATA: &[u8] = b"[CDATA[";
                let cdata = if i == 0 { b == b'[' } else { cdata };
                let pat = if cdata { CDATA } else { COMMENT };
                if pat[i as usize] != b {
                    return Err(ScanError::Dtd);
                }
                self.mode = if i as usize + 1 == pat.len() {
                    if cdata { Mode::CData } else { Mode::Comment }
                } else {
                    Mode::Bang { cdata, i: i + 1 }
                };
            }
            Mode::Tag => return self.tag_byte(b),
            Mode::Comment | Mode::CData | Mode::Pi => {
                if self.mode == Mode::CData {
                    self.text += 1;
                }
                let done = match self.mode {
                    Mode::Comment => self.prev2 == b'-' && self.prev == b'-' && b == b'>',
                    Mode::CData => self.prev2 == b']' && self.prev == b']' && b == b'>',
                    _ => self.prev == b'?' && b == b'>',
                };
                self.prev2 = self.prev;
                self.prev = b;
                if done {
                    self.mode = Mode::Text;
                    self.tok_start = self.pos;
                }
            }
        }
        Ok(())
    }

    fn tag_byte(&mut self, b: u8) -> std::result::Result<(), ScanError> {
        if self.quote != 0 {
            if b == self.quote {
                self.quote = 0;
            }
        } else if b == b'"' || b == b'\'' {
            self.quote = b;
            self.name_done = true;
        } else if b == b'>' {
            self.finish_tag(self.prev == b'/');
            self.mode = Mode::Text;
            self.tok_start = self.pos;
        } else if !self.name_done {
            if b.is_ascii_whitespace() || b == b'/' {
                self.name_done = true;
            } else if b == b':' {
                self.name_len = 0;
            } else if self.name_len < self.name.len() {
                self.name[self.name_len] = b;
                self.name_len += 1;
            } else {
                // Longer than any name we look for: make it match nothing.
                self.name_len = 0;
                self.name_done = true;
            }
        }
        self.prev = b;
        Ok(())
    }

    fn finish_tag(&mut self, self_closing: bool) {
        let local = &self.name[..self.name_len];
        let spanned = matches!(local, b"c" | b"si" | b"table-cell" | b"covered-table-cell");
        if self.end_tag {
            if spanned {
                self.depth = self.depth.saturating_sub(1);
            }
            return;
        }
        self.elements += 1;
        if local == b"si" {
            self.si += 1;
        }
        if spanned && !self_closing {
            if self.depth == 0 {
                self.span_start = self.tok_start;
            }
            self.depth += 1;
        }
    }
}

/// calamine's ODS reader expands every table of `content.xml` into dense
/// ranges when the file is opened, cloning a cell's value once per repeat.
/// Replay the same expansion arithmetically and refuse the file if the cells
/// or the cloned text would exceed the budgets.
fn check_ods_content<R: Read + Seek>(zip: &mut zip::ZipArchive<R>, lim: &Limits) -> Result<()> {
    use quick_xml::events::{BytesStart, Event};
    const MAX_ROWS: u64 = 1_048_576;
    const MAX_COLS: u64 = 16_384;

    fn repeats(e: &BytesStart<'_>, key: &str) -> u64 {
        e.try_get_attribute(key)
            .ok()
            .flatten()
            .and_then(|a| a.value.trim().parse().ok())
            .unwrap_or(1)
    }

    /// Bytes calamine copies out of a cell's attributes: string, date and
    /// time values, and the formula (kept in a parallel, equally expanded range).
    fn attr_text(e: &BytesStart<'_>) -> u64 {
        e.attributes()
            .with_checks(false)
            .flatten()
            .filter(|a| {
                matches!(
                    a.key.as_ref(),
                    "office:string-value" | "office:date-value" | "office:time-value" | "table:formula"
                )
            })
            .map(|a| a.value.len() as u64)
            .sum()
    }

    /// Characters a cell's content adds to its string, as calamine builds it.
    fn markup_text(e: &BytesStart<'_>) -> u64 {
        match e.name().as_ref() {
            // calamine caps a cell's expanded spaces at 32,767.
            "text:s" => repeats(e, "text:c").min(32_767),
            "text:p" | "text:tab" | "text:line-break" => 1,
            _ => 0,
        }
    }

    let f = zip.by_name("content.xml").map_err(sp)?;
    let mut x = quick_xml::Reader::from_reader(BufReader::new(f));
    let mut buf = Vec::new();
    let (mut loaded, mut dense, mut text) = (0u64, 0u64, 0u64);
    let mut table = OdsTable::default();
    let mut row: Option<OdsRow> = None;
    let mut cell: Option<OdsCell> = None;
    let over = |loaded: u64, dense: u64, text: u64| -> Result<()> {
        if loaded.max(dense) > lim.max_cells as u64 {
            return Err(too_many_cells(lim));
        }
        if text > lim.max_text_bytes {
            return Err(too_much_text(lim));
        }
        Ok(())
    };
    // The range calamine returns holds one copy of a cell's text per (row,
    // column) repeat: charged as text x column repeats x row repeats. While
    // expanding, it also still holds the unexpanded rows (one copy per column
    // repeat, never more than the expanded copies), so the transient peak is
    // at most twice what is charged.
    let cost = |chars: u64, cr: u64, row: &Option<OdsRow>| {
        chars.saturating_mul(cr).saturating_mul(row.as_ref().map_or(1, |r| r.repeats))
    };
    loop {
        buf.clear();
        let ev = x.read_event_into(&mut buf).map_err(sp)?;
        if let Some(c) = cell.as_mut() {
            let in_note = c.note > 0;
            match &ev {
                Event::Start(e) => {
                    c.depth += 1;
                    if e.name().as_ref() == "office:annotation" && !in_note {
                        c.note = c.depth;
                    } else if !in_note {
                        c.chars = c.chars.saturating_add(markup_text(e));
                    }
                }
                Event::Empty(e) if !in_note => c.chars = c.chars.saturating_add(markup_text(e)),
                Event::Text(t) if !in_note => c.chars += t.len() as u64,
                Event::CData(t) if !in_note => c.chars += t.len() as u64,
                // An entity or character reference: at most 4 UTF-8 bytes.
                Event::GeneralRef(_) if !in_note => c.chars += 4,
                Event::End(_) if c.depth > 0 => {
                    if c.note == c.depth {
                        c.note = 0;
                    }
                    c.depth -= 1;
                }
                Event::End(_) => {
                    text = text.saturating_add(cost(c.chars, c.cr, &row));
                    cell = None;
                    over(loaded, dense, text)?;
                }
                Event::Eof => break,
                _ => {}
            }
            continue;
        }
        let (e, empty) = match &ev {
            Event::Start(e) => (e, false),
            Event::Empty(e) => (e, true),
            Event::End(e) => {
                match e.name().as_ref() {
                    "table:table-row" => {
                        if let Some(r) = row.take() {
                            finish_row(&mut table, &r, &mut loaded, MAX_COLS);
                        }
                    }
                    "table:table" => {
                        if let (Some((r0, r1)), Some((c0, c1))) = (table.rows, table.cols) {
                            dense = dense.saturating_add((r1 - r0).saturating_mul(c1 - c0));
                        }
                        table = OdsTable::default();
                    }
                    _ => {}
                }
                over(loaded, dense, text)?;
                continue;
            }
            Event::Eof => break,
            _ => continue,
        };
        match e.name().as_ref() {
            "table:table" => {
                table = OdsTable::default();
                row = None;
            }
            "table:table-row" => {
                let rr = repeats(e, "table:number-rows-repeated").min(MAX_ROWS.saturating_sub(table.row));
                let r = OdsRow { repeats: rr, ..OdsRow::default() };
                if empty {
                    finish_row(&mut table, &r, &mut loaded, MAX_COLS);
                } else {
                    row = Some(r);
                }
            }
            "table:table-cell" | "table:covered-table-cell" => {
                let Some(r) = row.as_mut() else { continue };
                let cr = repeats(e, "table:number-columns-repeated").min(MAX_COLS.saturating_sub(r.col));
                let valued = e.attributes().with_checks(false).flatten().any(|a| {
                    let k = a.key.as_ref();
                    k.starts_with("office:") || k == "table:formula"
                });
                r.col += cr;
                if !empty || valued {
                    r.first.get_or_insert(r.col - cr);
                    r.end = r.col;
                    let c = OdsCell { depth: 0, note: 0, cr, chars: attr_text(e) };
                    if empty {
                        text = text.saturating_add(cost(c.chars, cr, &row));
                    } else {
                        cell = Some(c);
                    }
                }
            }
            _ => {}
        }
        over(loaded, dense, text)?;
    }
    over(loaded, dense, text)
}

/// A non-empty `table:table-cell` being read.
struct OdsCell {
    /// Elements open inside the cell.
    depth: u32,
    /// Depth of the enclosing `office:annotation` (skipped by calamine), or 0.
    note: u32,
    cr: u64,
    /// Characters of the cell's value.
    chars: u64,
}

#[derive(Default)]
struct OdsRow {
    repeats: u64,
    col: u64,
    /// First and one-past-last column holding a value.
    first: Option<u64>,
    end: u64,
}

#[derive(Default)]
struct OdsTable {
    row: u64,
    /// Bounding box of rows/columns with values, as half-open ranges.
    rows: Option<(u64, u64)>,
    cols: Option<(u64, u64)>,
}

/// calamine keeps, per row, every cell up to the last valued one.
fn finish_row(table: &mut OdsTable, r: &OdsRow, loaded: &mut u64, max_cols: u64) {
    *loaded = loaded.saturating_add(r.end.min(max_cols));
    if let Some(first) = r.first {
        let (lo, hi) = (table.row, table.row + r.repeats);
        table.rows = Some(table.rows.map_or((lo, hi), |(a, b)| (a.min(lo), b.max(hi))));
        table.cols = Some(table.cols.map_or((first, r.end), |(a, b)| (a.min(first), b.max(r.end))));
    }
    table.row += r.repeats;
}

// ---------- xls (BIFF8) pre-scan ----------

/// calamine copies a shared string into every cell that references it, so a
/// small `.xls` with one long string and many `LABELSST` records can expand
/// enormously. Sum the referenced string lengths before opening it.
fn check_biff(path: &Path, lim: &Limits) -> Result<()> {
    let mut cfb = cfb::open(path).map_err(sp)?;
    let name = if cfb.is_stream("Workbook") { "Workbook" } else { "Book" };
    let stream = cfb.open_stream(name).map_err(sp)?;
    let mut data = Vec::new();
    stream.take(lim.max_bytes.saturating_add(1)).read_to_end(&mut data)?;
    if data.len() as u64 > lim.max_bytes {
        return Err(Error::TooLarge(format!("workbook stream exceeds {} bytes", lim.max_bytes)));
    }
    let u16_at = |i: usize| u16::from_le_bytes([data[i], data[i + 1]]);
    let mut strings: Vec<u32> = Vec::new();
    let mut cost = 0u64;
    let mut i = 0;
    while i + 4 <= data.len() {
        let (typ, len) = (u16_at(i), u16_at(i + 2) as usize);
        let body = i + 4;
        let end = body + len;
        if end > data.len() {
            break;
        }
        match typ {
            0x00FC => {
                // SST, continued by CONTINUE (0x003C) records.
                let mut segs = vec![&data[body..end]];
                let mut j = end;
                while j + 4 <= data.len() && u16_at(j) == 0x003C {
                    let e = j + 4 + u16_at(j + 2) as usize;
                    if e > data.len() {
                        break;
                    }
                    segs.push(&data[j + 4..e]);
                    j = e;
                }
                strings = sst_lengths(&segs);
                i = j;
                continue;
            }
            0x00FD if len >= 10 => {
                let isst = u32::from_le_bytes([data[body + 6], data[body + 7], data[body + 8], data[body + 9]]);
                // Up to 3 UTF-8 bytes per UTF-16 unit.
                let chars = strings.get(isst as usize).copied().unwrap_or(0) as u64;
                cost = cost.saturating_add(chars * 3);
                if cost > lim.max_text_bytes {
                    return Err(too_much_text(lim));
                }
            }
            _ => {}
        }
        i = end;
    }
    Ok(())
}

/// Character counts of the strings in an SST record split over `segs`. A
/// string's characters may continue in the next segment, which then starts
/// with a fresh option byte; rich-text runs and extended data do not.
fn sst_lengths(segs: &[&[u8]]) -> Vec<u32> {
    struct Cur<'a> {
        segs: &'a [&'a [u8]],
        s: usize,
        o: usize,
    }
    impl Cur<'_> {
        fn byte(&mut self) -> Option<u8> {
            while self.s < self.segs.len() {
                if let Some(&b) = self.segs[self.s].get(self.o) {
                    self.o += 1;
                    return Some(b);
                }
                self.s += 1;
                self.o = 0;
            }
            None
        }
        fn u16(&mut self) -> Option<u16> {
            Some(u16::from_le_bytes([self.byte()?, self.byte()?]))
        }
        fn skip(&mut self, mut n: usize) -> Option<()> {
            while n > 0 {
                let seg = self.segs.get(self.s)?;
                let k = n.min(seg.len() - self.o);
                self.o += k;
                n -= k;
                if self.o == seg.len() {
                    self.s += 1;
                    self.o = 0;
                }
            }
            Some(())
        }
    }
    let mut c = Cur { segs, s: 0, o: 0 };
    let mut out = Vec::new();
    // cstTotal, cstUnique
    if c.skip(8).is_none() {
        return out;
    }
    let mut one = || -> Option<u32> {
        let cch = c.u16()? as usize;
        let flags = c.byte()?;
        let runs = if flags & 0x08 != 0 { c.u16()? as usize } else { 0 };
        let ext = if flags & 0x04 != 0 {
            u32::from_le_bytes([c.byte()?, c.byte()?, c.byte()?, c.byte()?]) as usize
        } else {
            0
        };
        let mut wide = flags & 0x01 != 0;
        let mut left = cch;
        while left > 0 {
            let seg = c.segs.get(c.s)?;
            let avail = seg.len() - c.o;
            if avail == 0 {
                c.s += 1;
                c.o = 0;
                wide = c.byte()? & 0x01 != 0;
                continue;
            }
            let per = if wide { 2 } else { 1 };
            let n = left.min(avail / per);
            if n == 0 {
                // Half a character before a segment break: malformed, skip it.
                c.o += avail;
                continue;
            }
            c.o += n * per;
            left -= n;
        }
        c.skip(runs * 4)?;
        c.skip(ext)?;
        Some(cch as u32)
    };
    while let Some(n) = one() {
        out.push(n);
    }
    out
}
