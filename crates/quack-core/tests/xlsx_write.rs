//! Results written into the tester's own .xlsx: only the changed cells move,
//! everything else in the workbook stays byte for byte.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use quack_core::*;
use rust_xlsxwriter::{
    Color, ConditionalFormatCell, ConditionalFormatCellRule, DataValidation, Format, FormatAlign, FormatBorder, Formula, Note, Workbook,
};
use tempfile::TempDir;

const DATE: &str = "2026-12-15";
const SHEET_PART: &str = "xl/worksheets/sheet1.xml";
const WORKBOOK_PART: &str = "xl/workbook.xml";

#[derive(Clone, Copy, PartialEq)]
enum List {
    Inline,
    Range,
    Name,
    /// Whole column D, entries from the whole column Lists!A.
    Column,
}

struct Fx {
    /// A merged title row above the header.
    title: bool,
    list: List,
    /// Test case numbers in sheet order; a merged "Payments" section row follows the 4th.
    order: Vec<u32>,
}

impl Default for Fx {
    fn default() -> Self {
        Self { title: false, list: List::Inline, order: (1..=6).collect() }
    }
}

/// Two tabs; coloured header; list validation and a conditional format on
/// Result; a formula column; frozen panes; a note; a hyperlink; widths, a row
/// height, a column style; a merged section row; a defined name; a summary
/// formula on the other tab. TC-5's Result is itself a formula.
fn fixture(path: &Path, fx: &Fx) {
    let mut wb = Workbook::new();
    let title = Format::new().set_bold().set_font_size(14).set_align(FormatAlign::Center);
    let head = Format::new().set_bold().set_background_color(Color::RGB(0xFFD966)).set_border(FormatBorder::Thin);
    let pct = Format::new().set_num_format("0%");
    let section = Format::new().set_italic().set_background_color(Color::RGB(0xDDEBF7));
    let wrap = Format::new().set_text_wrap();
    let ws = wb.add_worksheet().set_name("Plan").unwrap();
    let h = if fx.title {
        ws.merge_range(0, 0, 0, 6, "Checkout regression", &title).unwrap();
        ws.set_row_height(0, 30).unwrap();
        1
    } else {
        0
    };
    for (c, name) in ["ID", "Scenario", "Expected", "Result", "Checks [checklist: Totals|Tax]", "Notes", "Score"].iter().enumerate() {
        ws.write_string_with_format(h, c as u16, *name, &head).unwrap();
    }
    let mut r = h + 1;
    for (n, &tc) in fx.order.iter().enumerate() {
        ws.write_string(r, 0, format!("TC-{tc}")).unwrap();
        ws.write_string(r, 1, format!("Scenario {tc}")).unwrap();
        if tc == 2 {
            ws.write_url_with_text(r, 2, "https://example.com/spec", "spec").unwrap();
        } else {
            ws.write_string(r, 2, "Works").unwrap();
        }
        match tc {
            1 => drop(ws.write_string(r, 3, "Passed").unwrap()),
            5 => drop(ws.write_formula(r, 3, Formula::new("=IF(TRUE,\"Not run\",\"\")").set_result("Not run")).unwrap()),
            _ => drop(ws.write_string(r, 3, "Not run").unwrap()),
        }
        if tc == 1 {
            ws.write_string(r, 5, "ok").unwrap();
        }
        ws.write_formula_with_format(r, 6, format!("=IF(D{}=\"Passed\",1,0)", r + 1).as_str(), &pct).unwrap();
        r += 1;
        if n == 3 {
            ws.merge_range(r, 0, r, 6, "Payments", &section).unwrap();
            r += 1;
        }
    }
    let dv = match fx.list {
        List::Inline => DataValidation::new().allow_list_strings(&["Passed", "Failed", "Blocked", "Not run"]).unwrap(),
        List::Range => DataValidation::new().allow_list_formula(Formula::new("=Lists!$A$1:$A$4")),
        List::Name => DataValidation::new().allow_list_formula(Formula::new("=ResultList")),
        List::Column => DataValidation::new().allow_list_formula(Formula::new("=Lists!$A:$A")),
    };
    match fx.list {
        List::Column => ws.add_data_validation(0, 3, 1_048_575, 3, &dv).unwrap(),
        _ => ws.add_data_validation(h + 1, 3, h + 200, 3, &dv).unwrap(),
    };
    let cf = ConditionalFormatCell::new()
        .set_rule(ConditionalFormatCellRule::EqualTo("\"Failed\""))
        .set_format(Format::new().set_background_color(Color::RGB(0xFFC7CE)));
    ws.add_conditional_format(h + 1, 3, h + 200, 3, &cf).unwrap();
    ws.set_freeze_panes(h + 1, 1).unwrap();
    ws.insert_note(h + 1, 1, &Note::new("Use the test card").set_author("QA")).unwrap();
    ws.set_column_width(1, 40).unwrap();
    ws.set_column_width(5, 30).unwrap();
    ws.set_column_format(5, &wrap).unwrap();
    let ls = wb.add_worksheet().set_name("Lists").unwrap();
    for (i, v) in ["Passed", "Failed", "Blocked", "Not run"].iter().enumerate() {
        ls.write_string(i as u32, 0, *v).unwrap();
    }
    ls.write_formula(0, 2, "=COUNTIF(Plan!D:D,\"Passed\")").unwrap();
    wb.define_name("ResultList", "=Lists!$A$1:$A$4").unwrap();
    wb.save(path).unwrap();
    excel_like(path);
    if fx.list == List::Column {
        // As Excel writes a validation on a whole column.
        edit_part(path, SHEET_PART, r#"sqref="D1:D1048576""#, r#"sqref="D:D""#);
    }
}

/// rust_xlsxwriter asks for a full recalculation on load; Excel's own files
/// don't. Make the fixture look like one Excel saved.
fn excel_like(path: &Path) {
    edit_part(path, WORKBOOK_PART, r#"<calcPr calcId="124519" fullCalcOnLoad="1"/>"#, r#"<calcPr calcId="191029"/>"#);
}

/// Replace `from` (which must be there) with `to` in one part of the package.
fn edit_part(path: &Path, part: &str, from: &str, to: &str) {
    let xml = String::from_utf8(parts(path)[part].clone()).unwrap();
    assert!(xml.contains(from), "{part} has no {from}: {xml}");
    let xml = xml.replace(from, to);
    let mut src = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
    let tmp = path.with_extension("tmp");
    let mut w = zip::ZipWriter::new(std::fs::File::create(&tmp).unwrap());
    for i in 0..src.len() {
        let f = src.by_index_raw(i).unwrap();
        if f.name().unwrap() == part {
            drop(f);
            w.start_file(part, zip::write::SimpleFileOptions::default()).unwrap();
            w.write_all(xml.as_bytes()).unwrap();
        } else {
            w.raw_copy_file(f).unwrap();
        }
    }
    w.finish().unwrap();
    std::fs::rename(tmp, path).unwrap();
}

/// Every part, decompressed, by name.
fn parts(path: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut z = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
    (0..z.len())
        .map(|i| {
            let mut f = z.by_index(i).unwrap();
            let mut b = Vec::new();
            f.read_to_end(&mut b).unwrap();
            (f.name().unwrap().into_owned(), b)
        })
        .collect()
}

/// Every entry's name, compression method and compressed bytes, in order.
fn raw_entries(path: &Path) -> Vec<(String, zip::CompressionMethod, Vec<u8>)> {
    let mut z = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
    (0..z.len())
        .map(|i| {
            let mut f = z.by_index_raw(i).unwrap();
            let mut b = Vec::new();
            f.read_to_end(&mut b).unwrap();
            (f.name().unwrap().into_owned(), f.compression(), b)
        })
        .collect()
}

fn open_session(path: &Path) -> (Session, SourceStamp) {
    let stamp = SourceStamp::capture(path).unwrap();
    let sh = load(path, &LoadOptions { sheet: Some("Plan".into()), ..Default::default() }).unwrap();
    let schema = infer_schema(&sh);
    let store = sh.store_path();
    (Session::open(sh, schema, &store).unwrap(), stamp)
}

fn col(s: &Session, name: &str) -> usize {
    s.schema().columns.iter().find(|c| c.name == name).unwrap_or_else(|| panic!("no column {name}")).index
}

fn row(s: &Session, id: &str) -> usize {
    s.sheet().rows.iter().position(|r| r[0] == id).unwrap_or_else(|| panic!("no row {id}"))
}

fn set(s: &mut Session, id: &str, column: &str, v: Value) {
    let (r, c) = (row(s, id), col(s, column));
    s.set(r, c, v).unwrap();
}

fn copy_opts() -> XlsxWriteOptions {
    XlsxWriteOptions { output: XlsxOutput::DatedCopy, date: Some(DATE.into()) }
}

/// Cell text by (ID, column name) as import reads the file.
fn read(path: &Path) -> (Vec<String>, BTreeMap<String, Vec<String>>) {
    let sh = load(path, &LoadOptions { sheet: Some("Plan".into()), ..Default::default() }).unwrap();
    let rows = sh.rows.iter().map(|r| (r[0].clone(), r.clone())).collect();
    (sh.headers, rows)
}

fn cell(path: &Path, id: &str, column: &str) -> String {
    let (headers, rows) = read(path);
    let c = headers.iter().position(|h| parse_header_hint(h).0 == column).unwrap();
    rows[id][c].clone()
}

/// `<row r="N" ...>...</row>` chunks of a worksheet by row number.
fn xml_rows(xml: &str) -> BTreeMap<u32, String> {
    xml.split("<row ")
        .skip(1)
        .map(|chunk| {
            let body = &chunk[..chunk.find("</row>").map_or_else(|| chunk.find("/>").unwrap() + 2, |i| i + 6)];
            let n = body.split('"').nth(1).unwrap().parse().unwrap();
            (n, body.to_string())
        })
        .collect()
}

fn around_sheet_data(xml: &str) -> (&str, &str) {
    let a = xml.find("<sheetData>").unwrap();
    let b = xml.find("</sheetData>").unwrap();
    (&xml[..a], &xml[b..])
}

/// No temporary files left next to the source.
fn no_temp_files(dir: &Path) {
    let left: Vec<String> =
        std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).filter(|n| n.contains(".tmp")).collect();
    assert!(left.is_empty(), "temp files left: {left:?}");
}

fn setup(fx: &Fx) -> (TempDir, PathBuf) {
    let d = TempDir::new().unwrap();
    let p = d.path().join("plan.xlsx");
    fixture(&p, fx);
    (d, p)
}

#[test]
fn dated_copy_changes_only_the_edited_cells() {
    let (d, src) = setup(&Fx::default());
    let before = std::fs::read(&src).unwrap();
    let (mut s, stamp) = open_session(&src);
    assert_eq!(s.open_report().row_keys, RowKeyStrategy::Id);
    set(&mut s, "TC-2", "Result", Value::Choice("Fail".into()));
    set(&mut s, "TC-3", "Checks", Value::Checks(vec!["Tax".into(), "Totals".into()]));
    set(&mut s, "TC-3", "Notes", Value::Text("Total off by 1 cent".into()));
    set(&mut s, "TC-4", "Result", Value::Choice("Pass".into()));
    set(&mut s, "TC-1", "Result", Value::Choice("Pass".into())); // already "Passed": no change

    let rep = write_back_xlsx(&s, &stamp, &copy_opts()).unwrap();
    assert_eq!(rep.path, d.path().join(format!("plan (Quack {DATE}).xlsx")));
    assert_eq!(rep.backup, None);
    assert!(rep.skipped.is_empty(), "{:?}", rep.skipped);
    assert!(rep.recalc_on_open);
    let changed: Vec<(&str, &str, Option<&str>)> = rep.changed.iter().map(|c| (c.cell.as_str(), c.value.as_str(), c.mapped_from.as_deref())).collect();
    assert_eq!(
        changed,
        [("D3", "Failed", Some("Fail")), ("E4", "Totals; Tax", None), ("F4", "Total off by 1 cent", None), ("D5", "Passed", Some("Pass"))]
    );
    assert_eq!(std::fs::read(&src).unwrap(), before, "the source is never touched by a dated copy");
    no_temp_files(d.path());

    // Read back with calamine (through import): the new values, nothing else moved.
    let out = &rep.path;
    assert_eq!(cell(out, "TC-2", "Result"), "Failed");
    assert_eq!(cell(out, "TC-4", "Result"), "Passed");
    assert_eq!(cell(out, "TC-3", "Checks"), "Totals; Tax");
    assert_eq!(cell(out, "TC-3", "Notes"), "Total off by 1 cent");
    let ((h0, mut r0), (h1, r1)) = (read(&src), read(out));
    assert_eq!(h0, h1);
    r0.get_mut("TC-2").unwrap()[3] = "Failed".into();
    r0.get_mut("TC-4").unwrap()[3] = "Passed".into();
    r0.get_mut("TC-3").unwrap()[4] = "Totals; Tax".into();
    r0.get_mut("TC-3").unwrap()[5] = "Total off by 1 cent".into();
    assert_eq!(r0, r1);
    use calamine::Reader as _;
    let mut wb: calamine::Xlsx<_> = calamine::open_workbook(out).unwrap();
    assert_eq!(wb.sheet_names(), ["Plan", "Lists"]);
    let f = wb.worksheet_formula("Plan").unwrap();
    assert_eq!(f.get_value((2, 6)).map(String::as_str), Some("IF(D3=\"Passed\",1,0)"));
    assert_eq!(f.get_value((6, 3)).map(String::as_str), Some("IF(TRUE,\"Not run\",\"\")"));
    assert_eq!(wb.defined_names(), [("ResultList".to_string(), "Lists!$A$1:$A$4".to_string())]);
    let lists = wb.worksheet_range("Lists").unwrap();
    assert_eq!(lists.get_value((1, 0)), Some(&calamine::Data::String("Failed".into())));

    // Every part but the worksheet and workbook.xml is the same entry, compressed bytes and all.
    let (a, b) = (raw_entries(&src), raw_entries(out));
    assert_eq!(a.iter().map(|e| &e.0).collect::<Vec<_>>(), b.iter().map(|e| &e.0).collect::<Vec<_>>(), "same parts, same order");
    for (x, y) in a.iter().zip(&b) {
        if x.0 != SHEET_PART && x.0 != WORKBOOK_PART {
            assert_eq!(x, y, "{} changed", x.0);
        }
    }
    let (pa, pb) = (parts(&src), parts(out));
    // workbook.xml: only Excel's recalc-on-open flag was added.
    let wa = String::from_utf8(pa[WORKBOOK_PART].clone()).unwrap();
    let wb_xml = String::from_utf8(pb[WORKBOOK_PART].clone()).unwrap();
    assert_eq!(wb_xml, wa.replace(r#"<calcPr calcId="191029"/>"#, r#"<calcPr calcId="191029" fullCalcOnLoad="1"/>"#));
    // The worksheet: identical outside <sheetData> (views, panes, widths,
    // merges, conditional formats, validations, hyperlinks, the note's
    // drawing), and identical rows except the three edited ones.
    let (sa, sb) = (String::from_utf8(pa[SHEET_PART].clone()).unwrap(), String::from_utf8(pb[SHEET_PART].clone()).unwrap());
    assert_eq!(around_sheet_data(&sa), around_sheet_data(&sb));
    for needle in ["<dataValidation ", "<conditionalFormatting", "<mergeCell ", "state=\"frozen\"", "<hyperlink ", "<legacyDrawing", "customWidth"] {
        assert!(sb.contains(needle), "{needle} kept");
    }
    let (ra, rb) = (xml_rows(&sa), xml_rows(&sb));
    assert_eq!(ra.keys().collect::<Vec<_>>(), rb.keys().collect::<Vec<_>>());
    for (n, chunk) in &ra {
        if ![3, 4, 5].contains(n) {
            assert_eq!(chunk, &rb[n], "row {n}");
        }
    }
    // Edited cells keep their style; a new Notes cell takes the column's style.
    assert!(rb[&3].contains(r#"<c r="D3" t="inlineStr"><is><t>Failed</t></is></c>"#), "{}", rb[&3]);
    assert!(rb[&3].contains(r#"<c r="G3" s=""#) && rb[&3].contains("<f>IF(D3=\"Passed\",1,0)</f>"));
    let col_style = sa.split("<col ").find(|c| c.starts_with(r#"min="6""#)).and_then(|c| c.split("style=\"").nth(1)).map(|s| s[..s.find('"').unwrap()].to_string()).unwrap();
    assert!(rb[&4].contains(&format!(r#"<c r="F4" s="{col_style}" t="inlineStr"><is><t>Total off by 1 cent</t></is></c>"#)), "{}", rb[&4]);
}

#[test]
fn list_entries_come_from_ranges_and_defined_names_too() {
    for list in [List::Range, List::Name, List::Column] {
        let (_d, src) = setup(&Fx { list, ..Fx::default() });
        if list == List::Column {
            assert!(String::from_utf8(parts(&src)[SHEET_PART].clone()).unwrap().contains(r#"sqref="D:D""#));
        }
        let (mut s, stamp) = open_session(&src);
        set(&mut s, "TC-2", "Result", Value::Choice("fail".into()));
        set(&mut s, "TC-3", "Result", Value::Choice("Skip".into()));
        let rep = write_back_xlsx(&s, &stamp, &copy_opts()).unwrap();
        assert_eq!(rep.changed.len(), 1);
        assert_eq!((rep.changed[0].value.as_str(), rep.changed[0].mapped_from.as_deref()), ("Failed", Some("Fail")));
        assert_eq!(cell(&rep.path, "TC-2", "Result"), "Failed");
        assert_eq!(rep.skipped.len(), 1);
        assert_eq!(rep.skipped[0].reason, SkipReason::NotInList { list: ["Passed", "Failed", "Blocked", "Not run"].map(String::from).to_vec() });
    }
}

#[test]
fn values_outside_the_validation_list_are_reported_not_written() {
    let (_d, src) = setup(&Fx::default());
    let (mut s, stamp) = open_session(&src);
    set(&mut s, "TC-3", "Result", Value::Choice("Skip".into()));
    let rep = write_back_xlsx(&s, &stamp, &copy_opts()).unwrap();
    assert!(rep.changed.is_empty());
    assert_eq!(
        rep.skipped,
        [SkippedCell {
            cell: Some("D4".into()),
            row: "TC-3".into(),
            column: "Result".into(),
            value: "Skip".into(),
            reason: SkipReason::NotInList { list: ["Passed", "Failed", "Blocked", "Not run"].map(String::from).to_vec() },
        }]
    );
    assert_eq!(cell(&rep.path, "TC-3", "Result"), "Not run");
    assert!(!rep.recalc_on_open, "nothing changed, nothing to recalculate");
    assert_eq!(parts(&src), parts(&rep.path));
}

#[test]
fn formula_and_merged_cells_are_never_written() {
    let (_d, src) = setup(&Fx::default());
    let (mut s, stamp) = open_session(&src);
    set(&mut s, "TC-5", "Result", Value::Choice("Fail".into()));
    set(&mut s, "Payments", "Result", Value::Choice("Pass".into()));
    set(&mut s, "TC-6", "Result", Value::Choice("Blocked".into()));
    let rep = write_back_xlsx(&s, &stamp, &copy_opts()).unwrap();
    let skipped: Vec<(&str, &SkipReason)> = rep.skipped.iter().map(|k| (k.row.as_str(), &k.reason)).collect();
    assert_eq!(skipped, [("Payments", &SkipReason::MergedCell), ("TC-5", &SkipReason::Formula)]);
    assert_eq!(rep.changed.iter().map(|c| c.cell.as_str()).collect::<Vec<_>>(), ["D8"]);
    let out = parts(&rep.path);
    let xml = String::from_utf8(out[SHEET_PART].clone()).unwrap();
    assert!(xml.contains("<f>IF(TRUE,\"Not run\",\"\")</f>"));
    assert_eq!(cell(&rep.path, "TC-6", "Result"), "Blocked");
}

#[test]
fn tester_text_that_looks_like_a_formula_is_guarded() {
    let (_d, src) = setup(&Fx::default());
    let (mut s, stamp) = open_session(&src);
    set(&mut s, "TC-2", "Notes", Value::Text("=HYPERLINK(\"http://x\")".into()));
    set(&mut s, "TC-3", "Notes", Value::Text("- step 3 fails <b> & _x0041_".into()));
    let rep = write_back_xlsx(&s, &stamp, &copy_opts()).unwrap();
    assert_eq!(cell(&rep.path, "TC-2", "Notes"), "'=HYPERLINK(\"http://x\")");
    assert_eq!(cell(&rep.path, "TC-3", "Notes"), "- step 3 fails <b> & _x0041_");
    let xml = String::from_utf8(parts(&rep.path)[SHEET_PART].clone()).unwrap();
    assert!(!xml.contains("<f>HYPERLINK"), "written as text, never as a formula");
    // The editor's read undoes the guard, as for CSV.
    let (_, rows, _) = create::read_table(&rep.path, Some("Plan")).unwrap();
    assert!(rows.iter().any(|r| r[5] == "=HYPERLINK(\"http://x\")"));
}

#[test]
fn rows_are_matched_by_id_after_the_source_is_sorted() {
    let (d, src) = setup(&Fx::default());
    {
        let (mut s, _) = open_session(&src);
        set(&mut s, "TC-2", "Result", Value::Choice("Fail".into()));
        set(&mut s, "TC-6", "Notes", Value::Text("slow".into()));
    }
    // Someone sorts the sheet (descending) between sessions; the log replays by ID.
    let sorted = Fx { order: vec![6, 5, 4, 3, 2, 1], ..Fx::default() };
    fixture(&src, &sorted);
    let (s, stamp) = open_session(&src);
    let rep = write_back_xlsx(&s, &stamp, &copy_opts()).unwrap();
    assert_eq!(rep.changed.iter().map(|c| c.cell.as_str()).collect::<Vec<_>>(), ["F2", "D7"]);
    assert_eq!(cell(&rep.path, "TC-2", "Result"), "Failed");
    assert_eq!(cell(&rep.path, "TC-6", "Notes"), "slow");
    assert_eq!(cell(&rep.path, "TC-3", "Result"), "Not run");

    // A session whose rows are in the old order still lands by ID in the sorted file.
    let other = d.path().join("other.xlsx");
    fixture(&other, &Fx::default());
    let (mut old, _) = open_session(&other);
    set(&mut old, "TC-1", "Result", Value::Choice("Fail".into()));
    set(&mut old, "TC-6", "Result", Value::Choice("Blocked".into()));
    std::fs::copy(&src, &other).unwrap();
    let stamp = SourceStamp::capture(&other).unwrap();
    let rep = write_back_xlsx(&old, &stamp, &copy_opts()).unwrap();
    assert_eq!(rep.changed.iter().map(|c| (c.row.as_str(), c.cell.as_str())).collect::<Vec<_>>(), [("TC-1", "D8"), ("TC-6", "D2")]);
    assert_eq!(cell(&rep.path, "TC-1", "Result"), "Failed");
    assert_eq!(cell(&rep.path, "TC-6", "Result"), "Blocked");
}

#[test]
fn a_lock_file_refuses_in_place_and_is_flagged_on_a_copy() {
    let (d, src) = setup(&Fx::default());
    let (mut s, stamp) = open_session(&src);
    set(&mut s, "TC-2", "Result", Value::Choice("Fail".into()));
    let lock = d.path().join("~$plan.xlsx");
    std::fs::write(&lock, b"owner").unwrap();
    let before = std::fs::read(&src).unwrap();
    let err = write_back_xlsx(&s, &stamp, &XlsxWriteOptions { output: XlsxOutput::InPlace, date: None }).unwrap_err();
    assert!(matches!(&err, Error::SourceLocked(p) if *p == src), "{err}");
    assert!(err.to_string().contains("open in Excel"));
    assert_eq!(std::fs::read(&src).unwrap(), before);
    assert!(!backup_name(&src, 1).exists());
    no_temp_files(d.path());

    let rep = write_back_xlsx(&s, &stamp, &copy_opts()).unwrap();
    assert_eq!(rep.open_elsewhere.as_deref(), Some(lock.as_path()));
    assert_eq!(cell(&rep.path, "TC-2", "Result"), "Failed");

    // LibreOffice's lock file counts too.
    std::fs::remove_file(&lock).unwrap();
    std::fs::write(d.path().join(".~lock.plan.xlsx#"), b"x").unwrap();
    assert!(matches!(write_back_xlsx(&s, &stamp, &XlsxWriteOptions { output: XlsxOutput::InPlace, date: None }), Err(Error::SourceLocked(_))));
}

#[test]
fn a_file_changed_since_load_is_refused() {
    let (d, src) = setup(&Fx::default());
    let (mut s, stamp) = open_session(&src);
    set(&mut s, "TC-2", "Result", Value::Choice("Fail".into()));
    // Same size, different bytes: a content check, not a size or mtime check.
    let mut bytes = std::fs::read(&src).unwrap();
    let i = bytes.windows(4).position(|w| w == b"PK\x01\x02").unwrap() - 1;
    bytes[i] ^= 0xff;
    std::fs::write(&src, &bytes).unwrap();
    for output in [XlsxOutput::DatedCopy, XlsxOutput::InPlace] {
        let err = write_back_xlsx(&s, &stamp, &XlsxWriteOptions { output, date: Some(DATE.into()) }).unwrap_err();
        assert!(matches!(err, Error::SourceChanged(_)), "{err}");
    }
    assert!(!dated_copy_name(&src, DATE, 1).exists());
    assert!(!backup_name(&src, 1).exists());
    no_temp_files(d.path());
}

#[test]
fn dated_copies_never_overwrite() {
    let (d, src) = setup(&Fx::default());
    assert_eq!(dated_copy_name(&src, DATE, 1), d.path().join("plan (Quack 2026-12-15).xlsx"));
    assert_eq!(dated_copy_name(&src, DATE, 3), d.path().join("plan (Quack 2026-12-15)-3.xlsx"));
    assert_eq!(backup_name(&src, 1), d.path().join("plan.quack-backup.xlsx"));
    assert_eq!(backup_name(&src, 2), d.path().join("plan.quack-backup-2.xlsx"));
    std::fs::write(dated_copy_name(&src, DATE, 1), b"someone's file").unwrap();
    let (mut s, stamp) = open_session(&src);
    set(&mut s, "TC-2", "Result", Value::Choice("Fail".into()));
    let a = write_back_xlsx(&s, &stamp, &copy_opts()).unwrap();
    let b = write_back_xlsx(&s, &stamp, &copy_opts()).unwrap();
    assert_eq!(a.path, dated_copy_name(&src, DATE, 2));
    assert_eq!(b.path, dated_copy_name(&src, DATE, 3));
    assert_eq!(std::fs::read(dated_copy_name(&src, DATE, 1)).unwrap(), b"someone's file");
    // Without a date, today's local date names the copy.
    let c = write_back_xlsx(&s, &stamp, &XlsxWriteOptions::default()).unwrap();
    let name = c.path.file_name().unwrap().to_string_lossy().into_owned();
    let bad = XlsxWriteOptions { output: XlsxOutput::DatedCopy, date: Some("../2026-12-15".into()) };
    assert!(write_back_xlsx(&s, &stamp, &bad).is_err(), "the date can't name another folder");
    let date = &name["plan (Quack ".len()..][..10];
    assert!(date.bytes().enumerate().all(|(i, b)| if i == 4 || i == 7 { b == b'-' } else { b.is_ascii_digit() }), "{name}");
    assert_eq!(c.path, (1..10).map(|n| dated_copy_name(&src, date, n)).find(|p| *p == c.path).unwrap());
}

#[test]
fn in_place_writes_a_backup_first() {
    let (d, src) = setup(&Fx::default());
    let original = std::fs::read(&src).unwrap();
    let (mut s, stamp) = open_session(&src);
    set(&mut s, "TC-2", "Result", Value::Choice("Fail".into()));
    let in_place = XlsxWriteOptions { output: XlsxOutput::InPlace, date: None };
    let rep = write_back_xlsx(&s, &stamp, &in_place).unwrap();
    assert_eq!(rep.path, src);
    assert_eq!(rep.backup.as_deref(), Some(backup_name(&src, 1).as_path()));
    assert_eq!(std::fs::read(backup_name(&src, 1)).unwrap(), original);
    assert_eq!(cell(&src, "TC-2", "Result"), "Failed");
    no_temp_files(d.path());
    // Writing again with the stamp of the old file is refused.
    assert!(matches!(write_back_xlsx(&s, &stamp, &in_place), Err(Error::SourceChanged(_))));
    drop(s);

    // Reopened: nothing differs, so the file is left alone and no backup is made.
    let (mut s, stamp) = open_session(&src);
    let written = std::fs::read(&src).unwrap();
    let rep = write_back_xlsx(&s, &stamp, &in_place).unwrap();
    assert!(rep.changed.is_empty() && rep.backup.is_none());
    assert_eq!(std::fs::read(&src).unwrap(), written);
    // A new edit makes the next backup, beside the first.
    set(&mut s, "TC-3", "Result", Value::Choice("Blocked".into()));
    let rep = write_back_xlsx(&s, &stamp, &in_place).unwrap();
    assert_eq!(rep.backup.as_deref(), Some(backup_name(&src, 2).as_path()));
    assert_eq!(std::fs::read(backup_name(&src, 2)).unwrap(), written);
    assert_eq!(std::fs::read(backup_name(&src, 1)).unwrap(), original);
    assert_eq!((cell(&src, "TC-2", "Result"), cell(&src, "TC-3", "Result")), ("Failed".into(), "Blocked".into()));
}

#[test]
fn xls_ods_and_csv_are_not_written_back() {
    let d = TempDir::new().unwrap();
    for ext in ["xls", "ods", "csv"] {
        let sh = Sheet {
            source: d.path().join(format!("plan.{ext}")),
            sheet_name: (ext != "csv").then(|| "Plan".to_string()),
            headers: vec!["ID".into(), "Result".into()],
            rows: vec![vec!["TC-1".into(), "Pass".into()]],
            header_row: 0,
        };
        let store = d.path().join(format!("{ext}.quack.db"));
        let s = Session::open(sh.clone(), infer_schema(&sh), &store).unwrap();
        let stamp = SourceStamp::capture(&store).unwrap();
        let err = write_back_xlsx(&s, &stamp, &copy_opts()).unwrap_err();
        assert!(matches!(err, Error::Unsupported(_)), "{err}");
        assert!(err.to_string().contains("CSV"), "{err}");
    }
}

/// A title row above the header (merged across the table) is common in QA
/// sheets: import skips it, and write-back writes below the real header.
#[test]
fn a_merged_title_row_above_the_header() {
    let (_d, src) = setup(&Fx { title: true, ..Fx::default() });
    let (mut s, stamp) = open_session(&src);
    assert_eq!((s.sheet().header_row, s.sheet().headers[0].as_str()), (1, "ID"));
    set(&mut s, "TC-2", "Result", Value::Choice("Fail".into()));
    set(&mut s, "TC-6", "Notes", Value::Text("late".into()));
    let rep = write_back_xlsx(&s, &stamp, &copy_opts()).unwrap();
    assert_eq!(rep.changed.iter().map(|c| c.cell.as_str()).collect::<Vec<_>>(), ["D4", "F9"]);
    assert_eq!(cell(&rep.path, "TC-2", "Result"), "Failed");
    assert_eq!(cell(&rep.path, "TC-6", "Notes"), "late");
    let (a, b) = (parts(&src), parts(&rep.path));
    let (sa, sb) = (String::from_utf8(a[SHEET_PART].clone()).unwrap(), String::from_utf8(b[SHEET_PART].clone()).unwrap());
    assert_eq!(around_sheet_data(&sa), around_sheet_data(&sb));
    assert_eq!(xml_rows(&sa)[&1], xml_rows(&sb)[&1], "the title row is untouched");
}
