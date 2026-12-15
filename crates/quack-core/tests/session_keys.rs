//! Session log keyed by stable row key + column name: edits must follow the
//! test case, never the row/column position, and `open` must report what it did.

use std::path::{Path, PathBuf};

use quack_core::*;
use tempfile::TempDir;

const H: [&str; 4] = ["ID [id]", "Scenario [info]", "Result [enum: Pass|Fail|Blocked]", "Notes [text]"];

fn sheet_at(source: &str, name: Option<&str>, headers: &[&str], rows: &[&[&str]]) -> Sheet {
    Sheet {
        source: source.into(),
        sheet_name: name.map(String::from),
        headers: headers.iter().map(|s| s.to_string()).collect(),
        rows: rows.iter().map(|r| r.iter().map(|s| s.to_string()).collect()).collect(),
        header_row: 0,
    }
}

fn sheet(headers: &[&str], rows: &[&[&str]]) -> Sheet {
    sheet_at("plan.csv", None, headers, rows)
}

fn open(sh: &Sheet, store: &Path) -> Session {
    Session::open(sh.clone(), infer_schema(sh), store).unwrap()
}

fn choice(s: &str) -> Value {
    Value::Choice(s.into())
}

fn text(s: &str) -> Value {
    Value::Text(s.into())
}

fn base() -> Sheet {
    sheet(&H, &[&["TC-1", "login", "", ""], &["TC-2", "logout", "", ""], &["TC-3", "reset", "", ""]])
}

fn row_of(s: &Session, id: &str) -> usize {
    s.sheet().rows.iter().position(|r| r[0] == id).unwrap()
}

fn stale_files(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.file_name().unwrap().to_string_lossy().contains(".stale-"))
        .collect();
    v.sort();
    v
}

fn read_csv(p: &Path) -> Vec<Vec<String>> {
    load(p, &LoadOptions::default()).unwrap().rows
}

#[test]
fn fresh_then_resumed_report() {
    let d = TempDir::new().unwrap();
    let store = d.path().join("s.db");
    let mut s = open(&base(), &store);
    assert_eq!(
        *s.open_report(),
        OpenReport {
            created: true,
            resumed_edits: 0,
            orphaned: vec![],
            stale: None,
            migrated_from: None,
            row_keys: RowKeyStrategy::Id,
            id_column: Some("ID".into()),
        }
    );
    assert_eq!(s.row_key(1), Some("id:TC-2"));
    assert_eq!(s.row_key(9), None);
    s.set(0, 2, choice("Pass")).unwrap();
    s.set(0, 2, choice("Fail")).unwrap(); // two events, one cell
    s.set(1, 3, text("n")).unwrap();
    drop(s);
    let s = open(&base(), &store);
    let r = s.open_report();
    assert!(!r.created);
    assert_eq!(r.resumed_edits, 2);
    assert!(r.orphaned.is_empty() && r.stale.is_none() && r.migrated_from.is_none());
}

#[test]
fn resort_keeps_edits_on_the_same_test_case() {
    let d = TempDir::new().unwrap();
    let store = d.path().join("s.db");
    let mut s = open(&base(), &store);
    s.set(0, 2, choice("Fail")).unwrap();
    s.set(0, 3, text("broken")).unwrap();
    s.set(2, 2, choice("Pass")).unwrap();
    drop(s);

    let sorted = sheet(&H, &[&["TC-3", "reset", "", ""], &["TC-2", "logout", "", ""], &["TC-1", "login", "", ""]]);
    let s = open(&sorted, &store);
    assert_eq!(s.open_report().resumed_edits, 3);
    assert!(s.open_report().orphaned.is_empty());
    assert_eq!(s.value(0, 2).unwrap(), choice("Pass")); // TC-3
    assert_eq!(s.value(1, 2).unwrap(), Value::Empty); // TC-2 untouched
    assert_eq!(s.value(2, 2).unwrap(), choice("Fail")); // TC-1
    assert_eq!(s.value(2, 3).unwrap(), text("broken"));
    assert_eq!(s.untouched_rows(), vec![1]);

    let out = d.path().join("out.csv");
    s.write_back(&out).unwrap();
    assert_eq!(
        read_csv(&out),
        [["TC-3", "reset", "Pass", ""], ["TC-2", "logout", "", ""], ["TC-1", "login", "Fail", "broken"]]
    );
    assert!(stale_files(d.path()).is_empty());
}

#[test]
fn insert_and_delete_rows_keep_edits_and_store() {
    let d = TempDir::new().unwrap();
    let store = d.path().join("s.db");
    let mut s = open(&base(), &store);
    s.set(0, 2, choice("Fail")).unwrap();
    s.set(2, 3, text("slow")).unwrap();
    drop(s);

    // new row on top, untouched TC-2 deleted, new row at the end
    let changed = sheet(
        &H,
        &[&["TC-0", "signup", "", ""], &["TC-1", "login", "", ""], &["TC-3", "reset", "", ""], &["TC-9", "x", "", ""]],
    );
    let s = open(&changed, &store);
    let r = s.open_report();
    assert!(!r.created && r.stale.is_none());
    assert_eq!(r.resumed_edits, 2);
    assert!(r.orphaned.is_empty());
    assert_eq!(s.value(0, 2).unwrap(), Value::Empty);
    assert_eq!(s.value(1, 2).unwrap(), choice("Fail"));
    assert_eq!(s.value(2, 3).unwrap(), text("slow"));
    assert_eq!(s.untouched_rows(), vec![0, 3]);
    assert!(stale_files(d.path()).is_empty());
}

#[test]
fn removed_row_is_orphaned_not_reassigned_and_returns_with_the_row() {
    let d = TempDir::new().unwrap();
    let store = d.path().join("s.db");
    let mut s = open(&base(), &store);
    s.set(1, 2, choice("Pass")).unwrap();
    s.set(1, 2, choice("Fail")).unwrap();
    s.set(1, 3, text("gone")).unwrap();
    s.set(2, 2, choice("Blocked")).unwrap();
    drop(s);

    let without = sheet(&H, &[&["TC-1", "login", "", ""], &["TC-3", "reset", "", ""]]);
    let mut s = open(&without, &store);
    let r = s.open_report().clone();
    assert_eq!(r.resumed_edits, 1);
    assert_eq!(
        r.orphaned,
        vec![
            OrphanedEdit {
                row_key: "id:TC-2".into(),
                row_label: "TC-2".into(),
                column: "Result".into(),
                value: choice("Fail"),
                reason: OrphanReason::RowMissing
            },
            OrphanedEdit {
                row_key: "id:TC-2".into(),
                row_label: "TC-2".into(),
                column: "Notes".into(),
                value: text("gone"),
                reason: OrphanReason::RowMissing
            },
        ]
    );
    // TC-3 now sits where TC-2 was: it must show its own edit only.
    assert_eq!(s.value(1, 2).unwrap(), choice("Blocked"));
    assert_eq!(s.value(1, 3).unwrap(), Value::Empty);
    assert_eq!(s.value(0, 2).unwrap(), Value::Empty);
    // undo only touches edits visible in this session; orphans stay in the log
    assert_eq!(s.undo().unwrap(), Some((1, 2)));
    assert_eq!(s.undo().unwrap(), None);
    drop(s);

    // the row comes back: so do its edits
    let s = open(&base(), &store);
    assert!(s.open_report().orphaned.is_empty());
    assert_eq!(s.open_report().resumed_edits, 2);
    assert_eq!(s.value(1, 2).unwrap(), choice("Fail"));
    assert_eq!(s.value(1, 3).unwrap(), text("gone"));
    assert_eq!(s.value(2, 2).unwrap(), Value::Empty); // undone above
}

#[test]
fn column_reorder_removal_and_kind_change() {
    let d = TempDir::new().unwrap();
    let store = d.path().join("s.db");
    let mut s = open(&base(), &store);
    s.set(0, 2, choice("Fail")).unwrap();
    s.set(0, 3, text("note")).unwrap();
    drop(s);

    // reordered, a column added in front, hint options changed
    let h2 = ["Owner [info]", "Notes [text]", "Result [enum: Fail|Pass]", "Scenario [info]", "ID [id]"];
    let re = sheet(&h2, &[&["me", "", "", "logout", "TC-2"], &["me", "", "", "login", "TC-1"]]);
    let s = open(&re, &store);
    assert!(s.open_report().orphaned.is_empty());
    assert_eq!(s.value(1, 2).unwrap(), choice("Fail"));
    assert_eq!(s.value(1, 1).unwrap(), text("note"));
    assert_eq!(s.value(0, 1).unwrap(), Value::Empty);
    assert_eq!(s.value(0, 2).unwrap(), Value::Empty);
    drop(s);

    // Notes removed, Result turned into free text
    let h3 = ["ID [id]", "Scenario [info]", "Result [text]"];
    let cut = sheet(&h3, &[&["TC-1", "login", ""]]);
    let s = open(&cut, &store);
    let r = s.open_report();
    assert_eq!(r.resumed_edits, 0);
    let mut got: Vec<(&str, &str, OrphanReason)> =
        r.orphaned.iter().map(|o| (o.row_key.as_str(), o.column.as_str(), o.reason)).collect();
    got.sort_by_key(|g| g.1);
    assert_eq!(
        got,
        [("id:TC-1", "Notes", OrphanReason::ColumnMissing), ("id:TC-1", "Result", OrphanReason::ColumnChanged)]
    );
    assert_eq!(s.value(0, 2).unwrap(), Value::Empty);
    assert!(stale_files(d.path()).is_empty());
}

#[test]
fn duplicate_column_names_are_kept_apart() {
    let d = TempDir::new().unwrap();
    let store = d.path().join("s.db");
    let h = ["ID [id]", "Notes [text]", "Notes [text]"];
    let sh = sheet(&h, &[&["TC-1", "", ""]]);
    let mut s = open(&sh, &store);
    s.set(0, 1, text("first")).unwrap();
    s.set(0, 2, text("second")).unwrap();
    drop(s);
    let s = open(&sh, &store);
    assert_eq!(s.value(0, 1).unwrap(), text("first"));
    assert_eq!(s.value(0, 2).unwrap(), text("second"));
}

#[test]
fn no_id_sheet_with_duplicate_rows() {
    let d = TempDir::new().unwrap();
    let store = d.path().join("s.db");
    let h = ["Scenario [info]", "Steps [info]", "Result [enum: Pass|Fail]"];
    let a = sheet(&h, &[&["login", "click", ""], &["pay", "card", ""], &["login", "click", ""], &["pay", "cash", ""]]);
    let mut s = open(&a, &store);
    assert_eq!(s.open_report().row_keys, RowKeyStrategy::Content);
    let (k0, k2) = (s.row_key(0).unwrap().to_string(), s.row_key(2).unwrap().to_string());
    assert!(k0.starts_with("h:") && k0.ends_with("#0"), "{k0}");
    assert!(k2.ends_with("#1") && k0[..k0.len() - 1] == k2[..k2.len() - 1], "{k0} {k2}");
    assert_ne!(s.row_key(1), s.row_key(3));
    s.set(0, 2, choice("Pass")).unwrap(); // first login
    s.set(2, 2, choice("Fail")).unwrap(); // second login
    s.set(3, 2, choice("Fail")).unwrap(); // pay/cash
    drop(s);

    // re-sorted (duplicates keep their relative order), a row inserted, pay/card removed,
    // read-only columns swapped
    let h2 = ["Steps [info]", "Scenario [info]", "Result [enum: Pass|Fail]"];
    let b = sheet(&h2, &[&["cash", "pay", ""], &["new", "new", ""], &["click", "login", ""], &["click", "login", ""]]);
    let s = open(&b, &store);
    assert!(s.open_report().orphaned.is_empty());
    assert_eq!(s.open_report().resumed_edits, 3);
    assert_eq!(s.value(0, 2).unwrap(), choice("Fail"));
    assert_eq!(s.value(1, 2).unwrap(), Value::Empty);
    assert_eq!(s.value(2, 2).unwrap(), choice("Pass"));
    assert_eq!(s.value(3, 2).unwrap(), choice("Fail"));
    drop(s);

    // one duplicate deleted: the survivor is occurrence #0; #1's edit is orphaned, not moved
    let c = sheet(&h, &[&["login", "click", ""], &["pay", "cash", ""]]);
    let s = open(&c, &store);
    assert_eq!(s.value(0, 2).unwrap(), choice("Pass"));
    let o = &s.open_report().orphaned;
    assert_eq!(o.len(), 1);
    assert_eq!((o[0].row_key.as_str(), o[0].row_label.as_str(), o[0].reason), (k2.as_str(), "login", OrphanReason::RowMissing));
}

#[test]
fn blank_or_duplicated_ids_fall_back_per_row() {
    let d = TempDir::new().unwrap();
    let store = d.path().join("s.db");
    let a = sheet(&H, &[&["TC-1", "a", "", ""], &["", "b", "", ""], &["TC-5", "c", "", ""], &["TC-5", "d", "", ""]]);
    let mut s = open(&a, &store);
    assert_eq!(s.open_report().row_keys, RowKeyStrategy::Content);
    assert_eq!(s.row_key(0), Some("id:TC-1"));
    for r in 1..4 {
        assert!(s.row_key(r).unwrap().starts_with("h:"));
    }
    for (r, v) in ["Pass", "Fail", "Blocked", "Pass"].iter().enumerate() {
        s.set(r, 2, choice(v)).unwrap();
    }
    drop(s);
    let b = sheet(&H, &[&["TC-5", "d", "", ""], &["TC-5", "c", "", ""], &["", "b", "", ""], &["TC-1", "a", "", ""]]);
    let s = open(&b, &store);
    assert!(s.open_report().orphaned.is_empty());
    let got: Vec<Value> = (0..4).map(|r| s.value(r, 2).unwrap()).collect();
    assert_eq!(got, [choice("Pass"), choice("Blocked"), choice("Fail"), choice("Pass")]);
}

#[test]
fn position_is_the_last_resort_and_reported() {
    let d = TempDir::new().unwrap();
    let store = d.path().join("s.db");
    let a = sheet(&["R [enum: a|b]"], &[&[""], &[""]]);
    let mut s = open(&a, &store);
    assert_eq!(s.open_report().row_keys, RowKeyStrategy::Position);
    assert_eq!(s.row_key(1), Some("pos:1"));
    s.set(1, 0, choice("b")).unwrap();
    drop(s);
    // a row appended: no reset, the edit stays on its position
    let b = sheet(&["R [enum: a|b]"], &[&[""], &[""], &[""]]);
    let s = open(&b, &store);
    assert_eq!(s.value(1, 0).unwrap(), choice("b"));
    assert!(s.open_report().stale.is_none());
    assert!(stale_files(d.path()).is_empty());
}

#[test]
fn store_path_per_worksheet() {
    let src = Path::new("/a/b/plan.xlsx");
    assert_eq!(store_path_for(src, None), PathBuf::from("/a/b/plan.xlsx.quack.db"));
    assert_eq!(store_path_for(src, Some("Sheet 2")), PathBuf::from("/a/b/plan.xlsx.Sheet 2.quack.db"));
    assert_eq!(store_path_for(Path::new("plan.csv"), None), PathBuf::from("plan.csv.quack.db"));
    let sh = sheet_at("/a/b/plan.xlsx", Some("Cases"), &H, &[]);
    assert_eq!(sh.store_path(), PathBuf::from("/a/b/plan.xlsx.Cases.quack.db"));

    // unsafe characters are replaced, and distinct names never collide
    let (x, y) = (store_path_for(src, Some("a<b")), store_path_for(src, Some("a>b")));
    assert_ne!(x, y);
    for p in [&x, &y, &store_path_for(src, Some("../../etc/x:y*?")), &store_path_for(src, Some(""))] {
        assert_eq!(p.parent(), Some(Path::new("/a/b")));
        let name = p.file_name().unwrap().to_str().unwrap();
        assert!(name.starts_with("plan.xlsx.") && name.ends_with(".quack.db"), "{name}");
        assert!(!name.contains(['<', '>', '/', '\\', ':', '*', '?', '"', '|']), "{name}");
        assert_ne!(*p, store_path_for(src, None));
    }
    let long = "x".repeat(300);
    assert!(store_path_for(src, Some(&long)).file_name().unwrap().len() < 100);
    assert_ne!(store_path_for(src, Some(&long)), store_path_for(src, Some(&"x".repeat(301))));
}

// macOS (APFS) refuses file names that are not UTF-8, so such a sheet cannot exist there.
#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn store_path_keeps_non_utf8_file_names() {
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    let d = TempDir::new().unwrap();
    let src = d.path().join(std::ffi::OsString::from_vec(b"pl\xffan.csv".to_vec()));
    let store = store_path_for(&src, None);
    assert_eq!(store.file_name().unwrap().as_bytes(), b"pl\xffan.csv.quack.db");
    // a session works there, including a stale rename and write-back next to it
    let mut a = base();
    a.source = src.clone();
    let mut s = open(&a, &store);
    s.set(0, 2, choice("Pass")).unwrap();
    let out = d.path().join(std::ffi::OsString::from_vec(b"o\xffut.csv".to_vec()));
    s.write_back(&out).unwrap();
    assert!(out.exists());
    drop(s);
    let mut other = base();
    other.source = d.path().join("other.csv");
    let s = open(&other, &store);
    let stale = s.open_report().stale.clone().unwrap();
    assert!(stale.path.file_name().unwrap().as_bytes().starts_with(b"pl\xffan.csv.quack.stale-"));
    assert!(stale.path.exists());
}

#[test]
fn two_worksheets_are_isolated() {
    let d = TempDir::new().unwrap();
    let src = d.path().join("plan.xlsx");
    let src = src.to_str().unwrap();
    let rows: [&[&str]; 2] = [&["TC-1", "login", "", ""], &["TC-2", "logout", "", ""]];
    let a = sheet_at(src, Some("A"), &H, &rows);
    let b = sheet_at(src, Some("B"), &H, &rows);
    assert_ne!(a.store_path(), b.store_path());

    // both open at once, same ids, independent logs and undo
    let mut sa = open(&a, &a.store_path());
    let mut sb = open(&b, &b.store_path());
    sa.set(0, 2, choice("Fail")).unwrap();
    sb.set(0, 2, choice("Pass")).unwrap();
    sb.set(1, 2, choice("Pass")).unwrap();
    assert_eq!(sa.undo().unwrap(), Some((0, 2)));
    assert_eq!(sa.undo().unwrap(), None);
    sa.set(1, 3, text("a only")).unwrap();
    drop((sa, sb));

    let sa = open(&a, &a.store_path());
    let sb = open(&b, &b.store_path());
    assert_eq!(sa.value(0, 2).unwrap(), Value::Empty);
    assert_eq!(sa.value(1, 3).unwrap(), text("a only"));
    assert_eq!(sb.value(0, 2).unwrap(), choice("Pass"));
    assert_eq!(sb.value(1, 2).unwrap(), choice("Pass"));
    assert_eq!(sb.value(1, 3).unwrap(), Value::Empty);
    assert_eq!((sa.open_report().resumed_edits, sb.open_report().resumed_edits), (1, 2));
}

#[test]
fn wrong_worksheet_or_file_sets_the_store_aside_and_says_so() {
    let d = TempDir::new().unwrap();
    let store = d.path().join("shared.db");
    let rows: [&[&str]; 1] = [&["TC-1", "login", "", ""]];
    let a = sheet_at("plan.xlsx", Some("A"), &H, &rows);
    let b = sheet_at("plan.xlsx", Some("B"), &H, &rows);
    let other = sheet_at("other.xlsx", Some("B"), &H, &rows);

    let mut s = open(&a, &store);
    s.set(0, 2, choice("Fail")).unwrap();
    drop(s);

    // same file reached through another directory or letter case: still the same store
    let moved = sheet_at("/elsewhere/PLAN.xlsx", Some("A"), &H, &rows);
    let s = open(&moved, &store);
    assert!(s.open_report().stale.is_none());
    assert_eq!(s.value(0, 2).unwrap(), choice("Fail"));
    drop(s);

    let s = open(&b, &store);
    let r = s.open_report().clone();
    assert!(r.created);
    assert_eq!(r.resumed_edits, 0);
    let st = r.stale.unwrap();
    assert_eq!(st.reason, StaleReason::DifferentSheet);
    assert_eq!(s.value(0, 2).unwrap(), Value::Empty);
    drop(s);

    // immediately again (same second): the second stale file must not clobber the first
    let s = open(&other, &store);
    let st2 = s.open_report().stale.clone().unwrap();
    assert_eq!(st2.reason, StaleReason::DifferentSource);
    drop(s);
    assert_ne!(st.path, st2.path);
    assert_eq!(stale_files(d.path()), {
        let mut v = vec![st.path.clone(), st2.path];
        v.sort();
        v
    });

    // nothing was lost: the set-aside log still resumes for its own sheet
    let s = open(&a, &st.path);
    assert_eq!(s.value(0, 2).unwrap(), choice("Fail"));
    assert!(s.open_report().stale.is_none());
}

#[test]
fn second_open_is_locked() {
    let d = TempDir::new().unwrap();
    let store = d.path().join("s.db");
    let sh = base();
    let mut first = open(&sh, &store);
    // even before the first session writes anything
    let err = Session::open(sh.clone(), infer_schema(&sh), &store).err().unwrap();
    assert!(matches!(&err, Error::Locked(p) if p == &store), "{err:?}");
    assert!(err.to_string().contains("in use"));
    first.set(0, 2, choice("Fail")).unwrap();
    assert!(matches!(Session::open(sh.clone(), infer_schema(&sh), &store), Err(Error::Locked(_))));
    // a locked store of another sheet is not set aside either
    let b = sheet_at("plan.csv", Some("B"), &H, &[]);
    assert!(matches!(Session::open(b.clone(), infer_schema(&b), &store), Err(Error::Locked(_))));
    assert!(stale_files(d.path()).is_empty());
    // the first session is unaffected
    first.set(1, 2, choice("Pass")).unwrap();
    assert_eq!(first.undo().unwrap(), Some((1, 2)));
    drop(first);
    let s = open(&sh, &store);
    assert_eq!(s.open_report().resumed_edits, 1);
    assert_eq!(s.value(0, 2).unwrap(), choice("Fail"));
}

#[test]
fn undo_after_reorder_and_reopen() {
    let d = TempDir::new().unwrap();
    let store = d.path().join("s.db");
    let mut s = open(&base(), &store);
    s.set(0, 2, choice("Pass")).unwrap(); // TC-1
    s.set(1, 3, text("x")).unwrap(); // TC-2
    s.set(0, 2, choice("Fail")).unwrap(); // TC-1
    s.set(2, 2, choice("Blocked")).unwrap(); // TC-3
    assert_eq!(s.undo().unwrap(), Some((2, 2)));
    drop(s);

    // rows reversed and Result/Notes swapped
    let h2 = ["ID [id]", "Scenario [info]", "Notes [text]", "Result [enum: Pass|Fail|Blocked]"];
    let re = sheet(&h2, &[&["TC-3", "reset", "", ""], &["TC-2", "logout", "", ""], &["TC-1", "login", "", ""]]);
    let mut s = open(&re, &store);
    let (tc1, tc2, tc3) = (row_of(&s, "TC-1"), row_of(&s, "TC-2"), row_of(&s, "TC-3"));
    assert_eq!(s.value(tc3, 3).unwrap(), Value::Empty); // stayed undone
    assert_eq!(s.value(tc1, 3).unwrap(), choice("Fail"));
    assert_eq!(s.undo().unwrap(), Some((tc1, 3)));
    assert_eq!(s.value(tc1, 3).unwrap(), choice("Pass")); // back to the earlier edit
    assert_eq!(s.undo().unwrap(), Some((tc2, 2)));
    assert_eq!(s.value(tc2, 2).unwrap(), Value::Empty);
    s.set(tc3, 2, text("new")).unwrap();
    assert_eq!(s.undo().unwrap(), Some((tc3, 2)));
    assert_eq!(s.undo().unwrap(), Some((tc1, 3)));
    assert_eq!(s.value(tc1, 3).unwrap(), Value::Empty);
    assert_eq!(s.undo().unwrap(), None);
    drop(s);
    let s = open(&base(), &store);
    assert_eq!(s.open_report().resumed_edits, 0);
    assert_eq!(s.untouched_rows(), vec![0, 1, 2]);
}

#[test]
fn timestamps_are_utc_rfc3339() {
    let d = TempDir::new().unwrap();
    let store = d.path().join("s.db");
    let mut s = open(&base(), &store);
    s.set(0, 2, choice("Pass")).unwrap();
    drop(s);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;

    let conn = rusqlite::Connection::open(&store).unwrap();
    let (at, epoch): (String, i64) = conn
        .query_row("SELECT at, CAST(strftime('%s', at) AS INTEGER) FROM events", [], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap();
    // 2026-01-31T09:15:02.123Z
    let b = at.as_bytes();
    assert_eq!(b.len(), 24, "{at}");
    for (i, c) in b.iter().enumerate() {
        match i {
            4 | 7 => assert_eq!(*c, b'-', "{at}"),
            10 => assert_eq!(*c, b'T', "{at}"),
            13 | 16 => assert_eq!(*c, b':', "{at}"),
            19 => assert_eq!(*c, b'.', "{at}"),
            23 => assert_eq!(*c, b'Z', "{at}"),
            _ => assert!(c.is_ascii_digit(), "{at}"),
        }
    }
    // read as UTC it is "now" (a local-time stamp would be off by the zone offset)
    assert!((now - epoch).abs() <= 5, "{at} vs {now}");
    let created: String = conn.query_row("SELECT value FROM meta WHERE key='created_at'", [], |r| r.get(0)).unwrap();
    assert!(created.ends_with('Z') && created.len() == 24, "{created}");
    let meta = |k: &str| -> String { conn.query_row("SELECT value FROM meta WHERE key=?1", [k], |r| r.get(0)).unwrap() };
    assert_eq!(meta("schema_version"), "1");
    assert_eq!(meta("source_name"), "plan.csv");
    assert_eq!(meta("sheet"), "null");
}

#[test]
fn schema_must_describe_the_sheet() {
    let d = TempDir::new().unwrap();
    let store = d.path().join("s.db");
    let sh = base();
    let good = infer_schema(&sh);

    let mut swapped = good.clone();
    swapped.columns.swap(2, 3); // index no longer equals position
    let mut short = good.clone();
    short.columns.pop();
    let mut long = good.clone();
    long.columns.push(Column { index: 4, name: "Extra".into(), kind: ColumnKind::Text });
    let mut dup = good.clone();
    dup.columns[3].index = 2;
    for bad in [swapped, short, long, dup] {
        let err = Session::open(sh.clone(), bad, &store).err().unwrap();
        assert!(matches!(err, Error::SchemaMismatch(_)), "{err:?}");
    }
    let mut ragged = sh.clone();
    ragged.rows[1].pop();
    assert!(matches!(Session::open(ragged, good.clone(), &store), Err(Error::SchemaMismatch(_))));
    assert!(!store.exists(), "a rejected open must not create a store");
    Session::open(sh, good, &store).unwrap();
}

#[test]
fn write_back_guards_only_typed_formula_like_text() {
    let d = TempDir::new().unwrap();
    let store = d.path().join("s.db");
    let h = ["ID [id]", "Formula [info]", "Sign [enum: +|-|=x]", "Notes [text]", "Old [text]"];
    let sh = sheet(
        &h,
        &[
            &["TC-1", "=A1+B1", "", "", "=kept"],
            &["TC-2", "-1", "-", "", ""],
            &["TC-3", "", "", "", "@old"],
            &["TC-4", "", "", "", ""],
            &["TC-5", "", "", "", ""],
            &["TC-6", "", "", "", ""],
        ],
    );
    let mut s = open(&sh, &store);
    s.set(0, 3, text("=HYPERLINK(\"http://x\",\"y\")")).unwrap();
    s.set(1, 3, text("+1")).unwrap();
    s.set(2, 3, text("-2")).unwrap();
    s.set(3, 3, text("@SUM(A1)")).unwrap();
    s.set(4, 3, text("\tcmd")).unwrap();
    s.set(5, 3, text("plain = fine")).unwrap();
    s.set(3, 2, choice("+")).unwrap(); // options come from the sheet: verbatim
    s.set(4, 2, choice("=x")).unwrap();
    s.set(5, 4, text("=typed then undone")).unwrap();
    s.undo().unwrap();
    // the logical value is never altered
    assert_eq!(s.cell_text(0, 3).unwrap(), "=HYPERLINK(\"http://x\",\"y\")");
    assert_eq!(s.value(1, 3).unwrap(), text("+1"));

    let out = d.path().join("out.csv");
    s.write_back(&out).unwrap();
    let raw = std::fs::read_to_string(&out).unwrap();
    let mut rd = csv::ReaderBuilder::new().from_reader(raw.as_bytes());
    let rows: Vec<Vec<String>> = rd.records().map(|r| r.unwrap().iter().map(String::from).collect()).collect();
    let notes: Vec<&str> = rows.iter().map(|r| r[3].as_str()).collect();
    assert_eq!(notes, ["'=HYPERLINK(\"http://x\",\"y\")", "'+1", "'-2", "'@SUM(A1)", "'\tcmd", "plain = fine"]);
    // untouched source cells and enum choices are byte-for-byte what the sheet had
    assert_eq!(rows[0][1], "=A1+B1");
    assert_eq!(rows[0][4], "=kept");
    assert_eq!(rows[1][1], "-1");
    assert_eq!(rows[1][2], "-");
    assert_eq!(rows[2][4], "@old");
    assert_eq!(rows[3][2], "+");
    assert_eq!(rows[4][2], "=x");
    assert_eq!(rows[5][4], "");
    drop(s);

    // the guard is applied once: resuming over the written file does not stack quotes
    let mut again = load(&out, &LoadOptions::default()).unwrap();
    again.source = "plan.csv".into();
    let s = Session::open(again.clone(), infer_schema(&again), &store).unwrap();
    let out2 = d.path().join("out2.csv");
    s.write_back(&out2).unwrap();
    assert_eq!(std::fs::read_to_string(&out2).unwrap(), raw);
    let leftovers = std::fs::read_dir(d.path())
        .unwrap()
        .filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().contains("quack-tmp"))
        .count();
    assert_eq!(leftovers, 0);
}

// ---------- older / foreign stores ----------

fn v0_fingerprint(sh: &Sheet) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    let mut feed = |b: &[u8]| {
        for &x in b {
            h ^= u64::from(x);
            h = h.wrapping_mul(0x100000001b3);
        }
    };
    for header in &sh.headers {
        feed(header.as_bytes());
        feed(&[0]);
    }
    feed(&(sh.rows.len() as u64).to_le_bytes());
    format!("{h:016x}")
}

/// A store exactly as the first (positional) layout wrote it.
fn make_v0(store: &Path, fingerprint: &str, events: &[(i64, i64, &str, i64)]) {
    let conn = rusqlite::Connection::open(store).unwrap();
    conn.execute_batch(
        "CREATE TABLE events (id INTEGER PRIMARY KEY, row INTEGER NOT NULL, col INTEGER NOT NULL,
           value_json TEXT NOT NULL, undone INTEGER NOT NULL DEFAULT 0,
           at TEXT NOT NULL DEFAULT (datetime('now','localtime')));
         CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);",
    )
    .unwrap();
    conn.execute("INSERT INTO meta VALUES('fingerprint',?1)", [fingerprint]).unwrap();
    conn.execute("INSERT INTO meta VALUES('source','/old/place/plan.csv')", []).unwrap();
    for (row, col, json, undone) in events {
        conn.execute(
            "INSERT INTO events(row,col,value_json,undone) VALUES (?1,?2,?3,?4)",
            rusqlite::params![row, col, json, undone],
        )
        .unwrap();
    }
}

#[test]
fn v0_store_is_migrated_when_the_sheet_is_unchanged() {
    let d = TempDir::new().unwrap();
    let store = d.path().join("s.db");
    let sh = base();
    make_v0(
        &store,
        &v0_fingerprint(&sh),
        &[
            (0, 2, r#"{"t":"choice","v":"Pass"}"#, 0),
            (0, 2, r#"{"t":"choice","v":"Fail"}"#, 0),
            (2, 3, r#"{"t":"text","v":"note"}"#, 0),
            (1, 2, r#"{"t":"choice","v":"Blocked"}"#, 1),
        ],
    );
    let mut s = open(&sh, &store);
    let r = s.open_report();
    assert_eq!((r.created, r.migrated_from, r.resumed_edits), (false, Some(0), 2));
    assert!(r.stale.is_none() && r.orphaned.is_empty());
    assert_eq!(s.value(0, 2).unwrap(), choice("Fail"));
    assert_eq!(s.value(2, 3).unwrap(), text("note"));
    assert_eq!(s.value(1, 2).unwrap(), Value::Empty);
    // history order survived
    assert_eq!(s.undo().unwrap(), Some((2, 3)));
    assert_eq!(s.undo().unwrap(), Some((0, 2)));
    assert_eq!(s.value(0, 2).unwrap(), choice("Pass"));
    drop(s);

    // now a normal v1 store: keyed, so it survives a re-sort, and is not migrated again
    let sorted = sheet(&H, &[&["TC-3", "reset", "", ""], &["TC-1", "login", "", ""], &["TC-2", "logout", "", ""]]);
    let s = open(&sorted, &store);
    assert_eq!(s.open_report().migrated_from, None);
    assert_eq!(s.value(1, 2).unwrap(), choice("Pass"));
    drop(s);
    let conn = rusqlite::Connection::open(&store).unwrap();
    let bad: i64 = conn
        .query_row("SELECT COUNT(*) FROM events WHERE at NOT LIKE '____-__-__T__:__:__.___Z'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(bad, 0);
    assert!(stale_files(d.path()).is_empty());
}

#[test]
fn v0_store_for_a_changed_sheet_is_set_aside() {
    let d = TempDir::new().unwrap();
    let store = d.path().join("s.db");
    let sh = base();
    make_v0(&store, "0000000000000000", &[(0, 2, r#"{"t":"choice","v":"Pass"}"#, 0)]);
    let s = open(&sh, &store);
    let r = s.open_report();
    assert!(r.created && r.migrated_from.is_none());
    assert_eq!(r.stale.as_ref().unwrap().reason, StaleReason::LegacyLayout);
    assert_eq!(s.value(0, 2).unwrap(), Value::Empty);
    // the old log is intact in the stale file
    let old = rusqlite::Connection::open(&r.stale.as_ref().unwrap().path).unwrap();
    let n: i64 = old.query_row("SELECT COUNT(*) FROM events WHERE row=0 AND col=2", [], |r| r.get(0)).unwrap();
    assert_eq!(n, 1);
}

#[test]
fn unknown_version_and_garbage_are_set_aside() {
    let d = TempDir::new().unwrap();
    let sh = base();

    let store = d.path().join("future.db");
    drop(open(&sh, &store));
    let conn = rusqlite::Connection::open(&store).unwrap();
    conn.execute("UPDATE meta SET value='99' WHERE key='schema_version'", []).unwrap();
    drop(conn);
    let s = open(&sh, &store);
    let st = s.open_report().stale.clone().unwrap();
    assert_eq!(st.reason, StaleReason::SchemaVersion("99".into()));
    assert!(s.open_report().created);
    drop(s);

    let store = d.path().join("garbage.db");
    std::fs::write(&store, b"this is not an sqlite database, just some bytes that are long enough....").unwrap();
    let mut s = open(&sh, &store);
    let st = s.open_report().stale.clone().unwrap();
    assert_eq!(st.reason, StaleReason::Unreadable);
    assert!(std::fs::read(&st.path).unwrap().starts_with(b"this is not"));
    s.set(0, 2, choice("Pass")).unwrap();
    drop(s);

    let store = d.path().join("foreign.db");
    let conn = rusqlite::Connection::open(&store).unwrap();
    conn.execute_batch("CREATE TABLE somebody_else (x)").unwrap();
    drop(conn);
    let s = open(&sh, &store);
    assert_eq!(s.open_report().stale.as_ref().unwrap().reason, StaleReason::Unreadable);
}

// ---------- review fixes ----------

/// N2: an Id column inferred from its values flips to Info when one row gets
/// a blank or duplicated id; rows must still be keyed by it.
#[test]
fn inferred_id_column_survives_one_bad_id() {
    let d = TempDir::new().unwrap();
    let store = d.path().join("s.db");
    let h = ["Case", "Scenario [info]", "Result [enum: Pass|Fail]"];
    // more than 6 distinct values, so the flipped column is Info, not a choice
    let ids = ["TC-1", "TC-2", "TC-3", "TC-4", "TC-5", "TC-6", "TC-7", "TC-8"];
    let rows_a: Vec<[&str; 3]> = ids.iter().zip(["a", "b", "c", "d", "e", "f", "g", "h"]).map(|(i, sc)| [*i, sc, ""]).collect();
    let refs_a: Vec<&[&str]> = rows_a.iter().map(|r| r.as_slice()).collect();
    let a = sheet(&h, &refs_a);
    assert_eq!(infer_schema(&a).columns[0].kind, ColumnKind::Id);
    let mut s = open(&a, &store);
    assert_eq!(s.open_report().id_column.as_deref(), Some("Case"));
    for r in 0..8 {
        s.set(r, 2, choice(if r % 2 == 0 { "Pass" } else { "Fail" })).unwrap();
    }
    drop(s);

    // TC-2 loses its id, TC-4 is duplicated, scenarios edited, rows re-sorted
    let b = sheet(
        &h,
        &[
            &["TC-5", "e2", ""],
            &["", "b2", ""],
            &["TC-3", "c2", ""],
            &["TC-1", "a2", ""],
            &["TC-1", "x", ""],
            &["TC-4", "d2", ""],
            &["TC-6", "f", ""],
            &["TC-7", "g", ""],
            &["TC-8", "h", ""],
        ],
    );
    let schema = infer_schema(&b);
    assert_eq!(schema.columns[0].kind, ColumnKind::Info, "precondition: inference flipped");
    let s = Session::open(b.clone(), schema, &store).unwrap();
    let r = s.open_report();
    assert_eq!(r.id_column.as_deref(), Some("Case"));
    assert_eq!(r.row_keys, RowKeyStrategy::Content);
    assert_eq!(s.row_key(0), Some("id:TC-5"));
    assert_eq!(s.value(0, 2).unwrap(), choice("Pass"));
    assert_eq!(s.value(2, 2).unwrap(), choice("Pass"));
    assert_eq!(s.value(5, 2).unwrap(), choice("Fail"));
    // TC-2 (now blank) and TC-1 (now duplicated) fall back per row: their edits are orphaned, not misapplied
    assert_eq!(s.value(1, 2).unwrap(), Value::Empty);
    assert_eq!(s.value(3, 2).unwrap(), Value::Empty);
    assert_eq!(s.value(4, 2).unwrap(), Value::Empty);
    let mut orphans: Vec<&str> = r.orphaned.iter().map(|o| o.row_key.as_str()).collect();
    orphans.sort();
    assert_eq!(orphans, ["id:TC-1", "id:TC-2"]);
    drop(s);

    // fixed again: everything is back
    let s = open(&a, &store);
    assert_eq!(s.open_report().resumed_edits, 8);
    assert!(s.open_report().orphaned.is_empty());
}

/// N2: a recorded column whose values are no longer mostly unique is not used.
#[test]
fn recorded_id_column_is_dropped_when_values_are_mostly_duplicates() {
    let d = TempDir::new().unwrap();
    let store = d.path().join("s.db");
    let h = ["Case", "Scenario [info]", "Result [enum: Pass|Fail]"];
    let a = sheet(&h, &[&["TC-1", "a", ""], &["TC-2", "b", ""], &["TC-3", "c", ""]]);
    drop(open(&a, &store));
    let b = sheet(&h, &[&["TC-1", "a", ""], &["TC-1", "b", ""], &["TC-1", "c", ""]]);
    let s = open(&b, &store);
    assert_eq!(s.open_report().id_column, None);
    assert!(s.row_key(0).unwrap().starts_with("h:"));
}

/// N2: a project suite's id_column always wins, whatever the inferred kind.
#[test]
fn forced_id_column_wins() {
    let d = TempDir::new().unwrap();
    let store = d.path().join("s.db");
    let h = ["ID", "Ref", "Result [enum: Pass|Fail]"];
    let a = sheet(&h, &[&["1", "R-9", ""], &["2", "R-8", ""]]);
    let opts = OpenOptions { id_column: Some("ref".into()) };
    let mut s = Session::open_with(a.clone(), infer_schema(&a), &store, &opts).unwrap();
    assert_eq!(s.open_report().id_column.as_deref(), Some("Ref"));
    assert_eq!(s.row_key(0), Some("id:R-9"));
    s.set(0, 2, choice("Fail")).unwrap();
    drop(s);
    // the ID column is renumbered; edits follow Ref
    let b = sheet(&h, &[&["1", "R-8", ""], &["2", "R-9", ""]]);
    let s = Session::open_with(b.clone(), infer_schema(&b), &store, &opts).unwrap();
    assert_eq!(s.value(1, 2).unwrap(), choice("Fail"));
    // and the store remembers Ref even when opened without options
    drop(s);
    let s = open(&b, &store);
    assert_eq!(s.open_report().id_column.as_deref(), Some("Ref"));
    assert_eq!(s.value(1, 2).unwrap(), choice("Fail"));
}

/// N6: only formula-like text is guarded; ordinary notes are left alone.
#[test]
fn formula_guard_has_no_false_positives_on_notes() {
    let d = TempDir::new().unwrap();
    let store = d.path().join("s.db");
    let cases = [
        ("- step 3 fails", "- step 3 fails"),
        ("-not working", "-not working"),
        ("+ also on mobile", "+ also on mobile"),
        ("--", "--"),
        ("-", "-"),
        ("-2", "'-2"),
        ("+(1)", "'+(1)"),
        ("-=A1", "'-=A1"),
        ("-cmd|' /C calc'!A0", "'-cmd|' /C calc'!A0"),
        ("=1", "'=1"),
        ("@x", "'@x"),
        ("\rx", "'\rx"),
    ];
    let rows: Vec<Vec<String>> = (0..cases.len()).map(|i| vec![format!("TC-{i}"), String::new()]).collect();
    let row_refs: Vec<Vec<&str>> = rows.iter().map(|r| r.iter().map(String::as_str).collect()).collect();
    let row_slices: Vec<&[&str]> = row_refs.iter().map(|r| r.as_slice()).collect();
    let sh = sheet(&["ID [id]", "Notes [text]"], &row_slices);
    let mut s = open(&sh, &store);
    for (i, (typed, _)) in cases.iter().enumerate() {
        s.set(i, 1, text(typed)).unwrap();
    }
    let out = d.path().join("out.csv");
    s.write_back(&out).unwrap();
    let raw = std::fs::read_to_string(&out).unwrap();
    let mut rd = csv::ReaderBuilder::new().from_reader(raw.as_bytes());
    let got: Vec<String> = rd.records().map(|r| r.unwrap()[1].to_string()).collect();
    let want: Vec<&str> = cases.iter().map(|c| c.1).collect();
    assert_eq!(got, want);
}

/// N11: every stale reason reads distinctly in errors and reports.
#[test]
fn stale_reasons_are_distinct_in_messages() {
    let reasons = [
        StaleReason::DifferentSource,
        StaleReason::DifferentSheet,
        StaleReason::SchemaVersion("9".into()),
        StaleReason::LegacyLayout,
        StaleReason::Unreadable,
    ];
    let msgs: std::collections::HashSet<String> = reasons
        .iter()
        .map(|r| Error::StoreIncompatible { path: "s.db".into(), reason: r.clone() }.to_string())
        .collect();
    assert_eq!(msgs.len(), reasons.len());
    assert!(msgs.iter().all(|m| m.contains("still incompatible") && !m.contains("in use")));
}

/// Schema merges enum options ignoring case; source cells and edits map to
/// the option's spelling, and an unedited source cell is written back as is.
#[test]
fn choices_match_options_ignoring_case() {
    let d = TempDir::new().unwrap();
    let store = d.path().join("s.db");
    let h = ["ID [id]", "Result [enum: Pass|Fail]", "Checks [checklist: Login|Logout]"];
    let sh = sheet(&h, &[&["TC-1", "PASS", "login; LOGOUT"], &["TC-2", "weird", ""], &["TC-3", "", ""]]);
    let mut s = open(&sh, &store);
    assert_eq!(s.value(0, 1).unwrap(), choice("Pass"));
    assert_eq!(s.value(0, 2).unwrap(), Value::Checks(vec!["Login".into(), "Logout".into()]));
    assert_eq!(s.value(1, 1).unwrap(), choice("weird"), "no match: raw text kept");
    s.set(2, 1, choice("fail")).unwrap();
    assert_eq!(s.value(2, 1).unwrap(), choice("Fail"), "stored in the option's spelling");
    s.set(2, 2, Value::Checks(vec!["LOGOUT".into(), "logout".into()])).unwrap();
    assert_eq!(s.value(2, 2).unwrap(), Value::Checks(vec!["Logout".into()]));
    // re-setting the source value read back from the cell is accepted
    let v = s.value(0, 1).unwrap();
    s.set(0, 1, v).unwrap();
    assert!(matches!(s.set(1, 1, choice("weird")), Err(Error::BadValue { .. })));
    let out = d.path().join("out.csv");
    s.write_back(&out).unwrap();
    let rows = read_csv(&out);
    assert_eq!((rows[0][1].as_str(), rows[1][1].as_str(), rows[2][1].as_str()), ("Pass", "weird", "Fail"));
    assert_eq!(rows[0][2], "login; LOGOUT", "unedited cell written as in the source");
    drop(s);
    let s = open(&sh, &store);
    assert_eq!(s.value(2, 1).unwrap(), choice("Fail"));
}

/// Inference tolerates up to 10% blank or duplicated ids; those rows fall
/// back to content keys, the rest keep `id:` keys.
#[test]
fn tolerant_id_inference_falls_back_per_row() {
    let d = TempDir::new().unwrap();
    let store = d.path().join("s.db");
    let h = ["Case", "Scenario [info]", "Result [enum: Pass|Fail]"];
    let mut ids: Vec<String> = (1..=20).map(|i| format!("TC-{i}")).collect();
    ids[4] = String::new(); // one blank
    ids[9] = "TC-3".into(); // one duplicate
    let rows: Vec<[String; 3]> = ids.iter().enumerate().map(|(i, id)| [id.clone(), format!("s{i}"), String::new()]).collect();
    let refs: Vec<Vec<&str>> = rows.iter().map(|r| r.iter().map(String::as_str).collect()).collect();
    let slices: Vec<&[&str]> = refs.iter().map(|r| r.as_slice()).collect();
    let a = sheet(&h, &slices);
    let schema = infer_schema(&a);
    assert_eq!(schema.columns[0].kind, ColumnKind::Id, "precondition: tolerant inference");
    let mut s = Session::open(a.clone(), schema, &store).unwrap();
    assert_eq!(s.open_report().row_keys, RowKeyStrategy::Content);
    assert_eq!(s.open_report().id_column.as_deref(), Some("Case"));
    assert_eq!(s.row_key(0), Some("id:TC-1"));
    for r in [2, 4, 9] {
        assert!(s.row_key(r).unwrap().starts_with("h:"), "row {r}: {:?}", s.row_key(r));
    }
    for r in 0..20 {
        s.set(r, 2, choice(if r % 2 == 0 { "Pass" } else { "Fail" })).unwrap();
    }
    drop(s);
    // reversed: every edit follows its row
    let rev: Vec<&[&str]> = slices.iter().rev().copied().collect();
    let b = sheet(&h, &rev);
    let s = open(&b, &store);
    assert!(s.open_report().orphaned.is_empty());
    for r in 0..20 {
        assert_eq!(s.value(19 - r, 2).unwrap(), choice(if r % 2 == 0 { "Pass" } else { "Fail" }));
    }
}
