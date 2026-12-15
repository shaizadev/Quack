//! `quack-overlay --self-test`: builds the app state on a bundled tiny sheet and runs a few
//! headless frames (no window, no display), then checks Excel write-back in a temp folder and the
//! OpenProject draft (no network). Prints "self-test ok" (from `main`) and exits 0, or says what failed.
use std::path::Path;
use std::time::{Duration, Instant};

use eframe::egui;
use quack_core::XlsxOutput;

use crate::app::QuackApp;
use crate::save_results::{self, Stage};
use crate::{bugs, theme};

/// Three test cases, a Result column with a dropdown, Notes. Made by hand with openpyxl.
const SHEET: &[u8] = include_bytes!("../assets/selftest.xlsx");

fn ensure(ok: bool, what: &str) -> Result<(), String> {
    if ok { Ok(()) } else { Err(what.to_string()) }
}

/// One headless frame of `f` in a screen of `size`; returns how many shapes were painted.
fn frame(ctx: &egui::Context, n: u32, size: egui::Vec2, f: &mut dyn FnMut(&mut egui::Ui)) -> usize {
    let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)), time: Some(f64::from(n) * 0.05), ..Default::default() };
    let mut out = ctx.run_ui(input, |ui| f(ui));
    // Nothing uploads textures here.
    out.textures_delta.clear();
    out.shapes.len()
}

/// Two frames (the first installs fonts) and a check that something was drawn.
fn draws(ctx: &egui::Context, what: &str, size: egui::Vec2, f: &mut dyn FnMut(&mut egui::Ui)) -> Result<(), String> {
    let mut n = 0;
    for i in 0..3 {
        n = frame(ctx, i, size, f);
    }
    ensure(n > 0, &format!("{what} drew nothing"))
}

pub fn run() -> Result<(), String> {
    let dir = tempfile::Builder::new().prefix("quack-selftest-").tempdir().map_err(|e| format!("temp folder: {e}"))?;
    let sheet = dir.path().join("selftest.xlsx");
    std::fs::write(&sheet, SHEET).map_err(|e| format!("writing the bundled sheet: {e}"))?;

    // State: the sheet opens and its rows are keyed.
    let mut app = QuackApp::new(Some(sheet.clone()), None, false);
    let l = app.loaded.as_ref().ok_or_else(|| format!("the bundled sheet didn't open: {}", app.error.as_ref().map_or(String::new(), |e| e.body.clone())))?;
    ensure(l.session.row_count() == 3, "the bundled sheet should have 3 test cases")?;
    ensure(l.result_col.is_some(), "the bundled sheet should have a result column")?;
    ensure(l.stamp.is_some(), "an .xlsx sheet should have a source stamp")?;

    let ctx = egui::Context::default();
    theme::apply(&ctx);

    // The card at its three sizes.
    let compact = egui::vec2(324.0, 248.0);
    draws(&ctx, "the compact card", compact, &mut |ui| app.compact_card(ui))?;
    draws(&ctx, "the pill", egui::vec2(304.0, 64.0), &mut |ui| app.pill_card(ui))?;
    draws(&ctx, "the full form", egui::vec2(400.0, 700.0), &mut |ui| app.sheet_screen(ui))?;

    // A fail on the second test case: the File bug action appears and the draft has the row's words.
    app.row = 1;
    app.pick_result(1);
    ensure(app.row_is_fail(), "picking Fail should mark the row failed")?;
    draws(&ctx, "the compact card on a failed row", compact, &mut |ui| app.compact_card(ui))?;
    let draft = app.draft_for(1).ok_or("no draft for the failed row")?;
    ensure(draft.subject() == "TC-2: Pay with an expired card", &format!("unexpected bug title {:?}", draft.subject()))?;
    ensure(draft.expected == "A clear error" && draft.steps.contains("expired card") && draft.result == "Fail", "the draft should carry steps, expected and result")?;
    ensure(draft.sheet == "selftest.xlsx" && draft.tab == "Plan", "the draft should name the sheet and tab")?;
    ensure(draft.description().contains("## Expected\n\nA clear error"), "the draft's description is missing Expected")?;
    // No OpenProject settings: filing says what to set up, without touching the network.
    app.file_bug_for_card(&ctx);
    ensure(matches!(app.bug.as_ref().map(|b| &b.stage), Some(bugs::BugStage::NotSetUp(_))), "filing without settings should ask for them")?;
    draws(&ctx, "the File bug window", egui::vec2(480.0, 360.0), &mut |ui| app.bug_ui(ui))?;
    app.bug = None;
    let form = bugs::OpForm { base_url: "https://openproject.example.com/".into(), project: "qa".into(), type_name: String::new() };
    ensure(form.config().is_ok_and(|c| c.type_name == "Bug" && c.base_url == "https://openproject.example.com"), "the OpenProject form should normalise")?;
    draws(&ctx, "the settings", egui::vec2(380.0, 780.0), &mut |ui| {
        app.card_settings_ui(ui);
        app.openproject_settings_ui(ui)
    })?;

    // The main window with the sheet in the editor, and its failed-rows list.
    app.main_open = true;
    app.open_doc(&sheet, None);
    ensure(app.doc.is_some(), "the editor should open the bundled sheet")?;
    app.tour = None;
    app.refresh_progress();
    draws(&ctx, "the main window", egui::vec2(1100.0, 720.0), &mut |ui| app.main_panels(ui))?;

    // Excel write-back through the app's own path (snapshot, background thread, report).
    app.save();
    ensure(app.save_dialog.is_some(), "Save results on an .xlsx should open the Save results window")?;
    draws(&ctx, "the Save results window", egui::vec2(480.0, 420.0), &mut |ui| app.save_dialog_ui(ui))?;
    app.start_write(&ctx, XlsxOutput::DatedCopy);
    let started = Instant::now();
    let mut n = 10;
    while !matches!(app.save_dialog.as_ref().map(|d| &d.stage), Some(Stage::Done(_) | Stage::Failed(_))) {
        ensure(started.elapsed() < Duration::from_secs(20), "the write took too long")?;
        std::thread::sleep(Duration::from_millis(20));
        n += 1;
        frame(&ctx, n, egui::vec2(480.0, 420.0), &mut |ui| app.save_dialog_ui(ui));
    }
    let view = match app.save_dialog.as_ref().map(|d| &d.stage) {
        Some(Stage::Done(v)) => v.clone(),
        Some(Stage::Failed(f)) => return Err(format!("the copy wasn't written: {}", f.body)),
        _ => unreachable!(),
    };
    ensure(view.changed == 1 && view.skipped() == 0 && !view.in_place, &format!("expected 1 cell changed, got {} (skipped {})", view.changed, view.skipped()))?;
    check_copy(&view.path)?;
    draws(&ctx, "the report", egui::vec2(480.0, 420.0), &mut |ui| app.save_dialog_ui(ui))?;

    // In place: a backup is made first, and the file carries the result.
    let l = app.loaded.as_ref().ok_or("the sheet went away")?;
    let snap = save_results::snapshot(&l.session).map_err(|e| e.to_string())?;
    let w = save_results::write(snap, l.stamp.ok_or("no stamp")?, XlsxOutput::InPlace).map_err(|f| f.body)?;
    ensure(w.report.backup.as_ref().is_some_and(|b| b.exists()), "writing in place should leave a backup")?;
    check_copy(&w.report.path)?;
    // The same stamp is now stale: a second write says the file changed.
    let snap = save_results::snapshot(&l.session).map_err(|e| e.to_string())?;
    ensure(save_results::write(snap, l.stamp.ok_or("no stamp")?, XlsxOutput::InPlace).is_err_and(|f| f.reopen), "a stale stamp should say the file changed")?;
    ensure(w.new_stamp.is_some(), "writing in place should hand back the new stamp")?;
    Ok(())
}

/// The file at `path` has TC-2's Result as Fail.
fn check_copy(path: &Path) -> Result<(), String> {
    let sheet = quack_core::load(path, &Default::default()).map_err(|e| format!("reading {}: {e}", path.display()))?;
    let result = sheet.headers.iter().position(|h| h.trim().starts_with("Result")).ok_or("no Result column in the written file")?;
    let row = sheet.rows.iter().find(|r| r.first().is_some_and(|c| c == "TC-2")).ok_or("TC-2 is missing from the written file")?;
    ensure(row[result] == "Fail", &format!("TC-2's Result in {} is {:?}, expected Fail", path.display(), row[result]))?;
    Ok(())
}
