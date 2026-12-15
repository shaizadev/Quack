//! The main window: a normal, resizable window (full screen, minimize to the
//! taskbar) with the sheet library, the tour and the sheet editor. The floating
//! card stays the root viewport, so it keeps repainting while this window is
//! minimized; this window is an immediate viewport drawn from the root's frame.
use std::path::{Path, PathBuf};

use eframe::egui::{self, CornerRadius, Frame, Margin, Rect, RichText, Sense, Ui, Vec2, ViewportBuilder, ViewportCommand, ViewportId};
use quack_core::create::{self, NewColumn};
use quack_core::ColumnKind;

use crate::app::QuackApp;
use crate::art::Img;
use crate::logic::{Face, Status};
use crate::{theme, widgets};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Id,
    Info,
    Choice,
    Checklist,
    Text,
}

impl Kind {
    const ALL: [Kind; 5] = [Kind::Id, Kind::Info, Kind::Choice, Kind::Checklist, Kind::Text];
    fn label(self) -> &'static str {
        match self {
            Kind::Id => "ID",
            Kind::Info => "Detail",
            Kind::Choice => "Choice",
            Kind::Checklist => "Checklist",
            Kind::Text => "Text",
        }
    }
    fn help(self) -> &'static str {
        match self {
            Kind::Id => "names each test case (TC-1, TC-2…)",
            Kind::Info => "shown to the tester, written by you",
            Kind::Choice => "pick one, like Pass or Fail",
            Kind::Checklist => "tick several",
            Kind::Text => "free notes while testing",
        }
    }
}

pub(crate) struct EdCol {
    name: String,
    kind: Kind,
    /// Choice options or checklist items, comma separated.
    options: String,
}

/// A sheet open in the editor: columns and cells as written in the file.
pub(crate) struct Doc {
    path: Option<PathBuf>,
    name: String,
    cols: Vec<EdCol>,
    /// One cell per column, in column order.
    rows: Vec<Vec<String>>,
    dirty: bool,
    error: Option<String>,
    /// The worksheet shown, and all the workbook has; none for a CSV.
    tab: Option<String>,
    tabs: Vec<String>,
}

fn opts(s: &str) -> Vec<String> {
    s.split(',').map(|o| o.trim().to_string()).filter(|o| !o.is_empty()).collect()
}

impl Doc {
    fn new_sheet() -> Self {
        let c = |name: &str, kind, options: &str| EdCol { name: name.into(), kind, options: options.into() };
        Doc {
            path: None,
            name: "Test plan".into(),
            cols: vec![
                c("ID", Kind::Id, ""),
                c("Scenario", Kind::Info, ""),
                c("Steps", Kind::Info, ""),
                c("Expected", Kind::Info, ""),
                c("Result", Kind::Choice, "Pass, Fail, Blocked, Skip"),
                c("Notes", Kind::Text, ""),
            ],
            rows: vec![vec!["TC-1".into(), String::new(), String::new(), String::new(), String::new(), String::new()]],
            dirty: false,
            error: None,
            tab: None,
            tabs: vec![],
        }
    }

    fn load(path: &Path, tab: Option<&str>) -> quack_core::Result<Self> {
        let (cols, rows, tab) = create::read_table(path, tab)?;
        let cols = cols
            .into_iter()
            .map(|c| match c.kind {
                ColumnKind::Id => EdCol { name: c.name, kind: Kind::Id, options: String::new() },
                ColumnKind::Info => EdCol { name: c.name, kind: Kind::Info, options: String::new() },
                ColumnKind::Text => EdCol { name: c.name, kind: Kind::Text, options: String::new() },
                ColumnKind::Enum { options } => EdCol { name: c.name, kind: Kind::Choice, options: options.join(", ") },
                ColumnKind::Checklist { items } => EdCol { name: c.name, kind: Kind::Checklist, options: items.join(", ") },
            })
            .collect::<Vec<_>>();
        let n = cols.len();
        let rows = rows.into_iter().map(|mut r| { r.resize(n, String::new()); r }).collect();
        Ok(Doc { path: Some(path.to_path_buf()), name: stem(path), cols, rows, dirty: false, error: None, tab, tabs: quack_core::tabs(path)? })
    }

    /// Excel and ODS are shown here but written only as a CSV copy.
    fn read_only(&self) -> bool {
        self.path.as_ref().is_some_and(|p| !p.extension().is_some_and(|e| e.eq_ignore_ascii_case("csv")))
    }

    fn title(&self) -> String {
        self.path.as_deref().map_or_else(|| self.name.clone(), stem)
    }

    fn save_to(&mut self, path: &Path) -> bool {
        let cols: Vec<NewColumn> = self
            .cols
            .iter()
            .map(|c| NewColumn {
                name: c.name.clone(),
                kind: match c.kind {
                    Kind::Id => ColumnKind::Id,
                    Kind::Info => ColumnKind::Info,
                    Kind::Text => ColumnKind::Text,
                    Kind::Choice => ColumnKind::Enum { options: opts(&c.options) },
                    Kind::Checklist => ColumnKind::Checklist { items: opts(&c.options) },
                },
            })
            .collect();
        let rows: Vec<Vec<String>> = self.rows.iter().filter(|r| r.iter().any(|v| !v.trim().is_empty())).cloned().collect();
        match create::create_sheet(path, &cols, &rows) {
            Ok(()) => {
                self.path = Some(path.to_path_buf());
                self.name = stem(path);
                (self.tab, self.tabs) = (None, vec![]);
                self.dirty = false;
                self.error = None;
                true
            }
            Err(e) => {
                self.error = Some(e.to_string());
                false
            }
        }
    }

    fn add_row(&mut self) {
        let mut r = vec![String::new(); self.cols.len()];
        if let Some(i) = self.cols.iter().position(|c| c.kind == Kind::Id) {
            r[i] = create::next_id(&self.rows.iter().map(|r| r[i].clone()).collect::<Vec<_>>());
        }
        self.rows.push(r);
        self.dirty = true;
    }
}

fn stem(p: &Path) -> String {
    p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

const TOUR: [(Face, &str, &str); 6] = [
    (Face::Hello, "Hi, I'm Quack.", "Write your test sheet in this window. Then test it in a small card that floats over the app you're testing, one test case at a time."),
    (Face::Think, "This is your test card.", "While you test, I sit over your app and stay quiet, so you can see through me. Point at me and I come forward."),
    (Face::Happy, "Try it.", "Pick a result with a click or the 1 to 4 keys. J and K move between test cases. After a pick I move on by myself."),
    (Face::Wink, "Make it yours.", "Drag any edge of the card to resize it: it snaps to Pill, Compact, Regular and Large. Ctrl+M tucks it into the screen edge. Set how faded it gets in the Test card panel."),
    (Face::Wink, "Your sheet stays yours.", "Results are written to a copy next to your sheet. They follow each test case's ID, so you can re-sort the sheet safely."),
    (Face::Happy, "Let's start.", "Make a sheet here, or bring one you already have."),
];

/// The tour's practice sheet: three test cases, results kept only on screen.
#[derive(Default)]
pub(crate) struct Demo {
    row: usize,
    picks: [Option<usize>; 3],
}

const DEMO_CASES: [(&str, &str, &str); 3] = [
    ("TC-1", "Sign in with a saved password", "lands on the dashboard"),
    ("TC-2", "Apply promo code SAVE10", "total drops 10%"),
    ("TC-3", "Log out from the menu", "back on the sign-in page"),
];
const DEMO_OPTIONS: [&str; 4] = ["Pass", "Fail", "Blocked", "Skip"];

impl Demo {
    fn pick(&mut self, n: usize) {
        let p = &mut self.picks[self.row];
        *p = if *p == Some(n) { None } else { Some(n) };
        if p.is_some() && self.row < 2 {
            self.row += 1;
        }
    }

    fn say(&self) -> &'static str {
        let last = self.picks.iter().rev().flatten().next();
        match (self.picks.iter().all(Option::is_some), last) {
            (true, _) => "All three have a result. That's the whole loop.",
            (_, None) => "Your turn: press 1 for Pass.",
            (_, Some(1)) => "A fail. In the card, add a note to say what broke.",
            _ => "Next one, then.",
        }
    }

    fn face(&self) -> Face {
        match self.picks.iter().rev().flatten().next() {
            Some(1) => Face::Worried,
            Some(0) | None => Face::Happy,
            _ => Face::Think,
        }
    }
}

/// A demo card in the real card's style. `size` 0 = pill, 1 = compact, 2 = regular.
fn demo_card(ui: &mut Ui, demo: &mut Demo, size: usize, alpha: f32) {
    let w = [300.0, 320.0, 380.0][size];
    let h = [52.0, 220.0, 300.0][size];
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, h + 10.0), Sense::hover());
    let card = Rect::from_min_size(rect.min, Vec2::new(w, h));
    let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(card.shrink2(Vec2::new(14.0, if size == 0 { 10.0 } else { 12.0 }))));
    ui.multiply_opacity(alpha);
    let cr = CornerRadius::same(if size == 0 { 16 } else { 22 });
    ui.painter().rect_filled(card.translate(Vec2::new(0.0, 8.0)).shrink2(Vec2::new(6.0, 0.0)), cr, theme::SHADOW);
    ui.painter().rect_filled(card, cr, theme::CARD);
    let (id, scenario, expected) = DEMO_CASES[demo.row];
    let mut picked = None;
    let colors = [theme::PASS, theme::FAIL, theme::BLOCKED, theme::SKIP];
    let mut buttons = |ui: &mut Ui, letters: bool, bw: f32| {
        for (i, o) in DEMO_OPTIONS.iter().enumerate() {
            let on = demo.picks[demo.row] == Some(i);
            let text = if letters { o[..1].to_string() } else { o.to_string() };
            let b = egui::Button::new(RichText::new(text).font(theme::nunito_xb(12.5)).color(if on { egui::Color32::WHITE } else { theme::INK }))
                .fill(if on { colors[i] } else { theme::FOG })
                .corner_radius(CornerRadius::same(10))
                .min_size(Vec2::new(bw, if letters { 30.0 } else { 34.0 }));
            if ui.add(b).clicked() {
                picked = Some(i);
            }
        }
    };
    if size == 0 {
        ui.horizontal_centered(|ui| {
            ui.label(RichText::new(id).font(theme::display(15.0)));
            ui.label(RichText::new(format!("{}/3", demo.row + 1)).font(theme::nunito_b(12.0)).color(theme::MUTED));
            ui.add_space(ui.available_width() - 4.0 * 34.0);
            ui.spacing_mut().item_spacing.x = 4.0;
            buttons(ui, true, 30.0);
        });
    } else {
        ui.spacing_mut().item_spacing.y = 8.0;
        ui.horizontal(|ui| {
            ui.label(RichText::new(id).font(theme::display(17.0)));
            ui.label(RichText::new(format!("{} of 3", demo.row + 1)).font(theme::nunito_b(12.5)).color(theme::MUTED));
        });
        ui.label(RichText::new(scenario).font(theme::nunito_xb(14.5)));
        ui.label(RichText::new(format!("Expect: {expected}")).font(theme::nunito(13.0)).color(theme::MUTED));
        if size == 2 {
            Frame::new().fill(theme::FOG).corner_radius(CornerRadius::same(10)).inner_margin(Margin::same(8)).show(&mut ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new("1. Open the app\n2. Follow the scenario\n3. Compare with what's expected").font(theme::nunito(12.5)));
            });
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 5.0;
            let bw = (ui.available_width() - 15.0) / 4.0;
            buttons(ui, false, bw);
        });
        Frame::new().fill(theme::FOG).corner_radius(CornerRadius::same(10)).inner_margin(Margin::symmetric(10, 7)).show(&mut ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new("Add a note…").font(theme::nunito(13.0)).color(theme::MUTED));
        });
    }
    if let Some(i) = picked {
        demo.pick(i);
    }
}

pub(crate) const MAIN_ID: &str = "quack-main";

impl QuackApp {
    /// The test card's settings, in a window of their own so the sheet keeps the main window's width.
    pub(crate) fn card_settings_window(&mut self, ctx: &egui::Context) {
        if !self.card_settings_open {
            return;
        }
        let builder = ViewportBuilder::default().with_title("Settings").with_icon(crate::window_icon()).with_inner_size([380.0, 780.0]).with_min_inner_size([340.0, 420.0]);
        ctx.show_viewport_immediate(ViewportId::from_hash_of("quack-card-settings"), builder, |ui, _| {
            if ui.ctx().input(|i| i.viewport().close_requested()) {
                self.card_settings_open = false;
            }
            egui::CentralPanel::default().frame(Frame::new().fill(theme::CARD).inner_margin(Margin::same(20))).show(ui, |ui| {
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    ui.label(RichText::new("Test card").font(theme::display(18.0)));
                    self.card_settings_ui(ui);
                    ui.add_space(14.0);
                    ui.separator();
                    ui.add_space(8.0);
                    self.openproject_settings_ui(ui);
                });
            });
        });
    }

    /// Draw the main window, if open. Call once per frame from the root's `ui`.
    pub(crate) fn main_window(&mut self, ctx: &egui::Context) {
        if !self.main_open {
            return;
        }
        let builder = ViewportBuilder::default().with_title("Quack").with_icon(crate::window_icon()).with_inner_size([1100.0, 720.0]).with_min_inner_size([760.0, 520.0]);
        ctx.show_viewport_immediate(ViewportId::from_hash_of(MAIN_ID), builder, |ui, _| {
            let vctx = ui.ctx().clone();
            if vctx.input(|i| i.viewport().close_requested()) {
                if self.leave_doc() {
                    self.main_open = false;
                } else {
                    vctx.send_viewport_cmd(ViewportCommand::CancelClose);
                }
            }
            if vctx.input(|i| i.key_pressed(egui::Key::F11)) {
                let fs = vctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
                vctx.send_viewport_cmd(ViewportCommand::Fullscreen(!fs));
            }
            if vctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::S)) {
                self.save_doc();
            }
            self.main_panels(ui);
        });
    }

    /// The library on the left, the tour, editor or empty page on the right.
    pub(crate) fn main_panels(&mut self, ui: &mut Ui) {
        egui::Panel::left("library").resizable(false).default_size(240.0).frame(Frame::new().fill(theme::CARD).inner_margin(Margin::same(14))).show(ui, |ui| self.library_ui(ui));
        egui::CentralPanel::default().frame(Frame::new().fill(theme::FOG).inner_margin(Margin::same(20))).show(ui, |ui| {
            if let Some(step) = self.tour {
                self.tour_ui(ui, step);
            } else if self.doc.is_some() {
                self.editor_ui(ui);
            } else {
                self.empty_ui(ui);
            }
        });
    }

    fn library_ui(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::hover());
            self.art.paint(ui, Img::Mark, r);
            ui.label(RichText::new("Quack").font(theme::display(20.0)));
        });
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if widgets::button(ui, "New sheet", true).clicked() {
                self.new_doc();
            }
            if widgets::button(ui, "Open…", false).clicked() {
                self.pick_doc();
            }
        });
        ui.add_space(10.0);
        ui.label(RichText::new("Recent sheets").font(theme::nunito_xb(12.0)).color(theme::MUTED));
        if self.progress.is_empty() && !self.recent_sheets.is_empty() {
            self.refresh_progress();
        }
        let mut open = None;
        let mut forget = None;
        egui::ScrollArea::vertical().max_height(ui.available_height() - 40.0).show(ui, |ui| {
            for p in &self.recent_sheets {
                let current = self.doc.as_ref().and_then(|d| d.path.as_ref()) == Some(p);
                let st = self.statuses_for(p);
                let (rect, r) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 46.0), Sense::click());
                let painter = ui.painter();
                if current || r.hovered() {
                    painter.rect_filled(rect, CornerRadius::same(10), if current { theme::FOG } else { theme::HOVER.gamma_multiply(0.5) });
                }
                let inner = rect.shrink2(Vec2::new(10.0, 8.0));
                painter.with_clip_rect(inner.with_max_x(inner.right() - 40.0)).text(inner.left_top(), egui::Align2::LEFT_TOP, stem(p), theme::nunito_b(14.0), theme::INK);
                if !st.is_empty() {
                    let done = st.iter().filter(|s| **s != Status::Empty).count();
                    painter.text(inner.right_top(), egui::Align2::RIGHT_TOP, format!("{done}/{}", st.len()), theme::nunito_b(12.0), theme::MUTED);
                }
                strip(painter, Rect::from_min_size(egui::pos2(inner.left(), inner.bottom() - 5.0), Vec2::new(inner.width(), 5.0)), &st);
                let r = r.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(p.display().to_string());
                if r.clicked() {
                    open = Some(p.clone());
                }
                r.context_menu(|ui| {
                    if ui.button("Remove from list").clicked() {
                        forget = Some(p.clone());
                    }
                });
            }
            if self.recent_sheets.is_empty() {
                widgets::muted(ui, "Sheets you open or make show up here.");
            }
        });
        if let Some(p) = forget {
            self.recent_sheets.retain(|x| *x != p);
        }
        if let Some(p) = open {
            self.open_doc(&p, None);
        }
        ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
            if ui.link(RichText::new("Take the tour").font(theme::nunito_b(12.5)).color(theme::MUTED)).clicked() {
                self.tour = Some(0);
            }
        });
    }

    /// The tour: Quack talks while a live demo card shows what it means.
    fn tour_ui(&mut self, ui: &mut Ui, step: usize) {
        let (face, title, body) = TOUR[step];
        let last = step == TOUR.len() - 1;
        let ctx = ui.ctx().clone();
        let t = ctx.input(|i| i.time);
        if step == 2 {
            let keys = ctx.input(|i| [egui::Key::Num1, egui::Key::Num2, egui::Key::Num3, egui::Key::Num4, egui::Key::J, egui::Key::K].map(|k| i.key_pressed(k)));
            for (n, pressed) in keys.into_iter().enumerate() {
                if pressed {
                    match n {
                        0..=3 => self.demo.pick(n),
                        4 => self.demo.row = (self.demo.row + 1).min(2),
                        _ => self.demo.row = self.demo.row.saturating_sub(1),
                    }
                }
            }
        }
        ui.vertical_centered(|ui| {
            ui.set_max_width(620.0);
            ui.add_space((ui.available_height() - 560.0).max(0.0) / 2.0);
            // The stage: what Quack is talking about.
            let (stage, _) = ui.allocate_exact_size(Vec2::new(ui.available_width().min(560.0), 300.0), Sense::hover());
            let mut sui = ui.new_child(egui::UiBuilder::new().max_rect(stage).layout(egui::Layout::top_down(egui::Align::Center)));
            match step {
                1 => {
                    ctx.request_repaint_after(std::time::Duration::from_millis(50));
                    let hovering = (t % 4.0) > 1.8 && (t % 4.0) < 3.6;
                    let alpha = ctx.animate_value_with_time(egui::Id::unique("tour-fade"), if hovering { 1.0 } else { 0.35 }, if hovering { 0.12 } else { 0.4 });
                    sui.painter().rect_filled(stage, CornerRadius::same(18), egui::Color32::from_rgb(0xE4, 0xE7, 0xEC));
                    for (y, h, wf) in [(20.0, 12.0, 0.25), (44.0, 60.0, 0.92), (116.0, 40.0, 0.6), (168.0, 60.0, 0.92)] {
                        sui.painter().rect_filled(Rect::from_min_size(stage.min + Vec2::new(20.0, y), Vec2::new((stage.width() - 40.0) * wf, h)), CornerRadius::same(8), egui::Color32::WHITE);
                    }
                    let mut cui = sui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_size(stage.right_bottom() - Vec2::new(336.0, 236.0), Vec2::new(320.0, 230.0))));
                    let mut d = Demo::default();
                    demo_card(&mut cui, &mut d, 1, alpha);
                    let label = if hovering { "Pointer on the card: 100%" } else { "Quiet: 35%" };
                    sui.painter().text(stage.min + Vec2::new(16.0, 14.0), egui::Align2::LEFT_TOP, label, theme::nunito_xb(12.0), theme::INK);
                }
                2 => demo_card(&mut sui, &mut self.demo, 1, 1.0),
                3 => {
                    ctx.request_repaint_after(std::time::Duration::from_millis(200));
                    let i = ((t / 1.6) as usize) % 4;
                    let mut d = Demo::default();
                    sui.add_space(20.0);
                    if i < 3 {
                        demo_card(&mut sui, &mut d, i, 1.0);
                        sui.label(RichText::new(["Pill · 300 × 52", "Compact · 320 × 236", "Regular · 380 × 440"][i]).font(theme::nunito_xb(13.0)).color(theme::MUTED));
                    } else {
                        let (r, _) = sui.allocate_exact_size(Vec2::new(100.0, 160.0), Sense::hover());
                        self.art.paint(&sui, Img::Peek, r);
                        sui.label(RichText::new("Tucked into the screen edge (Ctrl+M)").font(theme::nunito_xb(13.0)).color(theme::MUTED));
                    }
                }
                _ => {
                    let (r, _) = sui.allocate_exact_size(Vec2::splat(180.0), Sense::hover());
                    self.art.paint(&sui, Img::Face(face), r);
                }
            }
            ui.add_space(12.0);
            // Quack's speech bubble.
            ui.horizontal(|ui| {
                if step != 0 {
                    let (r, _) = ui.allocate_exact_size(Vec2::new(76.0, 72.0), Sense::hover());
                    self.art.paint(ui, Img::Face(if step == 2 { self.demo.face() } else { face }), r);
                }
                Frame::new().fill(theme::CARD).corner_radius(CornerRadius::same(18)).inner_margin(Margin::same(16)).show(ui, |ui| {
                    ui.set_width(ui.available_width() - 32.0);
                    ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                        ui.label(RichText::new(title).font(theme::display(26.0)));
                        ui.label(RichText::new(body).font(theme::nunito(15.0)).color(theme::MUTED));
                        if step == 2 {
                            ui.label(RichText::new(self.demo.say()).font(theme::nunito_xb(13.5)));
                        }
                    });
                });
            });
            ui.add_space(10.0);
            if last {
                ui.horizontal(|ui| {
                    let w = (ui.available_width() - 10.0) / 2.0;
                    ui.allocate_ui(Vec2::new(w, 90.0), |ui| {
                        if widgets::choice_card(ui, "Create a new sheet", "Start from a template and write your test cases.", None, true).clicked() {
                            self.new_doc();
                        }
                    });
                    ui.allocate_ui(Vec2::new(w, 90.0), |ui| {
                        if widgets::choice_card(ui, "Open a sheet I have", "CSV, Excel or ODS.", None, false).clicked() {
                            self.pick_doc();
                        }
                    });
                });
            }
            ui.horizontal(|ui| {
                for i in 0..TOUR.len() {
                    let (r, _) = ui.allocate_exact_size(Vec2::new(if i == step { 18.0 } else { 7.0 }, 7.0), Sense::hover());
                    ui.painter().rect_filled(r, CornerRadius::same(4), if i == step { theme::INK } else { theme::HOVER });
                }
                if ui.link(RichText::new(if last { "Close the tour" } else { "Skip the tour" }).font(theme::nunito_b(12.5)).color(theme::MUTED)).clicked() {
                    self.tour = None;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if !last && widgets::button(ui, "Next", true).clicked() {
                        self.tour = Some(step + 1);
                    }
                    if step > 0 && widgets::button(ui, "Back", false).clicked() {
                        self.tour = Some(step - 1);
                    }
                });
            });
        });
    }

    fn empty_ui(&mut self, ui: &mut Ui) {
        ui.vertical_centered(|ui| {
            ui.add_space((ui.available_height() - 320.0).max(0.0) / 2.0);
            let (r, _) = ui.allocate_exact_size(Vec2::splat(150.0), Sense::hover());
            self.art.paint(ui, Img::Face(Face::Open), r);
            ui.label(RichText::new("Pick a sheet, or make one").font(theme::display(24.0)));
            widgets::muted(ui, "Write test cases here. Test them in the floating card, over the app you're testing.");
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.add_space((ui.available_width() - 260.0).max(0.0) / 2.0);
                if widgets::button(ui, "New sheet", true).clicked() {
                    self.new_doc();
                }
                if widgets::button(ui, "Open a sheet", false).clicked() {
                    self.pick_doc();
                }
            });
        });
    }

    pub(crate) fn editor_ui(&mut self, ui: &mut Ui) {
        let mut save = false;
        let mut test = false;
        let mut settings = false;
        let mut tab = None;
        let mut bug_row: Option<usize> = None;
        let results = self.doc.as_ref().and_then(|d| d.path.clone()).map(|p| self.statuses_for(&p)).unwrap_or_default();
        let Some(d) = self.doc.as_mut() else { return };
        let read_only = d.read_only();
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(RichText::new(format!("{}{}", d.title(), if d.dirty { " •" } else { "" })).font(theme::display(24.0)));
                widgets::muted(ui, &d.path.as_ref().and_then(|p| p.parent()).map_or("Not saved yet".into(), |p| p.display().to_string()));
                if d.tabs.len() > 1 {
                    egui::ComboBox::from_id_salt("tab").selected_text(format!("Tab: {}", d.tab.as_deref().unwrap_or_default())).width(220.0).show_ui(ui, |ui| {
                        for t in &d.tabs {
                            if ui.selectable_label(d.tab.as_ref() == Some(t), t).clicked() && d.tab.as_ref() != Some(t) {
                                tab = d.path.clone().zip(Some(t.clone()));
                            }
                        }
                    });
                }
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                test = widgets::button(ui, "Test in the card", true).on_hover_text("Save, then open it in the floating card").clicked();
                save = widgets::button(ui, if read_only { "Save as CSV…" } else { "Save" }, false).on_hover_text("Ctrl+S").clicked();
                if widgets::button(ui, "Settings", false).on_hover_text("The test card and OpenProject").clicked() {
                    settings = true;
                }
                ui.add_enabled_ui(!read_only, |ui| {
                    if widgets::button(ui, "Add column", false).clicked() {
                        d.cols.push(EdCol { name: format!("Column {}", d.cols.len() + 1), kind: Kind::Info, options: String::new() });
                        d.rows.iter_mut().for_each(|r| r.push(String::new()));
                        d.dirty = true;
                    }
                    if widgets::button(ui, "Add test case", false).clicked() {
                        d.add_row();
                    }
                });
            });
        });
        let aligned = results.len() == d.rows.len() && !d.dirty;
        if !results.is_empty() {
            ui.horizontal(|ui| {
                let w = (ui.available_width() - 24.0) / 4.0;
                for (label, k, c) in [("Passed", Status::Pass, theme::PASS), ("Failed", Status::Fail, theme::FAIL), ("Blocked", Status::Blocked, theme::BLOCKED), ("To do", Status::Empty, theme::INK)] {
                    Frame::new().fill(theme::CARD).corner_radius(CornerRadius::same(12)).inner_margin(Margin::symmetric(12, 8)).show(ui, |ui| {
                        ui.set_width(w - 24.0);
                        ui.label(RichText::new(label).font(theme::nunito_b(12.0)).color(theme::MUTED));
                        ui.label(RichText::new(results.iter().filter(|s| **s == k).count().to_string()).font(theme::display(22.0)).color(c));
                    });
                }
            });
        }
        let failed: Vec<(usize, String, String)> = if aligned { failed_rows(d, &results) } else { vec![] };
        if !failed.is_empty() {
            Frame::new().fill(theme::WARN_TINT).corner_radius(CornerRadius::same(14)).inner_margin(Margin::symmetric(12, 8)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new(format!("{} failed. File each in OpenProject.", failed.len())).font(theme::nunito_xb(13.5)));
                egui::ScrollArea::vertical().id_salt("failed").max_height(96.0).auto_shrink([false, true]).show(ui, |ui| {
                    for (ri, id, what) in &failed {
                        ui.horizontal(|ui| {
                            if widgets::button(ui, "File bug", false).clicked() {
                                bug_row = Some(*ri);
                            }
                            ui.add(egui::Label::new(RichText::new(format!("{id}  {what}")).font(theme::nunito_b(13.0))).truncate());
                        });
                    }
                });
            });
        }
        if read_only {
            widgets::banner_line(ui, "Excel and ODS sheets aren't changed here. Save as CSV to edit a copy; you can still test this one in the card.");
        }
        if let Some(e) = &d.error {
            widgets::banner_line(ui, &format!("Couldn't save: {e}"));
        }
        widgets::muted(ui, "You write the Detail columns. Testers fill Choice, Checklist and Text while testing.");
        ui.add_space(6.0);
        Frame::new().fill(theme::CARD).corner_radius(CornerRadius::same(18)).inner_margin(Margin::same(12)).show(ui, |ui| {
            ui.add_enabled_ui(!read_only, |ui| {
                egui::ScrollArea::both().auto_shrink([false, false]).show(ui, |ui| grid(ui, d, if aligned { &results } else { &[] }));
            });
        });
        if save {
            self.save_doc();
        }
        if settings {
            self.card_settings_open = true;
        }
        if let Some(ri) = bug_row {
            self.file_bug_from_doc(ui.ctx(), ri);
        }
        if let Some((p, t)) = tab {
            self.open_doc(&p, Some(&t));
            return;
        }
        if test {
            self.test_doc();
        }
    }

    /// File a bug for row `ri` of the sheet in the editor. When the card has the sheet open its
    /// values (notes, run details) are used; otherwise the file's own cells.
    fn file_bug_from_doc(&mut self, ctx: &egui::Context, ri: usize) {
        let Some(d) = &self.doc else { return };
        let Some(p) = d.path.clone() else { return };
        if self.live(&p).is_some_and(|l| l.session.row_count() == d.rows.len()) {
            if let Some(draft) = self.draft_for(ri) {
                self.begin_bug(ctx, draft);
            }
            return;
        }
        let cols: Vec<(String, ColumnKind)> = d
            .cols
            .iter()
            .map(|c| {
                let kind = match c.kind {
                    Kind::Id => ColumnKind::Id,
                    Kind::Info => ColumnKind::Info,
                    Kind::Text => ColumnKind::Text,
                    Kind::Choice => ColumnKind::Enum { options: opts(&c.options) },
                    Kind::Checklist => ColumnKind::Checklist { items: opts(&c.options) },
                };
                (c.name.clone(), kind)
            })
            .collect();
        let Some(cells) = d.rows.get(ri) else { return };
        let dctx = crate::bugs::DraftCtx {
            sheet: p.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(),
            tab: d.tab.clone().unwrap_or_default(),
            ..Default::default()
        };
        let draft = crate::bugs::draft_from_cells(&cols, cells, ri + 1, &dctx);
        self.begin_bug(ctx, draft);
    }

    // ---------- actions ----------

    fn new_doc(&mut self) {
        if self.leave_doc() {
            self.doc = Some(Doc::new_sheet());
            self.tour = None;
        }
    }

    fn pick_doc(&mut self) {
        if let Some(p) = rfd::FileDialog::new().add_filter("Spreadsheets", &["csv", "xlsx", "xls", "ods"]).pick_file() {
            self.open_doc(&p, None);
        }
    }

    /// Open a sheet in the editor: `tab` of a workbook, else the tab last shown, else Quack's pick.
    pub(crate) fn open_doc(&mut self, p: &Path, tab: Option<&str>) {
        if tab.is_none() && self.doc.as_ref().and_then(|d| d.path.as_deref()) == Some(p) {
            self.tour = None;
            return;
        }
        if !self.leave_doc() {
            return;
        }
        let last = self.tabs.get(p).map(String::as_str);
        // The tab last shown may be gone from the file by now.
        match Doc::load(p, tab.or(last)).or_else(|e| if tab.is_none() && last.is_some() { Doc::load(p, None) } else { Err(e) }) {
            Ok(d) => {
                if let Some(t) = &d.tab {
                    self.tabs.insert(p.to_path_buf(), t.clone());
                }
                self.doc = Some(d);
                self.tour = None;
                self.remember(p);
                self.refresh_progress();
            }
            Err(e) => {
                if !p.exists() {
                    self.recent_sheets.retain(|x| x != p);
                }
                rfd::MessageDialog::new().set_title("Couldn't open the sheet").set_description(format!("{}: {e}", p.display())).show();
            }
        }
    }

    /// Save the open sheet; a new one (or an Excel/ODS one) asks where, as CSV. Returns the path written.
    fn save_doc(&mut self) -> Option<PathBuf> {
        let d = self.doc.as_mut()?;
        let target = match &d.path {
            Some(p) if !d.read_only() => p.clone(),
            _ => rfd::FileDialog::new().add_filter("CSV", &["csv"]).set_file_name(format!("{}.csv", d.title())).save_file()?,
        };
        if !d.save_to(&target) {
            return None;
        }
        self.remember(&target);
        self.refresh_progress();
        // The card shows the new version if it has this sheet open.
        if self.loaded.as_ref().is_some_and(|l| l.source == target && l.run.is_none()) {
            self.open(target.clone(), None);
        }
        Some(target)
    }

    /// Save if needed, then open the sheet in the floating card.
    fn test_doc(&mut self) {
        let Some(d) = &self.doc else { return };
        let path = match (&d.path, d.dirty) {
            (Some(p), false) => Some(p.clone()),
            _ => self.save_doc(),
        };
        if let Some(p) = path {
            self.want_card = Some(p);
        }
    }

    /// Before leaving unsaved changes: save, discard or stay. True to go on.
    pub(crate) fn leave_doc(&mut self) -> bool {
        let Some(d) = &self.doc else { return true };
        if !d.dirty {
            return true;
        }
        let r = rfd::MessageDialog::new()
            .set_title("Unsaved changes")
            .set_description(format!("Save the changes to {}? If you don't, they're lost.", d.title()))
            .set_buttons(rfd::MessageButtons::YesNoCancel)
            .show();
        match r {
            rfd::MessageDialogResult::Yes => self.save_doc().is_some(),
            rfd::MessageDialogResult::No => {
                if let Some(d) = &mut self.doc {
                    d.dirty = false;
                }
                true
            }
            _ => false,
        }
    }

    /// Results for each listed sheet, read from disk (nothing is written).
    pub(crate) fn refresh_progress(&mut self) {
        self.progress = self
            .recent_sheets
            .iter()
            .filter(|p| self.live(p).is_none())
            .filter_map(|p| quack_core::results::sheet_statuses(p, self.tabs.get(p.as_path()).map(String::as_str)).ok().map(|st| (p.clone(), st)))
            .collect();
    }

    /// The card's sheet, if it is this file on the tab the main window shows.
    fn live(&self, p: &Path) -> Option<&crate::app::Loaded> {
        let tab = self.tabs.get(p);
        self.loaded.as_ref().filter(|l| l.source == p && (tab.is_none() || tab == l.session.sheet().sheet_name.as_ref()))
    }

    /// A sheet's results: live from the card when it has the sheet open, else as last read.
    fn statuses_for(&self, p: &Path) -> Vec<Status> {
        match self.live(p) {
            Some(l) => l.statuses.clone(),
            None => self.progress.get(p).cloned().unwrap_or_default(),
        }
    }

    /// A sheet was opened or made: keep it at the top of the recent list.
    pub(crate) fn remember(&mut self, p: &Path) {
        self.recent_sheets.retain(|x| x != p);
        self.recent_sheets.insert(0, p.to_path_buf());
        self.recent_sheets.truncate(30);
        self.opened_once = true;
    }
}

/// Rows whose result is Fail: (row, ID, scenario) for the list of bugs still to file.
fn failed_rows(d: &Doc, results: &[Status]) -> Vec<(usize, String, String)> {
    let id = d.cols.iter().position(|c| c.kind == Kind::Id);
    let what = d.cols.iter().position(|c| c.kind == Kind::Info);
    results
        .iter()
        .enumerate()
        .filter(|(_, s)| **s == Status::Fail)
        .filter_map(|(ri, _)| {
            let row = d.rows.get(ri)?;
            let cell = |i: Option<usize>| i.and_then(|i| row.get(i)).map(|s| s.trim().to_string()).unwrap_or_default();
            Some((ri, id.map_or_else(|| format!("Row {}", ri + 1), |_| cell(id)), cell(what)))
        })
        .collect()
}

/// Each column as wide as its longest value or its header, up to 360; longer text wraps.
fn col_widths(ui: &Ui, d: &Doc) -> Vec<f32> {
    let fit = |s: &str, font| ui.painter().layout_no_wrap(s.chars().take(400).collect(), font, theme::INK).size().x;
    let cell = egui::TextStyle::Body.resolve(ui.style());
    d.cols
        .iter()
        .enumerate()
        .map(|(i, c)| {
            // The name's field, and the kind menu next to the delete button.
            let mut w = (fit(&c.name, theme::nunito_b(14.0)) + 20.0).max(fit(c.kind.label(), cell.clone()) + 80.0);
            // Room to write in a sheet that can be edited.
            if !d.read_only() && matches!(c.kind, Kind::Info | Kind::Text) {
                w = w.max(140.0);
            }
            if c.kind == Kind::Checklist {
                let items = opts(&c.options);
                w = w.max(items.iter().map(|i| fit(i, cell.clone()) + 24.0).sum());
            } else {
                // Only the longest value is measured; a tenth more covers shorter ones with wider letters.
                let longest = d.rows.iter().map(|r| r[i].as_str()).max_by_key(|v| v.len()).unwrap_or_default();
                w = w.max(fit(longest, cell.clone()) * 1.1 + if c.kind == Kind::Choice { 44.0 } else { 20.0 });
            }
            w.min(360.0)
        })
        .collect()
}

/// The sheet as a grid: column setup in the first row, one test case per row after.
fn grid(ui: &mut Ui, d: &mut Doc, results: &[Status]) {
    let widths = col_widths(ui, d);
    let mut remove_col = None;
    let mut remove_row = None;
    let mut changed = false;
    egui::Grid::new("sheet").min_col_width(0.0).spacing(Vec2::new(10.0, 8.0)).striped(false).show(ui, |ui| {
        ui.label(RichText::new("#").font(theme::nunito_xb(13.0)));
        for (ci, c) in d.cols.iter_mut().enumerate() {
            let w = widths[ci];
            ui.vertical(|ui| {
                ui.set_width(w);
                changed |= ui.add(egui::TextEdit::singleline(&mut c.name).desired_width(w).font(theme::nunito_b(14.0))).changed();
                ui.horizontal(|ui| {
                    egui::ComboBox::from_id_salt(("kind", ci)).selected_text(c.kind.label()).width(w - 40.0).show_ui(ui, |ui| {
                        for k in Kind::ALL {
                            if ui.selectable_label(c.kind == k, format!("{}: {}", k.label(), k.help())).clicked() && c.kind != k {
                                c.kind = k;
                                if matches!(k, Kind::Choice | Kind::Checklist) && c.options.is_empty() {
                                    c.options = if k == Kind::Choice { "Pass, Fail, Blocked, Skip".into() } else { "First check".into() };
                                }
                                changed = true;
                            }
                        }
                    });
                    if widgets::icon_button(ui, 1).on_hover_text("Delete this column").clicked() {
                        remove_col = Some(ci);
                    }
                });
                if matches!(c.kind, Kind::Choice | Kind::Checklist) {
                    changed |= ui.add(egui::TextEdit::singleline(&mut c.options).hint_text("Options, separated by commas").desired_width(w)).changed();
                }
            });
        }
        ui.end_row();
        for (ri, row) in d.rows.iter_mut().enumerate() {
            let st = results.get(ri).copied().unwrap_or(Status::Empty);
            let (fill, fg) = theme::status_fill(st);
            let (r, _) = ui.allocate_exact_size(Vec2::new(30.0, 26.0), Sense::hover());
            ui.painter().rect_filled(r, CornerRadius::same(7), fill);
            ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, ri + 1, theme::nunito_b(12.0), fg);
            for (ci, c) in d.cols.iter().enumerate() {
                let w = widths[ci];
                let v = &mut row[ci];
                match c.kind {
                    Kind::Choice => {
                        let o = opts(&c.options);
                        egui::ComboBox::from_id_salt(("cell", ri, ci)).selected_text(if v.is_empty() { "—".to_string() } else { v.clone() }).width(w).show_ui(ui, |ui| {
                            if ui.selectable_label(v.is_empty(), "None").clicked() {
                                v.clear();
                                changed = true;
                            }
                            for x in o {
                                if ui.selectable_label(v.eq_ignore_ascii_case(&x), &x).clicked() {
                                    *v = x;
                                    changed = true;
                                }
                            }
                        });
                    }
                    Kind::Checklist => {
                        let items = opts(&c.options);
                        ui.horizontal_wrapped(|ui| {
                            ui.set_max_width(w);
                            let on: Vec<String> = v.split(';').map(|s| s.trim().to_lowercase()).filter(|s| !s.is_empty()).collect();
                            for it in &items {
                                let ticked = on.contains(&it.to_lowercase());
                                if ui.selectable_label(ticked, it).clicked() {
                                    let want: Vec<String> = if ticked { on.iter().filter(|x| **x != it.to_lowercase()).cloned().collect() } else { on.iter().cloned().chain([it.to_lowercase()]).collect() };
                                    *v = items.iter().filter(|i| want.contains(&i.to_lowercase())).cloned().collect::<Vec<_>>().join("; ");
                                    changed = true;
                                }
                            }
                        });
                    }
                    _ => {
                        changed |= ui.add(egui::TextEdit::multiline(v).desired_rows(1).desired_width(w).hint_text(&c.name)).changed();
                    }
                }
            }
            if widgets::icon_button(ui, 1).on_hover_text("Delete this test case").clicked() {
                remove_row = Some(ri);
            }
            ui.end_row();
        }
    });
    if d.rows.is_empty() {
        widgets::muted(ui, "No test cases yet. Add one above.");
    }
    if let Some(ci) = remove_col {
        d.cols.remove(ci);
        d.rows.iter_mut().for_each(|r| {
            r.remove(ci);
        });
        changed = true;
    }
    if let Some(ri) = remove_row {
        d.rows.remove(ri);
        changed = true;
    }
    d.dirty |= changed;
}

/// Results as a thin bar in status colours; untested rows stay fog.
fn strip(p: &egui::Painter, r: Rect, st: &[Status]) {
    p.rect_filled(r, CornerRadius::same(3), theme::FOG);
    let n = st.len().max(1) as f32;
    let mut x = r.left();
    for k in [Status::Pass, Status::Fail, Status::Blocked, Status::Skip, Status::Other] {
        let c = st.iter().filter(|s| **s == k).count() as f32;
        if c > 0.0 {
            let w = r.width() * c / n;
            p.rect_filled(Rect::from_min_size(egui::pos2(x, r.top()), Vec2::new(w, r.height())), CornerRadius::same(3), theme::status_fill(k).0);
            x += w;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_sheet_saves_and_loads_back() {
        let dir = tempfile::TempDir::new().unwrap();
        let p = dir.path().join("plan.csv");
        let mut d = Doc::new_sheet();
        d.rows[0][1] = "Log in".into();
        d.add_row();
        d.rows[1][1] = "Log out".into();
        d.rows[1][4] = "Pass".into();
        assert!(d.save_to(&p));
        let back = Doc::load(&p, None).unwrap();
        assert_eq!(back.cols.iter().map(|c| c.kind).collect::<Vec<_>>(), d.cols.iter().map(|c| c.kind).collect::<Vec<_>>());
        assert_eq!(back.rows, d.rows);
        assert_eq!(back.rows[1][0], "TC-2");
        assert!(!back.read_only());
    }

    #[test]
    fn invalid_columns_report_instead_of_writing() {
        let dir = tempfile::TempDir::new().unwrap();
        let p = dir.path().join("x.csv");
        let mut d = Doc::new_sheet();
        d.cols[4].options = " ".into();
        assert!(!d.save_to(&p));
        assert!(d.error.is_some() && !p.exists());
    }
}
