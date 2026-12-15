//! The test card's sizes and behaviour (Quack redesign): it draws as a Pill,
//! a Compact card or the full form depending on its size, fades to an idle
//! opacity while the pointer is elsewhere, and can let clicks pass through
//! while faded. Settings live in the main window's "Test card" panel.
use std::collections::HashMap;
use std::time::Duration;

use eframe::egui::{self, Color32, CornerRadius, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, Ui, Vec2, ViewportCommand};
use quack_core::{ColumnKind, Value};

use crate::app::QuackApp;
use crate::logic::{self, Status};
use crate::{theme, widgets};

/// Room around the card inside its window: 2 pt each side, the floor shadow below.
pub(crate) const INSET: Vec2 = Vec2::new(4.0, 12.0);
pub(crate) const MIN_CARD: Vec2 = Vec2::new(220.0, 48.0);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Preset {
    Pill,
    Compact,
    Regular,
    Large,
}

impl Preset {
    pub(crate) const ALL: [Preset; 4] = [Preset::Pill, Preset::Compact, Preset::Regular, Preset::Large];
    pub(crate) fn label(self) -> &'static str {
        match self {
            Preset::Pill => "Pill",
            Preset::Compact => "Compact",
            Preset::Regular => "Regular",
            Preset::Large => "Large",
        }
    }
    /// The card's own size; the window adds `INSET`.
    pub(crate) fn size(self) -> Vec2 {
        match self {
            Preset::Pill => Vec2::new(300.0, 52.0),
            Preset::Compact => Vec2::new(320.0, 236.0),
            Preset::Regular => Vec2::new(380.0, 440.0),
            Preset::Large => Vec2::new(440.0, 640.0),
        }
    }
    /// How a card of `size` is drawn: it shows more as it grows. Same thresholds as the macOS app.
    pub(crate) fn layout(size: Vec2) -> Preset {
        if size.y < 110.0 {
            Preset::Pill
        } else if size.y < 330.0 || size.x < 300.0 {
            Preset::Compact
        } else if size.y < 560.0 {
            Preset::Regular
        } else {
            Preset::Large
        }
    }
}

pub(crate) fn window_for(card: Vec2) -> Vec2 {
    card.max(MIN_CARD) + INSET
}

pub(crate) fn card_in(window: Vec2) -> Vec2 {
    window - INSET
}

pub(crate) struct CardSettings {
    pub(crate) idle: f32,
    /// Fade to `idle` when the pointer is elsewhere; off = always fully shown.
    pub(crate) fade: bool,
    /// While faded, clicks go to the app below until the pointer reaches the card's top strip (Windows).
    pub(crate) click_through: bool,
    pub(crate) snap: bool,
    pub(crate) per_sheet: bool,
    /// Card size per sheet path.
    pub(crate) sizes: HashMap<String, Vec2>,
}

impl Default for CardSettings {
    fn default() -> Self {
        Self { idle: 0.35, fade: true, click_through: false, snap: true, per_sheet: true, sizes: HashMap::new() }
    }
}

impl CardSettings {
    pub(crate) fn load(s: &dyn eframe::Storage) -> Self {
        let mut c = Self::default();
        let flag = |k: &str, d: bool| s.get_string(k).map_or(d, |v| v == "1");
        c.idle = s.get_string("card_idle").and_then(|v| v.parse::<f32>().ok()).filter(|v| (0.15..=0.9).contains(v)).unwrap_or(0.35);
        c.fade = flag("card_fade", true);
        c.click_through = flag("card_click_through", false);
        c.snap = flag("card_snap", true);
        c.per_sheet = flag("card_per_sheet", true);
        c.sizes = s
            .get_string("card_sizes")
            .unwrap_or_default()
            .lines()
            .filter_map(|l| {
                let (p, wh) = l.rsplit_once('\t')?;
                let (w, h) = logic::parse_size(wh)?;
                Some((p.to_string(), Vec2::new(w, h)))
            })
            .collect();
        c
    }

    pub(crate) fn save(&self, s: &mut dyn eframe::Storage) {
        let b = |v: bool| if v { "1" } else { "0" }.to_string();
        s.set_string("card_idle", self.idle.to_string());
        s.set_string("card_fade", b(self.fade));
        s.set_string("card_click_through", b(self.click_through));
        s.set_string("card_snap", b(self.snap));
        s.set_string("card_per_sheet", b(self.per_sheet));
        let lines: Vec<String> = self.sizes.iter().map(|(p, v)| format!("{p}\t{},{}", v.x, v.y)).collect();
        s.set_string("card_sizes", lines.join("\n"));
    }
}

impl QuackApp {
    /// The card's size now (inside its window).
    pub(crate) fn card_size(&self) -> Vec2 {
        card_in(self.size.unwrap_or(Self::FULL_SIZE))
    }

    /// Resize the card from the main window. Docked as the duck, it opens at this size.
    pub(crate) fn set_card_size(&mut self, ctx: &egui::Context, card: Vec2) {
        let w = window_for(card.round());
        if self.mini {
            if let Some(prev) = &mut self.prev {
                prev.1 = w;
            }
        } else {
            ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, ViewportCommand::InnerSize(w));
        }
        self.size = Some(w);
    }

    /// The main window's "Test card" panel.
    pub(crate) fn card_settings_ui(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        ui.spacing_mut().item_spacing.y = 10.0;
        ui.label(RichText::new("Size").font(theme::nunito_xb(13.0)));
        let cur = self.card_size();
        let mut want = None;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            for p in Preset::ALL {
                let on = (cur - p.size()).length() < 1.0;
                let (fill, fg) = if on { (theme::INK, Color32::WHITE) } else { (theme::FOG, theme::INK) };
                if ui.add(egui::Button::new(RichText::new(p.label()).font(theme::nunito_xb(12.0)).color(fg)).fill(fill).corner_radius(CornerRadius::same(9)).min_size(Vec2::new(0.0, 28.0))).clicked() {
                    want = Some(p.size());
                }
            }
        });
        let (mut w, mut h) = (cur.x, cur.y);
        ui.horizontal(|ui| {
            ui.label(RichText::new("W").font(theme::nunito_xb(12.5)).color(theme::MUTED));
            let a = ui.add(egui::DragValue::new(&mut w).range(MIN_CARD.x..=1600.0).speed(2.0));
            ui.label(RichText::new("H").font(theme::nunito_xb(12.5)).color(theme::MUTED));
            let b = ui.add(egui::DragValue::new(&mut h).range(MIN_CARD.y..=1600.0).speed(2.0));
            if a.changed() || b.changed() {
                want = Some(Vec2::new(w, h));
            }
        });
        widgets::muted(ui, "Or drag any edge of the card. 220 × 48 at the smallest.");
        if let Some(sz) = want {
            self.set_card_size(&ctx, sz);
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Idle opacity").font(theme::nunito_xb(13.0)));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| ui.label(RichText::new(format!("{}%", (self.card.idle * 100.0).round())).font(theme::nunito_xb(13.0))));
        });
        ui.add_enabled(self.card.fade, egui::Slider::new(&mut self.card.idle, 0.15..=0.9).step_by(0.05).show_value(false));
        ui.checkbox(&mut self.card.fade, "Fade when not in use");
        if cfg!(windows) {
            ui.add_enabled(self.card.fade, egui::Checkbox::new(&mut self.card.click_through, "Clicks pass through while faded"));
        }
        ui.checkbox(&mut self.card.snap, "Snap to screen edges");
        ui.checkbox(&mut self.card.per_sheet, "Remember size per sheet");
    }
}

/// Fill and text colour for a result option by its name.
fn option_colors(o: &str) -> (Color32, Color32) {
    theme::status_fill(logic::status_of(o))
}

impl QuackApp {
    /// The card's opacity this frame, and click-through: quiet unless the pointer is on
    /// it, a field has focus, or it was in use under 600 ms ago.
    pub(crate) fn card_alpha(&mut self, ctx: &egui::Context) -> f32 {
        let quiet_allowed = self.card.fade && self.screen == crate::app::Screen::Sheet && self.loaded.is_some();
        let pointer = cursor_in_window(ctx);
        let top_strip = pointer.is_some_and(|p| p.y < 44.0);
        let typing = ctx.egui_wants_keyboard_input();
        let shown_before = self.card_shown;
        let awake = !quiet_allowed || typing || (pointer.is_some() && (!self.card.click_through || shown_before || top_strip)) || self.drag.is_some() || self.resizing.is_some();
        if awake {
            self.card_awake_at = self.now;
        }
        let shown = self.now - self.card_awake_at < 0.6;
        self.card_shown = shown;
        let passthrough = cfg!(windows) && self.card.click_through && quiet_allowed && !shown;
        if passthrough != self.card_passthrough {
            self.card_passthrough = passthrough;
            ctx.send_viewport_cmd(ViewportCommand::MousePassthrough(passthrough));
        }
        if quiet_allowed {
            // Keep looking at the pointer: while clicks pass through, egui gets no pointer events.
            ctx.request_repaint_after(Duration::from_millis(if passthrough { 80 } else { 250 }));
        }
        let target = if shown { 1.0 } else { self.card.idle };
        ctx.animate_value_with_time(egui::Id::unique("card-alpha"), target, if shown { 0.12 } else { 0.4 })
    }

    /// Pick result option `n`; after a beat the card moves to the next test case.
    /// Picking the option the row already has clears it.
    pub(crate) fn pick_result(&mut self, n: usize) {
        let Some(l) = &self.loaded else { return };
        let Some(col) = l.result_col else { return };
        let Some(ColumnKind::Enum { options }) = l.session.schema().columns.get(col).map(|c| &c.kind) else { return };
        let Some(o) = options.get(n).cloned() else { return };
        let cur = l.session.value(self.row, col).ok();
        let clearing = matches!(&cur, Some(Value::Choice(v)) if v.eq_ignore_ascii_case(&o));
        let last = self.row + 1 >= l.session.row_count();
        self.commit_all();
        self.set(col, if clearing { Value::Empty } else { Value::Choice(o) });
        if !clearing && !last {
            self.advance = Some((self.now + 0.35, self.row));
        }
    }

    /// Move on after a pick, once its colour has been seen.
    pub(crate) fn tick_advance(&mut self, ctx: &egui::Context) {
        let Some((at, row)) = self.advance else { return };
        if self.now >= at {
            self.advance = None;
            if self.row == row {
                self.go(row + 1);
            }
        } else {
            ctx.request_repaint_after(Duration::from_secs_f64(at - self.now));
        }
    }

    fn case_texts(&self) -> (String, String, Option<String>, String) {
        let Some(l) = &self.loaded else { return Default::default() };
        let cell = |c: usize| l.session.cell_text(self.row, c).unwrap_or_default().trim().to_string();
        let cols = &l.session.schema().columns;
        let id = cols.iter().find(|c| c.kind == ColumnKind::Id).map(|c| cell(c.index)).filter(|v| !v.is_empty()).unwrap_or_else(|| format!("Test case {}", self.row + 1));
        let infos: Vec<_> = cols.iter().filter(|c| c.kind == ColumnKind::Info).collect();
        let is_exp = |n: &str| n.to_lowercase().starts_with("expected");
        let headline = infos.iter().filter(|c| !is_exp(&c.name)).map(|c| cell(c.index)).find(|v| !v.is_empty()).unwrap_or_else(|| id.clone());
        let expected = infos.iter().find(|c| is_exp(&c.name)).map(|c| cell(c.index)).filter(|v| !v.is_empty());
        let details = infos.iter().map(|c| (c.name.clone(), cell(c.index))).filter(|(_, v)| !v.is_empty()).map(|(n, v)| format!("{n}: {v}")).collect::<Vec<_>>().join("\n");
        (id, headline, expected, details)
    }

    fn result_buttons(&mut self, ui: &mut Ui, letters: bool) {
        let Some(l) = &self.loaded else { return };
        let Some(col) = l.result_col else { return };
        let Some(ColumnKind::Enum { options }) = l.session.schema().columns.get(col).map(|c| c.kind.clone()) else { return };
        let cur = match l.session.value(self.row, col) {
            Ok(Value::Choice(v)) => Some(v),
            _ => None,
        };
        let opts: Vec<String> = options.into_iter().take(4).collect();
        let n = opts.len().max(1) as f32;
        let gap = if letters { 4.0 } else { 5.0 };
        let w = if letters { 30.0 } else { (ui.available_width() - gap * (n - 1.0)) / n };
        let h = if letters { 30.0 } else { 34.0 };
        let mut picked = None;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for (i, o) in opts.iter().enumerate() {
                let on = cur.as_deref().is_some_and(|c| c.eq_ignore_ascii_case(o));
                let (fill, fg) = if on { option_colors(o) } else { (theme::FOG, theme::INK) };
                let text = if letters { o.chars().next().map(String::from).unwrap_or_default() } else { o.clone() };
                let b = egui::Button::new(RichText::new(text).font(theme::nunito_xb(12.5)).color(fg)).fill(fill).corner_radius(CornerRadius::same(10)).min_size(Vec2::new(w, h));
                if ui.add_sized([w, h], b).on_hover_text(format!("{o} ({})", i + 1)).clicked() {
                    picked = Some(i);
                }
            }
        });
        if let Some(i) = picked {
            self.pick_result(i);
        }
    }

    /// Compact: one test case at a glance.
    pub(crate) fn compact_card(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let (id, headline, expected, details) = self.case_texts();
        let (row, count) = (self.row, self.row_count());
        ui.spacing_mut().item_spacing.y = 8.0;
        ui.horizontal(|ui| {
            grip(ui);
            ui.label(RichText::new(&id).font(theme::display(17.0)));
            ui.label(RichText::new(format!("{} of {count}", row + 1)).font(theme::nunito_b(12.5)).color(theme::MUTED));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if widgets::icon_button(ui, 0).on_hover_text("Tuck into the duck (Ctrl+M)").clicked() {
                    self.toggle_mini(&ctx);
                }
            });
        });
        let r = ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.add(egui::Label::new(RichText::new(&headline).font(theme::nunito_xb(14.5))).truncate());
            if let Some(e) = &expected {
                ui.add(egui::Label::new(RichText::new(format!("Expect: {e}")).font(theme::nunito(13.0)).color(theme::MUTED)).truncate());
            }
        });
        if !details.is_empty() {
            r.response.on_hover_text(details);
        }
        self.result_buttons(ui, false);
        let note_col = self.loaded.as_ref().and_then(|l| l.session.schema().columns.iter().find(|c| c.kind == ColumnKind::Text).map(|c| c.index));
        if let Some(c) = note_col {
            let cur = self.loaded.as_ref().and_then(|l| l.session.value(self.row, c).ok());
            let fail = self.row_is_fail();
            let buf = self.bufs.entry(c).or_insert_with(|| match cur {
                Some(Value::Text(t)) => t,
                _ => String::new(),
            });
            let note_id = ui.scope_id().with(("note", self.row, c));
            let (mut changed, mut lost, mut file_bug) = (false, false, false);
            ui.horizontal(|ui| {
                let w = if fail { ui.available_width() - 80.0 } else { f32::INFINITY };
                let resp = ui.add(egui::TextEdit::singleline(buf).id(note_id).hint_text("Add a note…").font(theme::nunito(13.0)).margin(egui::Margin::symmetric(10, 7)).desired_width(w));
                (changed, lost) = (resp.changed(), resp.lost_focus());
                if fail && widgets::small_button(ui, "File bug").on_hover_text("File this failure in OpenProject").clicked() {
                    file_bug = true;
                }
            });
            if changed {
                self.dirty.insert(c);
            }
            if lost {
                self.commit_all();
            }
            if file_bug {
                self.file_bug_for_card(&ctx);
            }
        } else if self.row_is_fail() && widgets::button(ui, "File bug", false).on_hover_text("File this failure in OpenProject").clicked() {
            self.file_bug_for_card(&ctx);
        }
        // Progress and the arrows, pinned to the bottom.
        let statuses = self.loaded.as_ref().map(|l| l.statuses.clone()).unwrap_or_default();
        ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let next = egui::Button::new(RichText::new("›").font(theme::display(18.0)).color(Color32::WHITE)).fill(theme::INK).corner_radius(CornerRadius::same(9)).min_size(Vec2::splat(30.0));
                    if ui.add(next).on_hover_text("Next (J)").clicked() {
                        self.go(self.row + 1);
                    }
                    let prev = egui::Button::new(RichText::new("‹").font(theme::display(18.0))).fill(theme::FOG).corner_radius(CornerRadius::same(9)).min_size(Vec2::splat(30.0));
                    if ui.add(prev).on_hover_text("Previous (K)").clicked() {
                        self.go(self.row.saturating_sub(1));
                    }
                    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 14.0), Sense::click());
                    if let Some(i) = progress_bars(ui, rect, &statuses, self.row).filter(|_| resp.clicked()) {
                        self.go(i);
                    }
                });
            });
        });
    }

    /// Pill: the ID and the results, nothing else; hover for the scenario.
    pub(crate) fn pill_card(&mut self, ui: &mut Ui) {
        let (id, _, _, details) = self.case_texts();
        let (row, count) = (self.row, self.row_count());
        let r = ui.horizontal_centered(|ui| {
            ui.label(RichText::new(&id).font(theme::display(15.0)));
            ui.label(RichText::new(format!("{}/{count}", row + 1)).font(theme::nunito_b(12.0)).color(theme::MUTED));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let next = egui::Button::new(RichText::new("›").font(theme::display(17.0))).fill(theme::FOG).corner_radius(CornerRadius::same(9)).min_size(Vec2::splat(30.0));
                if ui.add(next).on_hover_text("Next (J)").clicked() {
                    self.go(self.row + 1);
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.add_space((ui.available_width() - 4.0 * 34.0).max(0.0));
                    self.result_buttons(ui, true);
                });
            });
        });
        if !details.is_empty() {
            r.response.on_hover_text(details);
        }
    }
}

/// Thin progress bars, one per row (or per few rows when they would not fit), coloured
/// by result; the current one ringed. Returns the (first) row under the pointer.
fn progress_bars(ui: &Ui, rect: Rect, statuses: &[Status], current: usize) -> Option<usize> {
    let gap = 3.0;
    let bars = logic::bars(statuses, (rect.width() / (gap + 3.0)) as usize);
    let now = bars.iter().rposition(|b| b.0 <= current);
    let n = bars.len().max(1) as f32;
    let w = ((rect.width() - gap * (n - 1.0)) / n).max(1.0);
    let p = ui.painter();
    let mut hit = None;
    let pointer = ui.ctx().pointer_hover_pos();
    for (i, (row, st)) in bars.iter().enumerate() {
        let r = Rect::from_min_size(Pos2::new(rect.left() + i as f32 * (w + gap), rect.center().y - 3.0), Vec2::new(w, 6.0));
        let fill = if *st == Status::Empty { theme::FOG } else { theme::status_fill(*st).0 };
        p.rect_filled(r, CornerRadius::same(3), fill);
        if Some(i) == now {
            p.rect_stroke(r.expand(2.0), CornerRadius::same(4), Stroke::new(2.0, theme::INK), StrokeKind::Outside);
        }
        if pointer.is_some_and(|q| r.expand2(Vec2::new(gap / 2.0, 6.0)).contains(q)) {
            hit = Some(*row);
        }
    }
    hit
}

fn grip(ui: &mut Ui) {
    let (r, _) = ui.allocate_exact_size(Vec2::new(10.0, 16.0), Sense::hover());
    for y in 0..3 {
        for x in 0..2 {
            ui.painter().circle_filled(Pos2::new(r.left() + 2.0 + x as f32 * 6.0, r.top() + 3.0 + y as f32 * 5.0), 1.6, Color32::from_rgb(0xB9, 0xB5, 0xB2));
        }
    }
}

/// Where the pointer is over the card window, in window points, or None.
/// While clicks pass through egui sees no pointer, so on Windows ask the OS.
#[cfg(windows)]
fn cursor_in_window(ctx: &egui::Context) -> Option<Pos2> {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;
    let outer = ctx.input(|i| i.viewport().inner_rect)?;
    let ppp = ctx.input(|i| i.viewport().native_pixels_per_point).unwrap_or(1.0);
    let mut pt = POINT { x: 0, y: 0 };
    // SAFETY: GetCursorPos writes one POINT.
    if unsafe { GetCursorPos(&mut pt) } == 0 {
        return ctx.pointer_hover_pos();
    }
    let p = Pos2::new(pt.x as f32 / ppp, pt.y as f32 / ppp);
    outer.contains(p).then(|| (p - outer.min).to_pos2())
}

#[cfg(not(windows))]
fn cursor_in_window(ctx: &egui::Context) -> Option<Pos2> {
    ctx.pointer_hover_pos()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_draw_as_themselves_and_sizes_round_trip() {
        for p in Preset::ALL {
            assert_eq!(Preset::layout(p.size()), p, "{p:?}");
            assert_eq!(card_in(window_for(p.size())), p.size());
        }
        assert_eq!(card_in(window_for(Vec2::new(10.0, 10.0))), MIN_CARD);
        assert_eq!(Preset::layout(Vec2::new(250.0, 400.0)), Preset::Compact);
    }
}
