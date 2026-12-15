//! quack-core: everything in Quack that is not pixels.
//!
//! Shells (the Rust overlay on Windows/Linux, the Swift overlay on macOS)
//! only draw the form for the current row and send edits back through
//! [`Session`]. This file is the public contract; the implementation lives
//! in the modules below.
//!
//! Quick sheet flow: [`load`] a file -> [`infer_schema`] -> [`Session::open`]
//! at [`Sheet::store_path`] -> check [`Session::open_report`] ->
//! [`Session::set`] / [`Session::undo`] -> [`Session::write_back`].
//!
//! Project flow: [`discover`] -> [`ProjectLocation::load`] -> [`Runs::create`]
//! -> [`Runs::open`] (a [`Session`] whose store is the run's `session.db`) ->
//! [`Runs::close`]. See `docs/product/projects.md`.

mod import;
mod project;
pub mod results;
pub mod create;
pub mod motion;
mod run;
mod schema;
mod session;
mod xlsx_write;

use std::ffi::OsString;
use std::path::{Path, PathBuf};

pub use import::{load, tabs, LoadOptions, Limits};
pub use schema::{infer_schema, parse_header_hint};
pub use project::{
    apply_overrides, command_argv, detect, discover, expand, Automation, BuildSource, ColumnOverride, Detection,
    Environment, LoadedProject, OverrideKind, Placeholders, Playwright, Project, ProjectLocation, Suite,
    WindowMatch, WriteBack, PROJECT_FILE,
};
pub use run::{build_from_git, data_dir, summarize, RunInfo, RunStatus, RunSummary, Runs};
pub use session::{
    OpenOptions, OpenReport, OrphanReason, OrphanedEdit, RowKeyStrategy, Session, StaleReason, StaleStore,
};
pub use xlsx_write::{
    backup_name, dated_copy_name, lock_file, write_back_xlsx, CellChange, SkipReason, SkippedCell, SourceStamp,
    XlsxOutput, XlsxWriteOptions, XlsxWriteReport,
};

/// A raw table as read from CSV/XLSX/XLS/ODS. All cells are text: formulas
/// are never evaluated (XLSX gives cached values only).
#[derive(Debug, Clone, PartialEq)]
pub struct Sheet {
    pub source: PathBuf,
    /// Worksheet name for spreadsheet files, `None` for CSV.
    pub sheet_name: Option<String>,
    /// Header cells exactly as written, hints included, e.g. `Result [enum: Pass|Fail]`.
    pub headers: Vec<String>,
    /// Data rows; every row has exactly `headers.len()` cells (padded with "").
    pub rows: Vec<Vec<String>>,
    /// 0-based row of the header in the source (worksheet row, or CSV record),
    /// after any title rows above it: "header found on row {header_row + 1}".
    /// Data row `i` is source row `header_row + 1 + i`.
    pub header_row: usize,
}

impl Sheet {
    /// Conventional session-store path for this sheet:
    /// `store_path_for(&self.source, self.sheet_name.as_deref())`.
    pub fn store_path(&self) -> PathBuf {
        store_path_for(&self.source, self.sheet_name.as_deref())
    }
}

/// Conventional session-store path, next to the source file and one per
/// worksheet: `plan.csv.quack.db` for `None`, `plan.xlsx.Sheet 2.quack.db`
/// for `Some("Sheet 2")`.
///
/// Pass the name of the worksheet that was actually loaded
/// ([`Sheet::sheet_name`]), not the user's `--sheet` argument, so the default
/// worksheet and the same worksheet named explicitly share one store.
///
/// The sheet name is made file-name safe: characters outside
/// `[alphanumeric _ - . space]` become `_` and it is cut to 48 characters; if
/// that changed it, `~<8 hex>` of a hash of the exact name is appended so two
/// different worksheets never map to one store. The source file name is used
/// as raw OS bytes (non-UTF-8 names are preserved).
pub fn store_path_for(source: &Path, sheet_name: Option<&str>) -> PathBuf {
    let mut name: OsString = source.file_name().map_or_else(|| "quack".into(), |n| n.to_os_string());
    if let Some(sheet) = sheet_name {
        name.push(".");
        name.push(results::safe_sheet_name(sheet));
    }
    name.push(".quack.db");
    source.with_file_name(name)
}

/// What kind of form field a column becomes on the overlay.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ColumnKind {
    /// Row identifier (e.g. `TC-103`); read-only, used for Playwright `@row:<id>` tags.
    Id,
    /// Read-only context shown on the overlay (scenario, steps, expected).
    Info,
    /// Single choice from a fixed list -> segmented buttons / dropdown.
    Enum { options: Vec<String> },
    /// Any subset of a fixed list -> checkboxes. Stored in the cell joined by "; ".
    Checklist { items: Vec<String> },
    /// Free text the tester writes (notes, actual result).
    Text,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Column {
    /// Position in `Sheet::headers`.
    pub index: usize,
    /// Header with any `[hint]` removed and trimmed, e.g. `Result`.
    pub name: String,
    pub kind: ColumnKind,
}

impl Column {
    /// Testers fill Enum, Checklist and Text columns; Id and Info are read-only.
    pub fn editable(&self) -> bool {
        matches!(self.kind, ColumnKind::Enum { .. } | ColumnKind::Checklist { .. } | ColumnKind::Text)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Schema {
    pub columns: Vec<Column>,
}

impl Schema {
    /// The first `Id` column, if any.
    pub fn id_column(&self) -> Option<&Column> {
        self.columns.iter().find(|c| c.kind == ColumnKind::Id)
    }
}

/// The value of one editable cell.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "t", content = "v", rename_all = "snake_case")]
pub enum Value {
    Empty,
    Choice(String),
    Checks(Vec<String>),
    Text(String),
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("unsupported file type: {0}")]
    Unsupported(String),
    #[error("file is too large: {0}")]
    TooLarge(String),
    #[error("no worksheet named {0:?}")]
    NoSuchSheet(String),
    #[error("the sheet has no header row")]
    Empty,
    #[error("row {row} or column {col} is out of range")]
    OutOfRange { row: usize, col: usize },
    #[error("column {0} is not editable")]
    ReadOnly(usize),
    #[error("value does not fit column {col}: {why}")]
    BadValue { col: usize, why: String },
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("csv: {0}")]
    Csv(#[from] csv::Error),
    #[error("spreadsheet: {0}")]
    Spreadsheet(String),
    /// The schema passed to [`Session::open`] does not describe the sheet
    /// (`columns[i].index == i` and one column per header are required).
    #[error("schema does not match the sheet: {0}")]
    SchemaMismatch(String),
    /// Another session (overlay window) already has this store open.
    #[error("session store {0:?} is in use by another Quack session")]
    Locked(PathBuf),
    /// The old store was set aside, but the store found at `path` on the
    /// second attempt is still not usable (someone recreated it meanwhile,
    /// or it cannot be opened as a Quack store at all).
    #[error("session store {path:?} is still incompatible after setting the old one aside: {reason}")]
    StoreIncompatible { path: PathBuf, reason: StaleReason },
    #[error("session store: {0}")]
    Store(#[from] rusqlite::Error),
    /// `.quack/project.toml` is invalid, or a placeholder cannot be expanded.
    #[error("project: {0}")]
    Project(String),
    /// A run does not exist, is closed, or its files are unusable.
    #[error("run: {0}")]
    Run(String),
    /// The sheet's file changed on disk since it was loaded (see
    /// [`SourceStamp`]); results are not written into it.
    #[error("{0:?} changed on disk since Quack opened it; open it again, then write the results")]
    SourceChanged(PathBuf),
    /// The sheet's file is open in Excel or another program (its lock file is
    /// next to it), or the OS refused to replace it.
    #[error("{0:?} is open in Excel or another program; close it there, or write a dated copy instead")]
    SourceLocked(PathBuf),
}

pub type Result<T> = std::result::Result<T, Error>;
