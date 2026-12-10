//! Overlay components, after brand/system/project/components (Button, ChoicePills,
//! Checklist, Banner, Overlay header). Sticker style: flat fill, 2px brown
//! outline, hard shadow.
use eframe::egui::{self, Color32, CornerRadius, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, Vec2};
use quack_core::Value;

use crate::art::{Art, Img};
use crate::logic::{self, Face};
use crate::theme;

pub struct ChipStyle {
    pub fill: Color32,
    pub fg: Color32,
    pub font: egui::FontId,
    pub min_h: f32,
    /// Horizontal padding inside the outline.
    pub pad: f32,
    pub shadow: bool,
}

/// Sticker control. The 2px shadow lives in the gap and is not part of the layout
/// size; pressing moves the body 2px into it and drops the shadow.
pub fn chip(ui: &mut Ui, text: &str, st: &ChipStyle) -> egui::Response {
    let galley = ui.painter().layout_no_wrap(text.to_string(), st.font.clone(), st.fg);
    let size = Vec2::new(galley.size().x + 2.0 * (st.pad + 2.0), st.min_h);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let pressed = resp.is_pointer_button_down_on();
    let cr = CornerRadius::same(CONTROL_R);
    let mut body = rect;
    let p = ui.painter();
    if st.shadow && !pressed {
        p.rect_filled(body.translate(Vec2::splat(2.0)), cr, theme::BROWN);
    }
    if pressed {
        body = body.translate(Vec2::splat(2.0));
    }
    let on = ui.is_enabled();
    let fade = |c: Color32| if on { c } else { c.gamma_multiply(0.45) };
    let fill = if resp.hovered() && st.fill == Color32::WHITE { theme::INFO_TINT } else { st.fill };
    p.rect_filled(body, cr, fade(fill));
    p.rect_stroke(body, cr, Stroke::new(2.0, fade(theme::BROWN)), StrokeKind::Inside);
    p.galley_with_override_text_color(body.center() - galley.size() / 2.0, galley, fade(st.fg));
    if resp.has_focus() {
        p.rect_stroke(rect.expand(2.0), CornerRadius::same(CONTROL_R + 2), Stroke::new(3.0, theme::FOCUS), StrokeKind::Outside);
    }
    resp
}

const CONTROL_R: u8 = 11;

pub fn button(ui: &mut Ui, text: &str, primary: bool) -> egui::Response {
    chip(ui, text, &ChipStyle { fill: if primary { theme::DUCK } else { Color32::WHITE }, fg: theme::INK, font: theme::fredoka(15.0), min_h: 38.0, pad: 14.0, shadow: true })
}

/// Enum field: pill buttons (selected = dark fill, white text), or a ComboBox for
/// many options. Returns the new value when the user changed it (click the
/// selected pill again to clear). The stored value matches options ignoring case.
pub fn enum_field(ui: &mut Ui, id: egui::Id, options: &[String], current: &Value) -> Option<Value> {
    let cur = match current {
        Value::Choice(s) => s.as_str(),
        _ => "",
    };
    let sel = logic::selected_option(options, cur);
    let mut out = None;
    if options.len() > 5 {
        let shown = sel.map_or(if cur.is_empty() { "-" } else { cur }, |i| options[i].as_str());
        egui::ComboBox::from_id_salt(id).selected_text(shown).width(ui.available_width() - 8.0).show_ui(ui, |ui| {
            for (i, o) in options.iter().enumerate() {
                if ui.selectable_label(sel == Some(i), o).clicked() && sel != Some(i) {
                    out = Some(Value::Choice(o.clone()));
                }
            }
        });
    } else {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::splat(4.0);
            for (i, o) in options.iter().enumerate() {
                let on = sel == Some(i);
                let st = ChipStyle { fill: if on { theme::INK } else { Color32::WHITE }, fg: if on { Color32::WHITE } else { theme::INK }, font: theme::nunito_b(14.0), min_h: 36.0, pad: 12.0, shadow: false };
                if chip(ui, o, &st).clicked() {
                    out = Some(if on { Value::Empty } else { Value::Choice(o.clone()) });
                }
            }
        });
    }
    out
}

pub fn tick(ui: &mut Ui, label: &str, on: bool, w: f32) -> bool {
    let g = ui.painter().layout_no_wrap(label.to_string(), theme::nunito(14.5), theme::INK);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 30.0), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let b = Rect::from_min_size(rect.left_center() - Vec2::new(0.0, 9.0), Vec2::splat(18.0));
    let p = ui.painter();
    let cr = CornerRadius::same(5);
    p.rect_filled(b, cr, if resp.hovered() { theme::INFO_TINT } else { Color32::WHITE });
    p.rect_stroke(b, cr, Stroke::new(2.0, theme::BROWN), StrokeKind::Inside);
    if on {
        // The brand tick: M2 6 l3 3 5-6 on a 12px box, 2.4px green, round caps.
        let c = b.center();
        let pts = [c + Vec2::new(-4.0, 0.0), c + Vec2::new(-1.0, 3.0), c + Vec2::new(4.0, -3.0)];
        p.add(egui::Shape::line(pts.to_vec(), Stroke::new(2.4, theme::PASS)));
        for q in pts {
            p.circle_filled(q, 1.2, theme::PASS);
        }
    }
    p.galley(Pos2::new(b.right() + 8.0, rect.center().y - g.size().y / 2.0), g, theme::INK);
    if resp.has_focus() {
        p.rect_stroke(b.expand(2.0), CornerRadius::same(7), Stroke::new(3.0, theme::FOCUS), StrokeKind::Outside);
    }
    resp.clicked()
}

/// Two-column checklist with green ticks.
pub fn checklist_field(ui: &mut Ui, id: egui::Id, items: &[String], current: &Value) -> Option<Value> {
    let mut checked: Vec<String> = match current {
        Value::Checks(v) => v.clone(),
        _ => vec![],
    };
    let mut changed = false;
    let col_w = ((ui.available_width() - 12.0) / 2.0).max(60.0);
    egui::Grid::new(id).num_columns(2).spacing([12.0, 4.0]).show(ui, |ui| {
        for pair in items.chunks(2) {
            for it in pair {
                let on = checked.contains(it);
                if tick(ui, it, on, col_w) {
                    changed = true;
                    if on {
                        checked.retain(|c| c != it);
                    } else {
                        checked.push(it.clone());
                    }
                }
            }
            ui.end_row();
        }
    });
    checked.sort_by_key(|c| items.iter().position(|i| i == c));
    changed.then_some(if checked.is_empty() { Value::Empty } else { Value::Checks(checked) })
}

/// Multiline text bound to a local buffer. Returns (edited, commit): `commit`
/// is true on focus loss or Ctrl+Enter, when the buffer should be logged.
/// Ctrl+Enter is consumed before the editor sees it, so it never adds a newline.
pub fn text_field(ui: &mut Ui, id: egui::Id, buf: &mut String) -> (bool, bool) {
    let focused = ui.memory(|m| m.has_focus(id));
    let ctrl_enter = focused && ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Enter));
    let r = ui.add(
        egui::TextEdit::multiline(buf)
            .id(id)
            .font(theme::nunito(16.0))
            .margin(egui::Margin::symmetric(11, 9))
            .desired_rows(1)
            .min_size(Vec2::new(0.0, 44.0))
            .desired_width(f32::INFINITY),
    );
    (r.changed(), r.lost_focus() || ctrl_enter)
}

/// Field label: bold name plus a small muted hint.
pub fn label_caption(ui: &mut Ui, name: &str, hint: &str) {
    let mut job = egui::text::LayoutJob::default();
    job.append(name, 0.0, egui::TextFormat::simple(theme::nunito_xb(13.0), theme::INK));
    job.append(hint, 4.0, egui::TextFormat::simple(theme::nunito_b(12.0), theme::MUTED));
    ui.label(job);
}

/// "**Name:** value" read-only line.
pub fn info_line(ui: &mut Ui, name: &str, value: &str) {
    let mut job = egui::text::LayoutJob::default();
    let fmt = |font| egui::TextFormat { line_height: Some(21.0), ..egui::TextFormat::simple(font, theme::INK) };
    job.append(&format!("{name}:"), 0.0, fmt(theme::nunito_xb(14.5)));
    job.append(value, 5.0, fmt(theme::nunito(14.5)));
    job.wrap.max_width = ui.available_width();
    ui.label(job);
}

/// The row ID heading, Fredoka 600 19px.
pub fn row_id(ui: &mut Ui, text: &str) {
    let mut job = egui::text::LayoutJob::default();
    job.append(text, 0.0, egui::TextFormat { line_height: Some(21.0), ..egui::TextFormat::simple(theme::fredoka(19.0), theme::INK) });
    job.wrap.max_width = ui.available_width();
    ui.label(job);
}

/// 28x28 header icon button: white, 2px outline, radius 9. `glyph` 0 = minimize, 1 = close.
pub fn icon_button(ui: &mut Ui, glyph: u8) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let p = ui.painter();
    let cr = CornerRadius::same(9);
    p.rect_filled(rect, cr, if resp.hovered() { theme::INFO_TINT } else { Color32::WHITE });
    p.rect_stroke(rect, cr, Stroke::new(2.0, theme::BROWN), StrokeKind::Inside);
    let c = rect.center();
    let st = Stroke::new(2.2, theme::INK);
    if glyph == 0 {
        p.line_segment([c + Vec2::new(-4.0, 0.0), c + Vec2::new(4.0, 0.0)], st);
    } else {
        p.line_segment([c + Vec2::new(-3.5, -3.5), c + Vec2::new(3.5, 3.5)], st);
        p.line_segment([c + Vec2::new(-3.5, 3.5), c + Vec2::new(3.5, -3.5)], st);
    }
    if resp.has_focus() {
        p.rect_stroke(rect.expand(2.0), CornerRadius::same(11), Stroke::new(3.0, theme::FOCUS), StrokeKind::Outside);
    }
    resp
}

/// Mascot-led notice: face, bold first line (what happened), second line (what it
/// means). `warn` uses the warn tint. Returns true when dismissed.
pub fn banner(ui: &mut Ui, art: &mut Art, face: Face, warn: bool, head: &str, body: &str, dismissible: bool) -> bool {
    let mut dismissed = false;
    egui::Frame::new()
        .fill(if warn { theme::WARN_TINT } else { theme::INFO_TINT })
        .stroke(Stroke::new(2.0, theme::BROWN))
        .corner_radius(CornerRadius::same(16))
        .inner_margin(egui::Margin::symmetric(12, 10))
        .show(ui, |ui| {
            let w = ui.available_width();
            ui.set_width(w);
            let text_w = w - 40.0 - 10.0 - if dismissible { 22.0 + 10.0 } else { 0.0 };
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(10.0, 0.0);
                let (r, _) = ui.allocate_exact_size(Vec2::splat(40.0), Sense::hover());
                art.paint(ui, Img::Face(face), r, false);
                ui.allocate_ui_with_layout(Vec2::new(text_w, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                    ui.set_min_width(text_w);
                    ui.spacing_mut().item_spacing.y = 0.0;
                    let lh = |font| egui::TextFormat { line_height: Some(20.0), ..egui::TextFormat::simple(font, theme::INK) };
                    let mut job = egui::text::LayoutJob::default();
                    job.append(head, 0.0, lh(theme::nunito_xb(14.5)));
                    job.wrap.max_width = text_w;
                    ui.label(job);
                    if !body.is_empty() {
                        let mut job = egui::text::LayoutJob::default();
                        job.append(body, 0.0, lh(theme::nunito(14.5)));
                        job.wrap.max_width = text_w;
                        ui.label(job);
                    }
                });
                if dismissible {
                    let (r, resp) = ui.allocate_exact_size(Vec2::splat(22.0), Sense::click());
                    let resp = resp.on_hover_text("Dismiss").on_hover_cursor(egui::CursorIcon::PointingHand);
                    let p = ui.painter();
                    let cr = CornerRadius::same(7);
                    p.rect_filled(r, cr, if resp.hovered() { Color32::WHITE } else { Color32::TRANSPARENT });
                    p.rect_stroke(r, cr, Stroke::new(2.0, theme::BROWN), StrokeKind::Inside);
                    let st = Stroke::new(2.0, theme::INK);
                    p.line_segment([r.center() + Vec2::new(-3.5, -3.5), r.center() + Vec2::new(3.5, 3.5)], st);
                    p.line_segment([r.center() + Vec2::new(-3.5, 3.5), r.center() + Vec2::new(3.5, -3.5)], st);
                    dismissed = resp.clicked();
                }
            });
        });
    dismissed
}

pub fn small(s: &str) -> egui::RichText {
    egui::RichText::new(s).font(theme::nunito(12.5))
}

/// Section heading, Fredoka 16.
pub fn section(ui: &mut Ui, text: &str) {
    ui.label(egui::RichText::new(text).font(theme::fredoka(16.0)));
}

/// Muted explanatory line, wrapped.
pub fn muted(ui: &mut Ui, text: &str) {
    ui.label(egui::RichText::new(text).font(theme::nunito(13.0)).color(theme::MUTED));
}

/// A row of small pills; returns the index clicked.
pub fn pill_row(ui: &mut Ui, labels: &[String], selected: usize) -> Option<usize> {
    let mut out = None;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::splat(6.0);
        for (i, l) in labels.iter().enumerate() {
            let on = i == selected;
            let st = ChipStyle { fill: if on { theme::INK } else { Color32::WHITE }, fg: if on { Color32::WHITE } else { theme::INK }, font: theme::nunito_b(14.0), min_h: 34.0, pad: 12.0, shadow: false };
            if chip(ui, l, &st).clicked() {
                out = Some(i);
            }
        }
    });
    out
}

/// Single-line text input with a hint.
pub fn text_input(ui: &mut Ui, id: egui::Id, buf: &mut String, hint: &str, width: f32) -> egui::Response {
    ui.add(
        egui::TextEdit::singleline(buf)
            .id(id)
            .hint_text(egui::RichText::new(hint).color(theme::MUTED))
            .font(theme::nunito(15.0))
            .margin(egui::Margin::symmetric(10, 8))
            .desired_width(width),
    )
}

/// A big choice on the welcome screen. `accent` fills it duck yellow.
pub fn choice_card(ui: &mut Ui, title: &str, desc: &str, badge: Option<&str>, accent: bool) -> egui::Response {
    let w = ui.available_width() - 4.0;
    let tg = ui.painter().layout_no_wrap(title.to_string(), theme::fredoka(17.0), theme::INK);
    let dg = ui.painter().layout(desc.to_string(), theme::nunito(13.5), theme::INK, w - 28.0);
    let h = 14.0 + tg.size().y + 4.0 + dg.size().y + 14.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let pressed = resp.is_pointer_button_down_on();
    let cr = CornerRadius::same(16);
    let mut body = rect;
    let p = ui.painter();
    if !pressed {
        p.rect_filled(body.translate(Vec2::splat(3.0)), cr, theme::BROWN);
    } else {
        body = body.translate(Vec2::splat(3.0));
    }
    let fill = if accent { theme::DUCK } else if resp.hovered() { theme::INFO_TINT } else { Color32::WHITE };
    p.rect_filled(body, cr, fill);
    p.rect_stroke(body, cr, Stroke::new(2.0, theme::BROWN), StrokeKind::Inside);
    let tpos = body.min + Vec2::new(14.0, 14.0);
    let tw = tg.size().x;
    p.galley(tpos, tg, theme::INK);
    if let Some(b) = badge {
        let g = p.layout_no_wrap(b.to_string(), theme::nunito_xb(11.5), Color32::WHITE);
        let size = g.size() + Vec2::new(14.0, 4.0);
        let pill = Rect::from_min_size(Pos2::new(tpos.x + tw + 10.0, tpos.y + 1.0), size);
        p.rect_filled(pill, CornerRadius::same(255), theme::INK);
        p.galley(pill.center() - g.size() / 2.0, g, Color32::WHITE);
    }
    p.galley(body.min + Vec2::new(14.0, h - 14.0 - dg.size().y), dg, theme::INK);
    if resp.has_focus() {
        p.rect_stroke(rect.expand(2.0), CornerRadius::same(18), Stroke::new(3.0, theme::FOCUS), StrokeKind::Outside);
    }
    resp
}

/// Dark monospace panel, like the landing page's demo log.
pub fn dark_frame() -> egui::Frame {
    egui::Frame::new().fill(theme::LOG_BG).corner_radius(CornerRadius::same(12)).inner_margin(egui::Margin::symmetric(12, 10))
}

pub fn mono(size: f32) -> egui::FontId {
    egui::FontId::new(size, egui::FontFamily::Monospace)
}

/// Header project switcher: a pill with the project name and a small caret.
pub fn switcher(ui: &mut Ui, text: &str, max_w: f32) -> egui::Response {
    let g = ui.painter().layout_no_wrap(text.to_string(), theme::fredoka(15.0), theme::INK);
    let w = (g.size().x + 14.0 + 22.0 + 8.0).min(max_w).max(60.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 30.0), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let p = ui.painter();
    let cr = CornerRadius::same(10);
    p.rect_filled(rect, cr, if resp.hovered() { theme::INFO_TINT } else { Color32::WHITE });
    p.rect_stroke(rect, cr, Stroke::new(2.0, theme::BROWN), StrokeKind::Inside);
    let clip = Rect::from_min_max(rect.min, Pos2::new(rect.right() - 24.0, rect.bottom()));
    p.with_clip_rect(clip).galley(Pos2::new(rect.left() + 10.0, rect.center().y - g.size().y / 2.0), g, theme::INK);
    let c = Pos2::new(rect.right() - 14.0, rect.center().y + 1.0);
    p.add(egui::Shape::convex_polygon(vec![c + Vec2::new(-4.5, -2.5), c + Vec2::new(4.5, -2.5), c + Vec2::new(0.0, 3.0)], theme::INK, Stroke::NONE));
    if resp.has_focus() {
        p.rect_stroke(rect.expand(2.0), CornerRadius::same(12), Stroke::new(3.0, theme::FOCUS), StrokeKind::Outside);
    }
    resp
}

/// One row of a menu. `checked` marks the current choice.
pub fn menu_item(ui: &mut Ui, text: &str, checked: bool) -> egui::Response {
    let g = ui.painter().layout_no_wrap(text.to_string(), if checked { theme::nunito_xb(14.5) } else { theme::nunito_b(14.5) }, theme::INK);
    let w = ui.available_width().max(g.size().x + 40.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 32.0), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let p = ui.painter();
    if resp.hovered() {
        p.rect_filled(rect, CornerRadius::same(8), theme::INFO_TINT);
    }
    if checked {
        let c = rect.left_center() + Vec2::new(14.0, 0.0);
        let pts = vec![c + Vec2::new(-4.0, 0.0), c + Vec2::new(-1.0, 3.0), c + Vec2::new(4.0, -3.0)];
        p.add(egui::Shape::line(pts, Stroke::new(2.4, theme::PASS)));
    }
    p.galley(Pos2::new(rect.left() + 28.0, rect.center().y - g.size().y / 2.0), g, theme::INK);
    resp
}

/// A number with a label in a status colour, for the run summary.
pub fn count_tile(ui: &mut Ui, label: &str, n: usize, fill: Color32, fg: Color32, w: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 62.0), Sense::hover());
    let p = ui.painter();
    let cr = CornerRadius::same(14);
    p.rect_filled(rect.translate(Vec2::splat(2.0)), cr, theme::BROWN);
    p.rect_filled(rect, cr, fill);
    p.rect_stroke(rect, cr, Stroke::new(2.0, theme::BROWN), StrokeKind::Inside);
    p.text(rect.center() + Vec2::new(0.0, -9.0), egui::Align2::CENTER_CENTER, n, theme::fredoka(24.0), fg);
    p.text(rect.center() + Vec2::new(0.0, 16.0), egui::Align2::CENTER_CENTER, label, theme::nunito_xb(12.5), fg);
}

/// A one-line warning inside a card.
pub fn banner_line(ui: &mut Ui, text: &str) {
    ui.label(egui::RichText::new(text).font(theme::nunito_b(13.0)).color(theme::FAIL));
}
