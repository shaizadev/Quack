//! Filing a bug in OpenProject from a failed row, and the OpenProject settings.
//!
//! The words and the draft are plain functions (tested). The network and the
//! keychain are used only from background threads. The API key is never shown,
//! logged or kept after it is saved: the field is cleared and there is no
//! `Debug` on anything that holds it.
use std::path::PathBuf;

use eframe::egui::{self, Frame, Margin, RichText, Ui, ViewportBuilder, ViewportId};
use quack_core::{ColumnKind, LoadedProject, Project};
use quack_integrations::{BugDraft, CreatedBug, Error, ErrorKind, ExistingBug, OpenProjectConfig, openproject};

use crate::app::QuackApp;
use crate::bg::{Job, Poll};
use crate::{theme, widgets};

// ---------- settings ----------

/// What the settings form edits.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct OpForm {
    pub base_url: String,
    pub project: String,
    pub type_name: String,
}

const KEY_URL: &str = "op_base_url";
const KEY_PROJECT: &str = "op_project";
const KEY_TYPE: &str = "op_type";

impl OpForm {
    pub fn is_empty(&self) -> bool {
        self.base_url.trim().is_empty() && self.project.trim().is_empty()
    }

    /// Checked settings, or what to fix, in a sentence.
    pub fn config(&self) -> Result<OpenProjectConfig, String> {
        let mut t = toml::Table::new();
        t.insert("base_url".into(), self.base_url.clone().into());
        t.insert("project".into(), self.project.clone().into());
        if !self.type_name.trim().is_empty() {
            t.insert("type".into(), self.type_name.clone().into());
        }
        OpenProjectConfig::from_table(&t).map_err(|e| e.to_string())
    }

    pub fn from_config(c: &OpenProjectConfig) -> Self {
        Self { base_url: c.base_url.clone(), project: c.project.clone(), type_name: c.type_name.clone() }
    }

    /// The project's own settings, when it has any that read.
    pub fn from_project(p: &Project) -> Option<Self> {
        OpenProjectConfig::from_project(p).ok().flatten().map(|c| Self::from_config(&c))
    }

    /// Write into `[integrations.openproject]`, keeping keys Quack does not edit (`api_key_ref`, unknown ones).
    pub fn write_to_project(&self, p: &mut Project) -> Result<(), String> {
        let cfg = self.config()?;
        let t = p.integrations.entry(quack_integrations::config::INTEGRATION_KEY.to_string()).or_default();
        t.remove("type_name");
        t.insert("base_url".into(), cfg.base_url.into());
        t.insert("project".into(), cfg.project.into());
        t.insert("type".into(), cfg.type_name.into());
        Ok(())
    }

    pub fn load(s: &dyn eframe::Storage) -> Self {
        Self { base_url: s.get_string(KEY_URL).unwrap_or_default(), project: s.get_string(KEY_PROJECT).unwrap_or_default(), type_name: s.get_string(KEY_TYPE).unwrap_or_default() }
    }

    pub fn save(&self, s: &mut dyn eframe::Storage) {
        s.set_string(KEY_URL, self.base_url.clone());
        s.set_string(KEY_PROJECT, self.project.clone());
        s.set_string(KEY_TYPE, self.type_name.clone());
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyState {
    Unknown,
    Checking,
    Saved,
    Missing,
    /// The keychain could not be used.
    Problem(String),
}

pub enum TestState {
    Running(Job<Result<String, BugError>>),
    Done(Result<String, BugError>),
}

/// The settings section's working state. Holds the key while it is typed, so it has no `Debug`.
pub struct OpState {
    pub form: OpForm,
    /// Last saved to this computer (quick sheet mode).
    pub stored: OpForm,
    pub key_input: String,
    pub key: KeyState,
    /// The server the key state is about.
    key_for: Option<String>,
    key_job: Option<Job<Result<bool, String>>>,
    pub test: Option<TestState>,
    pub note: Option<String>,
}

impl Default for OpState {
    fn default() -> Self {
        Self { form: OpForm::default(), stored: OpForm::default(), key_input: String::new(), key: KeyState::Unknown, key_for: None, key_job: None, test: None, note: None }
    }
}

// ---------- words ----------

/// What went wrong and its kind (the kind picks the next step to offer).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BugError {
    pub kind: ErrorKind,
    pub message: String,
}

pub fn bug_error(e: &Error) -> BugError {
    BugError { kind: e.kind(), message: error_message(e) }
}

/// Quack's wording for what OpenProject (or the setup) said.
pub fn error_message(e: &Error) -> String {
    match e {
        Error::NoApiKey { .. } => "Save your OpenProject API key in Settings first.".into(),
        Error::ProjectNotFound { project, host } => format!("Can't find the project '{project}' on {host}. Check the project identifier (the short name in its address) and that your account can see it."),
        Error::TypeNotFound { type_name, available, .. } => format!("The project has no work package type called '{type_name}'. It offers: {}.", available.join(", ")),
        Error::NotOpenProject { .. } => "That address doesn't look like OpenProject. Check the address in Settings.".into(),
        Error::Validation(m) => format!("OpenProject didn't accept the bug: {m}"),
        Error::Tls { host, .. } => format!("Can't make a secure connection to {host}. If your company uses its own certificate, the operating system needs to trust it."),
        Error::Redirected { location, .. } => format!("OpenProject is at another address now ({location}). Use that address in Settings."),
        Error::RateLimited => "OpenProject is getting too many requests. Wait a moment, then try again.".into(),
        e => match e.kind() {
            ErrorKind::Auth => "OpenProject didn't accept the API key. Make a new one under My account → Access tokens.".into(),
            ErrorKind::Permission => "Your OpenProject account isn't allowed to do that. Ask a project admin for the right role.".into(),
            ErrorKind::NotFound => "Can't find that in OpenProject. Check the address and the project in Settings.".into(),
            ErrorKind::Network => "Can't reach OpenProject. Check the address or your connection.".into(),
            ErrorKind::Server => "OpenProject had a problem on its side. Try again in a bit.".into(),
            // Config, Keychain, File, Validation: the integration's own sentence already says what to do.
            _ => e.to_string(),
        },
    }
}

/// Whether Settings is where the fix is.
pub fn needs_settings(k: ErrorKind) -> bool {
    matches!(k, ErrorKind::Config | ErrorKind::Auth | ErrorKind::NotFound | ErrorKind::Keychain)
}

/// `#123`, or `PROJ-123` as OpenProject shows it.
pub fn ref_label(display_id: &str) -> String {
    if !display_id.is_empty() && display_id.chars().all(|c| c.is_ascii_digit()) { format!("#{display_id}") } else { display_id.to_string() }
}

pub fn found_line(b: &ExistingBug) -> String {
    if b.status.trim().is_empty() { format!("Already filed as {}", ref_label(&b.display_id)) } else { format!("Already filed as {} ({})", ref_label(&b.display_id), b.status) }
}

pub fn filed_line(b: &CreatedBug) -> String {
    format!("Filed #{}", b.id)
}

// ---------- the draft ----------

/// Where and how the row was tested; only what is known is filled.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DraftCtx {
    pub result: String,
    pub environment: String,
    pub build: String,
    pub run_id: String,
    pub tester: String,
    /// File name and worksheet.
    pub sheet: String,
    pub tab: String,
}

fn has(name: &str, words: &[&str]) -> bool {
    let n = name.trim().to_lowercase();
    words.iter().any(|w| n == *w || n.starts_with(&format!("{w} ")) || n.starts_with(&format!("{w}:")) || n.starts_with(&format!("{w}_")) || n.starts_with(&format!("{w}s")))
}

/// Build a bug from one row: `cols` are the columns (name and kind), `cells` the row's text in the same order.
/// Columns are found by their names (Scenario/Title, Steps, Expected, Actual/Notes).
pub fn draft_from_cells(cols: &[(String, ColumnKind)], cells: &[String], row_number: usize, ctx: &DraftCtx) -> BugDraft {
    let cell = |i: usize| cells.get(i).map(|s| s.trim().to_string()).unwrap_or_default();
    let nonempty = |pred: &dyn Fn(&str, &ColumnKind) -> bool| cols.iter().enumerate().filter(|(_, (n, k))| pred(n, k)).map(|(i, _)| cell(i)).find(|v| !v.is_empty());
    let id = cols.iter().position(|(_, k)| *k == ColumnKind::Id).map(&cell).filter(|v| !v.is_empty()).unwrap_or_else(|| format!("Row {row_number}"));
    let is_steps = |n: &str| has(n, &["step", "steps", "procedure"]);
    let is_expected = |n: &str| has(n, &["expected"]);
    let is_actual = |n: &str| has(n, &["actual", "observed", "observation"]);
    let scenario = nonempty(&|n, k| *k != ColumnKind::Id && has(n, &["scenario", "title", "summary", "test case", "case", "name", "description"]))
        .or_else(|| nonempty(&|n, k| *k == ColumnKind::Info && !is_steps(n) && !is_expected(n)))
        .unwrap_or_default();
    let steps = nonempty(&|n, _| is_steps(n)).unwrap_or_default();
    let expected = nonempty(&|n, _| is_expected(n)).unwrap_or_default();
    let actual = nonempty(&|n, _| is_actual(n))
        .or_else(|| nonempty(&|n, k| matches!(k, ColumnKind::Text) && has(n, &["note", "notes", "comment", "comments", "remark", "remarks"])))
        .or_else(|| nonempty(&|_, k| matches!(k, ColumnKind::Text)))
        .unwrap_or_default();
    BugDraft {
        row_id: id,
        scenario,
        steps,
        expected,
        actual,
        result: if ctx.result.trim().is_empty() { "Fail".into() } else { ctx.result.clone() },
        environment: ctx.environment.clone(),
        build: ctx.build.clone(),
        run_id: ctx.run_id.clone(),
        tester: ctx.tester.clone(),
        sheet: ctx.sheet.clone(),
        tab: ctx.tab.clone(),
        attachment: None,
    }
}

// ---------- the flow ----------

pub enum BugStage {
    /// Nothing to ask OpenProject yet.
    NotSetUp(BugError),
    Checking(Job<Result<Vec<ExistingBug>, BugError>>),
    Found(Vec<ExistingBug>),
    Filing(Job<Result<CreatedBug, BugError>>),
    Filed(CreatedBug),
    Failed(BugError),
}

pub struct BugFlow {
    pub draft: BugDraft,
    pub config: Option<OpenProjectConfig>,
    pub stage: BugStage,
}

impl QuackApp {
    /// The card's current row has a Fail result.
    pub(crate) fn row_is_fail(&self) -> bool {
        self.loaded.as_ref().is_some_and(|l| l.statuses.get(self.row) == Some(&crate::logic::Status::Fail))
    }

    /// A bug drafted from a row of the card's sheet (its columns, notes and, in a run, the run's details).
    pub(crate) fn draft_for(&self, row: usize) -> Option<BugDraft> {
        let l = self.loaded.as_ref()?;
        let cols: Vec<(String, ColumnKind)> = l.session.schema().columns.iter().map(|c| (c.name.clone(), c.kind.clone())).collect();
        let cells: Vec<String> = (0..cols.len()).map(|c| l.session.cell_text(row, c).unwrap_or_default()).collect();
        let mut ctx = DraftCtx {
            result: l.result_col.map(|c| cells[c].clone()).unwrap_or_default(),
            sheet: l.source.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(),
            tab: l.session.sheet().sheet_name.clone().unwrap_or_default(),
            ..Default::default()
        };
        if let Some(run) = &l.run {
            ctx.environment = run.info.environment.clone();
            ctx.build = run.info.build.clone().unwrap_or_default();
            ctx.run_id = run.info.id.clone();
            ctx.tester = run.info.tester.clone();
        }
        Some(draft_from_cells(&cols, &cells, row + 1, &ctx))
    }

    /// File a bug for the card's current row (pending text is logged first).
    pub(crate) fn file_bug_for_card(&mut self, ctx: &egui::Context) {
        self.commit_all();
        if let Some(d) = self.draft_for(self.row) {
            self.begin_bug(ctx, d);
        }
    }

    /// The OpenProject settings in force: the project's, or the ones kept for quick sheets.
    pub(crate) fn op_config(&self) -> Result<OpenProjectConfig, BugError> {
        let not_set_up = || BugError { kind: ErrorKind::Config, message: "OpenProject isn't set up yet. Add its address and your project in Settings.".into() };
        match &self.project {
            Some(lp) => OpenProjectConfig::from_project(&lp.project).map_err(|e| bug_error(&e))?.ok_or_else(not_set_up),
            None if self.op.stored.is_empty() => Err(not_set_up()),
            None => self.op.stored.config().map_err(|message| BugError { kind: ErrorKind::Config, message }),
        }
    }

    /// Where the settings are kept, in words.
    pub(crate) fn op_home(&self) -> String {
        match &self.project {
            Some(lp) => format!("Saved in this project ({}).", lp.root.join(quack_core::PROJECT_FILE).display()),
            None => "Saved on this computer, for quick sheets. Open a project to keep them with it.".into(),
        }
    }

    pub(crate) fn reload_op_form(&mut self) {
        self.op.form = match &self.project {
            Some(lp) => OpForm::from_project(&lp.project).unwrap_or_default(),
            None => self.op.stored.clone(),
        };
        self.op.test = None;
        self.op.note = None;
        self.op.key_for = None;
        self.op.key = KeyState::Unknown;
    }

    /// Save the form to the project's `project.toml`, or to this computer in quick sheet mode.
    pub(crate) fn save_op_form(&mut self) {
        let form = self.op.form.clone();
        if let Err(m) = form.config() {
            self.op.note = Some(m);
            return;
        }
        let res = match &mut self.project {
            Some(lp) => save_into(lp, &form),
            None => {
                self.op.stored = form;
                Ok(())
            }
        };
        self.op.note = Some(match res {
            Ok(()) => "Saved.".into(),
            Err(m) => m,
        });
        // The form is normalised on save (no trailing slash, default type).
        if let Ok(c) = self.op.form.config() {
            self.op.form = OpForm::from_config(&c);
            if self.project.is_none() {
                self.op.stored = self.op.form.clone();
            }
        }
    }

    /// File a bug for the current card row, or the editor row given.
    pub(crate) fn begin_bug(&mut self, ctx: &egui::Context, draft: BugDraft) {
        let (config, stage) = match self.op_config() {
            Err(e) => (None, BugStage::NotSetUp(e)),
            Ok(c) => {
                let (c2, id) = (c.clone(), draft.row_id.clone());
                (Some(c), BugStage::Checking(Job::spawn(ctx, move || openproject::find_duplicates(&c2, &id).map_err(|e| bug_error(&e)))))
            }
        };
        self.bug = Some(BugFlow { draft, config, stage });
    }

    fn file_it(&mut self, ctx: &egui::Context) {
        let Some(f) = &mut self.bug else { return };
        let Some(c) = f.config.clone() else { return };
        let d = f.draft.clone();
        f.stage = BugStage::Filing(Job::spawn(ctx, move || openproject::file_bug(&c, &d).map_err(|e| bug_error(&e))));
    }

    /// The File bug window, when there is one. Call once per frame from the root's `ui`.
    pub(crate) fn bug_window(&mut self, ctx: &egui::Context) {
        if self.bug.is_none() {
            return;
        }
        let builder = ViewportBuilder::default().with_title("File a bug").with_icon(crate::window_icon()).with_inner_size([440.0, 300.0]).with_min_inner_size([360.0, 220.0]).with_always_on_top();
        ctx.show_viewport_immediate(ViewportId::from_hash_of("quack-file-bug"), builder, |ui, _| {
            let vctx = ui.ctx().clone();
            if vctx.input(|i| i.viewport().close_requested()) {
                // A bug being filed is filed either way; closing just stops watching.
                self.bug = None;
                return;
            }
            egui::CentralPanel::default().frame(Frame::new().fill(theme::CARD).inner_margin(Margin::same(20))).show(ui, |ui| self.bug_ui(ui));
        });
    }

    pub(crate) fn bug_ui(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let Some(f) = &mut self.bug else { return };
        ui.spacing_mut().item_spacing.y = 10.0;
        ui.label(RichText::new("File a bug").font(theme::display(22.0)));
        ui.add(egui::Label::new(RichText::new(f.draft.subject()).font(theme::nunito_b(13.5)).color(theme::MUTED)).truncate());
        let (mut close, mut settings, mut again, mut file_another) = (false, false, false, false);
        let not_set_up = matches!(f.stage, BugStage::NotSetUp(_));
        let mut open: Option<String> = None;
        let mut next: Option<BugStage> = None;
        match &mut f.stage {
            BugStage::NotSetUp(e) | BugStage::Failed(e) => {
                ui.label(RichText::new(&e.message).font(theme::nunito_b(14.5)).color(theme::FAIL));
                ui.horizontal_wrapped(|ui| {
                    if needs_settings(e.kind) && widgets::button(ui, "Open settings", true).clicked() {
                        settings = true;
                    }
                    if !not_set_up && widgets::button(ui, "Try again", !needs_settings(e.kind)).clicked() {
                        again = true;
                    }
                    if widgets::button(ui, "Close", false).clicked() {
                        close = true;
                    }
                });
            }
            BugStage::Checking(job) => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(RichText::new(format!("Checking whether {} is already filed…", f.draft.row_id)).font(theme::nunito_b(14.5)));
                });
                match job.poll() {
                    Poll::Running => ctx.request_repaint_after(std::time::Duration::from_millis(150)),
                    Poll::Done(Ok(found)) if found.is_empty() => file_another = true,
                    Poll::Done(Ok(found)) => next = Some(BugStage::Found(found)),
                    Poll::Done(Err(e)) => next = Some(BugStage::Failed(e)),
                    Poll::Lost => next = Some(BugStage::Failed(BugError { kind: ErrorKind::Server, message: "Something went wrong while asking OpenProject. Try again.".into() })),
                }
            }
            BugStage::Found(found) => {
                for b in found.iter() {
                    Frame::new().fill(theme::FOG).corner_radius(egui::CornerRadius::same(14)).inner_margin(Margin::symmetric(12, 10)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new(found_line(b)).font(theme::nunito_xb(15.0)));
                        ui.add(egui::Label::new(RichText::new(&b.subject).font(theme::nunito(13.0)).color(theme::MUTED)).truncate());
                        if widgets::button(ui, "Open", true).clicked() {
                            open = Some(b.url.clone());
                        }
                    });
                }
                ui.horizontal(|ui| {
                    if widgets::button(ui, "File another", false).clicked() {
                        file_another = true;
                    }
                    if widgets::button(ui, "Close", false).clicked() {
                        close = true;
                    }
                });
            }
            BugStage::Filing(job) => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(RichText::new("Filing the bug…").font(theme::nunito_b(14.5)));
                });
                match job.poll() {
                    Poll::Running => ctx.request_repaint_after(std::time::Duration::from_millis(150)),
                    Poll::Done(Ok(b)) => next = Some(BugStage::Filed(b)),
                    Poll::Done(Err(e)) => next = Some(BugStage::Failed(e)),
                    Poll::Lost => next = Some(BugStage::Failed(BugError { kind: ErrorKind::Server, message: "Something went wrong while filing. Check OpenProject before trying again: the bug may be there.".into() })),
                }
            }
            BugStage::Filed(b) => {
                ui.label(RichText::new(filed_line(b)).font(theme::display(20.0)).color(theme::PASS));
                ui.add(egui::Label::new(RichText::new(&b.subject).font(theme::nunito(13.5)).color(theme::MUTED)).truncate());
                if let Some(a) = &b.attachment_error {
                    ui.label(RichText::new(a).font(theme::nunito_b(13.0)).color(theme::FAIL));
                }
                ui.horizontal(|ui| {
                    if widgets::button(ui, "Open", true).clicked() {
                        open = Some(b.url.clone());
                    }
                    if widgets::button(ui, "Close", false).clicked() {
                        close = true;
                    }
                });
            }
        }
        if let Some(s) = next {
            f.stage = s;
        }
        if let Some(url) = open.filter(|u| u.starts_with("https://") || u.starts_with("http://")) {
            ctx.open_url(egui::OpenUrl::new_tab(url));
        }
        if file_another {
            self.file_it(&ctx);
        }
        if again && let Some(f) = self.bug.take() {
            self.begin_bug(&ctx, f.draft);
        }
        if settings {
            self.card_settings_open = true;
        }
        if close {
            self.bug = None;
        }
    }

    // ---------- settings section ----------

    pub(crate) fn openproject_settings_ui(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        ui.label(RichText::new("OpenProject").font(theme::display(18.0)));
        widgets::muted(ui, "File a bug from a failed row. Quack finds your project by the short name in its address.");
        let id = ui.scope_id().with("op");
        let mut focused = false;
        for (label, hint, pick) in [("Address", "https://openproject.example.com", 0), ("Project", "qa-regression", 1), ("Work package type", "Bug", 2)] {
            ui.label(RichText::new(label).font(theme::nunito_xb(13.0)));
            let buf = match pick {
                0 => &mut self.op.form.base_url,
                1 => &mut self.op.form.project,
                _ => &mut self.op.form.type_name,
            };
            let r = widgets::text_input(ui, id.with(pick), buf, hint, ui.available_width());
            if pick == 0 {
                focused = r.has_focus();
            }
            if r.changed() {
                self.op.note = None;
                self.op.test = None;
            }
        }
        widgets::muted(ui, &self.op_home());
        let form_config = self.op.form.config();
        ui.horizontal(|ui| {
            if ui.add_enabled_ui(form_config.is_ok(), |ui| widgets::button(ui, "Save settings", true)).inner.clicked() {
                self.save_op_form();
            }
            if ui.add_enabled_ui(form_config.is_ok(), |ui| widgets::button(ui, "Test connection", false)).inner.clicked()
                && let Ok(c) = &form_config
            {
                let c = c.clone();
                self.op.test = Some(TestState::Running(Job::spawn(&ctx, move || openproject::test_setup(&c).map(|u| u.name).map_err(|e| bug_error(&e)))));
            }
        });
        if let Err(m) = &form_config
            && !self.op.form.is_empty()
        {
            ui.label(RichText::new(m).font(theme::nunito(13.0)).color(theme::MUTED));
        }
        if let Some(n) = &self.op.note {
            widgets::muted(ui, n);
        }
        match &mut self.op.test {
            Some(TestState::Running(job)) => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(RichText::new("Testing…").font(theme::nunito_b(13.5)));
                });
                match job.poll() {
                    Poll::Running => ctx.request_repaint_after(std::time::Duration::from_millis(150)),
                    Poll::Done(r) => self.op.test = Some(TestState::Done(r)),
                    Poll::Lost => self.op.test = Some(TestState::Done(Err(BugError { kind: ErrorKind::Server, message: "The test stopped unexpectedly. Try again.".into() }))),
                }
            }
            Some(TestState::Done(Ok(name))) => {
                ui.label(RichText::new(format!("Connected as {name}")).font(theme::nunito_xb(14.0)).color(theme::PASS));
            }
            Some(TestState::Done(Err(e))) => {
                ui.label(RichText::new(&e.message).font(theme::nunito_b(13.5)).color(theme::FAIL));
            }
            None => {}
        }
        ui.add_space(4.0);
        ui.label(RichText::new("API key").font(theme::nunito_xb(13.0)));
        widgets::muted(ui, "Make one in OpenProject under My account → Access tokens. Quack keeps it in your system keychain, one per server.");
        self.poll_key(&ctx, form_config.as_ref().ok(), focused);
        let status = match &self.op.key {
            KeyState::Saved => Some(("A key is saved for this server.".to_string(), theme::PASS)),
            KeyState::Missing => Some(("No key saved for this server yet.".into(), theme::MUTED)),
            KeyState::Problem(m) => Some((m.clone(), theme::FAIL)),
            _ => None,
        };
        if let Some((t, c)) = status {
            ui.label(RichText::new(t).font(theme::nunito_b(13.0)).color(c));
        }
        ui.add(egui::TextEdit::singleline(&mut self.op.key_input).password(true).hint_text(RichText::new("Paste the key").color(theme::MUTED)).font(theme::nunito(15.0)).margin(Margin::symmetric(10, 8)).desired_width(ui.available_width()));
        let base = form_config.as_ref().ok().map(|c| c.base_url.clone());
        ui.horizontal(|ui| {
            let can = base.is_some() && !self.op.key_input.trim().is_empty();
            if ui.add_enabled_ui(can, |ui| widgets::button(ui, "Save key", false)).inner.clicked()
                && let Some(b) = &base
            {
                let key = std::mem::take(&mut self.op.key_input);
                let b = b.clone();
                self.op.key = KeyState::Checking;
                self.op.key_job = Some(Job::spawn(&ctx, move || quack_integrations::store_api_key(&b, &key).map(|()| true).map_err(|e| error_message(&e))));
                self.op.key_for = base.clone();
                self.op.test = None;
            }
            if ui.add_enabled_ui(base.is_some() && self.op.key == KeyState::Saved, |ui| widgets::button(ui, "Remove key", false)).inner.clicked()
                && let Some(b) = &base
            {
                let b = b.clone();
                self.op.key = KeyState::Checking;
                self.op.key_job = Some(Job::spawn(&ctx, move || quack_integrations::delete_api_key(&b).map(|()| false).map_err(|e| error_message(&e))));
                self.op.key_for = base.clone();
                self.op.test = None;
            }
        });
    }

    /// Keep the key's state current: look it up when the address changes (and is not being typed).
    fn poll_key(&mut self, ctx: &egui::Context, config: Option<&OpenProjectConfig>, typing_address: bool) {
        if let Some(job) = &mut self.op.key_job {
            match job.poll() {
                Poll::Running => ctx.request_repaint_after(std::time::Duration::from_millis(150)),
                Poll::Done(r) => {
                    self.op.key_job = None;
                    self.op.key = match r {
                        Ok(true) => KeyState::Saved,
                        Ok(false) => KeyState::Missing,
                        Err(m) => KeyState::Problem(m),
                    };
                }
                Poll::Lost => {
                    self.op.key_job = None;
                    self.op.key = KeyState::Unknown;
                }
            }
            return;
        }
        let base = config.map(|c| c.base_url.clone());
        if base != self.op.key_for && !typing_address {
            self.op.key_for = base.clone();
            self.op.key = KeyState::Unknown;
            if let Some(b) = base {
                self.op.key = KeyState::Checking;
                self.op.key_job = Some(Job::spawn(ctx, move || quack_integrations::get_api_key(&b).map(|k| k.is_some()).map_err(|e| error_message(&e))));
            }
        }
    }
}

fn save_into(lp: &mut LoadedProject, form: &OpForm) -> Result<(), String> {
    let mut p = lp.project.clone();
    form.write_to_project(&mut p)?;
    let file: PathBuf = p.save(&lp.root).map_err(|e| e.to_string())?;
    let _ = file;
    lp.project = p;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    fn cols() -> Vec<(String, ColumnKind)> {
        let enum_ = ColumnKind::Enum { options: vec!["Pass".into(), "Fail".into()] };
        vec![
            ("ID".into(), ColumnKind::Id),
            ("Scenario".into(), ColumnKind::Info),
            ("Steps".into(), ColumnKind::Info),
            ("Expected".into(), ColumnKind::Info),
            ("Result".into(), enum_),
            ("Notes".into(), ColumnKind::Text),
        ]
    }

    fn row(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_failed_row_becomes_a_bug_with_everything_the_sheet_knows() {
        let ctx = DraftCtx { result: "Fail".into(), environment: "staging".into(), build: "a1b2c3d".into(), run_id: "2026-12-15-staging-1".into(), tester: "sam".into(), sheet: "checkout.xlsx".into(), tab: "Payments".into() };
        let d = draft_from_cells(&cols(), &row(&["TC-12", "Pay with an expired card", "1. Add item\n2. Pay", "A clear error", "Fail", "Spinner forever"]), 12, &ctx);
        assert_eq!(d.row_id, "TC-12");
        assert_eq!(d.scenario, "Pay with an expired card");
        assert_eq!(d.steps, "1. Add item\n2. Pay");
        assert_eq!(d.expected, "A clear error");
        assert_eq!(d.actual, "Spinner forever");
        assert_eq!((d.environment.as_str(), d.build.as_str(), d.tester.as_str()), ("staging", "a1b2c3d", "sam"));
        assert_eq!((d.sheet.as_str(), d.tab.as_str(), d.run_id.as_str()), ("checkout.xlsx", "Payments", "2026-12-15-staging-1"));
        assert_eq!(d.subject(), "TC-12: Pay with an expired card");
        assert!(d.attachment.is_none());
        assert!(d.description().contains("## Actual\n\nSpinner forever"));
    }

    #[test]
    fn a_quick_sheet_row_leaves_run_details_out() {
        let d = draft_from_cells(&cols(), &row(&["TC-1", "Login", "", "", "", ""]), 1, &DraftCtx::default());
        assert_eq!(d.result, "Fail");
        let text = d.description();
        assert!(!text.contains("Environment") && !text.contains("Tester") && !text.contains("Run:"));
    }

    #[test]
    fn columns_are_found_by_name_with_fallbacks() {
        let c = vec![
            ("Test case ID".to_string(), ColumnKind::Id),
            ("Summary".into(), ColumnKind::Info),
            ("Procedure".into(), ColumnKind::Info),
            ("Expected result".into(), ColumnKind::Info),
            ("Actual result".into(), ColumnKind::Text),
            ("Comments".into(), ColumnKind::Text),
        ];
        let d = draft_from_cells(&c, &row(&["T-9", "Export", "Click export", "A file", "Nothing", "see log"]), 9, &DraftCtx::default());
        assert_eq!((d.scenario.as_str(), d.steps.as_str(), d.expected.as_str(), d.actual.as_str()), ("Export", "Click export", "A file", "Nothing"));
        // No scenario-like name: the first detail column that is not steps or expected.
        let c2 = vec![("ID".to_string(), ColumnKind::Id), ("Area".into(), ColumnKind::Info), ("Steps".into(), ColumnKind::Info)];
        assert_eq!(draft_from_cells(&c2, &row(&["A-1", "Billing", "Do it"]), 1, &DraftCtx::default()).scenario, "Billing");
        // No ID column or an empty ID: the row number keeps the title findable.
        assert_eq!(draft_from_cells(&c2, &row(&["", "Billing", ""]), 7, &DraftCtx::default()).row_id, "Row 7");
    }

    #[test]
    fn errors_are_worded_by_kind() {
        let host = || "op.example.com".to_string();
        assert_eq!(error_message(&Error::Unauthorized { host: host() }), "OpenProject didn't accept the API key. Make a new one under My account → Access tokens.");
        assert_eq!(error_message(&Error::Forbidden { message: String::new() }), "Your OpenProject account isn't allowed to do that. Ask a project admin for the right role.");
        assert_eq!(error_message(&Error::Timeout { host: host() }), "Can't reach OpenProject. Check the address or your connection.");
        assert_eq!(error_message(&Error::Offline { host: host(), detail: "dns".into() }), "Can't reach OpenProject. Check the address or your connection.");
        assert_eq!(error_message(&Error::Validation("Subject can't be blank.".into())), "OpenProject didn't accept the bug: Subject can't be blank.");
        assert!(error_message(&Error::ProjectNotFound { project: "qa".into(), host: host() }).starts_with("Can't find the project 'qa' on op.example.com."));
        let t = error_message(&Error::TypeNotFound { type_name: "Bug".into(), project: "qa".into(), available: vec!["Task".into(), "Epic".into()] });
        assert!(t.contains("'Bug'") && t.ends_with("It offers: Task, Epic."));
        assert!(error_message(&Error::NoApiKey { host: host() }).contains("Settings"));
        assert!(error_message(&Error::Server { status: 500, message: String::new() }).contains("Try again"));
        // The key is never in a message.
        let e = bug_error(&Error::Unauthorized { host: host() });
        assert_eq!(e.kind, ErrorKind::Auth);
        assert!(needs_settings(e.kind) && !needs_settings(ErrorKind::Network));
    }

    #[test]
    fn found_and_filed_lines() {
        let b = ExistingBug { id: 123, display_id: "123".into(), subject: "TC-12: x".into(), status: "In progress".into(), url: "https://op/work_packages/123".into() };
        assert_eq!(found_line(&b), "Already filed as #123 (In progress)");
        assert_eq!(found_line(&ExistingBug { display_id: "PROJ-7".into(), status: String::new(), ..b.clone() }), "Already filed as PROJ-7");
        let c = CreatedBug { id: 456, url: "u".into(), subject: "s".into(), attachment_error: None };
        assert_eq!(filed_line(&c), "Filed #456");
    }

    #[derive(Default)]
    struct Mem(HashMap<String, String>);
    impl eframe::Storage for Mem {
        fn get_string(&self, k: &str) -> Option<String> {
            self.0.get(k).cloned()
        }
        fn set_string(&mut self, k: &str, v: String) {
            self.0.insert(k.into(), v);
        }
        fn remove_string(&mut self, k: &str) {
            self.0.remove(k);
        }
        fn flush(&mut self) {}
    }

    fn form() -> OpForm {
        OpForm { base_url: "https://op.example.com/".into(), project: "qa-regression".into(), type_name: String::new() }
    }

    #[test]
    fn settings_round_trip_through_storage() {
        let f = OpForm::from_config(&form().config().unwrap());
        assert_eq!(f, OpForm { base_url: "https://op.example.com".into(), project: "qa-regression".into(), type_name: "Bug".into() });
        let mut m = Mem::default();
        f.save(&mut m);
        assert_eq!(OpForm::load(&m), f);
        assert!(OpForm::load(&Mem::default()).is_empty());
        assert!(m.0.values().all(|v| !v.to_lowercase().contains("key")));
    }

    #[test]
    fn settings_round_trip_through_project_toml_and_keep_other_keys() {
        let dir = tempfile::tempdir().unwrap();
        let (mut p, _) = Project::parse("id = \"shop\"\n[integrations.openproject]\nbase_url = \"https://old.example.com\"\nproject = \"old\"\napi_key_ref = \"keychain:quack/openproject\"\n").unwrap();
        let f = OpForm { base_url: "https://op.example.com".into(), project: "qa-regression".into(), type_name: "Defect".into() };
        f.write_to_project(&mut p).unwrap();
        p.save(dir.path()).unwrap();
        let (back, _) = Project::load(&dir.path().join(quack_core::PROJECT_FILE)).unwrap();
        assert_eq!(OpForm::from_project(&back), Some(f));
        let text = std::fs::read_to_string(dir.path().join(quack_core::PROJECT_FILE)).unwrap();
        assert!(text.contains("api_key_ref") && text.contains("[integrations.openproject]"), "{text}");
    }

    #[test]
    fn a_bad_form_says_what_to_fix_and_a_key_never_fits_in_a_project() {
        let bad = OpForm { base_url: "ftp://x".into(), project: "qa".into(), type_name: String::new() };
        assert!(bad.config().is_err());
        let (mut p, _) = Project::parse("id = \"shop\"\n").unwrap();
        assert!(bad.write_to_project(&mut p).is_err());
        assert!(p.integrations.is_empty());
        let none = OpForm { base_url: "https://op.example.com".into(), project: "bad name!".into(), type_name: String::new() };
        assert!(none.config().is_err());
    }
}
