//! Results written back into the tester's own Excel file (`quack_core::write_back_xlsx`).
//! Reads and writes the file: call `write_xlsx` from a background queue.
use quack_core::{SkipReason, SkippedCell, SourceStamp, XlsxOutput, XlsxWriteOptions, XlsxWriteReport};

use crate::{QuackError, Result, SheetSession, NO_WRITE_BACK, SOURCE_CHANGED};

/// Where the results of an `.xlsx` go.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum XlsxTarget {
    /// A new file next to the original, named with today's date. Never overwrites anything.
    DatedCopy,
    /// Into the original, after a backup copy of it.
    InPlace,
}

/// Why a result was not written, for grouping.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SkipKind {
    NotInList,
    Formula,
    MergedCell,
    TooLong,
    RowNotFound,
    ColumnNotFound,
}

/// A result that was left out of the file.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SkippedResult {
    pub kind: SkipKind,
    /// `D7`, when Quack found the cell.
    pub cell: Option<String>,
    /// The row's ID, or its first text.
    pub row: String,
    pub column: String,
    /// What Quack would have written.
    pub value: String,
    /// Heading for its kind (the same for every result of this kind, so they group), for example "Formula cells".
    pub group: String,
    /// One plain line about this result, for example `TC-12 Result: 'Pass' isn't in this column's dropdown (Passed, Failed)`.
    pub line: String,
}

/// What `write_xlsx` did.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct XlsxReport {
    /// The file with the results: the dated copy, or the original written in place.
    pub path: String,
    /// In place: the copy of the original made first.
    pub backup: Option<String>,
    /// How many cells were written.
    pub changed: u32,
    /// "3 cells changed.", or "Nothing to change: the file already has these results."
    pub headline: String,
    /// Skipped results, grouped by kind in a fixed order.
    pub skipped: Vec<SkippedResult>,
    /// The original is open in Excel (or LibreOffice): the copy has what is saved on disk, not what is on screen there.
    pub open_elsewhere: Option<String>,
    /// A sentence about `open_elsewhere`, ready to show.
    pub warning: Option<String>,
    /// Excel recalculates the workbook's formulas when it opens the file.
    pub recalc_on_open: bool,
}

fn who(s: &SkippedCell) -> String {
    match (s.row.trim().is_empty(), s.column.trim().is_empty()) {
        (true, _) => s.column.clone(),
        (false, true) => s.row.clone(),
        _ => format!("{} {}", s.row, s.column),
    }
}

fn line(s: &SkippedCell) -> String {
    let w = who(s);
    match &s.reason {
        SkipReason::NotInList { list } if list.is_empty() => format!("{w}: '{}' isn't in this column's dropdown", s.value),
        SkipReason::NotInList { list } => format!("{w}: '{}' isn't in this column's dropdown ({})", s.value, list.join(", ")),
        SkipReason::Formula => format!("{w}: the cell holds a formula, so Quack left it as it is"),
        SkipReason::MergedCell => format!("{w}: the cell is part of a merged range"),
        SkipReason::TooLong => format!("{w}: the text is longer than the 32,767 characters a cell holds"),
        SkipReason::RowNotFound => format!("{}: no row with this ID in the file now", s.row),
        SkipReason::ColumnNotFound => format!("{}: the file has no column called '{}' in its header row", s.row, s.column),
    }
}

fn kind_of(r: &SkipReason) -> (usize, SkipKind, &'static str) {
    match r {
        SkipReason::NotInList { .. } => (0, SkipKind::NotInList, "Not in the column's dropdown"),
        SkipReason::Formula => (1, SkipKind::Formula, "Formula cells"),
        SkipReason::MergedCell => (2, SkipKind::MergedCell, "Merged cells"),
        SkipReason::TooLong => (3, SkipKind::TooLong, "Too long for a cell"),
        SkipReason::RowNotFound => (4, SkipKind::RowNotFound, "Rows that aren't in the file"),
        SkipReason::ColumnNotFound => (5, SkipKind::ColumnNotFound, "Columns that aren't in the file"),
    }
}

fn report(r: XlsxWriteReport) -> XlsxReport {
    let path = |p: std::path::PathBuf| p.to_string_lossy().into_owned();
    let mut skipped: Vec<(usize, SkippedResult)> = r
        .skipped
        .iter()
        .map(|s| {
            let (rank, kind, group) = kind_of(&s.reason);
            (rank, SkippedResult { kind, cell: s.cell.clone(), row: s.row.clone(), column: s.column.clone(), value: s.value.clone(), group: group.into(), line: line(s) })
        })
        .collect();
    skipped.sort_by_key(|(rank, _)| *rank);
    let warning = r.open_elsewhere.as_ref().map(|lock| {
        let program = if lock.file_name().is_some_and(|n| n.to_string_lossy().starts_with("~$")) { "Excel" } else { "LibreOffice" };
        format!("The file is open in {program}; edits not saved there aren't in the copy.")
    });
    let changed = r.changed.len();
    let headline = match changed {
        0 => "Nothing to change: the file already has these results.".to_string(),
        1 => "1 cell changed.".to_string(),
        n => format!("{n} cells changed."),
    };
    XlsxReport {
        path: path(r.path),
        backup: r.backup.map(path),
        changed: changed as u32,
        headline,
        skipped: skipped.into_iter().map(|(_, s)| s).collect(),
        open_elsewhere: r.open_elsewhere.map(path),
        warning,
        recalc_on_open: r.recalc_on_open,
    }
}

#[uniffi::export]
impl SheetSession {
    /// Write all results into the `.xlsx` this sheet came from (the open worksheet only).
    /// Errors: `Unsupported` for .xls, .ods and CSV; `SourceChanged` when the file is not
    /// what Quack read; `SourceLocked` in place while Excel has it open.
    pub fn write_xlsx(&self, target: XlsxTarget) -> Result<XlsxReport> {
        let mut st = self.lock();
        if !st.source.extension().is_some_and(|e| e.eq_ignore_ascii_case("xlsx")) {
            return Err(QuackError::Unsupported { message: NO_WRITE_BACK.into() });
        }
        let Some(stamp) = st.stamp else { return Err(QuackError::SourceChanged { message: SOURCE_CHANGED.into() }) };
        let output = match target {
            XlsxTarget::DatedCopy => XlsxOutput::DatedCopy,
            XlsxTarget::InPlace => XlsxOutput::InPlace,
        };
        let r = quack_core::write_back_xlsx(&st.session, &stamp, &XlsxWriteOptions { output, date: None }).map_err(|e| match e {
            quack_core::Error::Unsupported(_) => QuackError::Unsupported { message: NO_WRITE_BACK.into() },
            e => e.into(),
        })?;
        // The original is now the file we wrote: it is the one later saves compare against.
        if r.backup.is_some() {
            st.stamp = SourceStamp::capture(&r.path).ok();
        }
        Ok(report(r))
    }
}
