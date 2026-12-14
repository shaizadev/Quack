//! Rules for a sheet being tested that every shell shares (the egui overlay and
//! the macOS app): what a result cell means, which column holds results, where
//! results are written, and which row to visit next.
use std::path::{Path, PathBuf};

use crate::{ColumnKind, Schema, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Pass,
    Fail,
    Blocked,
    Skip,
    Empty,
    Other,
}

/// Map a result cell's text to a status (case-insensitive, prefix match).
/// Placeholders like `Not run` mean no result yet.
pub fn status_of(text: &str) -> Status {
    let t = text.trim().to_lowercase();
    if t.is_empty() {
        return Status::Empty;
    }
    match t.as_str() {
        "not run" | "not started" | "not tested" | "untested" | "to do" | "todo" | "pending" => Status::Empty,
        s if s.starts_with("pass") => Status::Pass,
        s if s.starts_with("fail") => Status::Fail,
        s if s.starts_with("block") => Status::Blocked,
        s if s.starts_with("skip") => Status::Skip,
        _ => Status::Other,
    }
}

/// Column index of the first Enum column whose name contains result/status.
pub fn result_column(schema: &Schema) -> Option<usize> {
    schema
        .columns
        .iter()
        .find(|c| {
            let n = c.name.to_lowercase();
            matches!(c.kind, ColumnKind::Enum { .. }) && (n.contains("result") || n.contains("status"))
        })
        .map(|c| c.index)
}

pub fn value_status(v: &Value) -> Status {
    match v {
        Value::Choice(s) | Value::Text(s) => status_of(s),
        _ => Status::Empty,
    }
}

/// File-name-safe sheet name, also used for the session store (`store_path_for`):
/// characters outside `[alphanumeric _ - . space]` (this covers the Windows-illegal
/// `< > : " / \ | ? *` and control characters) become `_`, the name is cut to
/// 48 characters, and if that changed it `~<8 hex>` of a hash of the exact
/// name is appended so two different worksheets never share a file.
pub fn safe_sheet_name(sheet: &str) -> String {
    let mut safe: String = sheet
        .chars()
        .take(48)
        .map(|c| if c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | ' ') { c } else { '_' })
        .collect();
    if safe != sheet || safe.is_empty() {
        let mut h: u32 = 0x811c9dc5;
        for b in sheet.bytes() {
            h = (h ^ u32::from(b)).wrapping_mul(0x01000193);
        }
        safe.push_str(&format!("~{h:08x}"));
    }
    safe
}

/// `<full file name>[.<sheet>].results.csv` next to the source. Built with
/// OsString so non-UTF-8 names survive; the sheet name is sanitised.
pub fn results_path(src: &Path, sheet: Option<&str>) -> PathBuf {
    let mut name = src.file_name().map(|s| s.to_os_string()).unwrap_or_else(|| "sheet".into());
    if let Some(sh) = sheet {
        name.push(".");
        name.push(safe_sheet_name(sh));
    }
    name.push(".results.csv");
    src.with_file_name(name)
}

/// Next row after `cur` among `untouched`, wrapping around.
pub fn next_untouched(untouched: &[usize], cur: usize) -> Option<usize> {
    untouched.iter().copied().find(|&r| r > cur).or_else(|| untouched.iter().copied().find(|&r| r != cur))
}

/// Banner text for a set-aside session: (what happened, what it means).
/// `file` is the name the old session was kept under.
pub fn stale_banner(reason: &crate::StaleReason, file: &str) -> (String, String) {
    use crate::StaleReason::*;
    match reason {
        DifferentSource => ("Set aside a session from another file".into(), format!("It belonged to a file with a different name. It is kept as {file}, and this sheet starts clean.")),
        DifferentSheet => ("Set aside a session from another worksheet".into(), format!("It is kept as {file}, and this worksheet starts clean.")),
        SchemaVersion(v) => ("Set aside a session this Quack can't read".into(), format!("It uses store version {v}. It is kept as {file}, and this sheet starts clean.")),
        LegacyLayout => ("Set aside a session from an older layout".into(), format!("The sheet changed shape since it was written. It is kept as {file}.")),
        Unreadable => ("Set aside a session that wouldn't open".into(), format!("It is kept as {file}, untouched, and this sheet starts clean.")),
    }
}

/// When the session keys rows by a different column than the suite's ID
/// column, say so: (keyed by, suite says). `None` when they agree or either is unknown.
pub fn id_column_mismatch(keyed_by: Option<&str>, schema_id: Option<&str>) -> Option<(String, String)> {
    match (keyed_by, schema_id) {
        (Some(k), Some(s)) if !k.eq_ignore_ascii_case(s) => Some((k.to_string(), s.to_string())),
        _ => None,
    }
}

/// What opening a sheet found that the tester should hear about, worded for a
/// banner. `warn` marks problems; resuming earlier edits is good news.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenNotice {
    pub head: String,
    pub body: String,
    pub warn: bool,
}

/// The one thing worth saying after [`crate::Session::open`], most serious first.
pub fn open_notice(session: &crate::Session) -> Option<OpenNotice> {
    let n = |head: String, body: String, warn| Some(OpenNotice { head, body, warn });
    let r = session.open_report();
    if let Some(st) = &r.stale {
        let f = st.path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let (head, body) = stale_banner(&st.reason, &f);
        return n(head, body, true);
    }
    if !r.orphaned.is_empty() {
        let c = r.orphaned.len();
        let head = if c == 1 { "1 edit has no row any more.".to_string() } else { format!("{c} edits have no row any more.") };
        return n(head, "Their results are kept, not moved.".into(), true);
    }
    if let Some((keyed, suite)) = id_column_mismatch(r.id_column.as_deref(), session.schema().id_column().map(|c| c.name.as_str())) {
        return n(
            format!("Rows are keyed by {keyed}, but the ID column is {suite}."),
            "This run's log was started with the other column. Results stay with the rows they were logged for.".into(),
            true,
        );
    }
    if r.row_keys == crate::RowKeyStrategy::Position {
        return n("No ID column.".into(), "Results follow row order, so don't re-sort this sheet.".into(), true);
    }
    if r.resumed_edits > 0 {
        let head = if r.resumed_edits == 1 { "Resumed 1 edit.".to_string() } else { format!("Resumed {} edits.", r.resumed_edits) };
        return n(head, "Picking up where you left off.".into(), false);
    }
    None
}

/// Each row's status for a sheet on disk, for progress shown outside a test
/// session (the sheet list, the editor). A sheet never tested has no store,
/// and none is made: every row is `Empty`. Fails with `Error::Locked` while a
/// card has the sheet open; the caller then has the live statuses.
pub fn sheet_statuses(path: &Path, sheet: Option<&str>) -> crate::Result<Vec<Status>> {
    let sh = crate::load(path, &crate::LoadOptions { sheet: sheet.map(String::from), ..Default::default() })?;
    let store = sh.store_path();
    let schema = crate::infer_schema(&sh);
    let rc = result_column(&schema);
    if !store.exists() || rc.is_none() {
        let rows = sh.rows.len();
        return Ok(match rc {
            Some(c) => sh.rows.iter().map(|r| r.get(c).map_or(Status::Empty, |v| status_of(v))).collect(),
            None => vec![Status::Empty; rows],
        });
    }
    let s = crate::Session::open(sh, schema, &store)?;
    let c = rc.unwrap_or_default();
    Ok((0..s.row_count()).map(|r| s.value(r, c).map(|v| value_status(&v)).unwrap_or(Status::Empty)).collect())
}

/// Progress for all rows in at most `max` bars: each bar's first row and
/// status. A bar over several rows is a fail if any failed, else empty until all are done.
pub fn bars(statuses: &[Status], max: usize) -> Vec<(usize, Status)> {
    let (n, m) = (statuses.len(), statuses.len().min(max.max(1)));
    (0..m)
        .map(|i| {
            let rows = &statuses[i * n / m..(i + 1) * n / m];
            let st = [Status::Fail, Status::Empty].into_iter().find(|s| rows.contains(s)).unwrap_or(rows[0]);
            (i * n / m, st)
        })
        .collect()
}

/// How many rows in a row passed, ending at `row`.
pub fn pass_streak(statuses: &[Status], row: usize) -> usize {
    statuses.iter().take(row + 1).rev().take_while(|s| **s == Status::Pass).count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bars_group_rows_when_there_are_too_many() {
        use Status::*;
        assert_eq!(bars(&[Pass, Empty], 40), [(0, Pass), (1, Empty)]);
        assert_eq!(bars(&[Pass, Pass, Pass, Fail, Pass, Empty], 3), [(0, Pass), (2, Fail), (4, Empty)]);
        assert_eq!(bars(&[Empty; 821], 40).len(), 40);
        assert!(bars(&[], 40).is_empty());
    }

    #[test]
    fn placeholders_are_not_results() {
        assert_eq!(["Not run", " TODO ", "Pending", "maybe"].map(status_of), [Status::Empty, Status::Empty, Status::Empty, Status::Other]);
    }

    #[test]
    fn pass_streak_counts_back_from_the_row() {
        use Status::*;
        let s = [Pass, Fail, Pass, Pass, Empty];
        assert_eq!([0, 1, 3, 4].map(|r| pass_streak(&s, r)), [1, 0, 2, 0]);
        assert_eq!(pass_streak(&[], 0), 0);
    }

    #[test]
    fn statuses_from_disk_without_making_a_store() {
        let d = tempfile::TempDir::new().unwrap();
        let p = d.path().join("plan.csv");
        std::fs::write(&p, "ID,Scenario,Result\nTC-1,a,Pass\nTC-2,b,\n").unwrap();
        assert_eq!(sheet_statuses(&p, None).unwrap(), vec![Status::Pass, Status::Empty]);
        assert!(!crate::store_path_for(&p, None).exists());
        // With a session that logged a Fail on row 2, that result counts.
        let sh = crate::load(&p, &crate::LoadOptions::default()).unwrap();
        let schema = crate::infer_schema(&sh);
        let store = sh.store_path();
        let mut s = crate::Session::open(sh, schema, &store).unwrap();
        s.set(1, 2, crate::Value::Choice("Fail".into())).unwrap();
        assert!(matches!(sheet_statuses(&p, None), Err(crate::Error::Locked(_))));
        drop(s);
        assert_eq!(sheet_statuses(&p, None).unwrap(), vec![Status::Pass, Status::Fail]);
    }
}
