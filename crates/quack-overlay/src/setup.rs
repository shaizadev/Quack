//! The setup flow: one screen at a time, from picking a repo to saving
//! `.quack/project.toml`. State and the screens; the rules live in `logic`.
use std::path::{Path, PathBuf};

use eframe::egui::{self, Color32, CornerRadius, RichText, Sense, Stroke, StrokeKind, Ui, Vec2};
use quack_core::{apply_overrides, detect, Detection, Environment, LoadedProject, Playwright, Project, Schema, Sheet, Suite, WindowMatch};

use crate::art::{Art, Img};
use crate::logic::{self, Face, KindPill, Step, WizardFacts};
use crate::{theme, widgets};

pub struct SuiteDraft {
    pub sheet: String,
    pub suite: Suite,
    pub data: Sheet,
    pub inferred: Schema,
    pub schema: Schema,
}

impl SuiteDraft {
    fn rerender(&mut self) {
        self.schema = apply_overrides(&self.inferred, &self.suite);
    }

    fn values(&self, col: usize) -> Vec<String> {
        self.data.rows.iter().map(|r| r.get(col).cloned().unwrap_or_default()).collect()
    }
}

pub struct Wizard {
    pub step: Step,
    pub det: Option<Detection>,
    pub picked: Vec<bool>,
    pub drafts: Vec<SuiteDraft>,
    /// Sheets that would not read: (sheet, why).
    pub unreadable: Vec<(String, String)>,
    pub project: Option<Project>,
    pub pw: Option<Playwright>,
    pub automate: bool,
    pub env_id: String,
    pub env_url: String,
    pub env_error: Option<String>,
    pub existing: Option<LoadedProject>,
    pub saved: Option<PathBuf>,
    pub error: Option<String>,
}

pub enum Outcome {
    None,
    Cancel,
    /// Use this project (it exists, or was just saved).
    Open(LoadedProject),
    /// Saved: go straight to starting the first run.
    StartRun(LoadedProject),
}

/// A dev server on a common local port, if one answers. Local only.
pub fn probe_local_url() -> Option<String> {
    use std::net::{SocketAddr, TcpStream};
    use std::time::Duration;
    logic::COMMON_PORTS.iter().find_map(|port| {
        let addr: SocketAddr = ([127, 0, 0, 1], *port).into();
        TcpStream::connect_timeout(&addr, Duration::from_millis(120)).ok().map(|_| format!("http://localhost:{port}"))
    })
}

impl Wizard {
    pub fn new() -> Self {
        Wizard {
            step: Step::Repo,
            det: None,
            picked: vec![],
            drafts: vec![],
            unreadable: vec![],
            project: None,
            pw: None,
            automate: false,
            env_id: String::new(),
            env_url: String::new(),
            env_error: None,
            existing: None,
            saved: None,
            error: None,
        }
    }

    /// Wizard already pointed at a folder (`--setup DIR`, or the folder picker).
    pub fn for_repo(root: &Path) -> Self {
        let mut w = Wizard::new();
        w.set_repo(root);
        w
    }

    pub fn set_repo(&mut self, root: &Path) {
        let det = detect(root);
        let local = if det.base_url.is_none() { probe_local_url() } else { None };
        let project = det.project(local.as_deref());
        self.pw = project.automation.playwright.clone();
        self.automate = self.pw.is_some();
        self.picked = det.sheets.iter().map(|_| det.sheets.len() == 1).collect();
        self.existing = None;
        self.error = None;
        if let Some(loc) = &det.existing {
            match loc.load() {
                Ok(lp) => self.existing = Some(lp),
                Err(e) => self.error = Some(e.to_string()),
            }
        }
        self.project = Some(project);
        self.drafts.clear();
        self.unreadable.clear();
        self.saved = None;
        self.det = Some(det);
    }

    fn facts(&self) -> WizardFacts {
        WizardFacts {
            repo_chosen: self.det.is_some(),
            existing: self.existing.is_some(),
            picked_sheets: self.picked.iter().filter(|p| **p).count(),
            env_count: self.project.as_ref().map_or(0, |p| p.environments.len()),
            automating: self.automate && self.pw.is_some(),
            suites_without_id: self.drafts.iter().filter(|d| d.suite.id_column.is_none() && d.schema.id_column().is_none()).count(),
        }
    }

    /// Read the ticked sheets into suite drafts; ones already read keep their edits.
    fn build_suites(&mut self) {
        let Some(det) = &self.det else { return };
        let mut keep: Vec<SuiteDraft> = std::mem::take(&mut self.drafts);
        let mut out: Vec<SuiteDraft> = Vec::new();
        self.unreadable.clear();
        for (i, sheet) in det.sheets.iter().enumerate() {
            if !self.picked.get(i).copied().unwrap_or(false) {
                continue;
            }
            if let Some(pos) = keep.iter().position(|d| &d.sheet == sheet) {
                out.push(keep.remove(pos));
                continue;
            }
            let taken: Vec<&str> = out.iter().map(|d| d.suite.id.as_str()).collect();
            match det.suite_for(sheet, &taken) {
                Ok((suite, data, inferred)) => {
                    let schema = apply_overrides(&inferred, &suite);
                    out.push(SuiteDraft { sheet: sheet.clone(), suite, data, inferred, schema });
                }
                Err(e) => self.unreadable.push((sheet.clone(), e.to_string())),
            }
        }
        self.drafts = out;
    }

    /// The project as it would be saved.
    fn assembled(&self) -> Option<Project> {
        let mut p = self.project.clone()?;
        p.suites = self.drafts.iter().map(|d| d.suite.clone()).collect();
        p.automation.playwright = if self.automate { self.pw.clone() } else { None };
        Some(p)
    }

    fn go_next(&mut self) {
        match logic::next_step(self.step, &self.facts()) {
            Ok(next) => {
                if next == Step::Columns {
                    self.build_suites();
                    if self.drafts.is_empty() {
                        self.error = Some("None of the ticked sheets could be read.".into());
                        return;
                    }
                }
                self.error = None;
                self.step = next;
            }
            Err(why) => self.error = Some(why.into()),
        }
    }

    fn go_back(&mut self) {
        if let Some(p) = logic::prev_step(self.step, self.existing.is_some()) {
            self.error = None;
            self.step = p;
        }
    }
}

fn step_header(ui: &mut Ui, step: Step) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        for s in Step::ALL {
            let (r, _) = ui.allocate_exact_size(Vec2::new(26.0, 10.0), Sense::hover());
            let on = s.number() <= step.number();
            ui.painter().rect_filled(r, CornerRadius::same(5), if on { theme::DUCK } else { Color32::WHITE });
            ui.painter().rect_stroke(r, CornerRadius::same(5), Stroke::new(2.0, theme::BROWN), StrokeKind::Inside);
        }
    });
    ui.add_space(2.0);
    ui.label(RichText::new(format!("Step {} of {}", step.number(), Step::ALL.len())).font(theme::nunito_xb(12.5)).color(theme::MUTED));
    ui.label(RichText::new(step.label()).font(theme::fredoka(22.0)));
}

fn mono_line(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).font(widgets::mono(12.5)).color(theme::INK));
}

fn short(s: &str, n: usize) -> String {
    if s.chars().count() > n { s.chars().take(n.saturating_sub(1)).collect::<String>() + "\u{2026}" } else { s.to_string() }
}

/// Draw the current step. Returns what the app should do next.
pub fn show(ui: &mut Ui, w: &mut Wizard, art: &mut Art) -> Outcome {
    let mut outcome = Outcome::None;
    // Footer first, so the body gets what is left.
    egui::Panel::bottom("wizard-footer").frame(egui::Frame::NONE).show_separator_line(false).resizable(false).show(ui, |ui| {
        ui.add_space(10.0);
        if let Some(e) = &w.error {
            widgets::banner(ui, art, Face::Worried, true, e, "", false);
            ui.add_space(6.0);
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            if logic::prev_step(w.step, w.existing.is_some()).is_some() && widgets::button(ui, "Back", false).clicked() {
                w.go_back();
            }
            if w.step == Step::Review {
                review_buttons(ui, w, &mut outcome);
            } else {
                let ok = logic::next_step(w.step, &w.facts()).is_ok();
                if ui.add_enabled_ui(ok, |ui| widgets::button(ui, "Next", true)).inner.clicked() && ok {
                    w.go_next();
                }
                if !ok && let Err(why) = logic::next_step(w.step, &w.facts()) {
                    ui.label(RichText::new(why).font(theme::nunito(12.5)).color(theme::MUTED));
                }
            }
            if widgets::button(ui, "Cancel", false).clicked() {
                outcome = Outcome::Cancel;
            }
        });
    });
    egui::ScrollArea::vertical().id_salt("wizard-body").auto_shrink([false, false]).show(ui, |ui| {
        ui.set_width(ui.available_width());
        step_header(ui, w.step);
        ui.add_space(4.0);
        match w.step {
            Step::Repo => repo_step(ui, w, art),
            Step::Suites => suites_step(ui, w),
            Step::Columns => columns_step(ui, w),
            Step::Environments => env_step(ui, w),
            Step::Automation => automation_step(ui, w),
            Step::Review => review_step(ui, w),
        }
    });
    outcome
}

fn repo_step(ui: &mut Ui, w: &mut Wizard, art: &mut Art) {
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(Vec2::splat(64.0), Sense::hover());
        art.paint(ui, Img::Face(Face::Open), r, false);
        ui.vertical(|ui| {
            widgets::muted(ui, "Choose the folder of the repo you test. Quack reads it, and writes only .quack/project.toml.");
            if widgets::button(ui, if w.det.is_some() { "Choose another folder\u{2026}" } else { "Choose folder\u{2026}" }, w.det.is_none()).clicked()
                && let Some(dir) = rfd::FileDialog::new().pick_folder()
            {
                w.set_repo(&dir);
            }
        });
    });
    let Some(det) = &w.det else { return };
    ui.add_space(6.0);
    widgets::section(ui, "What Quack found");
    widgets::info_line(ui, "Folder", &det.root.to_string_lossy());
    widgets::info_line(ui, "Name", &det.name);
    widgets::info_line(ui, "Git", &match (&det.git_root, &det.remote) {
        (Some(_), Some(r)) => r.clone(),
        (Some(_), None) => "a repo with no remote".into(),
        _ => "not a git repo".into(),
    });
    widgets::info_line(ui, "Playwright", det.playwright_config.as_deref().unwrap_or("no config found"));
    if let Some(u) = &det.base_url {
        widgets::info_line(ui, "Base URL", u);
    }
    widgets::info_line(ui, "Sheets", &match det.sheets.len() {
        0 => "none found".to_string(),
        1 => "1 candidate".to_string(),
        n => format!("{n} candidates"),
    });
    if w.existing.is_some() {
        ui.add_space(6.0);
        widgets::banner(ui, art, Face::Happy, false, "This repo already has a Quack project.", "Review it next. Nothing is changed unless you say so.", false);
    }
}

fn suites_step(ui: &mut Ui, w: &mut Wizard) {
    widgets::muted(ui, "Tick the sheets Quack should use as suites. Each becomes one set of test cases.");
    let Some(det) = &w.det else { return };
    if det.sheets.is_empty() {
        ui.add_space(6.0);
        widgets::muted(ui, "No sheets found under qa/, tests/, docs/ or the repo root. Add a CSV or XLSX there, then come back.");
        return;
    }
    let width = ui.available_width();
    for (i, s) in det.sheets.iter().enumerate() {
        let on = w.picked.get(i).copied().unwrap_or(false);
        if widgets::tick(ui, s, on, width) {
            w.picked[i] = !on;
        }
    }
}

fn columns_step(ui: &mut Ui, w: &mut Wizard) {
    widgets::muted(ui, "Results follow the ID, so you can re-sort the sheet safely.");
    let mut changed_err = None;
    for (si, d) in w.drafts.iter_mut().enumerate() {
        ui.add_space(8.0);
        egui::Frame::new()
            .fill(Color32::WHITE)
            .stroke(Stroke::new(2.0, theme::BROWN))
            .corner_radius(CornerRadius::same(14))
            .inner_margin(egui::Margin::symmetric(12, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 6.0;
                ui.label(RichText::new(&d.suite.name).font(theme::fredoka(17.0)));
                mono_line(ui, &short(&d.sheet, 56));
                let names: Vec<String> = d.schema.columns.iter().map(|c| c.name.clone()).collect();
                let mut new_id: Option<Option<String>> = None;
                let mut new_result: Option<Option<String>> = None;
                egui::Grid::new(("pickers", si)).num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                    ui.label(RichText::new("ID column").font(theme::nunito_xb(13.0)));
                    let cur = d.suite.id_column.clone().or_else(|| d.schema.id_column().map(|c| c.name.clone()));
                    egui::ComboBox::from_id_salt(("idcol", si)).selected_text(cur.clone().unwrap_or_else(|| "(none)".into())).width(130.0).show_ui(ui, |ui| {
                        if ui.selectable_label(cur.is_none(), "(none)").clicked() {
                            new_id = Some(None);
                        }
                        for n in &names {
                            if ui.selectable_label(cur.as_deref() == Some(n), n).clicked() {
                                new_id = Some(Some(n.clone()));
                            }
                        }
                    });
                    ui.end_row();
                    ui.label(RichText::new("Result column").font(theme::nunito_xb(13.0)));
                    let cur = d.suite.result_column.clone();
                    egui::ComboBox::from_id_salt(("rescol", si)).selected_text(cur.clone().unwrap_or_else(|| "(none)".into())).width(130.0).show_ui(ui, |ui| {
                        if ui.selectable_label(cur.is_none(), "(none)").clicked() {
                            new_result = Some(None);
                        }
                        for n in &names {
                            if ui.selectable_label(cur.as_deref() == Some(n), n).clicked() {
                                new_result = Some(Some(n.clone()));
                            }
                        }
                    });
                    ui.end_row();
                });
                if let Some(id) = new_id {
                    match id {
                        Some(n) => {
                            if let Some(c) = d.inferred.columns.iter().find(|c| c.name == n).cloned() {
                                let v = d.values(c.index);
                                logic::set_column_kind(&mut d.suite, &c, KindPill::Id, &v);
                            }
                        }
                        None => {
                            // Clear the id column, and any column inference calls an ID.
                            d.suite.id_column = None;
                            let ids: Vec<_> = d.schema.columns.iter().filter(|c| c.kind == quack_core::ColumnKind::Id).cloned().collect();
                            for c in ids {
                                let v = d.values(c.index);
                                logic::set_column_kind(&mut d.suite, &c, KindPill::Info, &v);
                            }
                        }
                    }
                    d.rerender();
                }
                if let Some(r) = new_result {
                    logic::set_result_column(&mut d.suite, r.as_deref());
                    d.rerender();
                }
                for m in d.suite.missing_columns(&d.schema) {
                    widgets::banner_line(ui, &format!("The sheet has no column called {m}."));
                }
                if d.suite.id_column.is_none() && d.schema.id_column().is_none() {
                    widgets::banner_line(ui, "No ID column. Rows will be told apart by their content or position.");
                }
                ui.add_space(2.0);
                let mut set: Option<(quack_core::Column, KindPill)> = None;
                egui::Grid::new(("cols", si)).num_columns(3).spacing([12.0, 6.0]).show(ui, |ui| {
                for c in d.schema.columns.clone() {
                    {
                        let sample = d.data.rows.iter().map(|r| r.get(c.index).map(String::as_str).unwrap_or("")).find(|s| !s.trim().is_empty()).unwrap_or("");
                        ui.label(RichText::new(short(&c.name, 22)).font(theme::nunito_xb(13.5)));
                        let cur = logic::pill_of(&c.kind);
                        egui::ComboBox::from_id_salt(("kind", si, c.index)).selected_text(cur.label()).width(92.0).show_ui(ui, |ui| {
                            for k in KindPill::ALL {
                                if ui.selectable_label(k == cur, k.label()).clicked() && k != cur {
                                    set = Some((c.clone(), k));
                                }
                            }
                        });
                        ui.label(RichText::new(short(sample, 18)).font(theme::nunito(12.5)).color(theme::MUTED));
                    }
                    ui.end_row();
                }
                });
                if let Some((c, k)) = set {
                    let v = d.values(c.index);
                    logic::set_column_kind(&mut d.suite, &c, k, &v);
                    d.rerender();
                }
            });
        if d.schema.columns.is_empty() {
            changed_err = Some("A sheet has no columns.".to_string());
        }
    }
    let _ = changed_err;
}

fn env_step(ui: &mut Ui, w: &mut Wizard) {
    widgets::muted(ui, "Where do you test? Local is filled in from your Playwright config or a dev server Quack saw.");
    let git = w.det.as_ref().is_some_and(|d| d.git_root.is_some());
    let Some(p) = &mut w.project else { return };
    let mut remove = None;
    for (i, e) in p.environments.iter().enumerate() {
        ui.horizontal(|ui| {
            ui.label(RichText::new(&e.id).font(theme::nunito_xb(14.5)));
            mono_line(ui, e.url.as_deref().unwrap_or("(no URL)"));
            if widgets::button(ui, "Remove", false).clicked() {
                remove = Some(i);
            }
        });
    }
    if let Some(i) = remove {
        p.environments.remove(i);
    }
    ui.add_space(8.0);
    widgets::section(ui, "Add an environment");
    ui.horizontal(|ui| {
        widgets::text_input(ui, ui.scope_id().with("env-id"), &mut w.env_id, "id, e.g. staging", 130.0);
        widgets::text_input(ui, ui.scope_id().with("env-url"), &mut w.env_url, "https://staging.example.com", 250.0);
    });
    if widgets::button(ui, "Add environment", false).clicked() {
        let id = w.env_id.trim().to_string();
        let url = w.env_url.trim().to_string();
        w.env_error = if !logic::valid_slug(&id) {
            Some("Give it a short id: letters, numbers, - or _.".into())
        } else if p.environments.iter().any(|e| e.id == id) {
            Some(format!("There is already an environment called {id}."))
        } else if !(url.starts_with("http://") || url.starts_with("https://")) {
            Some("The URL should start with http:// or https://.".into())
        } else {
            p.environments.push(Environment {
                id,
                url: Some(url.clone()),
                window: Some(WindowMatch { url_prefix: Some(url), ..Default::default() }),
                build: git.then(|| quack_core::BuildSource { git: Some("HEAD".into()), ..Default::default() }),
                extra: Default::default(),
            });
            w.env_id.clear();
            w.env_url.clear();
            None
        };
    }
    if let Some(e) = &w.env_error {
        ui.label(RichText::new(e).font(theme::nunito_b(13.0)).color(theme::FAIL));
    }
}

fn automation_step(ui: &mut Ui, w: &mut Wizard) {
    let Some(det) = &w.det else { return };
    match (&det.playwright_config, &mut w.pw) {
        (Some(cfg), Some(pw)) => {
            let width = ui.available_width();
            if widgets::tick(ui, &format!("Run rows with Playwright ({cfg})"), w.automate, width) {
                w.automate = !w.automate;
            }
            widgets::muted(ui, "Quack runs one row's tests with this command when you press Run row. It does not run anything now, and it never edits your Playwright config.");
            ui.add_space(4.0);
            ui.add_enabled_ui(w.automate, |ui| {
                ui.label(RichText::new("Tag that links a test to a row").font(theme::nunito_xb(13.0)));
                widgets::text_input(ui, ui.scope_id().with("pw-tag"), &mut pw.tag, "@row:{id}", ui.available_width() - 6.0);
                ui.label(RichText::new("Command").font(theme::nunito_xb(13.0)));
                widgets::text_input(ui, ui.scope_id().with("pw-cmd"), &mut pw.command, "npx playwright test --grep {tag}", ui.available_width() - 6.0);
                if !pw.env.is_empty() {
                    ui.label(RichText::new("Environment variables").font(theme::nunito_xb(13.0)));
                    for (k, v) in &pw.env {
                        mono_line(ui, &format!("{k} = {v}"));
                    }
                }
            });
            widgets::muted(ui, "{id}, {tag}, {browser} and {environment.url} are filled in by Quack. No shell is used.");
        }
        _ => {
            widgets::section(ui, "No Playwright config found");
            widgets::muted(ui, "That's fine: Quack works without automation. Add a playwright.config.ts later and set the project up again.");
        }
    }
}

fn review_buttons(ui: &mut Ui, w: &mut Wizard, out: &mut Outcome) {
    if let Some(lp) = &w.existing {
        if widgets::button(ui, "Use this project", true).clicked() {
            *out = Outcome::Open(lp.clone());
        }
        return;
    }
    let (Some(p), Some(det)) = (w.assembled(), &w.det) else { return };
    let root = det.root.clone();
    if let Some(file) = &w.saved {
        let _ = file;
        let lp = LoadedProject { root, project: p, warnings: vec![] };
        if widgets::button(ui, "Start your first run", true).clicked() {
            *out = Outcome::StartRun(lp.clone());
        }
        if widgets::button(ui, "Not now", false).clicked() {
            *out = Outcome::Open(lp);
        }
        return;
    }
    let valid = p.to_toml();
    if ui.add_enabled_ui(valid.is_ok(), |ui| widgets::button(ui, "Save project", true)).inner.clicked() {
        match p.save(&root) {
            Ok(f) => {
                w.saved = Some(f);
                w.error = None;
            }
            Err(e) => w.error = Some(e.to_string()),
        }
    }
}

fn review_step(ui: &mut Ui, w: &mut Wizard) {
    let (text, note) = match (&w.existing, w.assembled()) {
        (Some(lp), _) => (lp.project.to_toml(), "This is the project file already in the repo."),
        (None, Some(p)) => (p.to_toml(), "Saving writes this one file, and nothing else in your repo."),
        _ => (Ok(String::new()), ""),
    };
    widgets::muted(ui, note);
    if let Some(f) = &w.saved {
        ui.label(RichText::new(format!("Saved {}", f.display())).font(theme::nunito_xb(13.5)).color(theme::PASS));
    }
    ui.add_space(4.0);
    match text {
        Ok(t) => {
            widgets::dark_frame().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 1.0;
                for line in t.lines() {
                    ui.label(RichText::new(line).font(widgets::mono(12.0)).color(if line.starts_with('[') { theme::LOG_YELLOW } else { theme::LOG_FG }));
                }
            });
        }
        Err(e) => {
            ui.label(RichText::new(format!("This setup isn't valid yet: {e}")).font(theme::nunito_b(13.5)).color(theme::FAIL));
        }
    }
}
