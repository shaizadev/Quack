//! Saving results into the tester's own Excel file: what to offer, the write on a
//! background thread, and the report in Quack's words. The wording is plain
//! functions (tested); the dialog is a window of its own so the small card
//! stays small.
use std::path::{Path, PathBuf};

use eframe::egui::{self, CornerRadius, Frame, Margin, RichText, Ui, ViewportBuilder, ViewportCommand, ViewportId};
use quack_core::{write_back_xlsx, ColumnKind, Session, SkipReason, SkippedCell, SourceStamp, XlsxOutput, XlsxWriteOptions, XlsxWriteReport};

use crate::app::QuackApp;
use crate::bg::{Job, Poll};
use crate::{theme, widgets};

/// What Save results does for a sheet, by its file type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// Written into the workbook: a copy or the original.
    Xlsx,
    /// A results CSV next to the sheet.
    Csv,
    /// `.xls` and `.ods`: only a results CSV.
    CsvCopyOnly,
}

pub fn target_of(path: &Path) -> Target {
    match path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).as_deref() {
        Some("xlsx") => Target::Xlsx,
        Some("xls" | "ods") => Target::CsvCopyOnly,
        _ => Target::Csv,
    }
}

/// The note for `.xls` and `.ods` sheets.
pub const NOT_WRITABLE: &str = "Save as .xlsx or CSV to write results back.";

/// A copy of the session's values that can move to another thread (a `Session`
/// holds a database connection that must stay with the UI). Edits are replayed
/// onto a fresh session over the same rows, so keys and values match the original.
pub struct Snapshot {
    session: Session,
    _dir: tempfile::TempDir,
}

pub fn snapshot(src: &Session) -> quack_core::Result<Snapshot> {
    let dir = tempfile::Builder::new().prefix("quack-save-").tempdir()?;
    let mut s = Session::open(src.sheet().clone(), src.schema().clone(), &dir.path().join("snapshot.quack.db"))?;
    for r in 0..src.row_count() {
        for c in &src.schema().columns {
            if matches!(c.kind, ColumnKind::Id | ColumnKind::Info) {
                continue;
            }
            let v = src.value(r, c.index)?;
            if s.value(r, c.index)? != v {
                s.set(r, c.index, v)?;
            }
        }
    }
    Ok(Snapshot { session: s, _dir: dir })
}

/// A finished write.
pub struct Written {
    pub report: XlsxWriteReport,
    /// In place: the file as it is now, so the next save does not call it changed.
    pub new_stamp: Option<SourceStamp>,
}

/// The slow part: runs off the UI thread.
pub fn write(snap: Snapshot, loaded: SourceStamp, output: XlsxOutput) -> Result<Written, Failure> {
    let report = write_back_xlsx(&snap.session, &loaded, &XlsxWriteOptions { output, date: None }).map_err(|e| failure_of(&e))?;
    let new_stamp = if output == XlsxOutput::InPlace && report.backup.is_some() { SourceStamp::capture(&report.path).ok() } else { None };
    Ok(Written { report, new_stamp })
}

/// A write that did not happen, in words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub head: String,
    pub body: String,
    /// Reopening the file fixes it (it changed since Quack opened it).
    pub reopen: bool,
}

pub fn failure_of(e: &quack_core::Error) -> Failure {
    use quack_core::Error as E;
    let (head, body, reopen) = match e {
        E::SourceChanged(_) => ("Couldn't save the results.", "The file changed since Quack opened it. Reopen it to pick up the changes, then save again.".to_string(), true),
        E::SourceLocked(_) => ("Couldn't save the results.", "Close the file in Excel, then try again.".to_string(), false),
        E::Unsupported(_) => ("Couldn't save the results.", NOT_WRITABLE.to_string(), false),
        e => ("Couldn't save the results.", e.to_string(), false),
    };
    Failure { head: head.into(), body, reopen }
}

/// Skipped cells of one kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkipGroup {
    pub title: &'static str,
    pub lines: Vec<String>,
}

fn who(s: &SkippedCell) -> String {
    match (s.row.trim().is_empty(), s.column.trim().is_empty()) {
        (true, _) => s.column.clone(),
        (false, true) => s.row.clone(),
        _ => format!("{} {}", s.row, s.column),
    }
}

/// One line per skipped cell, e.g. `TC-12 Result: 'Pass' isn't in this column's dropdown (Passed, Failed, Blocked)`.
pub fn skip_line(s: &SkippedCell) -> String {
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

fn group_of(r: &SkipReason) -> (usize, &'static str) {
    match r {
        SkipReason::NotInList { .. } => (0, "Not in the column's dropdown"),
        SkipReason::Formula => (1, "Formula cells"),
        SkipReason::MergedCell => (2, "Merged cells"),
        SkipReason::TooLong => (3, "Too long for a cell"),
        SkipReason::RowNotFound => (4, "Rows that aren't in the file"),
        SkipReason::ColumnNotFound => (5, "Columns that aren't in the file"),
    }
}

/// Skipped cells grouped by why, in a fixed order, in the order they were found within a group.
pub fn skip_groups(skipped: &[SkippedCell]) -> Vec<SkipGroup> {
    let mut groups: Vec<(usize, SkipGroup)> = vec![];
    for s in skipped {
        let (rank, title) = group_of(&s.reason);
        match groups.iter_mut().find(|(r, _)| *r == rank) {
            Some((_, g)) => g.lines.push(skip_line(s)),
            None => groups.push((rank, SkipGroup { title, lines: vec![skip_line(s)] })),
        }
    }
    groups.sort_by_key(|(r, _)| *r);
    groups.into_iter().map(|(_, g)| g).collect()
}

/// The report, ready to draw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReportView {
    pub path: PathBuf,
    pub backup: Option<PathBuf>,
    pub in_place: bool,
    pub changed: usize,
    pub groups: Vec<SkipGroup>,
    /// Warnings worth reading before trusting the file.
    pub warnings: Vec<String>,
}

impl ReportView {
    pub fn skipped(&self) -> usize {
        self.groups.iter().map(|g| g.lines.len()).sum()
    }

    pub fn headline(&self) -> String {
        match (self.changed, self.in_place) {
            (0, _) => "Nothing to change: the file already has these results.".into(),
            (1, _) => "1 cell changed.".into(),
            (n, _) => format!("{n} cells changed."),
        }
    }
}

pub fn report_view(r: &XlsxWriteReport, output: XlsxOutput) -> ReportView {
    let mut warnings = vec![];
    if let Some(lock) = &r.open_elsewhere {
        let program = if lock.file_name().is_some_and(|n| n.to_string_lossy().starts_with("~$")) { "Excel" } else { "LibreOffice" };
        warnings.push(format!("The file is open in {program}; edits not saved there aren't in the copy."));
    }
    ReportView {
        path: std::path::absolute(&r.path).unwrap_or_else(|_| r.path.clone()),
        backup: r.backup.clone(),
        in_place: output == XlsxOutput::InPlace,
        changed: r.changed.len(),
        groups: skip_groups(&r.skipped),
        warnings,
    }
}

pub enum Stage {
    Choose,
    /// Asked once before touching the original.
    ConfirmInPlace,
    Working(Job<Result<Written, Failure>>, XlsxOutput),
    Done(ReportView),
    Failed(Failure),
}

pub struct SaveDialog {
    pub stage: Stage,
    pub file: String,
    pub source: PathBuf,
}

impl SaveDialog {
    pub fn new(source: &Path) -> Self {
        Self { stage: Stage::Choose, file: source.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(), source: source.to_path_buf() }
    }
}

/// Open the file's folder with the file selected.
pub fn show_in_folder(path: &Path) {
    #[cfg(windows)]
    let cmd = std::process::Command::new("explorer").arg(format!("/select,{}", path.display())).spawn();
    #[cfg(target_os = "macos")]
    let cmd = std::process::Command::new("open").arg("-R").arg(path).spawn();
    #[cfg(not(any(windows, target_os = "macos")))]
    let cmd = std::process::Command::new("xdg-open").arg(path.parent().unwrap_or(Path::new("."))).spawn();
    let _ = cmd;
}

fn file_name(p: &Path) -> String {
    p.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

impl QuackApp {
    /// Begin the write: the snapshot is taken here, the file work happens on a thread.
    pub(crate) fn start_write(&mut self, ctx: &egui::Context, output: XlsxOutput) {
        let Some(l) = &self.loaded else { return };
        let Some(stamp) = l.stamp else {
            self.save_dialog = Some(SaveDialog { stage: Stage::Failed(Failure { head: "Couldn't save the results.".into(), body: "Quack couldn't read the file when it opened it. Reopen it, then save again.".into(), reopen: true }), file: l.file_name.clone(), source: l.source.clone() });
            return;
        };
        let stage = match snapshot(&l.session) {
            Ok(snap) => Stage::Working(Job::spawn(ctx, move || write(snap, stamp, output)), output),
            Err(e) => Stage::Failed(failure_of(&e)),
        };
        if let Some(d) = &mut self.save_dialog {
            d.stage = stage;
        }
    }

    /// The Save results window, when there is one. Call once per frame from the root's `ui`.
    pub(crate) fn save_dialog_window(&mut self, ctx: &egui::Context) {
        if self.save_dialog.is_none() {
            return;
        }
        let builder = ViewportBuilder::default().with_title("Save results").with_icon(crate::window_icon()).with_inner_size([480.0, 420.0]).with_min_inner_size([380.0, 260.0]).with_always_on_top();
        ctx.show_viewport_immediate(ViewportId::from_hash_of("quack-save-results"), builder, |ui, _| {
            let vctx = ui.ctx().clone();
            if vctx.input(|i| i.viewport().close_requested()) {
                if matches!(self.save_dialog.as_ref().map(|d| &d.stage), Some(Stage::Working(..))) {
                    vctx.send_viewport_cmd(ViewportCommand::CancelClose);
                } else {
                    self.save_dialog = None;
                    return;
                }
            }
            egui::CentralPanel::default().frame(Frame::new().fill(theme::CARD).inner_margin(Margin::same(20))).show(ui, |ui| self.save_dialog_ui(ui));
        });
    }

    pub(crate) fn save_dialog_ui(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let Some(d) = &mut self.save_dialog else { return };
        ui.spacing_mut().item_spacing.y = 10.0;
        ui.label(RichText::new("Save results").font(theme::display(22.0)));
        widgets::muted(ui, &d.file);
        let (mut go, mut close, mut back, mut reopen, mut folder) = (None, false, false, false, None);
        let mut finished = None;
        match &mut d.stage {
            Stage::Choose => {
                widgets::muted(ui, "Your results and notes go into this workbook's cells. Nothing else in it changes.");
                if widgets::choice_card(ui, "Save to a copy of the Excel file", "A new file next to this one, dated. The original stays as it is.", Some("Recommended"), true).clicked() {
                    go = Some(XlsxOutput::DatedCopy);
                }
                if widgets::choice_card(ui, "Write into the original file", "Puts the results in this file. Close it in Excel first.", None, false).clicked() {
                    d.stage = Stage::ConfirmInPlace;
                }
                if widgets::button(ui, "Cancel", false).clicked() {
                    close = true;
                }
            }
            Stage::ConfirmInPlace => {
                widgets::section(ui, "Write into the original?");
                widgets::muted(ui, &format!("Quack makes a backup of {} first, next to it, then writes the results into the original.", d.file));
                ui.horizontal(|ui| {
                    if widgets::button(ui, "Write into the original", true).clicked() {
                        go = Some(XlsxOutput::InPlace);
                    }
                    if widgets::button(ui, "Back", false).clicked() {
                        back = true;
                    }
                });
            }
            Stage::Working(job, output) => {
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(RichText::new(if *output == XlsxOutput::InPlace { "Backing up, then writing into the file…" } else { "Writing the copy…" }).font(theme::nunito_b(14.5)));
                });
                match job.poll() {
                    Poll::Running => ctx.request_repaint_after(std::time::Duration::from_millis(100)),
                    Poll::Done(r) => finished = Some((r, *output)),
                    Poll::Lost => finished = Some((Err(Failure { head: "Couldn't save the results.".into(), body: "Something went wrong while writing. Try again.".into(), reopen: false }), *output)),
                }
            }
            Stage::Done(v) => {
                let v = v.clone();
                report_ui(ui, &v, &mut folder, &mut close);
            }
            Stage::Failed(f) => {
                ui.label(RichText::new(&f.head).font(theme::nunito_xb(15.0)).color(theme::FAIL));
                ui.label(RichText::new(&f.body).font(theme::nunito(14.0)));
                ui.horizontal(|ui| {
                    if f.reopen && widgets::button(ui, "Reopen the file", true).clicked() {
                        reopen = true;
                    }
                    if widgets::button(ui, "Try again", !f.reopen).clicked() {
                        back = true;
                    }
                    if widgets::button(ui, "Close", false).clicked() {
                        close = true;
                    }
                });
            }
        }
        if let Some((r, output)) = finished {
            match r {
                Ok(w) => {
                    if let Some(l) = &mut self.loaded
                        && let Some(s) = w.new_stamp
                    {
                        l.stamp = Some(s);
                    }
                    self.wink_until = Some(self.now + crate::logic::WINK_SECS);
                    if let Some(d) = &mut self.save_dialog {
                        d.stage = Stage::Done(report_view(&w.report, output));
                    }
                }
                Err(f) => {
                    if let Some(d) = &mut self.save_dialog {
                        d.stage = Stage::Failed(f);
                    }
                }
            }
        }
        if let Some(p) = folder {
            show_in_folder(&p);
        }
        if let Some(o) = go {
            self.start_write(&ctx, o);
        }
        if back && let Some(d) = &mut self.save_dialog {
            d.stage = Stage::Choose;
        }
        if reopen {
            if let Some(d) = self.save_dialog.take() {
                let sheet = self.loaded.as_ref().and_then(|l| l.sheet_arg.clone());
                self.reopen_after_change(d.source, sheet);
            }
        } else if close {
            self.save_dialog = None;
        }
    }

    /// Reload a sheet whose file changed under us.
    fn reopen_after_change(&mut self, path: PathBuf, sheet: Option<String>) {
        if self.loaded.as_ref().is_some_and(|l| l.run.is_some()) {
            self.say(crate::app::Notice::new(crate::logic::Face::Open, "Reopen the run from the project.", "Quack can't swap the file under a run that is open."));
            return;
        }
        self.open(path, sheet);
    }
}

fn report_ui(ui: &mut Ui, v: &ReportView, folder: &mut Option<PathBuf>, close: &mut bool) {
    ui.label(RichText::new(v.headline()).font(theme::display(18.0)).color(if v.changed > 0 { theme::PASS } else { theme::INK }));
    ui.label(RichText::new(if v.in_place { "Written into" } else { "Saved as" }).font(theme::nunito_b(12.0)).color(theme::MUTED));
    ui.label(RichText::new(v.path.display().to_string()).font(theme::nunito_b(13.5)));
    if let Some(b) = &v.backup {
        widgets::muted(ui, &format!("Backup of the original: {}", file_name(b)));
    }
    for w in &v.warnings {
        Frame::new().fill(theme::WARN_TINT).corner_radius(CornerRadius::same(12)).inner_margin(Margin::symmetric(12, 8)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(w).font(theme::nunito_b(13.5)));
        });
    }
    if v.skipped() > 0 {
        ui.add_space(4.0);
        let n = v.skipped();
        widgets::section(ui, &format!("{n} {} not written", if n == 1 { "cell was" } else { "cells were" }));
        egui::ScrollArea::vertical().max_height(180.0).auto_shrink([false, true]).show(ui, |ui| {
            for g in &v.groups {
                ui.label(RichText::new(g.title).font(theme::nunito_xb(13.0)));
                for l in &g.lines {
                    ui.label(RichText::new(l).font(theme::nunito(13.0)).color(theme::MUTED));
                }
                ui.add_space(4.0);
            }
        });
    }
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        if widgets::button(ui, "Show in folder", false).clicked() {
            *folder = Some(v.path.clone());
        }
        if widgets::button(ui, "Done", true).clicked() {
            *close = true;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn skipped(row: &str, column: &str, value: &str, reason: SkipReason) -> SkippedCell {
        SkippedCell { cell: Some("E7".into()), row: row.into(), column: column.into(), value: value.into(), reason }
    }

    fn list() -> SkipReason {
        SkipReason::NotInList { list: vec!["Passed".into(), "Failed".into(), "Blocked".into()] }
    }

    #[test]
    fn a_value_outside_the_dropdown_names_the_row_column_and_choices() {
        assert_eq!(skip_line(&skipped("TC-12", "Result", "Pass", list())), "TC-12 Result: 'Pass' isn't in this column's dropdown (Passed, Failed, Blocked)");
    }

    #[test]
    fn every_reason_has_a_plain_line() {
        let lines: Vec<String> = [SkipReason::Formula, SkipReason::MergedCell, SkipReason::TooLong, SkipReason::RowNotFound, SkipReason::ColumnNotFound]
            .into_iter()
            .map(|r| skip_line(&skipped("TC-3", "Notes", "x", r)))
            .collect();
        assert_eq!(lines[0], "TC-3 Notes: the cell holds a formula, so Quack left it as it is");
        assert_eq!(lines[1], "TC-3 Notes: the cell is part of a merged range");
        assert!(lines[2].contains("32,767"));
        assert_eq!(lines[3], "TC-3: no row with this ID in the file now");
        assert_eq!(lines[4], "TC-3: the file has no column called 'Notes' in its header row");
        assert!(lines.iter().all(|l| !l.to_lowercase().contains("error") && !l.contains("invalid")));
    }

    #[test]
    fn skipped_cells_are_grouped_by_reason_in_a_fixed_order() {
        let s = vec![
            skipped("TC-5", "Result", "", SkipReason::Formula),
            skipped("TC-1", "Result", "Pass", list()),
            skipped("TC-2", "Result", "Skip", list()),
        ];
        let g = skip_groups(&s);
        assert_eq!(g.len(), 2);
        assert_eq!(g[0].title, "Not in the column's dropdown");
        assert_eq!(g[0].lines.len(), 2);
        assert!(g[0].lines[0].starts_with("TC-1"));
        assert_eq!(g[1].title, "Formula cells");
        assert!(skip_groups(&[]).is_empty());
    }

    #[test]
    fn failures_say_what_to_do_next() {
        let changed = failure_of(&quack_core::Error::SourceChanged("a.xlsx".into()));
        assert_eq!(changed.body, "The file changed since Quack opened it. Reopen it to pick up the changes, then save again.");
        assert!(changed.reopen);
        let locked = failure_of(&quack_core::Error::SourceLocked("a.xlsx".into()));
        assert_eq!(locked.body, "Close the file in Excel, then try again.");
        assert!(!locked.reopen);
        assert_eq!(failure_of(&quack_core::Error::Unsupported("x".into())).body, NOT_WRITABLE);
    }

    #[test]
    fn the_open_elsewhere_warning_names_the_program() {
        let r = XlsxWriteReport { path: "a (Quack 2026-12-15).xlsx".into(), backup: None, changed: vec![], skipped: vec![], open_elsewhere: Some("~$a.xlsx".into()), recalc_on_open: false };
        let v = report_view(&r, XlsxOutput::DatedCopy);
        assert_eq!(v.warnings, vec!["The file is open in Excel; edits not saved there aren't in the copy."]);
        let r2 = XlsxWriteReport { open_elsewhere: Some(".~lock.a.xlsx#".into()), ..r };
        assert!(report_view(&r2, XlsxOutput::DatedCopy).warnings[0].contains("LibreOffice"));
    }

    #[test]
    fn headline_counts_cells() {
        let mut v = ReportView { path: "a.xlsx".into(), backup: None, in_place: false, changed: 0, groups: vec![], warnings: vec![] };
        assert!(v.headline().starts_with("Nothing to change"));
        v.changed = 1;
        assert_eq!(v.headline(), "1 cell changed.");
        v.changed = 12;
        assert_eq!(v.headline(), "12 cells changed.");
    }

    #[test]
    fn file_types_pick_the_target() {
        assert_eq!(target_of(Path::new("a.XLSX")), Target::Xlsx);
        assert_eq!(target_of(Path::new("a.xls")), Target::CsvCopyOnly);
        assert_eq!(target_of(Path::new("a.ods")), Target::CsvCopyOnly);
        assert_eq!(target_of(Path::new("a.csv")), Target::Csv);
    }

    fn open_fixture() -> (tempfile::TempDir, PathBuf, Session, SourceStamp) {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("plan.xlsx");
        std::fs::write(&p, include_bytes!("../assets/selftest.xlsx")).unwrap();
        let stamp = SourceStamp::capture(&p).unwrap();
        let sheet = quack_core::load(&p, &Default::default()).unwrap();
        let schema = quack_core::infer_schema(&sheet);
        let store = sheet.store_path();
        let mut s = Session::open(sheet, schema, &store).unwrap();
        let col = s.schema().columns.iter().find(|c| c.name == "Result").unwrap().index;
        s.set(1, col, quack_core::Value::Choice("Fail".into())).unwrap();
        (dir, p, s, stamp)
    }

    #[test]
    fn a_snapshot_writes_the_sessions_results_and_leaves_the_session_usable() {
        let (_dir, p, session, stamp) = open_fixture();
        let w = write(snapshot(&session).unwrap(), stamp, XlsxOutput::DatedCopy).unwrap();
        assert_eq!(w.report.changed.len(), 1);
        assert!(w.report.skipped.is_empty() && w.new_stamp.is_none());
        let back = quack_core::load(&w.report.path, &Default::default()).unwrap();
        let result = back.headers.iter().position(|h| h.starts_with("Result")).unwrap();
        assert_eq!(back.rows[1][result], "Fail");
        assert_eq!(SourceStamp::capture(&p).unwrap(), stamp, "a copy leaves the original alone");
        assert_eq!(session.row_count(), 3);
    }

    #[test]
    fn a_file_changed_since_it_was_opened_says_so_and_offers_a_reopen() {
        let (_dir, p, session, stamp) = open_fixture();
        let mut bytes = std::fs::read(&p).unwrap();
        bytes.push(0);
        std::fs::write(&p, bytes).unwrap();
        let f = write(snapshot(&session).unwrap(), stamp, XlsxOutput::DatedCopy).err().unwrap();
        assert!(f.reopen);
        assert!(f.body.starts_with("The file changed since Quack opened it."));
    }

    #[test]
    fn in_place_backs_up_and_hands_back_the_new_stamp() {
        let (_dir, p, session, stamp) = open_fixture();
        let w = write(snapshot(&session).unwrap(), stamp, XlsxOutput::InPlace).unwrap();
        assert!(w.report.backup.as_ref().is_some_and(|b| b.exists()));
        assert_eq!(w.new_stamp, Some(SourceStamp::capture(&p).unwrap()));
        assert_ne!(w.new_stamp, Some(stamp));
    }
}
