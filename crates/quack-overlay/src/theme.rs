use eframe::egui::{self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Stroke};
use std::sync::Arc;

use crate::logic::Status;

pub const CREAM: Color32 = Color32::from_rgb(0xFF, 0xF4, 0xD2);
/// Outlines and shadows.
pub const BROWN: Color32 = Color32::from_rgb(0x3A, 0x26, 0x22);
/// Body text.
pub const INK: Color32 = Color32::from_rgb(0x2E, 0x21, 0x1D);
pub const MUTED: Color32 = Color32::from_rgb(0x6A, 0x5A, 0x52);
pub const DUCK: Color32 = Color32::from_rgb(0xFF, 0xD4, 0x3B);
/// Keyboard focus ring.
pub const FOCUS: Color32 = Color32::from_rgb(0x3D, 0x5F, 0xC4);
pub const PASS: Color32 = Color32::from_rgb(0x24, 0x7A, 0x4B);
pub const FAIL: Color32 = Color32::from_rgb(0xC8, 0x41, 0x2F);
pub const BLOCKED: Color32 = Color32::from_rgb(0x6E, 0x56, 0xC2);
pub const SKIP: Color32 = Color32::from_rgb(0x7A, 0x6F, 0x67);
/// Dark panel for logs and config, as on the landing page.
pub const LOG_BG: Color32 = Color32::from_rgb(0x1D, 0x17, 0x14);
pub const LOG_FG: Color32 = Color32::from_rgb(0xF3, 0xE7, 0xD8);
pub const LOG_GREEN: Color32 = Color32::from_rgb(0x7E, 0xE2, 0xA5);
pub const LOG_RED: Color32 = Color32::from_rgb(0xFF, 0x9D, 0x8F);
pub const LOG_YELLOW: Color32 = Color32::from_rgb(0xFF, 0xD8, 0x6B);
pub const LOG_DIM: Color32 = Color32::from_rgb(0xA9, 0x9A, 0x8C);
pub const INFO_TINT: Color32 = Color32::from_rgb(0xFF, 0xF8, 0xE5);
pub const WARN_TINT: Color32 = Color32::from_rgb(0xFF, 0xE1, 0xDC);

/// Fredoka 600, also handed to the SVG rasteriser for the sleeping duck's "z".
pub const FREDOKA_TTF: &[u8] = include_bytes!("../assets/fonts/fredoka-600.ttf");

pub const FREDOKA: &str = "fredoka";
pub const NUNITO_B: &str = "nunito-b";
pub const NUNITO_XB: &str = "nunito-xb";

pub fn fredoka(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(FREDOKA.into()))
}
pub fn nunito(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}
pub fn nunito_b(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(NUNITO_B.into()))
}
pub fn nunito_xb(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(NUNITO_XB.into()))
}

/// Fill colour and whether the number text is white, per status.
pub fn status_fill(s: Status) -> (Color32, Color32) {
    match s {
        Status::Pass => (PASS, Color32::WHITE),
        Status::Fail => (FAIL, Color32::WHITE),
        Status::Blocked => (BLOCKED, Color32::WHITE),
        Status::Skip => (SKIP, Color32::WHITE),
        Status::Empty => (Color32::WHITE, INK),
        Status::Other => (DUCK, INK),
    }
}

fn fonts() -> FontDefinitions {
    let mut f = FontDefinitions::default();
    let mut add = |key: &str, bytes: &'static [u8]| {
        f.font_data.insert(key.to_string(), Arc::new(FontData::from_static(bytes)));
    };
    add("fredoka-600", FREDOKA_TTF);
    add("nunito-400", include_bytes!("../assets/fonts/nunito-sans-400.ttf"));
    add("nunito-700", include_bytes!("../assets/fonts/nunito-sans-700.ttf"));
    add("nunito-800", include_bytes!("../assets/fonts/nunito-sans-800.ttf"));
    f.families.entry(FontFamily::Proportional).or_default().insert(0, "nunito-400".into());
    let fb = f.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    for (name, key) in [(FREDOKA, "fredoka-600"), (NUNITO_B, "nunito-700"), (NUNITO_XB, "nunito-800")] {
        let mut v = vec![key.to_string()];
        v.extend(fb.iter().filter(|k| !k.starts_with("nunito-400")).cloned());
        f.families.insert(FontFamily::Name(name.into()), v);
    }
    f
}

pub fn apply(ctx: &egui::Context) {
    ctx.set_fonts(fonts());
    let mut v = egui::Visuals::light();
    v.override_text_color = Some(INK);
    v.panel_fill = Color32::TRANSPARENT;
    v.window_fill = CREAM;
    v.faint_bg_color = CREAM;
    v.window_stroke = Stroke::new(2.0, BROWN);
    v.window_corner_radius = CornerRadius::same(14);
    v.popup_shadow = egui::Shadow::NONE;
    v.window_shadow = egui::Shadow::NONE;
    v.extreme_bg_color = Color32::WHITE;
    v.selection.bg_fill = DUCK.gamma_multiply(0.6);
    v.selection.stroke = Stroke::new(2.0, BROWN);
    v.text_cursor.stroke = Stroke::new(2.0, INK);
    let r = CornerRadius::same(11);
    for w in [&mut v.widgets.noninteractive, &mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
        w.corner_radius = r;
        w.bg_stroke = Stroke::new(2.0, BROWN);
        w.fg_stroke.color = INK;
        w.bg_fill = Color32::WHITE;
        w.weak_bg_fill = Color32::WHITE;
    }
    v.widgets.noninteractive.bg_stroke = Stroke::new(2.0, BROWN);
    v.widgets.hovered.weak_bg_fill = Color32::WHITE;
    v.widgets.hovered.bg_fill = Color32::WHITE;
    v.widgets.hovered.bg_stroke = Stroke::new(2.0, Color32::from_rgb(0x1A, 0x10, 0x0D));
    ctx.set_visuals(v);
    ctx.global_style_mut(|s| {
        s.spacing.item_spacing = egui::vec2(8.0, 12.0);
        s.spacing.button_padding = egui::vec2(10.0, 6.0);
        s.text_styles.insert(egui::TextStyle::Body, nunito(14.5));
        s.text_styles.insert(egui::TextStyle::Button, nunito_b(14.0));
        s.text_styles.insert(egui::TextStyle::Small, nunito(12.0));
    });
}
