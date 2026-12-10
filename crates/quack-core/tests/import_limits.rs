//! Untrusted-input hardening of `load`: decompression bombs, amplification,
//! encodings, delimiter sniffing and odd date values.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use quack_core::*;
use tempfile::TempDir;

fn write(dir: &TempDir, name: &str, bytes: &[u8]) -> PathBuf {
    let p = dir.path().join(name);
    std::fs::write(&p, bytes).unwrap();
    p
}

fn load_default(p: &Path) -> Result<Sheet> {
    load(p, &LoadOptions::default())
}

/// Peak resident memory of this test process so far, in MiB (Linux only).
fn peak_rss_mib() -> Option<u64> {
    let s = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = s.lines().find(|l| l.starts_with("VmHWM:"))?;
    Some(line.split_whitespace().nth(1)?.parse::<u64>().ok()? / 1024)
}

/// Every test in this binary is small; a bomb that got materialised would
/// push the process far past this.
fn assert_bounded_memory() {
    if let Some(mib) = peak_rss_mib() {
        assert!(mib < 512, "peak RSS {mib} MiB");
    }
}

fn assert_too_large(r: Result<Sheet>, started: Instant) {
    match r {
        Err(Error::TooLarge(_)) => {}
        Err(e) => panic!("expected TooLarge, got {e:?}"),
        Ok(s) => panic!("expected TooLarge, loaded {} rows", s.rows.len()),
    }
    assert!(started.elapsed() < Duration::from_secs(10), "took {:?}", started.elapsed());
    assert_bounded_memory();
}

/// A minimal xlsx package built by hand, so bombs can declare whatever they like.
fn xlsx(dir: &TempDir, name: &str, sheet_data: &str, shared: Option<&str>) -> PathBuf {
    xlsx_with(dir, name, sheet_data, shared, &[])
}

/// Like [`xlsx`], plus `extra` parts; an extra part replaces a standard one
/// of the same name.
fn xlsx_with(dir: &TempDir, name: &str, sheet_data: &str, shared: Option<&str>, extra: &[(&str, &str)]) -> PathBuf {
    let p = dir.path().join(name);
    let mut z = zip::ZipWriter::new(std::fs::File::create(&p).unwrap());
    let opt = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for (path, body) in extra {
        z.start_file(*path, opt).unwrap();
        z.write_all(body.as_bytes()).unwrap();
    }
    let mut part = |path: &str, body: &str| {
        if extra.iter().any(|(p, _)| *p == path) {
            return;
        }
        z.start_file(path, opt).unwrap();
        z.write_all(body.as_bytes()).unwrap();
    };
    part(
        "[Content_Types].xml",
        r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>"#,
    );
    part(
        "_rels/.rels",
        r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#,
    );
    part(
        "xl/workbook.xml",
        r#"<?xml version="1.0" encoding="UTF-8"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Cases" sheetId="1" r:id="rId1"/></sheets></workbook>"#,
    );
    part(
        "xl/_rels/workbook.xml.rels",
        r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#,
    );
    part(
        "xl/worksheets/sheet1.xml",
        &format!(
            r#"<?xml version="1.0" encoding="UTF-8"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>{sheet_data}</sheetData></worksheet>"#
        ),
    );
    if let Some(sst) = shared {
        part(
            "xl/sharedStrings.xml",
            &format!(
                r#"<?xml version="1.0" encoding="UTF-8"?><sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">{sst}</sst>"#
            ),
        );
    }
    z.finish().unwrap();
    p
}

fn inline(cell: &str, text: &str) -> String {
    format!(r#"<c r="{cell}" t="inlineStr"><is><t>{text}</t></is></c>"#)
}

#[test]
fn handmade_xlsx_loads() {
    let d = TempDir::new().unwrap();
    let rows = format!(
        r#"<row r="3">{}{}</row><row r="4">{}<c r="D4" t="s"><v>0</v></c></row>"#,
        inline("C3", "ID"),
        inline("D3", "Name"),
        inline("C4", "TC-1"),
    );
    let p = xlsx(&d, "ok.xlsx", &rows, Some("<si><t>shared</t></si>"));
    let s = load_default(&p).unwrap();
    assert_eq!(s.headers, ["ID", "Name"]);
    assert_eq!(s.rows, [["TC-1", "shared"]]);
}

#[test]
fn xlsx_far_cell_bomb_is_rejected_without_a_dense_grid() {
    let d = TempDir::new().unwrap();
    // Declares A1:CM1048576 and has a single value in the last row: the
    // old dense range for this was ~95 million cells (3.2 GB RSS).
    let rows = format!(r#"<row r="1">{}</row><row r="1048576"><c r="CM1048576"><v>1</v></c></row>"#, inline("A1", "ID"));
    let p = xlsx(&d, "far.xlsx", &rows, None);
    assert!(std::fs::metadata(&p).unwrap().len() < 10_000);
    let t = Instant::now();
    assert_too_large(load_default(&p), t);
}

#[test]
fn xlsx_far_column_and_cell_budget() {
    let d = TempDir::new().unwrap();
    let rows = format!(r#"<row r="1">{}<c r="XFD1"><v>1</v></c></row>"#, inline("A1", "ID"));
    let p = xlsx(&d, "wide.xlsx", &rows, None);
    let t = Instant::now();
    assert_too_large(load_default(&p), t);

    // Within rows and columns, but over the cell budget once padded.
    let rows = format!(r#"<row r="1">{}<c r="J1"><v>1</v></c></row><row r="200"><c r="A200"><v>2</v></c></row>"#, inline("A1", "ID"));
    let p = xlsx(&d, "grid.xlsx", &rows, None);
    let mut o = LoadOptions::default();
    o.limits.max_cells = 1_000;
    assert!(matches!(load(&p, &o), Err(Error::TooLarge(_))));
    o.limits.max_cells = 2_000;
    assert_eq!(load(&p, &o).unwrap().rows.len(), 199);
}

#[test]
fn xlsx_shared_string_amplification_is_rejected() {
    let d = TempDir::new().unwrap();
    // One 1 MiB shared string referenced by 5,000 cells: 5 GB if every cell
    // got its own copy. Each kept copy is clipped, and the clipped total
    // still exceeds the 64 MiB text budget.
    let sst = format!("<si><t>{}</t></si>", "x".repeat(1 << 20));
    let mut rows = format!(r#"<row r="1">{}</row>"#, inline("A1", "ID"));
    for r in 2..=5_000 {
        rows.push_str(&format!(r#"<row r="{r}"><c r="A{r}" t="s"><v>0</v></c></row>"#));
    }
    let p = xlsx(&d, "sst.xlsx", &rows, Some(&sst));
    let t = Instant::now();
    assert_too_large(load_default(&p), t);
}

#[test]
fn xlsx_shared_string_table_over_budget_is_rejected_before_parsing() {
    let d = TempDir::new().unwrap();
    let sst = format!("<si><t>{}</t></si>", "y".repeat(2 << 20));
    let rows = format!(r#"<row r="1">{}</row>"#, inline("A1", "ID"));
    let p = xlsx(&d, "big-sst.xlsx", &rows, Some(&sst));
    let mut o = LoadOptions::default();
    o.limits.max_text_bytes = 1 << 20;
    let t = Instant::now();
    assert_too_large(load(&p, &o), t);
    // The same file is fine with the default budget.
    assert_eq!(load_default(&p).unwrap().headers, ["ID"]);

    // Many tiny strings are bounded by count, like cells.
    let sst = "<si><t>a</t></si>".repeat(40_000);
    let p = xlsx(&d, "many-sst.xlsx", &rows, Some(&sst));
    assert_eq!(load(&p, &o).unwrap().headers, ["ID"]);
    o.limits.max_cells = 10_000;
    assert!(matches!(load(&p, &o), Err(Error::TooLarge(_))));
}

#[test]
fn xlsx_oversized_xml_token_and_dtd_are_rejected() {
    let d = TempDir::new().unwrap();
    let rows = format!(r#"<row r="1">{}</row>"#, inline("A1", &"z".repeat(5 << 20)));
    let p = xlsx(&d, "token.xlsx", &rows, None);
    let t = Instant::now();
    assert_too_large(load_default(&p), t);

    // A cell made of many small rich-text runs is still one huge cell.
    let runs = "<r><t>abcdefgh</t></r>".repeat(300_000);
    let rows = format!(r#"<row r="1"><c r="A1" t="inlineStr"><is>{runs}</is></c></row>"#);
    let p = xlsx(&d, "runs.xlsx", &rows, None);
    assert!(matches!(load_default(&p), Err(Error::TooLarge(_))));

    let p = xlsx(&d, "dtd.xlsx", r#"<!DOCTYPE x [<!ENTITY a "b">]><row r="1"></row>"#, None);
    assert!(matches!(load_default(&p), Err(Error::Spreadsheet(_))));
}

#[test]
fn xlsx_with_wrong_extension_contents_is_sniffed() {
    let d = TempDir::new().unwrap();
    let p = xlsx(&d, "really-xlsx.xls", &format!(r#"<row r="1">{}</row>"#, inline("A1", "ID")), None);
    assert_eq!(load_default(&p).unwrap().headers, ["ID"]);
    let p = write(&d, "junk.xlsx", b"not a workbook at all");
    assert!(matches!(load_default(&p), Err(Error::Spreadsheet(_))));
}

fn ods(dir: &TempDir, name: &str, table_body: &str) -> PathBuf {
    let p = dir.path().join(name);
    let mut z = zip::ZipWriter::new(std::fs::File::create(&p).unwrap());
    let stored = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    let deflated = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    z.start_file("mimetype", stored).unwrap();
    z.write_all(b"application/vnd.oasis.opendocument.spreadsheet").unwrap();
    z.start_file("META-INF/manifest.xml", deflated).unwrap();
    z.write_all(br#"<?xml version="1.0" encoding="UTF-8"?><manifest:manifest xmlns:manifest="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0" manifest:version="1.2"><manifest:file-entry manifest:full-path="/" manifest:media-type="application/vnd.oasis.opendocument.spreadsheet"/><manifest:file-entry manifest:full-path="content.xml" manifest:media-type="text/xml"/></manifest:manifest>"#).unwrap();
    z.start_file("content.xml", deflated).unwrap();
    write!(
        z,
        r#"<?xml version="1.0" encoding="UTF-8"?><office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" office:version="1.2"><office:body><office:spreadsheet><table:table table:name="Cases">{table_body}</table:table></office:spreadsheet></office:body></office:document-content>"#
    )
    .unwrap();
    z.finish().unwrap();
    p
}

fn ods_cell(text: &str) -> String {
    format!(r#"<table:table-cell office:value-type="string"><text:p>{text}</text:p></table:table-cell>"#)
}

#[test]
fn ods_loads_and_repeat_bombs_are_rejected() {
    let d = TempDir::new().unwrap();
    let body = format!(
        r#"<table:table-row>{}{}</table:table-row><table:table-row>{}{}<table:table-cell table:number-columns-repeated="1000"/></table:table-row><table:table-row table:number-rows-repeated="1048000"><table:table-cell table:number-columns-repeated="1024"/></table:table-row>"#,
        ods_cell("ID"),
        ods_cell("Name"),
        ods_cell("TC-1"),
        ods_cell("x"),
    );
    let p = ods(&d, "ok.ods", &body);
    let s = load_default(&p).unwrap();
    assert_eq!(s.headers, ["ID", "Name"]);
    assert_eq!(s.rows, [["TC-1", "x"]]);

    // A valued cell repeated across 100 columns and a million rows.
    let body = format!(
        r#"<table:table-row>{}</table:table-row><table:table-row table:number-rows-repeated="1000000"><table:table-cell office:value-type="string" table:number-columns-repeated="100"><text:p>x</text:p></table:table-cell></table:table-row>"#,
        ods_cell("ID")
    );
    let p = ods(&d, "rows.ods", &body);
    let t = Instant::now();
    assert_too_large(load_default(&p), t);

    // A far cell: header at the top, one value a million rows down.
    let body = format!(
        r#"<table:table-row>{}</table:table-row><table:table-row table:number-rows-repeated="1000000"><table:table-cell table:number-columns-repeated="50"/></table:table-row><table:table-row><table:table-cell table:number-columns-repeated="49"/>{}</table:table-row>"#,
        ods_cell("ID"),
        ods_cell("far")
    );
    let p = ods(&d, "far.ods", &body);
    let t = Instant::now();
    assert_too_large(load_default(&p), t);

    // Text cloned by repeats: 2,000 x 40 KB copies of one cell.
    let body = format!(
        r#"<table:table-row>{}</table:table-row><table:table-row table:number-rows-repeated="2000">{}</table:table-row>"#,
        ods_cell("ID"),
        ods_cell(&"w".repeat(40_000))
    );
    let p = ods(&d, "text.ods", &body);
    let t = Instant::now();
    assert_too_large(load_default(&p), t);
}

#[test]
fn csv_wide_empty_bomb_is_rejected_early() {
    let d = TempDir::new().unwrap();
    // 100k rows x 256 empty fields: 25.6 MB, previously ~658 MB RSS.
    let mut body = String::from("ID,Name\n");
    let blank = ",".repeat(255) + "\n";
    for _ in 0..100_000 {
        body.push_str(&blank);
    }
    let p = write(&d, "wide.csv", body.as_bytes());
    let t = Instant::now();
    assert_too_large(load_default(&p), t);
}

#[test]
fn csv_limits_are_per_record() {
    let d = TempDir::new().unwrap();
    // Leading and trailing blank rows do not count as rows.
    let p = write(&d, "a.csv", b"\n\n,,\nID,N\n1,a\n2,b\n,,\n\n,\n");
    let mut o = LoadOptions::default();
    o.limits.max_rows = 2;
    let s = load(&p, &o).unwrap();
    assert_eq!(s.headers, ["ID", "N"]);
    assert_eq!(s.rows.len(), 2);
    // Trailing empty fields do not make a row wider.
    let p = write(&d, "b.csv", b"ID,N,,,,\n1,a,,,,,,,\n");
    o.limits.max_cols = 2;
    assert_eq!(load(&p, &o).unwrap().headers, ["ID", "N"]);
    // Blank rows between data rows do count.
    let p = write(&d, "c.csv", b"ID\n1\n\n,\n2\n");
    assert!(matches!(load(&p, &o), Err(Error::TooLarge(_))));
    // Cell text budget.
    let p = write(&d, "d.csv", b"ID,N\n1,abcdefghij\n");
    let mut o = LoadOptions::default();
    o.limits.max_text_bytes = 8;
    assert!(matches!(load(&p, &o), Err(Error::TooLarge(_))));
}

#[test]
fn csv_windows_1252() {
    let d = TempDir::new().unwrap();
    let p = write(&d, "cp.csv", b"ID,Name\n1,Caf\xe9 \x80\n");
    let s = load_default(&p).unwrap();
    assert_eq!(s.rows[0], ["1", "Caf\u{e9} \u{20ac}"]);
}

#[test]
fn csv_utf16_with_bom() {
    let d = TempDir::new().unwrap();
    let text = "ID\tName\r\n1\tCaf\u{e9} \u{1F986}\r\n";
    let mut le = vec![0xFF, 0xFE];
    let mut be = vec![0xFE, 0xFF];
    for u in text.encode_utf16() {
        le.extend(u.to_le_bytes());
        be.extend(u.to_be_bytes());
    }
    for (name, bytes) in [("le.csv", le), ("be.csv", be)] {
        let s = load_default(&write(&d, name, &bytes)).unwrap();
        assert_eq!(s.headers, ["ID", "Name"], "{name}");
        assert_eq!(s.rows[0], ["1", "Caf\u{e9} \u{1F986}"], "{name}");
    }
}

#[test]
fn csv_utf8_with_and_without_bom() {
    let d = TempDir::new().unwrap();
    for (name, bytes) in [("a.csv", &b"\xEF\xBB\xBFID,N\n1,\xC3\xA9\n"[..]), ("b.csv", &b"ID,N\n1,\xC3\xA9\n"[..])] {
        let s = load_default(&write(&d, name, bytes)).unwrap();
        assert_eq!(s.headers, ["ID", "N"]);
        assert_eq!(s.rows[0], ["1", "\u{e9}"]);
    }
}

#[test]
fn csv_delimiter_is_sniffed() {
    let d = TempDir::new().unwrap();
    let p = write(&d, "semi.csv", "ID;Name;Price\n1;a, b;1,50\n2;c;2,00\n".as_bytes());
    let s = load_default(&p).unwrap();
    assert_eq!(s.headers, ["ID", "Name", "Price"]);
    assert_eq!(s.rows[0], ["1", "a, b", "1,50"]);

    let p = write(&d, "tab.csv", b"ID\tName\n1\tx, y; z\n");
    let s = load_default(&p).unwrap();
    assert_eq!(s.headers, ["ID", "Name"]);
    assert_eq!(s.rows[0], ["1", "x, y; z"]);

    let p = write(&d, "one.csv", b"ID\n1\n2\n");
    assert_eq!(load_default(&p).unwrap().rows.len(), 2);
}

#[test]
fn quoted_delimiters_do_not_confuse_the_sniffer() {
    let d = TempDir::new().unwrap();
    let p = write(&d, "q1.csv", b"\"ID;x;y\",Name\n\"a;b;c\",d\n\"e;f;g\",h\n");
    let s = load_default(&p).unwrap();
    assert_eq!(s.headers, ["ID;x;y", "Name"]);
    assert_eq!(s.rows[1], ["e;f;g", "h"]);

    // Quoted newline and commas inside a ';' file.
    let p = write(&d, "q2.csv", b"ID;Steps\n1;\"open, then\nclose, then, done\"\n2;x\n");
    let s = load_default(&p).unwrap();
    assert_eq!(s.headers, ["ID", "Steps"]);
    assert_eq!(s.rows[0], ["1", "open, then\nclose, then, done"]);
}

#[test]
fn out_of_range_dates_and_durations_render_raw() {
    use rust_xlsxwriter::{Format, Workbook};
    let d = TempDir::new().unwrap();
    let p = d.path().join("dates.xlsx");
    let mut wb = Workbook::new();
    let ws = wb.add_worksheet();
    let date = Format::new().set_num_format("yyyy-mm-dd");
    let time = Format::new().set_num_format("hh:mm");
    let dur = Format::new().set_num_format("[h]:mm:ss");
    ws.write_string(0, 0, "ok").unwrap();
    ws.write_string(0, 1, "neg").unwrap();
    ws.write_string(0, 2, "huge").unwrap();
    ws.write_string(0, 3, "time").unwrap();
    ws.write_string(0, 4, "dur").unwrap();
    ws.write_string(0, 5, "negdur").unwrap();
    ws.write_number_with_format(1, 0, 45000.0, &date).unwrap();
    ws.write_number_with_format(1, 1, -5.0, &date).unwrap();
    ws.write_number_with_format(1, 2, 3_000_000.0, &date).unwrap();
    ws.write_number_with_format(1, 3, 0.5, &time).unwrap();
    ws.write_number_with_format(1, 4, 1.25, &dur).unwrap();
    ws.write_number_with_format(1, 5, -0.5, &dur).unwrap();
    wb.save(&p).unwrap();
    let s = load_default(&p).unwrap();
    assert_eq!(s.rows[0], ["2023-03-15", "-5", "3000000", "12:00:00", "30:00:00", "-0.5"]);
}

/// A minimal BIFF8 workbook: one sheet, a shared-string table (split over
/// CONTINUE records like Excel does) and `LABELSST` cells.
fn xls(dir: &TempDir, name: &str, strings: &[String], cells: &[(u16, u16, u32)]) -> PathBuf {
    fn rec(out: &mut Vec<u8>, typ: u16, body: &[u8]) {
        out.extend(typ.to_le_bytes());
        out.extend((body.len() as u16).to_le_bytes());
        out.extend(body);
    }
    fn bof(dt: u16) -> Vec<u8> {
        let mut b = vec![];
        b.extend(0x0600u16.to_le_bytes());
        b.extend(dt.to_le_bytes());
        b.extend([0u8; 12]);
        b
    }
    // SST: 8-byte header, then strings; a string's characters continue in a
    // CONTINUE record that starts with a fresh option byte.
    const MAX_REC: usize = 8224;
    let mut sst_recs: Vec<Vec<u8>> = vec![vec![]];
    let n = strings.len() as u32;
    sst_recs[0].extend(n.to_le_bytes());
    sst_recs[0].extend(n.to_le_bytes());
    for s in strings {
        if sst_recs.last().unwrap().len() + 4 > MAX_REC {
            sst_recs.push(vec![]);
        }
        let cur = sst_recs.last_mut().unwrap();
        cur.extend((s.len() as u16).to_le_bytes());
        cur.push(0);
        let mut chars = s.as_bytes();
        loop {
            let cur = sst_recs.last_mut().unwrap();
            let room = MAX_REC - cur.len();
            let k = room.min(chars.len());
            cur.extend(&chars[..k]);
            chars = &chars[k..];
            if chars.is_empty() {
                break;
            }
            sst_recs.push(vec![0]);
        }
    }
    let mut globals = vec![];
    rec(&mut globals, 0x0809, &bof(0x0005));
    let sheet_name = b"Cases";
    let boundsheet_at = globals.len();
    let mut bs = vec![0u8; 4];
    bs.extend([0, 0, sheet_name.len() as u8, 0]);
    bs.extend(sheet_name);
    rec(&mut globals, 0x0085, &bs);
    for (i, body) in sst_recs.iter().enumerate() {
        rec(&mut globals, if i == 0 { 0x00FC } else { 0x003C }, body);
    }
    rec(&mut globals, 0x000A, &[]);
    let sheet_pos = globals.len() as u32;
    globals[boundsheet_at + 4..boundsheet_at + 8].copy_from_slice(&sheet_pos.to_le_bytes());
    rec(&mut globals, 0x0809, &bof(0x0010));
    for &(r, c, isst) in cells {
        let mut b = vec![];
        b.extend(r.to_le_bytes());
        b.extend(c.to_le_bytes());
        b.extend(0u16.to_le_bytes());
        b.extend(isst.to_le_bytes());
        rec(&mut globals, 0x00FD, &b);
    }
    rec(&mut globals, 0x000A, &[]);
    let p = dir.path().join(name);
    let mut cf = cfb::create(&p).unwrap();
    cf.create_stream("Workbook").unwrap().write_all(&globals).unwrap();
    cf.flush().unwrap();
    p
}

#[test]
fn xls_loads_with_continued_shared_strings() {
    let d = TempDir::new().unwrap();
    let long = "x".repeat(30_000);
    let strings = ["ID".to_string(), "Steps".to_string(), "TC-1".to_string(), long.clone()];
    let p = xls(&d, "ok.xls", &strings, &[(0, 0, 0), (0, 1, 1), (1, 0, 2), (1, 1, 3)]);
    let s = load_default(&p).unwrap();
    assert_eq!(s.sheet_name.as_deref(), Some("Cases"));
    assert_eq!(s.headers, ["ID", "Steps"]);
    assert_eq!(s.rows[0][0], "TC-1");
    assert_eq!(s.rows[0][1], long);
}

#[test]
fn xls_shared_string_and_far_cell_bombs_are_rejected() {
    let d = TempDir::new().unwrap();
    // One 30,000-char string copied into 3,000 cells by calamine.
    let strings = ["ID".to_string(), "x".repeat(30_000)];
    let mut cells = vec![(0, 0, 0)];
    cells.extend((1..=3_000).map(|r| (r, 0, 1)));
    let p = xls(&d, "sst.xls", &strings, &cells);
    let t = Instant::now();
    assert_too_large(load_default(&p), t);
    // Refused before calamine copies the string, even when clipping would
    // have made the kept text small.
    let mut o = LoadOptions::default();
    o.limits.max_cell_chars = 10;
    o.limits.max_text_bytes = 1 << 20;
    let p = xls(&d, "sst-small.xls", &strings, &cells[..100]);
    assert!(matches!(load(&p, &o), Err(Error::TooLarge(_))));
    o.limits.max_text_bytes = 64 << 20;
    assert_eq!(load(&p, &o).unwrap().rows[0][0], "xxxxxxxxxx");

    // A cell at the last row and column of the BIFF8 grid.
    let p = xls(&d, "far.xls", &["ID".to_string()], &[(0, 0, 0), (65_535, 255, 0)]);
    let t = Instant::now();
    assert_too_large(load_default(&p), t);
}

#[test]
fn comma_file_with_semicolons_in_a_checklist_hint() {
    let d = TempDir::new().unwrap();
    let p = write(&d, "hint.csv", b"ID,Checks [checklist: a;b;c;d],Notes\nTC-1,a; b; c; d,ok\nTC-2,a;b;c;d,\n");
    let s = load_default(&p).unwrap();
    assert_eq!(s.headers, ["ID", "Checks [checklist: a;b;c;d]", "Notes"]);
    assert_eq!(s.rows[0], ["TC-1", "a; b; c; d", "ok"]);

    // Equal agreement and no hints: ',' wins the tie.
    let p = write(&d, "tie.csv", b"ID,Steps\nTC-1,a;b\n");
    assert_eq!(load_default(&p).unwrap().headers, ["ID", "Steps"]);

    // The other way round: a ';' file whose hint holds commas.
    let p = write(&d, "semi-hint.csv", b"ID;Result [enum: Pass,ok|Fail];Notes\nTC-1;Fail;x, y\n");
    let s = load_default(&p).unwrap();
    assert_eq!(s.headers, ["ID", "Result [enum: Pass,ok|Fail]", "Notes"]);
    assert_eq!(s.rows[0], ["TC-1", "Fail", "x, y"]);
}

#[test]
fn normal_sized_ods_loads() {
    let d = TempDir::new().unwrap();
    // 30,000 x 10 cells the way LibreOffice writes them: ~5 MB of text in
    // ~38 MB of XML. Charging element bytes x (repeats + 1) refused this.
    let cell = |t: &str| {
        format!(
            r#"<table:table-cell table:style-name="ce1" office:value-type="string" calcext:value-type="string"><text:p>{t}</text:p></table:table-cell>"#
        )
    };
    let mut body = String::from("<table:table-row>");
    for c in 0..10 {
        body.push_str(&cell(&format!("Column {c}")));
    }
    body.push_str("</table:table-row>");
    for r in 0..30_000 {
        body.push_str("<table:table-row>");
        for c in 0..10 {
            body.push_str(&cell(&format!("r{r} c{c} text")));
        }
        body.push_str("</table:table-row>");
    }
    let p = ods(&d, "normal.ods", &body);
    let s = load_default(&p).unwrap();
    assert_eq!(s.headers.len(), 10);
    assert_eq!(s.rows.len(), 30_000);
    assert_eq!(s.rows[29_999][9], "r29999 c9 text");
    assert_bounded_memory();
}

#[test]
fn ods_text_cloned_through_spaces_and_attributes_is_rejected() {
    let d = TempDir::new().unwrap();
    // These would be rejected once loaded too, but only after calamine built
    // 600-800 MB of strings: the pre-scan must refuse them first.
    // 30,000 expanded spaces per cell x 20,000 rows.
    let body = format!(
        r#"<table:table-row>{}</table:table-row><table:table-row table:number-rows-repeated="20000"><table:table-cell office:value-type="string"><text:p>a<text:s text:c="30000"/></text:p></table:table-cell></table:table-row>"#,
        ods_cell("ID")
    );
    let p = ods(&d, "spaces.ods", &body);
    let t = Instant::now();
    assert_too_large(load_default(&p), t);

    // A 40 KB string value in an attribute, repeated 20,000 times.
    let body = format!(
        r#"<table:table-row>{}</table:table-row><table:table-row table:number-rows-repeated="20000"><table:table-cell office:value-type="string" office:string-value="{}"/></table:table-row>"#,
        ods_cell("ID"),
        "v".repeat(40_000)
    );
    let p = ods(&d, "attr.ods", &body);
    let t = Instant::now();
    assert_too_large(load_default(&p), t);

    // Comment text is not part of the value: a big note on a repeated cell is fine.
    let body = format!(
        r#"<table:table-row>{}</table:table-row><table:table-row table:number-rows-repeated="2000"><table:table-cell office:value-type="string"><office:annotation><text:p>{}</text:p></office:annotation><text:p>x</text:p></table:table-cell></table:table-row>"#,
        ods_cell("ID"),
        "n".repeat(40_000)
    );
    let p = ods(&d, "note.ods", &body);
    assert_eq!(load_default(&p).unwrap().rows.len(), 2000);
}

#[test]
fn parts_calamine_never_loads_are_not_charged() {
    let d = TempDir::new().unwrap();
    let rows = format!(r#"<row r="1">{}</row><row r="2">{}</row>"#, inline("A1", "ID"), inline("A2", "TC-1"));
    // 2.2 million records: ~9 MB of XML. Charged at 32 bytes per element
    // this was ~80 MB of "metadata" and the workbook was refused.
    let records = format!("<pivotCacheRecords>{}</pivotCacheRecords>", "<r/>".repeat(2_200_000));
    let chart = format!("<chartSpace>{}</chartSpace>", "<c:pt/>".repeat(500_000));
    let extra = [
        ("xl/pivotCache/pivotCacheRecords1.xml", records.as_str()),
        ("xl/charts/chart1.xml", chart.as_str()),
        ("xl/comments1.xml", chart.as_str()),
    ];
    let p = xlsx_with(&d, "pivot.xlsx", &rows, None, &extra);
    let s = load_default(&p).unwrap();
    assert_eq!(s.rows, [["TC-1"]]);
    assert_bounded_memory();

    // They still count towards the inflated-XML total and the token caps.
    let mut o = LoadOptions::default();
    o.limits.max_xml_bytes = 4 << 20;
    assert!(matches!(load(&p, &o), Err(Error::TooLarge(_))));
    let big = format!("<x>{}</x>", "t".repeat(5 << 20));
    let p = xlsx_with(&d, "token-chart.xlsx", &rows, None, &[("xl/charts/chart1.xml", &big)]);
    assert!(matches!(load_default(&p), Err(Error::TooLarge(_))));
}

#[test]
fn style_clones_are_charged_per_xf() {
    let d = TempDir::new().unwrap();
    let rows = format!(r#"<row r="1">{}</row>"#, inline("A1", "ID"));
    // calamine copies a number format's code into every <xf> that uses it:
    // a 2 MB code and 40 xfs is 80 MB of strings.
    let styles = |xfs: usize| {
        format!(
            r#"<?xml version="1.0"?><styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><numFmts count="1"><numFmt numFmtId="164" formatCode="{}"/></numFmts><cellXfs count="{xfs}">{}</cellXfs></styleSheet>"#,
            "0".repeat(2 << 20),
            r#"<xf numFmtId="164"/>"#.repeat(xfs)
        )
    };
    let p = xlsx_with(&d, "styles.xlsx", &rows, None, &[("xl/styles.xml", &styles(40))]);
    let t = Instant::now();
    assert_too_large(load_default(&p), t);
    // A handful is fine.
    let p = xlsx_with(&d, "few-styles.xlsx", &rows, None, &[("xl/styles.xml", &styles(4))]);
    assert_eq!(load_default(&p).unwrap().headers, ["ID"]);
}

#[test]
fn worksheet_parts_are_scanned_whatever_their_extension() {
    let d = TempDir::new().unwrap();
    let rels = r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.bin"/></Relationships>"#;
    let sheet = |data: &str| {
        format!(
            r#"<?xml version="1.0"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>{data}</sheetData></worksheet>"#
        )
    };
    let ok = sheet(&format!(r#"<row r="1">{}</row>"#, inline("A1", "ID")));
    let p = xlsx_with(&d, "bin.xlsx", "", None, &[("xl/_rels/workbook.xml.rels", rels), ("xl/worksheets/sheet1.bin", &ok)]);
    assert_eq!(load_default(&p).unwrap().headers, ["ID"]);

    let bomb = sheet(&format!(r#"<row r="1">{}</row>"#, inline("A1", &"z".repeat(5 << 20))));
    let p = xlsx_with(&d, "bin-token.xlsx", "", None, &[("xl/_rels/workbook.xml.rels", rels), ("xl/worksheets/sheet1.bin", &bomb)]);
    let t = Instant::now();
    assert_too_large(load_default(&p), t);
}
