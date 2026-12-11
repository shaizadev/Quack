//! The screens around the sheet: welcome, project home, start run, run summary.
use eframe::egui::{self, CornerRadius, RichText, Sense, StrokeKind, Ui, Vec2};

use crate::app::{Cmd, QuackApp, Screen};
use crate::art::Img;
use crate::logic::{self, Face};
use crate::{setup, theme, widgets};

impl QuackApp {
    /// A scrolling body filling the space the user sized the window to.
    fn scroll_body(&mut self, ui: &mut Ui, id: &str, add: impl FnOnce(&mut Self, &mut Ui)) {
        egui::ScrollArea::vertical().id_salt(id).auto_shrink([false, false]).show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(self, ui);
        });
    }

    pub(crate) fn setup_screen(&mut self, ui: &mut Ui) {
        let Some(mut w) = self.wizard.take() else {
            self.screen = Screen::Welcome;
            return;
        };
        let out = setup::show(ui, &mut w, &mut self.art);
        self.wizard = Some(w);
        if !matches!(out, setup::Outcome::None) {
            self.cmd = Some(Cmd::SetupDone(Box::new(out)));
        }
    }

    pub(crate) fn welcome_screen(&mut self, ui: &mut Ui) {
        self.scroll_body(ui, "welcome", |s, ui| {
            ui.add_space(4.0);
            ui.vertical_centered(|ui| {
                let (r, _) = ui.allocate_exact_size(Vec2::new(150.0, 136.0), Sense::hover());
                s.art.paint(ui, Img::Face(Face::Open), r);
                ui.label(RichText::new("Welcome to Quack").font(theme::display(24.0)));
                widgets::muted(ui, "Your test sheet, one row at a time. How would you like to start?");
            });
            ui.add_space(6.0);
            let mut cmd = None;
            if widgets::choice_card(ui, "Set up a project from a repo", "Pick your repo. Quack finds the sheets and Playwright config, and saves a shared setup.", Some("Recommended"), true).clicked() {
                cmd = Some(Cmd::SetupDialog);
            }
            ui.add_space(4.0);
            if widgets::choice_card(ui, "Just open a sheet", "Quick sheet mode: open one CSV or XLSX and test from it. Nothing else to set up.", None, false).clicked() {
                cmd = Some(Cmd::QuickSheetDialog);
            }
            ui.add_space(4.0);
            if widgets::choice_card(ui, "Open an existing project", "Choose a folder that already has .quack/project.toml.", None, false).clicked() {
                cmd = Some(Cmd::OpenProjectDialog);
            }
            ui.add_space(6.0);
            if widgets::choice_card(ui, "Write or edit a sheet", "Opens the Quack window: your sheets, the editor and the tour.", None, false).clicked() {
                s.main_open = true;
            }
            if cmd.is_some() {
                s.cmd = cmd;
            }
            ui.add_space(4.0);
            s.banners(ui);
        });
    }

    pub(crate) fn project_screen(&mut self, ui: &mut Ui) {
        let Some(lp) = self.project.clone() else {
            self.screen = Screen::Welcome;
            return;
        };
        let has_suites = !lp.project.suites.is_empty() && !lp.project.environments.is_empty();
        egui::Panel::bottom("footer").frame(egui::Frame::NONE).show_separator_line(false).resizable(false).show(ui, |ui| {
            ui.add_space(12.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(8.0, 10.0);
                if ui.add_enabled_ui(has_suites, |ui| widgets::button(ui, "Start run", true)).inner.clicked() {
                    self.cmd = Some(Cmd::StartRun(0));
                }
                if widgets::button(ui, "Open another project\u{2026}", false).clicked() {
                    self.cmd = Some(Cmd::OpenProjectDialog);
                }
                if widgets::button(ui, "Quick sheet\u{2026}", false).clicked() {
                    self.cmd = Some(Cmd::QuickSheetDialog);
                }
            });
        });
        self.scroll_body(ui, "project", |s, ui| {
            ui.add_space(4.0);
            ui.label(RichText::new(if lp.project.name.is_empty() { &lp.project.id } else { &lp.project.name }).font(theme::display(22.0)));
            ui.label(RichText::new(lp.root.to_string_lossy()).font(widgets::mono(11.5)).color(theme::MUTED));
            if s.project_warn_open && !lp.warnings.is_empty() {
                let n = lp.warnings.len();
                let head = if n == 1 { "1 note about .quack/project.toml.".to_string() } else { format!("{n} notes about .quack/project.toml.") };
                let body = format!("{} Unknown keys are kept as written.", lp.warnings.join(" "));
                if widgets::banner(ui, &mut s.art, Face::Worried, true, &head, &body, true) {
                    s.project_warn_open = false;
                }
            }
            widgets::section(ui, "Suites");
            if lp.project.suites.is_empty() {
                widgets::muted(ui, "No suites yet. Set the project up again to add some.");
            }
            for (i, su) in lp.project.suites.iter().enumerate() {
                egui::Frame::new().fill(theme::FOG).corner_radius(CornerRadius::same(14)).inner_margin(egui::Margin::symmetric(12, 8)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.label(RichText::new(if su.name.is_empty() { &su.id } else { &su.name }).font(theme::display(15.5)));
                            ui.label(RichText::new(&su.sheet).font(widgets::mono(11.5)).color(theme::MUTED));
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if !lp.project.environments.is_empty() && widgets::button(ui, "Start run", false).clicked() {
                                s.cmd = Some(Cmd::StartRun(i));
                            }
                        });
                    });
                });
            }
            for e in &lp.project.environments {
                widgets::info_line(ui, &format!("Environment {}", e.id), e.url.as_deref().unwrap_or("no URL"));
            }
            widgets::section(ui, "Recent runs");
            if s.project_runs.is_empty() {
                widgets::muted(ui, "No runs yet. Start one when you're ready to test.");
            }
            let runs = s.project_runs.clone();
            for r in &runs {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        ui.label(RichText::new(&r.id).font(theme::nunito_xb(13.5)));
                        let detail = match &r.summary {
                            Some(sm) => logic::summary_line(sm),
                            None => format!("Open, started by {}", r.tester),
                        };
                        ui.label(RichText::new(detail).font(theme::nunito(12.5)).color(theme::MUTED));
                    });
                    if r.status == quack_core::RunStatus::Open {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if widgets::button(ui, "Resume", false).clicked() {
                                s.cmd = Some(Cmd::Resume(r.id.clone()));
                            }
                        });
                    }
                });
            }
            s.banners(ui);
        });
    }

    pub(crate) fn start_run_screen(&mut self, ui: &mut Ui) {
        let (Some(lp), Some(mut st)) = (self.project.clone(), self.start.take()) else {
            self.screen = Screen::Project;
            return;
        };
        egui::Panel::bottom("footer").frame(egui::Frame::NONE).show_separator_line(false).resizable(false).show(ui, |ui| {
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if widgets::button(ui, "Start run", true).clicked() {
                    self.cmd = Some(Cmd::BeginRun);
                }
                if widgets::button(ui, "Cancel", false).clicked() {
                    self.cmd = Some(Cmd::BackToProject);
                }
            });
            self.banners(ui);
        });
        let suites: Vec<String> = lp.project.suites.iter().map(|s| if s.name.is_empty() { s.id.clone() } else { s.name.clone() }).collect();
        let envs: Vec<String> = lp.project.environments.iter().map(|e| e.id.clone()).collect();
        self.scroll_body(ui, "startrun", |s, ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(Vec2::splat(56.0), Sense::hover());
                s.art.paint(ui, Img::Face(Face::Open), r);
                ui.vertical(|ui| {
                    ui.label(RichText::new("Start a run").font(theme::display(22.0)));
                    widgets::muted(ui, "Everything is filled in. Change what's not right.");
                });
            });
            widgets::label_caption(ui, "Suite", "which sheet");
            if let Some(i) = widgets::pill_row(ui, &suites, st.suite) {
                st.suite = i;
            }
            widgets::label_caption(ui, "Environment", "where you test");
            if let Some(i) = widgets::pill_row(ui, &envs, st.env) {
                st.env = i;
                if !st.build_touched {
                    st.build = logic::build_default(&lp, i);
                }
            }
            if let Some(e) = lp.project.environments.get(st.env)
                && let Some(u) = &e.url
            {
                widgets::muted(ui, u);
            }
            widgets::label_caption(ui, "Build", "commit or version");
            let r = widgets::text_input(ui, ui.scope_id().with("build"), &mut st.build, "e.g. 4f2c1a9", ui.available_width() - 6.0);
            if r.changed() {
                st.build_touched = true;
            }
            let hint = match lp.project.environments.get(st.env).and_then(|e| e.build.as_ref()) {
                Some(b) if b.git.is_some() && !st.build.is_empty() => "From git HEAD. Edit it if you're testing something else.".to_string(),
                Some(b) if b.git.is_some() => "No git commit found. Type the build if you know it.".to_string(),
                Some(b) if b.http.is_some() => "This environment reads its build from a URL. Quack doesn't fetch it, so type it in.".to_string(),
                _ => "Optional. Type the build or version you're testing.".to_string(),
            };
            widgets::muted(ui, &hint);
            widgets::label_caption(ui, "Tester", "your name");
            widgets::text_input(ui, ui.scope_id().with("tester"), &mut st.tester, "your name", ui.available_width() - 6.0);
        });
        self.start = Some(st);
    }

    pub(crate) fn summary_screen(&mut self, ui: &mut Ui) {
        let Some(sm) = self.summary.as_ref().map(|s| s.info.clone()) else {
            self.screen = Screen::Project;
            return;
        };
        let sum = sm.summary.clone().unwrap_or_default();
        egui::Panel::bottom("footer").frame(egui::Frame::NONE).show_separator_line(false).resizable(false).show(ui, |ui| {
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if widgets::button(ui, "Write results", true).clicked() {
                    self.save();
                }
                if widgets::button(ui, "Back to project", false).clicked() {
                    self.cmd = Some(Cmd::BackToProject);
                }
            });
            self.banners(ui);
        });
        self.scroll_body(ui, "summary", |s, ui| {
            let face = if sum.fail == 0 { Face::Happy } else { Face::Worried };
            ui.vertical_centered(|ui| {
                let (r, _) = ui.allocate_exact_size(Vec2::splat(112.0), Sense::hover());
                s.art.paint(ui, Img::Face(face), r);
                let head = if sum.fail == 0 { "Nothing failed.".to_string() } else if sum.fail == 1 { "1 row failed.".to_string() } else { format!("{} rows failed.", sum.fail) };
                ui.label(RichText::new(head).font(theme::display(22.0)));
                widgets::muted(ui, &format!("Run ended after {}.", logic::format_duration(sum.duration_secs)));
            });
            ui.add_space(4.0);
            let mut tiles = vec![("Pass", sum.pass, theme::PASS, egui::Color32::WHITE), ("Fail", sum.fail, theme::FAIL, egui::Color32::WHITE), ("Blocked", sum.blocked, theme::BLOCKED, egui::Color32::WHITE), ("Skip", sum.skip, theme::SKIP, egui::Color32::WHITE), ("Untouched", sum.untouched, theme::FOG, theme::INK)];
            if sum.other > 0 {
                tiles.push(("Other", sum.other, theme::DUCK, theme::INK));
            }
            let gap = 8.0;
            let w = (ui.available_width() - 6.0 - gap * 2.0) / 3.0;
            for chunk in tiles.chunks(3) {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    for (l, n, f, fg) in chunk {
                        widgets::count_tile(ui, l, *n, *f, *fg, w);
                    }
                });
            }
            ui.add_space(4.0);
            widgets::info_line(ui, "Run", &sm.id);
            widgets::info_line(ui, "Suite", &sm.suite);
            widgets::info_line(ui, "Environment", &sm.environment);
            if let Some(b) = &sm.build {
                widgets::info_line(ui, "Build", b);
            }
            widgets::info_line(ui, "Tester", &sm.tester);
            widgets::info_line(ui, "Rows", &sum.total.to_string());
        });
    }
}

#[allow(dead_code)]
fn _unused(_: StrokeKind) {}
