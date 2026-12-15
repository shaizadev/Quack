//! UniFFI bridge from quack-core to the macOS app: a quick-sheet session, the
//! same one the egui overlay opens for a sheet outside a project. The rules
//! (statuses, result column, results file, banners) come from
//! `quack_core::results`, so both shells behave the same.
mod openproject;
mod xlsx;

use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

use quack_core::motion::Duck;
use quack_core::results::{self, Status};
use quack_core::{ColumnKind, LoadOptions, Session, SourceStamp, Value};

pub use openproject::*;
pub use xlsx::*;

uniffi::setup_scaffolding!();

#[derive(Debug, uniffi::Error)]
pub enum QuackError {
    /// Another Quack window already has this sheet open.
    Locked { message: String },
    /// The Excel file was changed by something else since Quack opened it.
    SourceChanged { message: String },
    /// The Excel file is open in Excel (or the system won't replace it).
    SourceLocked { message: String },
    /// Results can't be written into this kind of file.
    Unsupported { message: String },
    Failed { message: String },
}

pub(crate) const SOURCE_CHANGED: &str = "The file changed since Quack opened it. Reopen it to pick up the changes, then save again.";
pub(crate) const SOURCE_LOCKED: &str = "Close the file in Excel, then try again.";
pub(crate) const NO_WRITE_BACK: &str = "Save as .xlsx or CSV to write results back.";

impl std::fmt::Display for QuackError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Locked { message }
            | Self::SourceChanged { message }
            | Self::SourceLocked { message }
            | Self::Unsupported { message }
            | Self::Failed { message } => f.write_str(message),
        }
    }
}

impl std::error::Error for QuackError {}

impl From<quack_core::Error> for QuackError {
    fn from(e: quack_core::Error) -> Self {
        match e {
            quack_core::Error::Locked(_) => Self::Locked { message: e.to_string() },
            quack_core::Error::SourceChanged(_) => Self::SourceChanged { message: SOURCE_CHANGED.into() },
            quack_core::Error::SourceLocked(_) => Self::SourceLocked { message: SOURCE_LOCKED.into() },
            quack_core::Error::Unsupported(_) => Self::Unsupported { message: e.to_string() },
            e => Self::Failed { message: e.to_string() },
        }
    }
}

pub(crate) type Result<T> = std::result::Result<T, QuackError>;

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum FieldKind {
    Id,
    Info,
    Choice { options: Vec<String> },
    Checklist { items: Vec<String> },
    Text,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Field {
    pub index: u32,
    pub name: String,
    pub kind: FieldKind,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum FieldValue {
    Empty,
    Choice { value: String },
    Checks { items: Vec<String> },
    Text { value: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum RowStatus {
    Pass,
    Fail,
    Blocked,
    Skip,
    Empty,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Notice {
    pub head: String,
    pub body: String,
    pub warn: bool,
}

impl From<Value> for FieldValue {
    fn from(v: Value) -> Self {
        match v {
            Value::Empty => Self::Empty,
            Value::Choice(value) => Self::Choice { value },
            Value::Checks(items) => Self::Checks { items },
            Value::Text(value) => Self::Text { value },
        }
    }
}

impl From<FieldValue> for Value {
    fn from(v: FieldValue) -> Self {
        match v {
            FieldValue::Empty => Self::Empty,
            FieldValue::Choice { value } => Self::Choice(value),
            FieldValue::Checks { items } => Self::Checks(items),
            FieldValue::Text { value } => Self::Text(value),
        }
    }
}

impl From<Status> for RowStatus {
    fn from(s: Status) -> Self {
        match s {
            Status::Pass => Self::Pass,
            Status::Fail => Self::Fail,
            Status::Blocked => Self::Blocked,
            Status::Skip => Self::Skip,
            Status::Empty => Self::Empty,
            Status::Other => Self::Other,
        }
    }
}

/// A column of a sheet made in the app.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct NewColumn {
    pub name: String,
    pub kind: FieldKind,
}

impl From<FieldKind> for ColumnKind {
    fn from(k: FieldKind) -> Self {
        match k {
            FieldKind::Id => Self::Id,
            FieldKind::Info => Self::Info,
            FieldKind::Choice { options } => Self::Enum { options },
            FieldKind::Checklist { items } => Self::Checklist { items },
            FieldKind::Text => Self::Text,
        }
    }
}

/// Write a new test sheet (CSV with column hints) to `path`. Empty IDs get `TC-<n>`.
#[uniffi::export]
pub fn create_sheet(path: String, columns: Vec<NewColumn>, rows: Vec<Vec<String>>) -> Result<()> {
    let cols: Vec<quack_core::create::NewColumn> = columns.into_iter().map(|c| quack_core::create::NewColumn { name: c.name, kind: c.kind.into() }).collect();
    Ok(quack_core::create::create_sheet(std::path::Path::new(&path), &cols, &rows)?)
}

/// Each row's result for a sheet on disk (sheet list, editor). Locked while
/// the card has it open: use the open session's statuses then.
#[uniffi::export]
pub fn sheet_statuses(path: String, sheet: Option<String>) -> Result<Vec<RowStatus>> {
    Ok(results::sheet_statuses(std::path::Path::new(&path), sheet.as_deref())?.into_iter().map(RowStatus::from).collect())
}

/// A whole sheet for the editor: its columns and cells as written.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Table {
    pub columns: Vec<NewColumn>,
    pub rows: Vec<Vec<String>>,
    /// The worksheet this is, and all the workbook has; none for a CSV.
    pub tab: Option<String>,
    pub tabs: Vec<String>,
}

/// Read a sheet for editing (`sheet` picks a worksheet of a workbook).
#[uniffi::export]
pub fn read_table(path: String, sheet: Option<String>) -> Result<Table> {
    let path = std::path::Path::new(&path);
    let (cols, rows, tab) = quack_core::create::read_table(path, sheet.as_deref())?;
    let columns = cols
        .into_iter()
        .map(|c| NewColumn {
            name: c.name,
            kind: match c.kind {
                ColumnKind::Id => FieldKind::Id,
                ColumnKind::Info => FieldKind::Info,
                ColumnKind::Enum { options } => FieldKind::Choice { options },
                ColumnKind::Checklist { items } => FieldKind::Checklist { items },
                ColumnKind::Text => FieldKind::Text,
            },
        })
        .collect();
    Ok(Table { columns, rows, tab, tabs: quack_core::tabs(path)? })
}

/// Add a test case at the end of the CSV at `path`; values line up with its columns.
#[uniffi::export]
pub fn append_test_case(path: String, values: Vec<String>) -> Result<()> {
    Ok(quack_core::create::append_row(std::path::Path::new(&path), &values)?)
}

/// One shape of the duck: `points` is x, y, x, y... Colours are 0xRRGGBBAA, 0 for none.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct DuckShape {
    pub points: Vec<f32>,
    pub closed: bool,
    pub fill: u32,
    pub stroke: u32,
    pub width: f32,
}

/// The duck as it looks now, and in how many seconds to ask again (`None`: it stays like this).
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct DuckFrame {
    pub shapes: Vec<DuckShape>,
    pub next: Option<f64>,
}

/// One animated duck (`quack_core::motion::Duck`). `now` is any clock in seconds that only goes forward.
#[derive(uniffi::Object)]
pub struct DuckMotion {
    duck: Mutex<Duck>,
}

#[uniffi::export]
impl DuckMotion {
    /// `docked`: peeking in from the screen edge instead of standing in a box.
    #[uniffi::constructor]
    pub fn new(mood: String, docked: bool, now: f64) -> Arc<Self> {
        Arc::new(Self { duck: Mutex::new(if docked { Duck::docked(&mood, now) } else { Duck::new(&mood, now) }) })
    }

    /// The docked duck was just put at the screen edge.
    pub fn enter(&self, now: f64) {
        self.lock().enter(now);
    }

    pub fn hover(&self, on: bool, now: f64) {
        self.lock().hover(on, now);
    }

    /// Set the mood and draw it in a `w` x `h` box, y down.
    pub fn frame(&self, mood: String, now: f64, w: f32, h: f32, left: bool, still: bool) -> DuckFrame {
        let mut d = self.lock();
        d.set_mood(&mood, now);
        let f = d.frame(now, w, h, left, still);
        let shape = |s: quack_core::motion::Shape| DuckShape { points: s.points.into_flattened(), closed: s.closed, fill: s.fill, stroke: s.stroke, width: s.width };
        DuckFrame { shapes: f.shapes.into_iter().map(shape).collect(), next: f.next }
    }
}

impl DuckMotion {
    fn lock(&self) -> MutexGuard<'_, Duck> {
        self.duck.lock().unwrap_or_else(|e| e.into_inner())
    }
}

pub(crate) struct State {
    pub(crate) session: Session,
    pub(crate) source: PathBuf,
    result_col: Option<usize>,
    /// The file as it was when Quack read it (`.xlsx` only), so write-back can tell it changed.
    pub(crate) stamp: Option<SourceStamp>,
}

/// One open sheet. Calls are serialised; the app calls from the main thread.
#[derive(uniffi::Object)]
pub struct SheetSession {
    state: Mutex<State>,
}

fn idx(n: u32) -> usize {
    n as usize
}

#[uniffi::export]
impl SheetSession {
    /// Open a CSV, XLSX, XLS or ODS sheet (`sheet` picks a worksheet) and its session log.
    #[uniffi::constructor]
    pub fn open(path: String, sheet: Option<String>) -> Result<Arc<Self>> {
        let source = PathBuf::from(path);
        let is_xlsx = source.extension().is_some_and(|e| e.eq_ignore_ascii_case("xlsx"));
        // Right before reading it: write-back refuses a file that no longer matches.
        let stamp = if is_xlsx { SourceStamp::capture(&source).ok() } else { None };
        let sh = quack_core::load(&source, &LoadOptions { sheet, ..Default::default() })?;
        let schema = quack_core::infer_schema(&sh);
        let store = sh.store_path();
        let session = Session::open(sh, schema, &store)?;
        let result_col = results::result_column(session.schema());
        Ok(Arc::new(Self { state: Mutex::new(State { session, source, result_col, stamp }) }))
    }

    /// Where the sheet is on disk.
    pub fn path(&self) -> String {
        self.lock().source.to_string_lossy().into_owned()
    }

    pub fn file_name(&self) -> String {
        self.lock().source.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
    }

    /// The worksheet that is open; `None` for a CSV.
    pub fn tab(&self) -> Option<String> {
        self.lock().session.sheet().sheet_name.clone()
    }

    pub fn row_count(&self) -> u32 {
        self.lock().session.row_count() as u32
    }

    pub fn fields(&self) -> Vec<Field> {
        let st = self.lock();
        st.session
            .schema()
            .columns
            .iter()
            .map(|c| Field {
                index: c.index as u32,
                name: c.name.clone(),
                kind: match &c.kind {
                    ColumnKind::Id => FieldKind::Id,
                    ColumnKind::Info => FieldKind::Info,
                    ColumnKind::Enum { options } => FieldKind::Choice { options: options.clone() },
                    ColumnKind::Checklist { items } => FieldKind::Checklist { items: items.clone() },
                    ColumnKind::Text => FieldKind::Text,
                },
            })
            .collect()
    }

    /// The column the number keys set (Result or Status).
    pub fn result_column(&self) -> Option<u32> {
        self.lock().result_col.map(|c| c as u32)
    }

    /// The cell as the sheet shows it, with any logged edit applied.
    pub fn cell_text(&self, row: u32, col: u32) -> String {
        self.lock().session.cell_text(idx(row), idx(col)).unwrap_or_default()
    }

    pub fn value(&self, row: u32, col: u32) -> Result<FieldValue> {
        Ok(self.lock().session.value(idx(row), idx(col))?.into())
    }

    /// Log an edit. Logging the value the cell already has is a no-op.
    pub fn set(&self, row: u32, col: u32, value: FieldValue) -> Result<()> {
        let mut st = self.lock();
        let v: Value = value.into();
        if st.session.value(idx(row), idx(col)).is_ok_and(|cur| cur == v) {
            return Ok(());
        }
        Ok(st.session.set(idx(row), idx(col), v)?)
    }

    /// Undo the last logged edit; returns the row it was on.
    pub fn undo(&self) -> Result<Option<u32>> {
        Ok(self.lock().session.undo()?.map(|(r, _)| r as u32))
    }

    pub fn statuses(&self) -> Vec<RowStatus> {
        let st = self.lock();
        (0..st.session.row_count())
            .map(|r| match st.result_col {
                Some(c) => st.session.value(r, c).map(|v| results::value_status(&v)).unwrap_or(Status::Empty).into(),
                None => RowStatus::Empty,
            })
            .collect()
    }

    /// The next row with no result or edit after `current`, wrapping around.
    pub fn next_untouched(&self, current: u32) -> Option<u32> {
        results::next_untouched(&self.lock().session.untouched_rows(), idx(current)).map(|r| r as u32)
    }

    /// Write the sheet with all results next to the source; returns the file name.
    pub fn write_results(&self) -> Result<String> {
        let st = self.lock();
        let out = results::results_path(&st.source, st.session.sheet().sheet_name.as_deref());
        st.session.write_back(&out)?;
        Ok(out.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default())
    }

    /// What opening the sheet found that the tester should hear about.
    pub fn open_notice(&self) -> Option<Notice> {
        results::open_notice(&self.lock().session).map(|n| Notice { head: n.head, body: n.body, warn: n.warn })
    }
}

impl SheetSession {
    pub(crate) fn lock(&self) -> MutexGuard<'_, State> {
        // A panic mid-call leaves the session as SQLite left it; keep serving.
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quick_sheet_round_trip() {
        let d = tempfile::TempDir::new().unwrap();
        let src = d.path().join("plan.csv");
        std::fs::write(&src, "ID,Scenario,Result,Notes\nTC-1,login,,\nTC-2,logout,,\n").unwrap();
        let s = SheetSession::open(src.to_string_lossy().into_owned(), None).unwrap();
        assert_eq!((s.file_name().as_str(), s.row_count()), ("plan.csv", 2));
        let rc = s.result_column().unwrap();
        assert!(matches!(&s.fields()[rc as usize].kind, FieldKind::Choice { options } if options[0] == "Pass"));
        s.set(1, rc, FieldValue::Choice { value: "Fail".into() }).unwrap();
        assert_eq!(s.statuses(), vec![RowStatus::Empty, RowStatus::Fail]);
        assert_eq!(s.next_untouched(1), Some(0));
        assert_eq!(s.write_results().unwrap(), "plan.csv.results.csv");
        assert!(std::fs::read_to_string(d.path().join("plan.csv.results.csv")).unwrap().contains("Fail"));
        assert_eq!(s.undo().unwrap(), Some(1));
        assert_eq!(s.statuses(), vec![RowStatus::Empty, RowStatus::Empty]);
        // A second window on the same sheet is refused, not corrupted.
        assert!(matches!(SheetSession::open(src.to_string_lossy().into_owned(), None), Err(QuackError::Locked { .. })));
    }

    #[test]
    fn create_then_add_a_case() {
        let d = tempfile::TempDir::new().unwrap();
        let p = d.path().join("new.csv").to_string_lossy().into_owned();
        let cols = vec![
            NewColumn { name: "ID".into(), kind: FieldKind::Id },
            NewColumn { name: "Scenario".into(), kind: FieldKind::Info },
            NewColumn { name: "Result".into(), kind: FieldKind::Choice { options: vec!["Pass".into(), "Fail".into()] } },
        ];
        create_sheet(p.clone(), cols, vec![vec!["".into(), "Log in".into()]]).unwrap();
        append_test_case(p.clone(), vec!["".into(), "Log out".into()]).unwrap();
        let s = SheetSession::open(p, None).unwrap();
        assert_eq!(s.row_count(), 2);
        assert_eq!((s.cell_text(1, 0), s.cell_text(1, 1)), ("TC-2".to_string(), "Log out".to_string()));
        assert!(matches!(&s.fields()[2].kind, FieldKind::Choice { .. }));
    }

    fn workbook(path: &std::path::Path) {
        let mut wb = rust_xlsxwriter::Workbook::new();
        let ws = wb.add_worksheet().set_name("Plan").unwrap();
        for (c, h) in ["ID", "Scenario", "Steps", "Expected", "Result", "Notes"].iter().enumerate() {
            ws.write_string(0, c as u16, *h).unwrap();
        }
        for (r, (id, what)) in [("TC-1", "Pay by card"), ("TC-2", "Pay with PayPal")].iter().enumerate() {
            ws.write_string(r as u32 + 1, 0, *id).unwrap();
            ws.write_string(r as u32 + 1, 1, *what).unwrap();
            ws.write_string(r as u32 + 1, 2, "Open checkout").unwrap();
            ws.write_string(r as u32 + 1, 3, "Order placed").unwrap();
        }
        wb.save(path).unwrap();
    }

    fn open_xlsx(dir: &std::path::Path) -> (Arc<SheetSession>, PathBuf) {
        let p = dir.join("plan.xlsx");
        workbook(&p);
        (SheetSession::open(p.to_string_lossy().into_owned(), None).unwrap(), p)
    }

    fn fail_first(s: &SheetSession) {
        let rc = s.result_column().unwrap();
        s.set(0, rc, FieldValue::Choice { value: "Fail".into() }).unwrap();
        let notes = s.fields().iter().find(|f| f.name == "Notes").unwrap().index;
        s.set(0, notes, FieldValue::Text { value: "Card is declined".into() }).unwrap();
    }

    #[test]
    fn excel_copy_then_in_place_with_a_backup() {
        let d = tempfile::TempDir::new().unwrap();
        let (s, p) = open_xlsx(d.path());
        fail_first(&s);
        let r = s.write_xlsx(XlsxTarget::DatedCopy).unwrap();
        assert_eq!((r.changed, r.skipped.len(), r.backup.clone(), r.open_elsewhere.clone()), (2, 0, None, None));
        assert!(r.path.contains("Quack 20") && std::path::Path::new(&r.path).exists());
        let original = std::fs::read(&p).unwrap();
        let r = s.write_xlsx(XlsxTarget::InPlace).unwrap();
        assert_eq!(r.path, p.to_string_lossy());
        let backup = r.backup.unwrap();
        assert_eq!(std::fs::read(&backup).unwrap(), original);
        assert_ne!(std::fs::read(&p).unwrap(), original);
        // Saving again after our own write is not mistaken for someone else's change.
        s.set(1, s.result_column().unwrap(), FieldValue::Choice { value: "Pass".into() }).unwrap();
        // Only what differs from the file is written now: the new Pass.
        assert_eq!(s.write_xlsx(XlsxTarget::InPlace).unwrap().changed, 1);
    }

    #[test]
    fn excel_errors_are_distinct_and_worded_for_people() {
        let d = tempfile::TempDir::new().unwrap();
        let (s, p) = open_xlsx(d.path());
        fail_first(&s);
        std::fs::write(d.path().join("~$plan.xlsx"), b"x").unwrap();
        match s.write_xlsx(XlsxTarget::InPlace) {
            Err(QuackError::SourceLocked { message }) => assert_eq!(message, "Close the file in Excel, then try again."),
            other => panic!("{other:?}"),
        }
        // A copy is still fine, and says the file is open elsewhere.
        assert!(s.write_xlsx(XlsxTarget::DatedCopy).unwrap().open_elsewhere.is_some());
        std::fs::remove_file(d.path().join("~$plan.xlsx")).unwrap();
        let mut bytes = std::fs::read(&p).unwrap();
        bytes.push(0);
        std::fs::write(&p, bytes).unwrap();
        match s.write_xlsx(XlsxTarget::DatedCopy) {
            Err(QuackError::SourceChanged { message }) => {
                assert_eq!(message, "The file changed since Quack opened it. Reopen it to pick up the changes, then save again.")
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn csv_cannot_be_written_as_excel() {
        let d = tempfile::TempDir::new().unwrap();
        let src = d.path().join("plan.csv");
        std::fs::write(&src, "ID,Result\nTC-1,\n").unwrap();
        let s = SheetSession::open(src.to_string_lossy().into_owned(), None).unwrap();
        assert!(matches!(s.write_xlsx(XlsxTarget::DatedCopy), Err(QuackError::Unsupported { message }) if message == "Save as .xlsx or CSV to write results back."));
    }

    #[test]
    fn a_bug_draft_comes_from_the_row() {
        let d = tempfile::TempDir::new().unwrap();
        let (s, _) = open_xlsx(d.path());
        fail_first(&s);
        let b = s.bug_draft(0);
        assert_eq!((b.row_id.as_str(), b.scenario.as_str(), b.steps.as_str()), ("TC-1", "Pay by card", "Open checkout"));
        assert_eq!((b.expected.as_str(), b.actual.as_str(), b.result.as_str()), ("Order placed", "Card is declined", "Fail"));
        assert_eq!((b.sheet.as_str(), b.tab.as_str()), ("plan.xlsx", "Plan"));
    }
}
