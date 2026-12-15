//! Results written back into the tester's own `.xlsx`, keeping everything else.
//!
//! # How
//!
//! An `.xlsx` is a zip of XML parts. Write-back touches as little as it can:
//!
//! * In the loaded worksheet's part only the `<c>` elements of cells that
//!   change are replaced (plus new `<c>`/`<row>` elements for cells that did
//!   not exist yet); every other byte of that part is copied from the source.
//! * `workbook.xml` gets `fullCalcOnLoad="1"` on `<calcPr>` when a cell changed
//!   and the workbook has formulas, so totals that count results are
//!   recalculated when Excel opens the file instead of showing stale values.
//! * Every other part is copied still compressed, byte for byte
//!   (`raw_copy_file`): other tabs, styles, shared strings, comments, drawings,
//!   tables, defined names, macros-free extensions Quack doesn't know about.
//!
//! Library choice: umya-spreadsheet 2.x was tried on a generated workbook
//! (merged title, coloured header, list validation, conditional format,
//! formulas, frozen panes, a note, a hyperlink, widths, a second tab, a defined
//! name). It kept those features but rewrote every part: it added a custom
//! width to columns C:D, turned numeric formula results into text (`t="str"`),
//! dropped `fullCalcOnLoad` and the workbook's theme version, and changed the
//! frozen pane's selection. Editing the part in place cannot do any of that.
//!
//! # Rules
//!
//! * Rows are matched by the session's row keys (ID, else the read-only
//!   content, else position), columns by header name, so the cells land where
//!   the rows are in the file, not where they were when testing started.
//! * The header row is the one import found (`Sheet::header_row`, titles
//!   above it skipped), checked cell by cell against the worksheet.
//! * Only editable columns of rows whose value differs from the file change.
//!   Cells holding a formula and cells inside a merged range (not its top-left
//!   cell) are never written; they are reported.
//! * Values are written as text cells (`inlineStr`), keeping the cell's style.
//!   A cell with a list validation gets the list's own spelling (`Pass` →
//!   `Passed`, matched without case, then by status, then by prefix); a value
//!   that fits no entry is reported and not written.
//! * Tester text that a spreadsheet would run as a formula gets the session's
//!   formula guard (a leading `'`), as in the CSV write-back.
//! * The source must be unchanged since it was loaded ([`SourceStamp`]); in
//!   place it must not be open in Excel or LibreOffice (their lock file next
//!   to it), and the OS must allow replacing it. Output goes to a temporary
//!   file that is renamed into place, so a failure never leaves half a file.
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};

use quick_xml::events::{BytesStart, Event};
use quick_xml::name::QName;
use quick_xml::{Reader, XmlVersion};

use crate::results::{status_of, Status};
use crate::session::formula_like;
use crate::{parse_header_hint, ColumnKind, Error, Limits, LoadOptions, Result, Session};

/// What a source file was when it was loaded: its size and a hash of its
/// bytes. Capture it right before [`crate::load`]; write-back refuses if the
/// file no longer matches. (Content, not mtime: a file copied back unchanged
/// still matches, and a same-size edit within the mtime resolution does not.)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SourceStamp {
    len: u64,
    hash: u64,
}

impl SourceStamp {
    pub fn capture(path: &Path) -> Result<Self> {
        let mut f = File::open(path)?;
        let mut buf = vec![0u8; 64 * 1024];
        let (mut len, mut hash) = (0u64, FNV_SEED);
        loop {
            let n = f.read(&mut buf)?;
            if n == 0 {
                return Ok(Self { len, hash });
            }
            len += n as u64;
            fnv(&mut hash, &buf[..n]);
        }
    }

    fn of(bytes: &[u8]) -> Self {
        let mut hash = FNV_SEED;
        fnv(&mut hash, bytes);
        Self { len: bytes.len() as u64, hash }
    }
}

const FNV_SEED: u64 = 0xcbf2_9ce4_8422_2325;

fn fnv(h: &mut u64, bytes: &[u8]) {
    for &b in bytes {
        *h = (*h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
    }
}

/// Where the results go.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum XlsxOutput {
    /// A new file next to the source, `<stem> (Quack YYYY-MM-DD).xlsx`
    /// (`-2`, `-3`... when taken). Never overwrites anything.
    #[default]
    DatedCopy,
    /// Replace the source, after copying it to `<stem>.quack-backup.xlsx`
    /// (`-2`, `-3`... when taken). Only when the tester asked for it.
    InPlace,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct XlsxWriteOptions {
    pub output: XlsxOutput,
    /// Date in the copy's name (`YYYY-MM-DD`); today's local date when `None`.
    pub date: Option<String>,
}

/// One cell that was written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CellChange {
    /// `D7`.
    pub cell: String,
    /// The row's ID (or first read-only text), for messages.
    pub row: String,
    pub column: String,
    /// What was written.
    pub value: String,
    /// The session's value when it was written as a validation list entry
    /// instead (`Pass` written as `Passed`).
    pub mapped_from: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkipReason {
    /// The cell's validation list has no entry for the value.
    NotInList { list: Vec<String> },
    /// The cell holds a formula; it is never overwritten.
    Formula,
    /// The cell is covered by a merged range it doesn't start.
    MergedCell,
    /// Longer than the 32,767 characters a cell can hold.
    TooLong,
    /// The session's row is not in the file (or its key is ambiguous there).
    RowNotFound,
    /// The session's column is not in the file's header row.
    ColumnNotFound,
}

/// A change that was not written, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkippedCell {
    /// `D7`, when the cell was found.
    pub cell: Option<String>,
    pub row: String,
    pub column: String,
    pub value: String,
    pub reason: SkipReason,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XlsxWriteReport {
    /// The file written: the dated copy, or the source itself in place.
    pub path: PathBuf,
    /// In place: where the source was copied first. `None` when nothing
    /// changed (the source is then left alone).
    pub backup: Option<PathBuf>,
    pub changed: Vec<CellChange>,
    pub skipped: Vec<SkippedCell>,
    /// A dated copy was made while the source had a lock file next to it
    /// (open in Excel or LibreOffice). The copy has what is on disk, not
    /// unsaved edits made there.
    pub open_elsewhere: Option<PathBuf>,
    /// `workbook.xml` was marked so Excel recalculates formulas on open.
    pub recalc_on_open: bool,
}

/// Write the session's results into its `.xlsx` source (a dated copy by
/// default, or in place with a backup); see the module docs.
///
/// `loaded` is the [`SourceStamp`] captured when the sheet was loaded.
///
/// Errors: [`Error::Unsupported`] for `.xls`, `.ods` and CSV sources;
/// [`Error::SourceChanged`] when the file differs from `loaded`;
/// [`Error::SourceLocked`] in place when it is open in Excel/LibreOffice or the
/// OS refuses to replace it; [`Error::Spreadsheet`] when the workbook can't be
/// read or its worksheet doesn't line up with what was loaded.
pub fn write_back_xlsx(session: &Session, loaded: &SourceStamp, opts: &XlsxWriteOptions) -> Result<XlsxWriteReport> {
    let src = session.sheet().source.clone();
    let ext = src.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).unwrap_or_default();
    match ext.as_str() {
        "xlsx" => {}
        "xls" | "ods" => {
            return Err(Error::Unsupported(format!(
                "results can't be written into a .{ext} file, nor into an .xlsx copy of it; save them as CSV instead"
            )))
        }
        _ => return Err(Error::Unsupported(format!("results go into .xlsx files only; save .{ext} results as CSV"))),
    }
    let sheet_name = session.sheet().sheet_name.clone().ok_or_else(|| Error::Spreadsheet("no worksheet name".into()))?;
    let date = match &opts.date {
        Some(d) if is_date(d) => d.clone(),
        Some(d) => return Err(Error::Io(std::io::Error::new(std::io::ErrorKind::InvalidInput, format!("date {d:?} is not YYYY-MM-DD")))),
        None => today_local()?,
    };
    let lock = lock_file(&src);
    if opts.output == XlsxOutput::InPlace && lock.is_some() {
        return Err(Error::SourceLocked(src));
    }
    let limits = Limits::default();
    if fs::metadata(&src)?.len() > limits.max_bytes {
        return Err(Error::TooLarge(format!("more than {} bytes", limits.max_bytes)));
    }
    let bytes = fs::read(&src)?;
    if SourceStamp::of(&bytes) != *loaded {
        return Err(Error::SourceChanged(src));
    }
    // Import's view of the file (and its pre-scan against hostile packages),
    // then make sure that is still the file whose bytes we hold.
    let cur = crate::load(&src, &LoadOptions { sheet: Some(sheet_name.clone()), limits })?;
    if SourceStamp::capture(&src)? != *loaded {
        return Err(Error::SourceChanged(src));
    }

    let mut zip = zip::ZipArchive::new(Cursor::new(&bytes[..])).map_err(sp)?;
    let (wb_part, sheet_part) = locate_sheet(&mut zip, &sheet_name, limits.max_xml_bytes)?;
    let sheet_xml = read_part(&mut zip, &sheet_part, limits.max_xml_bytes)?
        .ok_or_else(|| Error::Spreadsheet(format!("worksheet part {sheet_part} is missing")))?;
    let mut book: calamine::Xlsx<_> = calamine::Reader::new(Cursor::new(&bytes[..])).map_err(sp)?;
    let grid = grid(&mut book, &sheet_name, limits.max_cell_chars)?;
    let origin = locate_table(&grid, &cur)?;
    let scan = scan_sheet(&sheet_xml)?;
    let mut lists = Lists { book: &mut book, sheet: &sheet_name, cache: HashMap::new(), max: limits.max_cell_chars };
    let plan = plan(session, &cur, origin, &scan, &mut lists)?;

    let mut report = XlsxWriteReport {
        path: src.clone(),
        backup: None,
        changed: plan.changed,
        skipped: plan.skipped,
        open_elsewhere: None,
        recalc_on_open: false,
    };
    if plan.targets.is_empty() && opts.output == XlsxOutput::InPlace {
        return Ok(report);
    }

    let mut parts: HashMap<String, Vec<u8>> = HashMap::new();
    if !plan.targets.is_empty() {
        parts.insert(sheet_part.clone(), rewrite_sheet(&sheet_xml, &plan.targets, &scan)?);
        if scan.any_formula || other_sheets_have_formulas(&mut zip, &sheet_part, limits.max_xml_bytes)? {
            let wb = read_part(&mut zip, &wb_part, limits.max_xml_bytes)?
                .ok_or_else(|| Error::Spreadsheet("workbook part is missing".into()))?;
            if let Some(new) = full_calc_on_load(&wb)? {
                parts.insert(wb_part.clone(), new);
            }
            report.recalc_on_open = true;
        }
    }

    let dir = src.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new(".")).to_path_buf();
    let tmp = temp_path(&dir, "out");
    let written = write_package(&mut zip, &parts, &tmp).and_then(|()| copy_permissions(&src, &tmp));
    if let Err(e) = written {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    match opts.output {
        XlsxOutput::DatedCopy => {
            report.path = place_new(&tmp, |n| dated_copy_name(&src, &date, n))?;
            report.open_elsewhere = lock;
        }
        XlsxOutput::InPlace => {
            let bak = temp_path(&dir, "bak");
            let backup = File::create(&bak)
                .and_then(|mut f| f.write_all(&bytes).and_then(|()| f.sync_all()))
                .map_err(Error::from)
                .and_then(|()| copy_permissions(&src, &bak))
                .and_then(|()| place_new(&bak, |n| backup_name(&src, n)));
            let backup = match backup {
                Ok(b) => b,
                Err(e) => {
                    let _ = fs::remove_file(&bak);
                    let _ = fs::remove_file(&tmp);
                    return Err(e);
                }
            };
            report.backup = Some(backup);
            let res = if lock_file(&src).is_some() {
                Err(Error::SourceLocked(src.clone()))
            } else if SourceStamp::capture(&src).map_or(true, |s| s != *loaded) {
                Err(Error::SourceChanged(src.clone()))
            } else {
                fs::rename(&tmp, &src).map_err(|e| if refused(&e) { Error::SourceLocked(src.clone()) } else { e.into() })
            };
            if let Err(e) = res {
                let _ = fs::remove_file(&tmp);
                return Err(e);
            }
        }
    }
    sync_dir(&dir);
    Ok(report)
}

/// `<stem> (Quack <date>).<ext>` for `n == 1`, `<stem> (Quack <date>)-<n>.<ext>` after.
pub fn dated_copy_name(src: &Path, date: &str, n: u32) -> PathBuf {
    sibling(src, &format!(" (Quack {date}){}", suffix(n)))
}

/// `<stem>.quack-backup.<ext>` for `n == 1`, `<stem>.quack-backup-<n>.<ext>` after.
pub fn backup_name(src: &Path, n: u32) -> PathBuf {
    sibling(src, &format!(".quack-backup{}", suffix(n)))
}

fn suffix(n: u32) -> String {
    if n <= 1 { String::new() } else { format!("-{n}") }
}

/// The source's stem + `tail` + its own extension, as raw OS text.
fn sibling(src: &Path, tail: &str) -> PathBuf {
    let mut name: OsString = src.file_stem().map_or_else(|| "sheet".into(), |s| s.to_os_string());
    name.push(tail);
    if let Some(ext) = src.extension() {
        name.push(".");
        name.push(ext);
    }
    src.with_file_name(name)
}

/// Excel's owner file `~$<name>` or LibreOffice's `.~lock.<name>#` next to `src`.
pub fn lock_file(src: &Path) -> Option<PathBuf> {
    let name = src.file_name()?;
    let mut excel = OsString::from("~$");
    excel.push(name);
    let mut office = OsString::from(".~lock.");
    office.push(name);
    office.push("#");
    [excel, office].into_iter().map(|n| src.with_file_name(n)).find(|p| p.symlink_metadata().is_ok())
}

/// The OS would not let us replace the file (Windows: open in another program).
fn refused(e: &std::io::Error) -> bool {
    e.kind() == std::io::ErrorKind::PermissionDenied || (cfg!(windows) && matches!(e.raw_os_error(), Some(32 | 33)))
}

fn is_date(d: &str) -> bool {
    d.len() == 10 && d.bytes().enumerate().all(|(i, b)| if i == 4 || i == 7 { b == b'-' } else { b.is_ascii_digit() })
}

fn today_local() -> Result<String> {
    let c = rusqlite::Connection::open_in_memory()?;
    Ok(c.query_row("SELECT date('now','localtime')", [], |r| r.get(0))?)
}

fn temp_path(dir: &Path, what: &str) -> PathBuf {
    use std::sync::atomic::{AtomicU32, Ordering};
    static N: AtomicU32 = AtomicU32::new(0);
    dir.join(format!(".quack-{what}-{}-{}.tmp", std::process::id(), N.fetch_add(1, Ordering::Relaxed)))
}

/// Move `tmp` to the first `name(n)` (n = 1, 2, ...) that does not exist,
/// never replacing a file: a hard link fails if the name is taken.
fn place_new(tmp: &Path, name: impl Fn(u32) -> PathBuf) -> Result<PathBuf> {
    for n in 1..10_000 {
        let dest = name(n);
        match fs::hard_link(tmp, &dest) {
            Ok(()) => {
                let _ = fs::remove_file(tmp);
                return Ok(dest);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            // No hard links here (FAT, some shares): check, then rename.
            Err(_) if dest.symlink_metadata().is_ok() => continue,
            Err(_) => {
                if let Err(e) = fs::rename(tmp, &dest) {
                    let _ = fs::remove_file(tmp);
                    return Err(e.into());
                }
                return Ok(dest);
            }
        }
    }
    let _ = fs::remove_file(tmp);
    Err(Error::Io(std::io::Error::new(std::io::ErrorKind::AlreadyExists, "no free file name")))
}

/// The source's permissions, unless it is read-only: its copy stays editable.
fn copy_permissions(from: &Path, to: &Path) -> Result<()> {
    let p = fs::metadata(from)?.permissions();
    if !p.readonly() {
        fs::set_permissions(to, p)?;
    }
    Ok(())
}

fn sync_dir(dir: &Path) {
    #[cfg(unix)]
    if let Ok(d) = File::open(dir) {
        let _ = d.sync_all();
    }
    #[cfg(not(unix))]
    let _ = dir;
}

fn sp(e: impl std::fmt::Display) -> Error {
    Error::Spreadsheet(e.to_string())
}

// ---------- the package ----------

/// A part's bytes, looked up case-insensitively as OPC names are; at most `max` bytes.
fn read_part<R: Read + std::io::Seek>(zip: &mut zip::ZipArchive<R>, name: &str, max: u64) -> Result<Option<Vec<u8>>> {
    let Some(i) = zip.index_for_name(name).or_else(|| {
        let names: Vec<String> = zip.file_names().filter_map(|n| n.ok().map(|n| n.into_owned())).collect();
        names.iter().position(|n| n.eq_ignore_ascii_case(name)).and_then(|p| zip.index_for_name(&names[p]))
    }) else {
        return Ok(None);
    };
    let mut out = Vec::new();
    zip.by_index(i).map_err(sp)?.take(max + 1).read_to_end(&mut out)?;
    if out.len() as u64 > max {
        return Err(Error::TooLarge(format!("part {name} is over {max} bytes")));
    }
    Ok(Some(out))
}

fn local(name: QName<'_>) -> String {
    name.local_name().as_ref().to_string()
}

fn attr(e: &BytesStart<'_>, key: &str) -> Option<String> {
    e.attributes().flatten().find(|a| a.key.local_name().as_ref() == key && a.key.prefix().is_none()).and_then(|a| a.normalized_value(XmlVersion::Implicit1_0).ok().map(|v| v.into_owned()))
}

/// `r:id`: a prefixed attribute named `id`.
fn rel_id(e: &BytesStart<'_>) -> Option<String> {
    e.attributes().flatten().find(|a| a.key.local_name().as_ref() == "id" && a.key.prefix().is_some()).and_then(|a| a.normalized_value(XmlVersion::Implicit1_0).ok().map(|v| v.into_owned()))
}

/// Internal relationships (id, type, target), targets resolved against `base`.
fn relationships(xml: &[u8], base: &str) -> Result<Vec<(String, String, String)>> {
    let mut r = Reader::from_reader(xml);
    let mut out = Vec::new();
    loop {
        match r.read_event().map_err(sp)? {
            Event::Start(e) | Event::Empty(e) if e.local_name().as_ref() == "Relationship" => {
                if attr(&e, "TargetMode").is_some_and(|m| m.eq_ignore_ascii_case("External")) {
                    continue;
                }
                let (Some(id), Some(ty), Some(target)) = (attr(&e, "Id"), attr(&e, "Type"), attr(&e, "Target")) else { continue };
                out.push((id, ty, resolve(base, &target)));
            }
            Event::Eof => return Ok(out),
            _ => {}
        }
    }
}

/// `target` relative to the folder `base` (ending in `/` or empty); `/x` is from the root.
fn resolve(base: &str, target: &str) -> String {
    let joined = match target.strip_prefix('/') {
        Some(t) => t.to_string(),
        None => format!("{base}{target}"),
    };
    let mut parts: Vec<&str> = Vec::new();
    for p in joined.split('/') {
        match p {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    parts.join("/")
}

fn folder(part: &str) -> &str {
    part.rfind('/').map_or("", |i| &part[..=i])
}

fn rels_of(part: &str) -> String {
    let (dir, file) = part.rsplit_once('/').unwrap_or(("", part));
    if dir.is_empty() { format!("_rels/{file}.rels") } else { format!("{dir}/_rels/{file}.rels") }
}

/// (workbook part, worksheet part) for the worksheet called `sheet`.
fn locate_sheet<R: Read + std::io::Seek>(zip: &mut zip::ZipArchive<R>, sheet: &str, max: u64) -> Result<(String, String)> {
    let missing = |what: &str| Error::Spreadsheet(format!("not an xlsx workbook: {what} is missing"));
    let root = read_part(zip, "_rels/.rels", max)?.ok_or_else(|| missing("_rels/.rels"))?;
    let wb_part = relationships(&root, "")?
        .into_iter()
        .find(|(_, ty, _)| ty.ends_with("/officeDocument"))
        .map(|(_, _, t)| t)
        .ok_or_else(|| missing("the workbook relationship"))?;
    let wb = read_part(zip, &wb_part, max)?.ok_or_else(|| missing(&wb_part))?;
    let mut r = Reader::from_reader(&wb[..]);
    let mut id = None;
    loop {
        match r.read_event().map_err(sp)? {
            Event::Start(e) | Event::Empty(e) if e.local_name().as_ref() == "sheet" && attr(&e, "name").as_deref() == Some(sheet) => {
                id = rel_id(&e);
                break;
            }
            Event::Eof => break,
            _ => {}
        }
    }
    let id = id.ok_or_else(|| Error::NoSuchSheet(sheet.to_string()))?;
    let rels = read_part(zip, &rels_of(&wb_part), max)?.ok_or_else(|| missing("the workbook's relationships"))?;
    let part = relationships(&rels, folder(&wb_part))?
        .into_iter()
        .find(|(i, _, _)| *i == id)
        .map(|(_, _, t)| t)
        .ok_or_else(|| missing(&format!("the part of worksheet {sheet:?}")))?;
    Ok((wb_part, part))
}

/// Does any worksheet other than `except` hold a formula?
fn other_sheets_have_formulas<R: Read + std::io::Seek>(zip: &mut zip::ZipArchive<R>, except: &str, max: u64) -> Result<bool> {
    let names: Vec<String> = zip
        .file_names()
        .filter_map(|n| n.ok().map(|n| n.into_owned()))
        .filter(|n| n.contains("worksheets/") && !n.contains("_rels/") && n.ends_with(".xml") && !n.eq_ignore_ascii_case(except))
        .collect();
    for n in names {
        let Some(xml) = read_part(zip, &n, max)? else { continue };
        let mut r = Reader::from_reader(&xml[..]);
        let mut in_cell = false;
        loop {
            match r.read_event().map_err(sp)? {
                Event::Start(e) if e.local_name().as_ref() == "c" => in_cell = true,
                Event::End(e) if e.local_name().as_ref() == "c" => in_cell = false,
                Event::Start(e) | Event::Empty(e) if in_cell && e.local_name().as_ref() == "f" => return Ok(true),
                Event::Eof => break,
                _ => {}
            }
        }
    }
    Ok(false)
}

/// Copy the package to `out`, replacing the parts in `parts`; every other
/// entry is copied without being decompressed.
fn write_package<R: Read + std::io::Seek>(zip: &mut zip::ZipArchive<R>, parts: &HashMap<String, Vec<u8>>, out: &Path) -> Result<()> {
    let file = File::create(out)?;
    let mut w = zip::ZipWriter::new(file);
    for i in 0..zip.len() {
        let name = zip.by_index_raw(i).map_err(sp)?.name().map_err(sp)?.into_owned();
        match parts.get(&name) {
            Some(bytes) => {
                let f = zip.by_index_raw(i).map_err(sp)?;
                let options = zip::write::SimpleFileOptions::default()
                    .compression_method(zip::CompressionMethod::Deflated)
                    .last_modified_time(f.last_modified().unwrap_or_default())
                    .large_file(bytes.len() as u64 >= u64::from(u32::MAX));
                drop(f);
                w.start_file(name, options).map_err(sp)?;
                w.write_all(bytes)?;
            }
            None => w.raw_copy_file(zip.by_index_raw(i).map_err(sp)?).map_err(sp)?,
        }
    }
    if !zip.comment().is_empty() {
        w.set_raw_comment(zip.comment().into()).map_err(sp)?;
    }
    let file = w.finish().map_err(sp)?;
    file.sync_all()?;
    Ok(())
}

// ---------- the grid, as import reads it ----------

type Grid = HashMap<(u32, u32), String>;

/// Non-empty cells of the worksheet, rendered as import renders them.
fn grid<R: Read + std::io::Seek>(book: &mut calamine::Xlsx<R>, sheet: &str, max: usize) -> Result<Grid> {
    let mut cells = book.worksheet_cells_reader(sheet).map_err(sp)?;
    let mut out = Grid::new();
    while let Some(c) = cells.next_cell().map_err(sp)? {
        let s = render(c.get_value(), max);
        if !s.is_empty() {
            out.insert(c.get_position(), s);
        }
    }
    Ok(out)
}

/// The same text `import` makes of a cell (kept in step with `import::render_view`).
fn render(d: &calamine::DataRef<'_>, max: usize) -> String {
    use calamine::DataRef as D;
    let s = match d {
        D::Empty | D::Error(_) => String::new(),
        D::String(s) | D::DateTimeIso(s) | D::DurationIso(s) => s.clone(),
        D::SharedString(s) => s.to_string(),
        D::Int(i) => i.to_string(),
        D::Float(f) => num(*f),
        D::Bool(b) => if *b { "TRUE" } else { "FALSE" }.to_string(),
        D::DateTime(dt) => date(dt),
    };
    match s.char_indices().nth(max) {
        Some((i, _)) => s[..i].to_string(),
        None => s,
    }
}

fn num(f: f64) -> String {
    if f.is_finite() && f.fract() == 0.0 && f.abs() < 1e15 { format!("{}", f as i64) } else { f.to_string() }
}

fn date(dt: &calamine::ExcelDateTime) -> String {
    let v = dt.as_f64();
    if !v.is_finite() {
        return num(v);
    }
    if dt.is_datetime() {
        if !(0.0..2_958_466.0).contains(&v) {
            return num(v);
        }
        let (y, mo, d, h, mi, s, _) = dt.to_ymd_hms_milli();
        if v < 1.0 {
            return format!("{h:02}:{mi:02}:{s:02}");
        }
        if (h, mi, s) == (0, 0, 0) { format!("{y:04}-{mo:02}-{d:02}") } else { format!("{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}:{s:02}") }
    } else {
        let secs = v * 86_400.0;
        if !(0.0..1e12).contains(&secs) {
            return num(v);
        }
        let secs = secs.round() as i64;
        format!("{:02}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60)
    }
}

/// (header row, first column), zero-based, of the table import loaded: its
/// header row ([`crate::Sheet::header_row`]), checked cell by cell against the
/// loaded headers and every loaded data row below it.
fn locate_table(grid: &Grid, cur: &crate::Sheet) -> Result<(u32, u32)> {
    let c0 = grid.keys().map(|&(_, c)| c).min().unwrap_or(0);
    let text = |r: u32, c: usize| grid.get(&(r, c0 + c as u32)).map_or("", String::as_str);
    let matches = |r: u32, cells: &[String]| cells.iter().enumerate().all(|(c, v)| text(r, c) == v);
    let header = u32::try_from(cur.header_row).map_err(sp)?;
    if !matches(header, &cur.headers) {
        return Err(Error::Spreadsheet(format!("row {} of the worksheet is not the header Quack loaded", header + 1)));
    }
    for (i, row) in cur.rows.iter().enumerate() {
        if !matches(header + 1 + i as u32, row) {
            return Err(Error::Spreadsheet(format!("row {} of the worksheet is not what Quack loaded", header + 2 + i as u32)));
        }
    }
    Ok((header, c0))
}

// ---------- worksheet scan ----------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Area {
    r0: u32,
    c0: u32,
    r1: u32,
    c1: u32,
}

impl Area {
    fn contains(&self, r: u32, c: u32) -> bool {
        (self.r0..=self.r1).contains(&r) && (self.c0..=self.c1).contains(&c)
    }
}

#[derive(Debug, Default)]
struct Scan {
    formulas: HashSet<(u32, u32)>,
    any_formula: bool,
    merges: Vec<Area>,
    /// List validations: the areas and `formula1`.
    lists: Vec<(Vec<Area>, String)>,
    /// `<col min max style>`, one-based columns.
    col_styles: Vec<(u32, u32, String)>,
}

/// Zero-based (row, col) of `D7` (`$` allowed).
fn parse_cell(s: &str) -> Option<(u32, u32)> {
    let s = s.trim().replace('$', "");
    let split = s.find(|c: char| c.is_ascii_digit())?;
    let (letters, digits) = s.split_at(split);
    if letters.is_empty() || letters.len() > 3 || !letters.chars().all(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    let col = letters.chars().fold(0u32, |n, c| n * 26 + (c.to_ascii_uppercase() as u32 - 'A' as u32 + 1)) - 1;
    let row: u32 = digits.parse().ok().filter(|&r| r > 0)?;
    Some((row - 1, col))
}

/// `D3:D200`, `D3`, or whole columns/rows (`D:D`, `$A:$B`, `3:5`).
fn parse_area(s: &str) -> Option<Area> {
    let (a, b) = s.split_once(':').unwrap_or((s, s));
    let ((r0, c0), (r1, c1)) = match (parse_cell(a), parse_cell(b)) {
        (Some(x), Some(y)) => (x, y),
        _ if s.contains(':') => {
            // Whole columns: the letters of `D:D`, as cells on the first and last row.
            let col = |v: &str| parse_cell(&format!("{}1", v.replace('$', ""))).map(|(_, c)| c);
            let row = |v: &str| v.replace('$', "").parse::<u32>().ok().filter(|&r| r > 0).map(|r| r - 1);
            match (col(a), col(b), row(a), row(b)) {
                (Some(c0), Some(c1), _, _) => ((0, c0), (MAX_ROW, c1)),
                (_, _, Some(r0), Some(r1)) => ((r0, 0), (r1, MAX_COL)),
                _ => return None,
            }
        }
        _ => return None,
    };
    Some(Area { r0: r0.min(r1), c0: c0.min(c1), r1: r0.max(r1), c1: c0.max(c1) })
}

const MAX_ROW: u32 = 1_048_575;
const MAX_COL: u32 = 16_383;

fn a1(row: u32, col: u32) -> String {
    let mut letters = Vec::new();
    let mut n = col + 1;
    while n > 0 {
        letters.push(b'A' + ((n - 1) % 26) as u8);
        n = (n - 1) / 26;
    }
    letters.reverse();
    format!("{}{}", String::from_utf8_lossy(&letters), row + 1)
}

/// Text of a text or entity event, entities resolved.
fn push_text(out: &mut String, ev: &Event<'_>) {
    match ev {
        Event::Text(t) => out.push_str(&t.xml10_content()),
        Event::CData(t) => out.push_str(t),
        Event::GeneralRef(g) => match g.resolve_char_ref() {
            Ok(Some(c)) => out.push(c),
            _ => out.push_str(match &**g {
                "lt" => "<",
                "gt" => ">",
                "amp" => "&",
                "quot" => "\"",
                "apos" => "'",
                _ => "",
            }),
        },
        _ => {}
    }
}

/// Position bookkeeping for `<row>`/`<c>` whose `r` may be left out.
#[derive(Default)]
struct Pos {
    row: Option<u32>,
    col: Option<u32>,
}

impl Pos {
    fn row(&mut self, e: &BytesStart<'_>) -> u32 {
        let r = attr(e, "r").and_then(|v| v.trim().parse::<u32>().ok()).filter(|&r| r > 0).map(|r| r - 1);
        let r = r.unwrap_or_else(|| self.row.map_or(0, |p| p + 1));
        self.row = Some(r);
        self.col = None;
        r
    }

    fn cell(&mut self, e: &BytesStart<'_>) -> (u32, u32) {
        let at = attr(e, "r").and_then(|v| parse_cell(&v));
        let row = self.row.unwrap_or(0);
        let col = at.map_or_else(|| self.col.map_or(0, |p| p + 1), |(_, c)| c);
        self.col = Some(col);
        (row, col)
    }
}

fn scan_sheet(xml: &[u8]) -> Result<Scan> {
    let mut r = Reader::from_reader(xml);
    let mut s = Scan::default();
    let mut pos = Pos::default();
    let mut cell: Option<(u32, u32)> = None;
    // Inside a list validation: (sqref, formula1 text, inside formula1, inside sqref element).
    let mut dv: Option<(String, String, bool, bool)> = None;
    loop {
        let ev = r.read_event().map_err(sp)?;
        match &ev {
            Event::Start(e) | Event::Empty(e) => {
                let empty = matches!(ev, Event::Empty(_));
                match e.local_name().as_ref() {
                    "row" => {
                        pos.row(e);
                    }
                    "c" => cell = if empty { None } else { Some(pos.cell(e)) },
                    // Only a cell's own <f>: extLst rules hold <xm:f> too.
                    "f" => {
                        if let Some(c) = cell {
                            s.any_formula = true;
                            s.formulas.insert(c);
                        }
                    }
                    "col" => {
                        let n = |k: &str| attr(e, k).and_then(|v| v.parse::<u32>().ok());
                        if let (Some(min), Some(max), Some(style)) = (n("min"), n("max"), attr(e, "style")) {
                            s.col_styles.push((min, max, style));
                        }
                    }
                    "mergeCell" => s.merges.extend(attr(e, "ref").and_then(|v| parse_area(&v))),
                    "dataValidation" if !empty && attr(e, "type").as_deref() == Some("list") => {
                        dv = Some((attr(e, "sqref").unwrap_or_default(), String::new(), false, false));
                    }
                    "formula1" if !empty => {
                        if let Some(d) = &mut dv {
                            d.2 = true;
                        }
                    }
                    "sqref" if !empty => {
                        if let Some(d) = &mut dv {
                            d.3 = true;
                        }
                    }
                    _ => {}
                }
                if empty && e.local_name().as_ref() == "c" {
                    pos.cell(e);
                }
            }
            Event::End(e) => match e.local_name().as_ref() {
                "c" => cell = None,
                "formula1" => {
                    if let Some(d) = &mut dv {
                        d.2 = false;
                    }
                }
                "sqref" => {
                    if let Some(d) = &mut dv {
                        d.3 = false;
                    }
                }
                "dataValidation" => {
                    if let Some((sqref, f, _, _)) = dv.take() {
                        let areas: Vec<Area> = sqref.split_whitespace().filter_map(parse_area).collect();
                        if !areas.is_empty() && !f.trim().is_empty() {
                            s.lists.push((areas, f.trim().to_string()));
                        }
                    }
                }
                _ => {}
            },
            Event::Text(_) | Event::CData(_) | Event::GeneralRef(_) => {
                if let Some(d) = &mut dv {
                    if d.2 {
                        push_text(&mut d.1, &ev);
                    } else if d.3 {
                        push_text(&mut d.0, &ev);
                    }
                }
            }
            Event::Eof => return Ok(s),
            _ => {}
        }
    }
}

// ---------- validation lists ----------

struct Lists<'a, R: Read + std::io::Seek> {
    book: &'a mut calamine::Xlsx<R>,
    sheet: &'a str,
    cache: HashMap<String, Option<Vec<String>>>,
    max: usize,
}

impl<R: Read + std::io::Seek> Lists<'_, R> {
    /// Entries of a list validation's `formula1`: an inline `"a,b,c"`, a
    /// range (`$H$1:$H$4`, `Lists!$A$1:$A$4`) or a defined name for one.
    /// `None` when it is something else (`INDIRECT(...)`, `OFFSET(...)`).
    fn entries(&mut self, formula: &str) -> Option<Vec<String>> {
        if let Some(v) = self.cache.get(formula) {
            return v.clone();
        }
        let v = self.resolve(formula, 0);
        self.cache.insert(formula.to_string(), v.clone());
        v
    }

    fn resolve(&mut self, formula: &str, depth: u8) -> Option<Vec<String>> {
        let f = formula.trim().trim_start_matches('=').trim();
        if let Some(inner) = f.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
            return Some(inner.replace("\"\"", "\"").split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect());
        }
        let (sheet, range) = match f.rsplit_once('!') {
            Some((s, r)) => {
                let s = s.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')).map_or_else(|| s.to_string(), |s| s.replace("''", "'"));
                (s, r)
            }
            None => (self.sheet.to_string(), f),
        };
        if let Some(area) = parse_area(range) {
            let mut cells = self.book.worksheet_cells_reader(&sheet).ok()?;
            let mut found: BTreeMap<(u32, u32), String> = BTreeMap::new();
            while let Ok(Some(c)) = cells.next_cell() {
                let (r, col) = c.get_position();
                if area.contains(r, col) {
                    let s = render(c.get_value(), self.max).trim().to_string();
                    if !s.is_empty() {
                        found.insert((r, col), s);
                    }
                }
            }
            return Some(found.into_values().collect());
        }
        if depth > 0 || f.contains(['(', ' ', ',']) {
            return None;
        }
        use calamine::Reader as _;
        let target = self.book.defined_names().iter().find(|(n, _)| n.eq_ignore_ascii_case(f)).map(|(_, v)| v.clone())?;
        self.resolve(&target, depth + 1)
    }
}

/// The list's own spelling of `value`: the same text, the same text in any
/// case, the only entry with the same status (`Pass` → `Passed`), or the only
/// entry one is a prefix of. `None` when there is no single answer.
fn fit_to_list(value: &str, list: &[String]) -> Option<String> {
    let v = value.trim();
    if let Some(e) = list.iter().find(|e| e.as_str() == v).or_else(|| list.iter().find(|e| e.eq_ignore_ascii_case(v))) {
        return Some(e.clone());
    }
    let one = |hits: Vec<&String>| if hits.len() == 1 { Some(hits[0].clone()) } else { None };
    let st = status_of(v);
    if matches!(st, Status::Pass | Status::Fail | Status::Blocked | Status::Skip)
        && let Some(e) = one(list.iter().filter(|e| status_of(e) == st).collect())
    {
        return Some(e);
    }
    let lv = v.to_lowercase();
    one(list.iter().filter(|e| {
        let le = e.to_lowercase();
        !le.is_empty() && !lv.is_empty() && (le.starts_with(&lv) || lv.starts_with(&le))
    }).collect())
}

// ---------- what to write ----------

struct Plan {
    /// row -> col -> text, zero-based.
    targets: BTreeMap<u32, BTreeMap<u32, String>>,
    changed: Vec<CellChange>,
    skipped: Vec<SkippedCell>,
}

/// Columns by name (hint removed; exact, then ignoring case), the n-th
/// duplicate to the n-th duplicate.
fn column_map(from: &[String], to: &[String]) -> Vec<Option<usize>> {
    let names = |h: &[String]| h.iter().map(|h| parse_header_hint(h).0).collect::<Vec<_>>();
    let (from, to) = (names(from), names(to));
    let nth = |names: &[String], i: usize| names[..i].iter().filter(|n| n.eq_ignore_ascii_case(&names[i])).count();
    (0..from.len())
        .map(|i| {
            let k = nth(&from, i);
            let pick = |eq: &dyn Fn(&str, &str) -> bool| (0..to.len()).filter(|&j| eq(&to[j], &from[i])).nth(k);
            pick(&|a, b| a == b).or_else(|| pick(&|a, b| a.eq_ignore_ascii_case(b)))
        })
        .collect()
}

fn plan<R: Read + std::io::Seek>(session: &Session, cur: &crate::Sheet, origin: (u32, u32), scan: &Scan, lists: &mut Lists<'_, R>) -> Result<Plan> {
    let (header, c0) = origin;
    let ss = session.sheet();
    let schema = session.schema();
    let cols = column_map(&ss.headers, &cur.headers);
    let read_only: Vec<usize> = schema.columns.iter().filter(|c| !c.editable()).map(|c| c.index).collect();
    let id_col = session
        .open_report()
        .id_column
        .as_deref()
        .and_then(|n| schema.columns.iter().position(|c| c.name == n).or_else(|| schema.columns.iter().position(|c| c.name.eq_ignore_ascii_case(n))));

    // Rows of `cur` by ID, and by read-only content (with occurrence index).
    let mut by_id: HashMap<&str, Vec<usize>> = HashMap::new();
    if let Some(j) = id_col.and_then(|c| cols[c]) {
        for (i, row) in cur.rows.iter().enumerate() {
            by_id.entry(row[j].trim()).or_default().push(i);
        }
    }
    let content = |row: &[String], map: &dyn Fn(usize) -> Option<usize>| -> Option<Vec<String>> {
        read_only.iter().map(|&c| map(c).map(|j| row[j].trim().to_string())).collect()
    };
    let mut by_content: HashMap<Vec<String>, Vec<usize>> = HashMap::new();
    for (i, row) in cur.rows.iter().enumerate() {
        if let Some(k) = content(row, &|c| cols[c]) {
            by_content.entry(k).or_default().push(i);
        }
    }
    let mut seen_content: HashMap<Vec<String>, usize> = HashMap::new();

    let mut p = Plan { targets: BTreeMap::new(), changed: Vec::new(), skipped: Vec::new() };
    for r in 0..session.row_count() {
        let srow = &ss.rows[r];
        let label = id_col
            .map(|c| srow[c].trim())
            .filter(|s| !s.is_empty())
            .or_else(|| read_only.iter().map(|&c| srow[c].trim()).find(|s| !s.is_empty()))
            .map_or_else(|| format!("row {}", r + 1), |s| s.chars().take(80).collect());
        let key = session.row_key(r).unwrap_or_default();
        let target = if let Some(id) = key.strip_prefix("id:") {
            by_id.get(id).filter(|v| v.len() == 1).map(|v| v[0])
        } else if key.starts_with("pos:") {
            (r < cur.rows.len()).then_some(r)
        } else {
            content(srow, &Some).and_then(|k| {
                let n = seen_content.entry(k.clone()).or_default();
                *n += 1;
                by_content.get(&k).and_then(|v| v.get(*n - 1).copied())
            })
        };
        for col in schema.columns.iter().filter(|c| c.editable()) {
            let mut text = session.cell_text(r, col.index)?;
            if col.kind == ColumnKind::Text && text != srow[col.index] && formula_like(&text) {
                text.insert(0, '\'');
            }
            let skip = |cell: Option<String>, value: &str, reason| SkippedCell { cell, row: label.clone(), column: col.name.clone(), value: value.to_string(), reason };
            let (Some(i), Some(j)) = (target, cols[col.index]) else {
                if text != srow[col.index] {
                    p.skipped.push(skip(None, &text, if target.is_none() { SkipReason::RowNotFound } else { SkipReason::ColumnNotFound }));
                }
                continue;
            };
            let now = &cur.rows[i][j];
            if &text == now {
                continue;
            }
            let (row, cn) = (header + 1 + i as u32, c0 + j as u32);
            let cell = a1(row, cn);
            let mut value = text.clone();
            let mut mapped_from = None;
            if !text.is_empty() {
                let formula = scan.lists.iter().find(|(areas, _)| areas.iter().any(|a| a.contains(row, cn))).map(|(_, f)| f.clone());
                if let Some(list) = formula.and_then(|f| lists.entries(&f)) {
                    match fit_to_list(&text, &list) {
                        Some(e) if e != text => {
                            mapped_from = Some(text.clone());
                            value = e;
                        }
                        Some(_) => {}
                        None => {
                            p.skipped.push(skip(Some(cell), &text, SkipReason::NotInList { list }));
                            continue;
                        }
                    }
                }
            }
            if &value == now {
                continue;
            }
            let reason = if scan.formulas.contains(&(row, cn)) {
                Some(SkipReason::Formula)
            } else if scan.merges.iter().any(|m| m.contains(row, cn) && (m.r0, m.c0) != (row, cn)) {
                Some(SkipReason::MergedCell)
            } else if value.encode_utf16().count() > 32_767 {
                Some(SkipReason::TooLong)
            } else {
                None
            };
            if let Some(reason) = reason {
                p.skipped.push(skip(Some(cell), &value, reason));
                continue;
            }
            p.targets.entry(row).or_default().insert(cn, value.clone());
            p.changed.push(CellChange { cell, row: label.clone(), column: col.name.clone(), value, mapped_from });
        }
    }
    Ok(p)
}

// ---------- rewriting the worksheet ----------

/// Text for an `<is><t>`: XML-escaped, characters XML can't hold as `_xHHHH_`,
/// and a literal `_xHHHH_` protected as `_x005F_xHHHH_` (what Excel does).
fn cell_text_xml(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let b = s.as_bytes();
    for (i, ch) in s.char_indices() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '_' if b.len() >= i + 7 && b[i + 1] == b'x' && b[i + 2..i + 6].iter().all(u8::is_ascii_hexdigit) && b[i + 6] == b'_' => out.push_str("_x005F_"),
            '\t' | '\n' => out.push(ch),
            c if (c as u32) < 0x20 || c == '\u{FFFE}' || c == '\u{FFFF}' => out.push_str(&format!("_x{:04X}_", c as u32)),
            c => out.push(c),
        }
    }
    out
}

fn attr_xml(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('"', "&quot;")
}

struct Writer<'a> {
    xml: &'a [u8],
    out: Vec<u8>,
    copied: usize,
    prefix: String,
}

impl Writer<'_> {
    fn copy_to(&mut self, at: usize) {
        self.out.extend_from_slice(&self.xml[self.copied..at]);
        self.copied = at;
    }

    fn put(&mut self, s: &str) {
        self.out.extend_from_slice(s.as_bytes());
    }

    fn cell(&mut self, row: u32, col: u32, style: Option<&str>, text: &str) {
        let p = self.prefix.clone();
        let s = style.map(|s| format!(" s=\"{}\"", attr_xml(s))).unwrap_or_default();
        let r = a1(row, col);
        if text.is_empty() {
            self.put(&format!("<{p}c r=\"{r}\"{s}/>"));
            return;
        }
        let space = if text.trim() != text || text.contains('\n') { " xml:space=\"preserve\"" } else { "" };
        self.put(&format!("<{p}c r=\"{r}\"{s} t=\"inlineStr\"><{p}is><{p}t{space}>{}</{p}t></{p}is></{p}c>", cell_text_xml(text)));
    }

    fn new_row(&mut self, row: u32, cells: &BTreeMap<u32, String>, scan: &Scan) {
        let p = self.prefix.clone();
        self.put(&format!("<{p}row r=\"{}\">", row + 1));
        for (&c, text) in cells.iter().filter(|(_, t)| !t.is_empty()) {
            let style = col_style(scan, c);
            self.cell(row, c, style, text);
        }
        self.put(&format!("</{p}row>"));
    }

    /// Re-emit the start tag `start..end` (`end` before its `>` or `/>`) with
    /// `r="<r>"` added after its name; the rest is copied as usual.
    fn add_r(&mut self, start: usize, end: usize, name_len: usize, r: &str) {
        self.copy_to(start);
        let head = start + 1 + name_len;
        self.out.extend_from_slice(&self.xml[start..head]);
        self.put(&format!(" r=\"{r}\""));
        self.out.extend_from_slice(&self.xml[head..end]);
        self.copied = end;
    }
}

/// Style a new cell in column `col` takes from its `<col>` (Excel does the same).
fn col_style(scan: &Scan, col: u32) -> Option<&str> {
    scan.col_styles.iter().find(|(min, max, _)| (*min..=*max).contains(&(col + 1))).map(|(_, _, s)| s.as_str())
}

fn rewrite_sheet(xml: &[u8], targets: &BTreeMap<u32, BTreeMap<u32, String>>, scan: &Scan) -> Result<Vec<u8>> {
    let mut r = Reader::from_reader(xml);
    let mut w = Writer { xml, out: Vec::with_capacity(xml.len() + 4096), copied: 0, prefix: String::new() };
    let mut pending = targets.clone();
    let mut in_data = false;
    let mut pos = Pos::default();
    // Cells still to write in the current row, and the style new cells take there.
    let mut row_cells: Option<(u32, BTreeMap<u32, String>, Option<String>)> = None;
    loop {
        let start = r.buffer_position() as usize;
        let ev = r.read_event().map_err(sp)?;
        let end = r.buffer_position() as usize;
        match ev {
            Event::Start(e) if e.local_name().as_ref() == "sheetData" => {
                in_data = true;
                let name = e.name();
                w.prefix = name.prefix().map(|p| format!("{}:", p.as_ref())).unwrap_or_default();
            }
            Event::Empty(e) if e.local_name().as_ref() == "sheetData" && !pending.is_empty() => {
                let name = e.name();
                w.prefix = name.prefix().map(|p| format!("{}:", p.as_ref())).unwrap_or_default();
                w.copy_to(start);
                let p = w.prefix.clone();
                w.put(&format!("<{p}sheetData>"));
                for (row, cells) in std::mem::take(&mut pending) {
                    w.new_row(row, &cells, scan);
                }
                w.put(&format!("</{p}sheetData>"));
                w.copied = end;
            }
            Event::Start(ref e) | Event::Empty(ref e) if in_data && e.local_name().as_ref() == "row" => {
                let empty = matches!(ev, Event::Empty(_));
                let has_r = attr(e, "r").is_some();
                let rn = pos.row(e);
                let earlier: Vec<u32> = pending.range(..rn).map(|(&k, _)| k).collect();
                if !earlier.is_empty() {
                    w.copy_to(start);
                    for k in earlier {
                        let cells = pending.remove(&k).unwrap_or_default();
                        w.new_row(k, &cells, scan);
                    }
                }
                if !has_r {
                    w.add_r(start, if empty { end - 2 } else { end - 1 }, e.name().as_ref().len(), &(rn + 1).to_string());
                }
                let style = (attr(e, "customFormat").is_some_and(|v| v == "1" || v == "true")).then(|| attr(e, "s")).flatten();
                let cells = pending.remove(&rn);
                if empty {
                    if let Some(cells) = cells.filter(|c| c.values().any(|t| !t.is_empty())) {
                        // `<row .../>` becomes `<row ...>cells</row>`.
                        w.copy_to(end - 2);
                        let trim = w.out.iter().rev().take_while(|b| b.is_ascii_whitespace()).count();
                        w.out.truncate(w.out.len() - trim);
                        w.put(">");
                        for (&c, text) in cells.iter().filter(|(_, t)| !t.is_empty()) {
                            let st = style.as_deref().or_else(|| col_style(scan, c));
                            w.cell(rn, c, st, text);
                        }
                        let p = w.prefix.clone();
                        w.put(&format!("</{p}row>"));
                        w.copied = end;
                    }
                } else {
                    row_cells = cells.map(|c| (rn, c, style));
                }
            }
            Event::Start(ref e) | Event::Empty(ref e) if in_data && e.local_name().as_ref() == "c" => {
                let empty = matches!(ev, Event::Empty(_));
                let has_r = attr(e, "r").is_some();
                let (rn, cn) = pos.cell(e);
                let Some((_, cells, style)) = row_cells.as_mut() else {
                    if !empty {
                        let name = e.name().as_ref().to_string();
                        r.read_to_end(QName(&name)).map_err(sp)?;
                    }
                    continue;
                };
                let before: Vec<u32> = cells.range(..cn).map(|(&k, _)| k).collect();
                if !before.is_empty() {
                    w.copy_to(start);
                    for k in before {
                        let text = cells.remove(&k).unwrap_or_default();
                        if !text.is_empty() {
                            let st = style.clone();
                            w.cell(rn, k, st.as_deref().or_else(|| col_style(scan, k)), &text);
                        }
                    }
                }
                let replace = cells.remove(&cn);
                let s_attr = attr(e, "s");
                let name = e.name().as_ref().to_string();
                let mut close = end;
                if !empty {
                    r.read_to_end(QName(&name)).map_err(sp)?;
                    close = r.buffer_position() as usize;
                }
                match replace {
                    Some(text) => {
                        w.copy_to(start);
                        w.cell(rn, cn, s_attr.as_deref(), &text);
                        w.copied = close;
                    }
                    None if !has_r => w.add_r(start, if empty { end - 2 } else { end - 1 }, name.len(), &a1(rn, cn)),
                    None => {}
                }
            }
            Event::End(e) if in_data && e.local_name().as_ref() == "row" => {
                if let Some((rn, cells, style)) = row_cells.take() {
                    w.copy_to(start);
                    for (c, text) in cells.into_iter().filter(|(_, t)| !t.is_empty()) {
                        w.cell(rn, c, style.as_deref().or_else(|| col_style(scan, c)), &text);
                    }
                }
            }
            Event::End(e) if e.local_name().as_ref() == "sheetData" => {
                in_data = false;
                if !pending.is_empty() {
                    w.copy_to(start);
                    for (row, cells) in std::mem::take(&mut pending) {
                        w.new_row(row, &cells, scan);
                    }
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    if !pending.is_empty() || row_cells.is_some() {
        return Err(Error::Spreadsheet("the worksheet has no sheetData to write into".into()));
    }
    w.copy_to(xml.len());
    Ok(w.out)
}

// ---------- workbook.xml ----------

/// Elements that come after `<calcPr>` in a workbook, in schema order.
const AFTER_CALC_PR: [&str; 9] = [
    "oleSize",
    "customWorkbookViews",
    "pivotCaches",
    "smartTagPr",
    "smartTagTypes",
    "webPublishing",
    "fileRecoveryPr",
    "webPublishObjects",
    "extLst",
];

/// `workbook.xml` with `<calcPr fullCalcOnLoad="1">`, or `None` when it already says so.
fn full_calc_on_load(xml: &[u8]) -> Result<Option<Vec<u8>>> {
    let mut r = Reader::from_reader(xml);
    let mut depth = 0usize;
    let mut prefix = String::new();
    loop {
        let start = r.buffer_position() as usize;
        let ev = r.read_event().map_err(sp)?;
        let end = r.buffer_position() as usize;
        let splice = |at: usize, until: usize, s: &str| {
            let mut out = Vec::with_capacity(xml.len() + s.len());
            out.extend_from_slice(&xml[..at]);
            out.extend_from_slice(s.as_bytes());
            out.extend_from_slice(&xml[until..]);
            out
        };
        match &ev {
            Event::Start(e) | Event::Empty(e) => {
                let name = local(e.name());
                if depth == 0 {
                    prefix = e.name().prefix().map(|p| format!("{}:", p.as_ref())).unwrap_or_default();
                } else if depth == 1 && name == "calcPr" {
                    if attr(e, "fullCalcOnLoad").is_some_and(|v| v == "1" || v == "true") {
                        return Ok(None);
                    }
                    let qname = e.name().as_ref().to_string();
                    let mut tag = format!("<{qname}");
                    for a in e.attributes().flatten().filter(|a| a.key.as_ref() != "fullCalcOnLoad") {
                        let raw = a.value.replace('"', "&quot;");
                        tag.push_str(&format!(" {}=\"{raw}\"", a.key.as_ref()));
                    }
                    tag.push_str(" fullCalcOnLoad=\"1\"");
                    tag.push_str(if matches!(ev, Event::Empty(_)) { "/>" } else { ">" });
                    return Ok(Some(splice(start, end, &tag)));
                } else if depth == 1 && AFTER_CALC_PR.contains(&name.as_str()) {
                    return Ok(Some(splice(start, start, &format!("<{prefix}calcPr fullCalcOnLoad=\"1\"/>"))));
                }
                if matches!(ev, Event::Start(_)) {
                    depth += 1;
                }
            }
            Event::End(_) => {
                if depth == 1 {
                    return Ok(Some(splice(start, start, &format!("<{prefix}calcPr fullCalcOnLoad=\"1\"/>"))));
                }
                depth = depth.saturating_sub(1);
            }
            Event::Eof => return Err(Error::Spreadsheet("workbook.xml has no root element".into())),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cell_refs_round_trip() {
        for (s, rc) in [("A1", (0, 0)), ("$D$7", (6, 3)), ("Z10", (9, 25)), ("AA1", (0, 26)), ("XFD3", (2, 16383))] {
            assert_eq!(parse_cell(s), Some(rc), "{s}");
            assert_eq!(a1(rc.0, rc.1), s.replace('$', ""));
        }
        assert_eq!(parse_cell("ResultList"), None);
        assert_eq!(parse_area("D3:D200"), Some(Area { r0: 2, c0: 3, r1: 199, c1: 3 }));
        assert_eq!(parse_area("$D:$E"), Some(Area { r0: 0, c0: 3, r1: MAX_ROW, c1: 4 }));
        assert_eq!(parse_area("3:5"), Some(Area { r0: 2, c0: 0, r1: 4, c1: MAX_COL }));
        assert_eq!(parse_area("D"), None);
    }

    #[test]
    fn values_fit_the_list_spelling() {
        let list: Vec<String> = ["Passed", "Failed", "Blocked", "Not run"].map(String::from).to_vec();
        assert_eq!(fit_to_list("Pass", &list).as_deref(), Some("Passed"));
        assert_eq!(fit_to_list("fail", &list).as_deref(), Some("Failed"));
        assert_eq!(fit_to_list("BLOCKED", &list).as_deref(), Some("Blocked"));
        assert_eq!(fit_to_list("Skip", &list), None);
        let two: Vec<String> = ["Pass", "Pass with notes"].map(String::from).to_vec();
        assert_eq!(fit_to_list("pass", &two).as_deref(), Some("Pass"));
        assert_eq!(fit_to_list("Passed", &two).as_deref(), Some("Pass"));
        let ambiguous: Vec<String> = ["Passed", "Pass with notes"].map(String::from).to_vec();
        assert_eq!(fit_to_list("Pass", &ambiguous), None);
    }

    #[test]
    fn text_is_escaped_for_excel() {
        assert_eq!(cell_text_xml("a<b & c_x0041_\u{1}"), "a&lt;b &amp; c_x005F_x0041__x0001_");
    }

    #[test]
    fn calc_pr_is_added_in_schema_order() {
        let x = br#"<workbook xmlns="m"><sheets/><definedNames/><extLst/></workbook>"#;
        let out = String::from_utf8(full_calc_on_load(x).unwrap().unwrap()).unwrap();
        assert_eq!(out, r#"<workbook xmlns="m"><sheets/><definedNames/><calcPr fullCalcOnLoad="1"/><extLst/></workbook>"#);
        let x = br#"<x:workbook xmlns:x="m"><x:sheets/><x:calcPr calcId="191029"/></x:workbook>"#;
        let out = String::from_utf8(full_calc_on_load(x).unwrap().unwrap()).unwrap();
        assert_eq!(out, r#"<x:workbook xmlns:x="m"><x:sheets/><x:calcPr calcId="191029" fullCalcOnLoad="1"/></x:workbook>"#);
        assert!(full_calc_on_load(br#"<workbook><calcPr fullCalcOnLoad="1"/></workbook>"#).unwrap().is_none());
        let x = br#"<workbook><sheets/></workbook>"#;
        assert_eq!(full_calc_on_load(x).unwrap().unwrap(), br#"<workbook><sheets/><calcPr fullCalcOnLoad="1"/></workbook>"#);
    }

    #[test]
    fn rewrite_replaces_inserts_and_keeps_the_rest() {
        let xml = br#"<worksheet><cols><col min="3" max="3" style="9"/></cols><sheetData><row r="1"><c r="A1" t="s"><v>0</v></c></row><row r="2" spans="1:3"><c r="A2" s="4" t="s"><v>1</v></c><c r="B2" s="5"/></row><row r="4"><c r="A4"><v>2</v></c></row></sheetData><mergeCells/></worksheet>"#;
        let scan = scan_sheet(xml).unwrap();
        let mut t: BTreeMap<u32, BTreeMap<u32, String>> = BTreeMap::new();
        t.entry(1).or_default().insert(1, "Pass".into());
        t.entry(1).or_default().insert(2, " x ".into());
        t.entry(2).or_default().insert(0, "new".into());
        t.entry(4).or_default().insert(1, "end".into());
        let out = String::from_utf8(rewrite_sheet(xml, &t, &scan).unwrap()).unwrap();
        assert_eq!(
            out,
            concat!(
                r#"<worksheet><cols><col min="3" max="3" style="9"/></cols><sheetData><row r="1"><c r="A1" t="s"><v>0</v></c></row>"#,
                r#"<row r="2" spans="1:3"><c r="A2" s="4" t="s"><v>1</v></c><c r="B2" s="5" t="inlineStr"><is><t>Pass</t></is></c>"#,
                r#"<c r="C2" s="9" t="inlineStr"><is><t xml:space="preserve"> x </t></is></c></row>"#,
                r#"<row r="3"><c r="A3" t="inlineStr"><is><t>new</t></is></c></row>"#,
                r#"<row r="4"><c r="A4"><v>2</v></c></row>"#,
                r#"<row r="5"><c r="B5" t="inlineStr"><is><t>end</t></is></c></row></sheetData><mergeCells/></worksheet>"#
            )
        );
    }

    #[test]
    fn rewrite_numbers_implicit_cells_it_touches() {
        let xml = br#"<x:worksheet xmlns:x="m"><x:sheetData><x:row><x:c t="s"><x:v>0</x:v></x:c><x:c><x:v>5</x:v></x:c></x:row></x:sheetData></x:worksheet>"#;
        let scan = scan_sheet(xml).unwrap();
        let mut t: BTreeMap<u32, BTreeMap<u32, String>> = BTreeMap::new();
        t.entry(0).or_default().insert(1, "Fail".into());
        let out = String::from_utf8(rewrite_sheet(xml, &t, &scan).unwrap()).unwrap();
        assert_eq!(out, r#"<x:worksheet xmlns:x="m"><x:sheetData><x:row r="1"><x:c r="A1" t="s"><x:v>0</x:v></x:c><x:c r="B1" t="inlineStr"><x:is><x:t>Fail</x:t></x:is></x:c></x:row></x:sheetData></x:worksheet>"#);
    }

    #[test]
    fn scan_finds_lists_formulas_and_merges() {
        let xml = br#"<worksheet xmlns:xm="xm" xmlns:x14="x14"><sheetData><row r="3"><c r="G3"><f>1+1</f><v>2</v></c></row></sheetData><mergeCells><mergeCell ref="A1:G1"/></mergeCells><dataValidations><dataValidation type="list" sqref="D3:D9 F3"><formula1>"Passed,Failed"</formula1></dataValidation></dataValidations><extLst><ext><x14:dataValidations><x14:dataValidation type="list"><x14:formula1><xm:f>Lists!$A$1:$A$4</xm:f></x14:formula1><xm:sqref>E3:E9</xm:sqref></x14:dataValidation></x14:dataValidations></ext></extLst></worksheet>"#;
        let s = scan_sheet(xml).unwrap();
        assert!(s.formulas.contains(&(2, 6)) && s.any_formula);
        assert_eq!(s.merges, vec![Area { r0: 0, c0: 0, r1: 0, c1: 6 }]);
        assert_eq!(s.lists.len(), 2);
        assert_eq!(s.lists[0].1, "\"Passed,Failed\"");
        assert_eq!(s.lists[0].0.len(), 2);
        assert_eq!(s.lists[1], (vec![Area { r0: 2, c0: 4, r1: 8, c1: 4 }], "Lists!$A$1:$A$4".to_string()));
    }
}
