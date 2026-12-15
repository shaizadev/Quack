use std::path::{Path, PathBuf};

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

fn sheet(headers: &[&str], rows: &[&[&str]]) -> Sheet {
    Sheet {
        source: "x.csv".into(),
        sheet_name: None,
        headers: headers.iter().map(|s| s.to_string()).collect(),
        rows: rows.iter().map(|r| r.iter().map(|s| s.to_string()).collect()).collect(),
        header_row: 0,
    }
}

fn kind_of(s: &Sheet, i: usize) -> ColumnKind {
    infer_schema(s).columns[i].kind.clone()
}

// ---------- import ----------

#[test]
fn csv_bom_padding_trailing_empty() {
    let d = TempDir::new().unwrap();
    let p = write(&d, "a.CSV", b"\xEF\xBB\xBF\n\nID,Name,Note\nTC-1,x\nTC-2,y,z,extra\n,,\n\n");
    let s = load_default(&p).unwrap();
    assert_eq!(s.headers, ["ID", "Name", "Note", ""]);
    assert_eq!(s.rows.len(), 2);
    assert!(s.rows.iter().all(|r| r.len() == s.headers.len()));
    assert_eq!(s.rows[0][..3], ["TC-1", "x", ""]);
    assert_eq!(s.rows[1][3], "extra");
    assert_eq!(s.sheet_name, None);
}

#[test]
fn csv_bom_stripped_from_header() {
    let d = TempDir::new().unwrap();
    let p = write(&d, "a.csv", b"\xEF\xBB\xBFID,B\n1,2\n");
    assert_eq!(load_default(&p).unwrap().headers[0], "ID");
}

#[test]
fn unsupported_and_empty() {
    let d = TempDir::new().unwrap();
    let p = write(&d, "a.txt", b"x");
    assert!(matches!(load_default(&p), Err(Error::Unsupported(_))));
    let p = write(&d, "e.csv", b"\n,,\n");
    assert!(matches!(load_default(&p), Err(Error::Empty)));
}

#[test]
fn limits() {
    let d = TempDir::new().unwrap();
    let p = write(&d, "a.csv", b"a,b,c\n1,2,3\n4,5,6\n7,8,9\n");
    let mut o = LoadOptions::default();
    o.limits.max_bytes = 5;
    assert!(matches!(load(&p, &o), Err(Error::TooLarge(_))));
    let mut o = LoadOptions::default();
    o.limits.max_rows = 2;
    assert!(matches!(load(&p, &o), Err(Error::TooLarge(_))));
    o.limits.max_rows = 3;
    assert_eq!(load(&p, &o).unwrap().rows.len(), 3);
    let mut o = LoadOptions::default();
    o.limits.max_cols = 2;
    assert!(matches!(load(&p, &o), Err(Error::TooLarge(_))));
    let mut o = LoadOptions::default();
    o.limits.max_cell_chars = 1;
    let p2 = write(&d, "b.csv", "héllo,w\nabc,d\n".as_bytes());
    let s = load(&p2, &o).unwrap();
    assert_eq!(s.headers[0], "h");
    assert_eq!(s.rows[0][0], "a");
}

fn make_xlsx(path: &Path) {
    use rust_xlsxwriter::{Format, Workbook};
    let mut wb = Workbook::new();
    let ws = wb.add_worksheet();
    ws.set_name("Cases").unwrap();
    ws.write_string(0, 0, "ID").unwrap();
    ws.write_string(0, 1, "Qty").unwrap();
    ws.write_string(0, 2, "Flag").unwrap();
    ws.write_string(0, 3, "Date").unwrap();
    ws.write_string(1, 0, "TC-1").unwrap();
    ws.write_number(1, 1, 3.0).unwrap();
    ws.write_boolean(1, 2, true).unwrap();
    let f = Format::new().set_num_format("yyyy-mm-dd");
    ws.write_number_with_format(1, 3, 45000.0, &f).unwrap();
    ws.write_string(2, 0, "TC-2").unwrap();
    ws.write_number(2, 1, 2.5).unwrap();
    ws.write_formula(2, 2, "=1+1").unwrap();
    let ws2 = wb.add_worksheet();
    ws2.set_name("Other").unwrap();
    ws2.write_string(0, 0, "H").unwrap();
    ws2.write_string(1, 0, "v").unwrap();
    wb.save(path).unwrap();
}

#[test]
fn xlsx_import() {
    let d = TempDir::new().unwrap();
    let p = d.path().join("t.XLSX");
    make_xlsx(&p);
    let s = load_default(&p).unwrap();
    assert_eq!(s.sheet_name.as_deref(), Some("Cases"));
    assert_eq!(s.headers, ["ID", "Qty", "Flag", "Date"]);
    assert_eq!(s.rows[0], ["TC-1", "3", "TRUE", "2023-03-15"]);
    assert_eq!(s.rows[1][1], "2.5");
    // formula is never evaluated; cached value is absent
    assert_ne!(s.rows[1][2], "=1+1");

    let o = LoadOptions { sheet: Some("Other".into()), ..Default::default() };
    let s = load(&p, &o).unwrap();
    assert_eq!(s.headers, ["H"]);
    assert_eq!(s.rows[0], ["v"]);

    let o = LoadOptions { sheet: Some("Nope".into()), ..Default::default() };
    assert!(matches!(load(&p, &o), Err(Error::NoSuchSheet(_))));
}

#[test]
fn workbook_opens_on_the_test_cases_not_the_cover() {
    let d = TempDir::new().unwrap();
    let p = d.path().join("plan.xlsx");
    let mut wb = rust_xlsxwriter::Workbook::new();
    let tabs: [(&str, &[&[&str]]); 3] = [
        ("Start here", &[&["QA test plan"], &["Status", "Pick from the dropdown"]]),
        ("Summary", &[&["QA: results"], &["Area", "Pass"]]),
        ("Test cases", &[&["ID", "What to test", "Priority", "Status"], &["A-01", "Log in", "High", "Not run"], &["A-02", "Log out", "Low", "Pass"], &["A-03", "Sign up", "Low", "Not run"]]),
    ];
    for (name, rows) in tabs {
        let ws = wb.add_worksheet();
        ws.set_name(name).unwrap();
        for (r, row) in rows.iter().enumerate() {
            for (c, v) in row.iter().enumerate() {
                ws.write_string(r as u32, c as u16, *v).unwrap();
            }
        }
    }
    wb.save(&p).unwrap();

    let s = load_default(&p).unwrap();
    assert_eq!(s.sheet_name.as_deref(), Some("Test cases"));
    let sc = infer_schema(&s);
    assert!(matches!(&sc.columns[3].kind, ColumnKind::Enum { options } if options == &["Pass", "Fail", "Blocked", "Skip"]));
    let mut s = Session::open(s, sc, &d.path().join("s.db")).unwrap();
    // "Not run" and the sheet's own Priority are not the tester's work.
    assert_eq!(s.untouched_rows(), [0, 2]);
    let sum = summarize(&s, None);
    assert_eq!((sum.pass, sum.other, sum.untouched), (1, 0, 2));
    s.set(0, 3, Value::Choice("Fail".into())).unwrap();
    assert_eq!(s.untouched_rows(), [2]);

    // Asking for the cover still gives the cover.
    let o = LoadOptions { sheet: Some("Start here".into()), ..Default::default() };
    assert_eq!(load(&p, &o).unwrap().sheet_name.as_deref(), Some("Start here"));
    assert_eq!(quack_core::tabs(&p).unwrap(), ["Start here", "Summary", "Test cases"]);
    assert_eq!(results::sheet_statuses(&p, Some("Start here")).unwrap().len(), 1);
    assert_eq!(results::sheet_statuses(&p, None).unwrap().len(), 3);
}

// ---------- schema ----------

#[test]
fn hints() {
    let (n, k) = parse_header_hint("Result [enum: Pass|Fail|Blocked|Skip]");
    assert_eq!(n, "Result");
    assert_eq!(k, Some(ColumnKind::Enum { options: ["Pass", "Fail", "Blocked", "Skip"].map(String::from).to_vec() }));
    let (n, k) = parse_header_hint("  Checks  [CheckList:  Totals | Tax ||Totals| ]  ");
    assert_eq!(n, "Checks");
    assert_eq!(k, Some(ColumnKind::Checklist { items: vec!["Totals".into(), "Tax".into()] }));
    assert_eq!(parse_header_hint("X [ID]"), ("X".into(), Some(ColumnKind::Id)));
    assert_eq!(parse_header_hint("X [info]").1, Some(ColumnKind::Info));
    assert_eq!(parse_header_hint("X [Text]").1, Some(ColumnKind::Text));
    assert_eq!(parse_header_hint(" Plain "), ("Plain".into(), None));
    assert_eq!(parse_header_hint("Odd [wat]").1, None);
}

#[test]
fn infer_id() {
    let s = sheet(&["Name", "Test ID", "Key"], &[&["a", "1", "k1"], &["b", "2", "k2"]]);
    assert_eq!(kind_of(&s, 1), ColumnKind::Id);
    assert_eq!(kind_of(&s, 2), ColumnKind::Info); // only first Id
    let s = sheet(&["Ref", "Other"], &[&["TC-101", "AB-12"], &["TC-102", "AB-12"]]);
    assert_eq!(kind_of(&s, 0), ColumnKind::Id);
    assert_eq!(kind_of(&s, 1), ColumnKind::Info);
}

#[test]
fn infer_result_checks_notes() {
    let s = sheet(&["Result", "Checks", "Notes"], &[&["Fail", "A; B", "x"], &["Maybe", "B;C", ""]]);
    assert_eq!(
        kind_of(&s, 0),
        ColumnKind::Enum { options: ["Pass", "Fail", "Blocked", "Skip", "Maybe"].map(String::from).to_vec() }
    );
    assert_eq!(kind_of(&s, 1), ColumnKind::Checklist { items: ["A", "B", "C"].map(String::from).to_vec() });
    assert_eq!(kind_of(&s, 2), ColumnKind::Text);
    // commas are not separators: Session splits on ';' only
    let s = sheet(&["Checklist"], &[&["A, B"], &["B,C"]]);
    assert_eq!(kind_of(&s, 0), ColumnKind::Checklist { items: ["A, B", "B,C"].map(String::from).to_vec() });
}

#[test]
fn infer_generic_enum() {
    let s = sheet(&["Browser"], &[&["Chrome"], &["Safari"], &["Chrome"], &[""]]);
    assert_eq!(kind_of(&s, 0), ColumnKind::Enum { options: vec!["Chrome".into(), "Safari".into()] });
    // all unique -> Info
    let s = sheet(&["B"], &[&["a"], &["b"], &["c"]]);
    assert_eq!(kind_of(&s, 0), ColumnKind::Info);
    // too few values
    let s = sheet(&["B"], &[&["a"], &["a"]]);
    assert_eq!(kind_of(&s, 0), ColumnKind::Info);
    // long value
    let long = "x".repeat(25);
    let s = sheet(&["B"], &[&[long.as_str()], &[long.as_str()], &["a"]]);
    assert_eq!(kind_of(&s, 0), ColumnKind::Info);
    // > 6 distinct
    let s = sheet(&["B"], &[&["1"], &["2"], &["3"], &["4"], &["5"], &["6"], &["7"], &["1"]]);
    assert_eq!(kind_of(&s, 0), ColumnKind::Info);
}

#[test]
fn hint_beats_inference_and_name_is_clean() {
    let s = sheet(&["ID [info]", "Notes [enum: a|b]"], &[&["TC-1", ""]]);
    let sc = infer_schema(&s);
    assert_eq!(sc.columns[0].kind, ColumnKind::Info);
    assert_eq!(sc.columns[1].name, "Notes");
    assert!(sc.id_column().is_none());
}

// ---------- session ----------

fn demo_session(dir: &TempDir) -> Session {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/demo.csv");
    let sh = load_default(&p).unwrap();
    let sc = infer_schema(&sh);
    Session::open(sh, sc, &dir.path().join("demo.quack.db")).unwrap()
}

#[test]
fn demo_values() {
    let d = TempDir::new().unwrap();
    let s = demo_session(&d);
    assert_eq!(s.row_count(), 8);
    assert_eq!(s.schema().id_column().unwrap().name, "ID");
    assert_eq!(s.value(0, 4).unwrap(), Value::Choice("Pass".into()));
    assert_eq!(s.value(0, 5).unwrap(), Value::Checks(vec!["Totals".into(), "Tax line".into(), "Receipt email".into()]));
    assert_eq!(s.value(2, 4).unwrap(), Value::Empty);
    assert_eq!(s.untouched_rows(), (2..8).collect::<Vec<_>>());
}

#[test]
fn set_undo_resume() {
    let d = TempDir::new().unwrap();
    let store = d.path().join("s.db");
    let mk = || {
        let sh = load_default(&Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/demo.csv")).unwrap();
        let sc = infer_schema(&sh);
        Session::open(sh, sc, &store).unwrap()
    };
    let mut s = mk();
    s.set(2, 4, Value::Choice("Pass".into())).unwrap();
    s.set(2, 4, Value::Choice("Fail".into())).unwrap();
    s.set(2, 5, Value::Checks(vec!["Promo code".into(), "Totals".into()])).unwrap();
    s.set(2, 6, Value::Text("hi, \"there\"".into())).unwrap();
    assert_eq!(s.cell_text(2, 5).unwrap(), "Totals; Promo code");
    assert_eq!(s.undo().unwrap(), Some((2, 6)));
    assert_eq!(s.value(2, 6).unwrap(), Value::Empty);
    drop(s);

    let mut s = mk();
    assert_eq!(s.value(2, 4).unwrap(), Value::Choice("Fail".into()));
    assert_eq!(s.value(2, 6).unwrap(), Value::Empty);
    assert_eq!(s.undo().unwrap(), Some((2, 5)));
    assert_eq!(s.undo().unwrap(), Some((2, 4)));
    assert_eq!(s.value(2, 4).unwrap(), Value::Choice("Pass".into()));
    assert_eq!(s.undo().unwrap(), Some((2, 4)));
    assert_eq!(s.value(2, 4).unwrap(), Value::Empty);
    assert_eq!(s.undo().unwrap(), None);
    // undoing an edit of a pre-filled cell restores the original
    s.set(0, 4, Value::Choice("Skip".into())).unwrap();
    s.undo().unwrap();
    assert_eq!(s.value(0, 4).unwrap(), Value::Choice("Pass".into()));
    assert_eq!(s.cell_text(0, 4).unwrap(), "Pass");
}

#[test]
fn adding_a_row_keeps_edits() {
    let d = TempDir::new().unwrap();
    let store = d.path().join("s.db");
    let a = sheet(&["R [enum: a|b]"], &[&[""], &[""]]);
    let mut s = Session::open(a.clone(), infer_schema(&a), &store).unwrap();
    s.set(0, 0, Value::Choice("a".into())).unwrap();
    drop(s);
    let b = sheet(&["R [enum: a|b]"], &[&[""], &[""], &[""]]);
    let s = Session::open(b.clone(), infer_schema(&b), &store).unwrap();
    assert_eq!(s.value(0, 0).unwrap(), Value::Choice("a".into()));
    let stale = std::fs::read_dir(d.path())
        .unwrap()
        .filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().contains(".stale-"))
        .count();
    assert_eq!(stale, 0);
    drop(s);
    // same sheet reopens without resetting
    let mut s = Session::open(b.clone(), infer_schema(&b), &store).unwrap();
    s.set(1, 0, Value::Choice("b".into())).unwrap();
    drop(s);
    let s = Session::open(b.clone(), infer_schema(&b), &store).unwrap();
    assert_eq!(s.value(1, 0).unwrap(), Value::Choice("b".into()));
}

#[test]
fn validation_errors() {
    let d = TempDir::new().unwrap();
    let mut s = demo_session(&d);
    assert!(matches!(s.set(99, 4, Value::Empty), Err(Error::OutOfRange { .. })));
    assert!(matches!(s.set(0, 99, Value::Empty), Err(Error::OutOfRange { .. })));
    assert!(matches!(s.value(99, 0), Err(Error::OutOfRange { .. })));
    assert!(matches!(s.set(0, 0, Value::Text("x".into())), Err(Error::ReadOnly(0))));
    assert!(matches!(s.set(0, 1, Value::Empty), Err(Error::ReadOnly(1))));
    assert!(matches!(s.set(0, 4, Value::Choice("Maybe".into())), Err(Error::BadValue { .. })));
    assert!(matches!(s.set(0, 4, Value::Text("Pass".into())), Err(Error::BadValue { .. })));
    assert!(matches!(s.set(0, 5, Value::Checks(vec!["Nope".into()])), Err(Error::BadValue { .. })));
    assert!(matches!(s.set(0, 6, Value::Choice("x".into())), Err(Error::BadValue { .. })));
    s.set(0, 4, Value::Empty).unwrap();
    assert_eq!(s.cell_text(0, 4).unwrap(), "");
    assert_eq!(s.undo().unwrap(), Some((0, 4)));
    assert_eq!(s.undo().unwrap(), None); // rejected sets left no events
}

#[test]
fn write_back_round_trip() {
    let d = TempDir::new().unwrap();
    let mut s = demo_session(&d);
    s.set(2, 4, Value::Choice("Blocked".into())).unwrap();
    s.set(2, 5, Value::Checks(vec!["Promo code".into(), "Totals".into()])).unwrap();
    s.set(2, 6, Value::Text("line1, \"q\"\nline2".into())).unwrap();
    let out = d.path().join("out.csv");
    s.write_back(&out).unwrap();
    let back = load_default(&out).unwrap();
    assert_eq!(back.headers, s.sheet().headers);
    assert_eq!(back.rows.len(), 8);
    assert_eq!(back.rows[2][4], "Blocked");
    assert_eq!(back.rows[2][5], "Totals; Promo code");
    assert_eq!(back.rows[2][6], "line1, \"q\"\nline2");
    assert_eq!(back.rows[0], s.sheet().rows[0]);
    let leftovers: Vec<_> = std::fs::read_dir(d.path())
        .unwrap()
        .filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().contains("quack-tmp"))
        .collect();
    assert!(leftovers.is_empty());
}

#[test]
fn expected_and_actual_result_columns() {
    let s = sheet(
        &["ID", "Steps", "Expected Result", "Actual Result", "Result"],
        &[&["TC-1", "a", "ok", "ok", "Pass"], &["TC-2", "b", "ok2", "bad", "fail"]],
    );
    let k: Vec<_> = (0..5).map(|i| kind_of(&s, i)).collect();
    assert_eq!(k[2], ColumnKind::Info);
    assert_eq!(k[3], ColumnKind::Text);
    assert!(matches!(k[4], ColumnKind::Enum { .. }));
    for h in ["Test status", "Outcome", "result"] {
        let s = sheet(&[h], &[&["Pass"]]);
        assert!(matches!(kind_of(&s, 0), ColumnKind::Enum { .. }), "{h}");
    }
    // "result" must be a whole word, not part of one.
    let s = sheet(&["Resultset x"], &[&["Pass"]]);
    assert_eq!(kind_of(&s, 0), ColumnKind::Info);
}

#[test]
fn plural_and_prefixed_result_headers() {
    for h in ["Test Results", "Results", "Test status", "Statuses", "Outcomes", "Run result"] {
        let s = sheet(&[h], &[&["Pass"]]);
        assert!(matches!(kind_of(&s, 0), ColumnKind::Enum { .. }), "{h}");
    }
    for h in ["Expected results", "Expected result", "Expected Results (UI)"] {
        assert_eq!(kind_of(&sheet(&[h], &[&["ok"]]), 0), ColumnKind::Info, "{h}");
    }
    for h in ["Actual results", "Actual Result"] {
        assert_eq!(kind_of(&sheet(&[h], &[&["ok"]]), 0), ColumnKind::Text, "{h}");
    }
}

#[test]
fn inferred_id_tolerates_one_odd_value() {
    let ids: Vec<String> = (1..=10).map(|i| format!("TC-{i}")).collect();
    let col = |extra: &[&str]| -> Sheet {
        let rows: Vec<Vec<&str>> =
            ids.iter().map(|s| s.as_str()).chain(extra.iter().copied()).map(|v| vec![v, "x"]).collect();
        let rows: Vec<&[&str]> = rows.iter().map(|r| r.as_slice()).collect();
        sheet(&["Case", "Steps"], &rows)
    };
    // One blank (1 of 11), one duplicate (10 of 11 unique), one odd id (10 of 11 match).
    for extra in [&[""][..], &["TC-10"], &["legacy 7"], &[]] {
        let s = col(extra);
        assert_eq!(kind_of(&s, 0), ColumnKind::Id, "{extra:?}");
        assert_eq!(infer_schema(&s).id_column().unwrap().index, 0);
    }
    // Too many blanks, duplicates or odd values.
    for extra in [&["", ""][..], &["TC-1", "TC-2"], &["a", "b"]] {
        assert_eq!(kind_of(&col(extra), 0), ColumnKind::Info, "{extra:?}");
    }
    // Tiny sheets: a blank or duplicate is more than 10%.
    let s = sheet(&["Ref"], &[&["TC-1"], &[""]]);
    assert_eq!(kind_of(&s, 0), ColumnKind::Info);
    let s = sheet(&["Ref"], &[&["TC-1"]]);
    assert_eq!(kind_of(&s, 0), ColumnKind::Id);
    // Still only the first id-like column.
    let s = sheet(&["A", "B"], &[&["TC-1", "X-1"], &["TC-2", "X-2"]]);
    assert_eq!((kind_of(&s, 0), kind_of(&s, 1)), (ColumnKind::Id, ColumnKind::Info));
}

#[test]
fn enum_options_ignore_case_and_keep_first_spelling() {
    let s = sheet(&["Result"], &[&["PASS"], &["Pass"], &["fail"], &["FAIL"], &["Weird"], &["WEIRD"]]);
    assert_eq!(
        kind_of(&s, 0),
        ColumnKind::Enum { options: ["PASS", "fail", "Blocked", "Skip", "Weird"].map(String::from).to_vec() }
    );
    let s = sheet(&["Browser"], &[&["Chrome"], &["chrome"], &["Safari"], &["CHROME"]]);
    assert_eq!(kind_of(&s, 0), ColumnKind::Enum { options: vec!["Chrome".into(), "Safari".into()] });
}

#[test]
fn hinted_checklist_item_with_semicolon_is_split() {
    let (_, k) = parse_header_hint("C [checklist: a;b|c|a]");
    assert_eq!(k, Some(ColumnKind::Checklist { items: ["a", "b", "c"].map(String::from).to_vec() }));
}

#[test]
fn result_option_order_is_stable() {
    let s = sheet(&["Result"], &[&["FAIL"], &["Weird"], &["pass"]]);
    assert_eq!(
        kind_of(&s, 0),
        ColumnKind::Enum { options: ["pass", "FAIL", "Blocked", "Skip", "Weird"].map(String::from).to_vec() }
    );
}
