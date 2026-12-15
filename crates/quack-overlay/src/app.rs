use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use eframe::egui::{self, Align2, Color32, CornerRadius, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, Ui, Vec2, ViewportCommand};
use quack_core::{ColumnKind, LoadOptions, LoadedProject, RunInfo, Runs, Session, SourceStamp, Value};

use crate::art::{Art, Img};
use crate::logic::{self, Action, DockInputs, Face, Key, RunOutcome, Side, Status};
use crate::runner::{Msg, Runner};
use crate::setup::{self, Wizard};
use crate::window::{MoveTrack, ResizeTrack};
use crate::{theme, widgets};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    Welcome,
    Setup,
    Project,
    StartRun,
    Sheet,
    Summary,
}

pub struct ActiveRun {
    pub info: RunInfo,
    pub runs: Runs,
}

pub struct Loaded {
    pub session: Session,
    pub source: PathBuf,
    /// The sheet name asked for when opening, so the file can be reopened.
    pub sheet_arg: Option<String>,
    pub file_name: String,
    pub result_col: Option<usize>,
    pub statuses: Vec<Status>,
    /// Set when this is a project run; `None` for a quick sheet.
    pub run: Option<ActiveRun>,
    /// The file as it was just before Quack read it, for writing results back into an `.xlsx`.
    pub stamp: Option<SourceStamp>,
}

/// A message under the buttons: mascot face, what happened, what it means.
pub struct Notice {
    pub face: Face,
    pub head: String,
    pub body: String,
}

impl Notice {
    pub fn new(face: Face, head: impl Into<String>, body: impl Into<String>) -> Self {
        Self { face, head: head.into(), body: body.into() }
    }
}

/// A dock drag handed to the window manager (`StartDrag`); we only learn where
/// it ended by watching the outer rect settle.
pub struct StartRun {
    pub suite: usize,
    pub env: usize,
    pub build: String,
    pub build_touched: bool,
    pub tester: String,
}

pub struct Summary {
    pub info: RunInfo,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogKind {
    Cmd,
    Out,
    Err,
    Good,
    Bad,
    Dim,
}

/// A Playwright run of one row, in progress or just finished.
pub struct PwState {
    pub runner: Runner,
    pub log: VecDeque<(String, LogKind)>,
    pub row: usize,
    pub row_id: String,
    pub started: Instant,
    pub finished: bool,
}

/// Things the screens ask for; handled after the frame is drawn.
pub enum Cmd {
    ProjectHome,
    OpenRecent(PathBuf),
    OpenProjectDialog,
    QuickSheetDialog,
    SetupDialog,
    StartRun(usize),
    BeginRun,
    Resume(String),
    EndRun,
    BackToProject,
    RunRow,
    StopRow,
    SetupDone(Box<setup::Outcome>),
}

pub struct QuackApp {
    pub(crate) screen: Screen,
    pub(crate) project: Option<LoadedProject>,
    pub(crate) project_runs: Vec<RunInfo>,
    pub(crate) loaded: Option<Loaded>,
    pub(crate) wizard: Option<Box<Wizard>>,
    pub(crate) start: Option<StartRun>,
    pub(crate) summary: Option<Summary>,
    pub(crate) row: usize,
    pub(crate) error: Option<Notice>,
    /// Transient status ("Results written"), cleared by the next action or after 4 seconds.
    pub(crate) info: Option<(Notice, f64)>,
    pub(crate) banner_open: bool,
    pub(crate) project_warn_open: bool,
    pub(crate) mini: bool,
    start_minimized: bool,
    side: Side,
    /// Outer position and inner size of the full overlay while minimized.
    pub(crate) prev: Option<(Pos2, Vec2)>,
    /// Inner size to return to when the setup screens close.
    pre_setup_size: Option<Vec2>,
    /// Local edit buffers for text columns of `self.row`, committed lazily.
    pub(crate) bufs: HashMap<usize, String>,
    pub(crate) dirty: HashSet<usize>,
    pub(crate) art: Art,
    pub(crate) now: f64,
    frames: u32,
    /// Last user activity, for the dock's sleep.
    active_at: f64,
    pub(crate) wink_until: Option<f64>,
    /// Row statuses when the overlay was minimized.
    seen: Vec<Status>,
    /// A window move in progress (dock or full overlay).
    pub(crate) drag: Option<MoveTrack>,
    pub(crate) resizing: Option<ResizeTrack>,
    /// Inner size of the full overlay as the user left it, saved between launches.
    pub(crate) size: Option<Vec2>,
    /// Saved size to apply once the window exists.
    restore_size: Option<Vec2>,
    /// Row the strip was last scrolled to.
    strip_row: Option<usize>,
    pub(crate) cmd: Option<Cmd>,
    pub(crate) tester: String,
    pub(crate) default_browsers: String,
    pub(crate) recent: Vec<PathBuf>,
    pub(crate) pw: Option<PwState>,
    /// Asking once which browser to use: (text typed, row to run).
    pub(crate) ask_browser: Option<(String, usize)>,
    pub(crate) confirm_end: Option<f64>,
    /// Resize to the setup size on the first frame (started with `--setup`).
    want_setup_size: bool,
    /// The main window (library, editor, tour) is open.
    pub(crate) main_open: bool,
    pub(crate) doc: Option<crate::main_window::Doc>,
    /// Step of the tour shown in the main window, if any.
    pub(crate) tour: Option<usize>,
    pub(crate) recent_sheets: Vec<PathBuf>,
    /// A sheet has been opened or made once; until then the main window starts with the tour.
    pub(crate) opened_once: bool,
    /// A sheet the main window asked to test in the card (handled in the root's frame).
    pub(crate) want_card: Option<PathBuf>,
    pub(crate) card: crate::card::CardSettings,
    /// When the card was last in use; it fades 600 ms after.
    pub(crate) card_awake_at: f64,
    pub(crate) card_shown: bool,
    pub(crate) card_passthrough: bool,
    /// After a result pick: (when, from which row) to move on to the next test case.
    pub(crate) advance: Option<(f64, usize)>,
    /// Results per sheet on disk, for the main window's progress bars.
    pub(crate) progress: HashMap<PathBuf, Vec<Status>>,
    /// The tab last shown in the main window, per workbook.
    pub(crate) tabs: HashMap<PathBuf, String>,
    /// The tour's practice card.
    pub(crate) demo: crate::main_window::Demo,
    pub(crate) card_settings_open: bool,
    /// The Save results window (Excel write-back and its report).
    pub(crate) save_dialog: Option<crate::save_results::SaveDialog>,
    /// The File bug window.
    pub(crate) bug: Option<crate::bugs::BugFlow>,
    /// OpenProject settings and the key's state.
    pub(crate) op: crate::bugs::OpState,
}

impl QuackApp {
    pub fn new(path: Option<PathBuf>, sheet: Option<String>, start_minimized: bool) -> Self {
        let mut app = Self {
            screen: Screen::Welcome,
            project: None,
            project_runs: vec![],
            loaded: None,
            wizard: None,
            start: None,
            summary: None,
            row: 0,
            error: None,
            info: None,
            banner_open: false,
            project_warn_open: true,
            mini: false,
            start_minimized,
            side: Side::Right,
            prev: None,
            pre_setup_size: None,
            bufs: HashMap::new(),
            dirty: HashSet::new(),
            art: Art::default(),
            now: 0.0,
            frames: 0,
            active_at: 0.0,
            wink_until: None,
            seen: vec![],
            drag: None,
            resizing: None,
            size: None,
            restore_size: None,
            strip_row: None,
            cmd: None,
            tester: std::env::var("USER").or_else(|_| std::env::var("USERNAME")).unwrap_or_default(),
            default_browsers: String::new(),
            recent: vec![],
            pw: None,
            ask_browser: None,
            confirm_end: None,
            want_setup_size: false,
            // Started without a sheet: the main window, with the card tucked away as the duck.
            main_open: path.is_none(),
            doc: None,
            tour: None,
            recent_sheets: vec![],
            opened_once: false,
            want_card: None,
            card: Default::default(),
            card_awake_at: 0.0,
            card_shown: true,
            card_passthrough: false,
            advance: None,
            progress: HashMap::new(),
            tabs: HashMap::new(),
            demo: Default::default(),
            card_settings_open: false,
            save_dialog: None,
            bug: None,
            op: Default::default(),
        };
        app.start_minimized = start_minimized || path.is_none();
        match path {
            Some(p) if p.is_dir() => {
                if !app.open_project_at(&p) && app.error.is_none() {
                    app.error = Some(Notice::new(Face::Open, "No Quack project in that folder.", "Set one up from the welcome screen."));
                }
            }
            Some(p) => {
                // A sheet inside a project opens that project; anything else is a quick sheet.
                if quack_core::discover(&p).is_some_and(|loc| loc.load().is_ok()) {
                    app.open_project_at(&p);
                    app.start_for_sheet(&p);
                } else {
                    app.open(p, sheet);
                }
            }
            None => {
                if let Ok(cwd) = std::env::current_dir() {
                    app.open_project_at(&cwd);
                }
            }
        }
        app
    }

    /// Start in the setup screens for this folder (`--setup DIR`).
    pub fn with_setup(mut self, dir: &Path) -> Self {
        self.wizard = Some(Box::new(Wizard::for_repo(dir)));
        self.screen = Screen::Setup;
        self.pre_setup_size = Some(Self::FULL_SIZE);
        self.want_setup_size = true;
        self
    }

    pub fn load_storage(&mut self, s: Option<&dyn eframe::Storage>) {
        let Some(s) = s else { return };
        if let Some(t) = s.get_string("tester").filter(|t| !t.trim().is_empty()) {
            self.tester = t;
        }
        if let Some(b) = s.get_string("default_browsers") {
            self.default_browsers = b;
        }
        if let Some(r) = s.get_string("recent_projects") {
            self.recent = r.lines().filter(|l| !l.is_empty()).map(PathBuf::from).collect();
        }
        self.recent_sheets = s.get_string("recent_sheets").map(|r| r.lines().filter(|l| !l.is_empty()).map(PathBuf::from).collect()).unwrap_or_default();
        self.opened_once = s.get_string("opened_sheet").is_some_and(|v| v == "1");
        if self.main_open && !self.opened_once {
            self.tour = Some(0);
        }
        self.card = crate::card::CardSettings::load(s);
        self.op.stored = crate::bugs::OpForm::load(s);
        self.reload_op_form();
        // v2: the card's default dropped to Compact; earlier big sizes are not restored.
        self.restore_size = s.get_string("window_size_v2").and_then(|v| logic::parse_size(&v)).map(|(w, h)| Vec2::new(w, h));
    }

    // ---------- navigation ----------

    pub(crate) fn set_screen(&mut self, ctx: &egui::Context, s: Screen) {
        if self.screen == Screen::Setup
            && s != Screen::Setup
            && let Some(size) = self.pre_setup_size.take()
        {
            ctx.send_viewport_cmd(ViewportCommand::InnerSize(size));
        }
        if s == Screen::Setup && self.screen != Screen::Setup {
            let inner = ctx.input(|i| i.viewport().inner_rect).map_or(Self::FULL_SIZE, |r| r.size());
            self.pre_setup_size = Some(inner);
            ctx.send_viewport_cmd(ViewportCommand::InnerSize(Self::SETUP_SIZE));
        }
        self.screen = s;
        self.info = None;
    }

    /// Open the project at or above `start`. Returns whether one was opened.
    pub(crate) fn open_project_at(&mut self, start: &Path) -> bool {
        let Some(loc) = quack_core::discover(start) else { return false };
        match loc.load() {
            Ok(lp) => {
                self.set_project(lp);
                true
            }
            Err(e) => {
                self.error = Some(Notice::new(Face::Confused, "Couldn't open that project.", e.to_string()));
                false
            }
        }
    }

    fn set_project(&mut self, lp: LoadedProject) {
        self.drop_session();
        self.recent.retain(|p| *p != lp.root);
        self.recent.insert(0, lp.root.clone());
        self.recent.truncate(6);
        self.project = Some(lp);
        self.reload_op_form();
        self.project_warn_open = true;
        self.error = None;
        self.refresh_runs();
        self.screen = Screen::Project;
    }

    pub(crate) fn refresh_runs(&mut self) {
        self.project_runs = self
            .project
            .as_ref()
            .and_then(|lp| Runs::new(&lp.project.id).ok())
            .and_then(|r| r.list().ok())
            .map(|l| logic::recent_runs(l, 6))
            .unwrap_or_default();
    }

    /// Pause whatever is open: pending text is logged, the command stopped, the
    /// session released. A run stays open and can be resumed from the project.
    pub(crate) fn drop_session(&mut self) {
        self.commit_all();
        if let Some(p) = &self.pw {
            p.runner.stop();
        }
        self.pw = None;
        self.ask_browser = None;
        self.loaded = None;
        self.bufs.clear();
        self.dirty.clear();
        self.confirm_end = None;
    }

    fn start_for_sheet(&mut self, sheet: &Path) {
        let Some(lp) = &self.project else { return };
        let abs = std::path::absolute(sheet).unwrap_or_else(|_| sheet.to_path_buf());
        let idx = lp.project.suites.iter().position(|s| lp.resolve(&s.sheet) == abs).unwrap_or(0);
        self.begin_start_run(idx);
    }

    pub(crate) fn begin_start_run(&mut self, suite: usize) {
        let Some(lp) = &self.project else { return };
        if lp.project.suites.is_empty() || lp.project.environments.is_empty() {
            self.error = Some(Notice::new(
                Face::Open,
                "This project needs a suite and an environment first.",
                "Set it up again, or add them to .quack/project.toml.",
            ));
            return;
        }
        let env = lp.project.environments.iter().position(|e| e.id == "local").unwrap_or(0);
        let build = logic::build_default(lp, env);
        self.start = Some(StartRun { suite: suite.min(lp.project.suites.len() - 1), env, build, build_touched: false, tester: self.tester.clone() });
        self.error = None;
        self.screen = Screen::StartRun;
    }

    /// Create and open a run from the start-run dialog.
    fn do_start_run(&mut self) {
        let (Some(lp), Some(st)) = (self.project.clone(), self.start.as_ref()) else { return };
        let (Some(suite), Some(env)) = (lp.project.suites.get(st.suite), lp.project.environments.get(st.env)) else { return };
        let tester = st.tester.trim().to_string();
        if tester.is_empty() {
            self.error = Some(Notice::new(Face::Open, "Add your name first.", "The run records who tested it."));
            return;
        }
        let build = st.build.clone();
        let result = Runs::new(&lp.project.id).and_then(|runs| {
            let info = runs.create(&lp.project, &suite.id, &env.id, Some(&build), &tester)?;
            Ok((runs, info))
        });
        match result {
            Ok((runs, info)) => {
                self.tester = tester;
                self.open_run(&lp, runs, info);
            }
            Err(e) => self.run_error(&e),
        }
    }

    fn run_error(&mut self, e: &quack_core::Error) {
        let (h, b) = logic::open_error_banner(e);
        self.error = Some(Notice::new(Face::Worried, h, b));
    }

    /// Open a run's session and show its rows.
    pub(crate) fn open_run(&mut self, lp: &LoadedProject, runs: Runs, info: RunInfo) {
        self.commit_all();
        self.loaded = None;
        let stamp = lp.project.suite(&info.suite).and_then(|s| Self::stamp_of(&lp.resolve(&s.sheet)));
        match runs.open(lp, &info.id) {
            Ok(session) => {
                let Some(suite) = lp.project.suite(&info.suite) else { return };
                let source = lp.resolve(&suite.sheet);
                let l = Self::make_loaded(session, source, suite.worksheet.clone(), suite.result_column.as_deref(), Some(ActiveRun { info, runs }), stamp);
                self.row = 0;
                self.bufs.clear();
                self.dirty.clear();
                self.error = None;
                self.banner_open = true;
                self.strip_row = None;
                self.loaded = Some(l);
                self.screen = Screen::Sheet;
                self.start = None;
            }
            Err(e) => {
                self.run_error(&e);
            }
        }
    }

    fn resume_run(&mut self, id: &str) {
        let Some(lp) = self.project.clone() else { return };
        match Runs::new(&lp.project.id).and_then(|runs| runs.get(id).map(|i| (runs, i))) {
            Ok((runs, info)) => self.open_run(&lp, runs, info),
            Err(e) => self.run_error(&e),
        }
    }

    /// End the run: its summary is stored and the run is closed.
    fn end_run(&mut self) {
        self.commit_all();
        if let Some(p) = &self.pw {
            p.runner.stop();
        }
        let Some(l) = &self.loaded else { return };
        let Some(run) = &l.run else { return };
        let res_name = l.result_col.map(|c| l.session.schema().columns[c].name.clone());
        match run.runs.close(&run.info.id, &l.session, res_name.as_deref()) {
            Ok(info) => {
                self.summary = Some(Summary { info });
                self.pw = None;
                self.error = None;
                self.info = None;
                self.screen = Screen::Summary;
            }
            Err(e) => self.error = Some(Notice::new(Face::Worried, "Couldn't end the run.", e.to_string())),
        }
        self.confirm_end = None;
    }

    // ---------- quick sheet ----------

    /// What an `.xlsx` is right now (call just before loading it); other files are not written into.
    pub(crate) fn stamp_of(path: &Path) -> Option<SourceStamp> {
        (crate::save_results::target_of(path) == crate::save_results::Target::Xlsx).then(|| SourceStamp::capture(path).ok()).flatten()
    }

    fn make_loaded(session: Session, source: PathBuf, sheet_arg: Option<String>, result_name: Option<&str>, run: Option<ActiveRun>, stamp: Option<SourceStamp>) -> Loaded {
        let by_name = result_name.and_then(|n| session.schema().columns.iter().find(|c| c.name.eq_ignore_ascii_case(n.trim())).map(|c| c.index));
        let result_col = by_name.or_else(|| logic::result_column(session.schema()));
        let mut file_name = source.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        if let Some(t) = &session.sheet().sheet_name {
            file_name += &format!(" · {t}");
        }
        let mut l = Loaded {
            session,
            file_name,
            source,
            sheet_arg,
            result_col,
            statuses: vec![],
            run,
            stamp,
        };
        l.statuses = (0..l.session.row_count()).map(|r| l.status_of(r)).collect();
        l
    }

    /// Open a sheet in quick mode. Pending edits are committed and the current session dropped
    /// first, so reopening the same sheet does not trip over our own lock. If the open fails, the
    /// previous sheet comes back.
    pub(crate) fn open(&mut self, path: PathBuf, sheet: Option<String>) {
        self.commit_all();
        let prev = self.loaded.take().filter(|l| l.run.is_none()).map(|l| (l.source, l.sheet_arg, self.row));
        match Self::try_open(&path, sheet.clone()) {
            Ok(l) => {
                let same = prev.as_ref().is_some_and(|(p, s, _)| *p == path && *s == sheet);
                self.row = if same { prev.map_or(0, |p| p.2).min(l.session.row_count().saturating_sub(1)) } else { 0 };
                self.banner_open = true;
                self.loaded = Some(l);
                self.bufs.clear();
                self.dirty.clear();
                self.error = None;
                self.info = None;
                self.strip_row = None;
                self.screen = Screen::Sheet;
                self.remember(&path);
                if let Some(sz) = self.card.sizes.get(&path.to_string_lossy().into_owned()).filter(|_| self.card.per_sheet) {
                    self.restore_size = Some(crate::card::window_for(*sz));
                }
            }
            Err(e) => {
                let name = path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                self.error = Some(match e {
                    quack_core::Error::Locked(_) => Notice::new(Face::Confused, "This sheet is already open in another Quack window.", "Close that window, or open a different sheet."),
                    e => Notice::new(Face::Confused, format!("Couldn't open {name}."), e.to_string()),
                });
                if let Some((p, s, row)) = prev
                    && let Ok(l) = Self::try_open(&p, s)
                {
                    self.row = row.min(l.session.row_count().saturating_sub(1));
                    self.loaded = Some(l);
                }
                self.bufs.clear();
                self.dirty.clear();
            }
        }
    }

    pub(crate) fn try_open(path: &Path, sheet: Option<String>) -> quack_core::Result<Loaded> {
        let stamp = Self::stamp_of(path);
        let sh = quack_core::load(path, &LoadOptions { sheet: sheet.clone(), ..Default::default() })?;
        let schema = quack_core::infer_schema(&sh);
        let store = sh.store_path();
        let session = Session::open(sh, schema, &store)?;
        Ok(Self::make_loaded(session, path.to_path_buf(), sheet, None, None, stamp))
    }

    fn pick_file(&mut self) {
        let f = rfd::FileDialog::new().add_filter("Spreadsheets", &["csv", "xlsx", "xls", "ods"]).pick_file();
        if let Some(p) = f {
            self.drop_run_for_quick();
            self.open(p, None);
        }
    }

    /// Leaving a project run for a quick sheet pauses the run.
    fn drop_run_for_quick(&mut self) {
        if self.loaded.as_ref().is_some_and(|l| l.run.is_some()) {
            self.drop_session();
        }
    }

    pub(crate) fn go(&mut self, row: usize) {
        self.commit_all();
        if let Some(l) = &self.loaded {
            self.row = row.min(l.session.row_count().saturating_sub(1));
            self.bufs.clear();
        }
    }

    /// Log any pending text-field edits of the current row.
    pub(crate) fn commit_all(&mut self) {
        let cols: Vec<usize> = self.dirty.drain().collect();
        for c in cols {
            let Some(t) = self.bufs.get(&c).cloned() else { continue };
            let v = if t.is_empty() { Value::Empty } else { Value::Text(t) };
            let same = self.loaded.as_ref().and_then(|l| l.session.value(self.row, c).ok()).is_some_and(|cur| cur == v);
            if !same {
                self.set(c, v);
            }
        }
    }

    pub(crate) fn row_count(&self) -> usize {
        self.loaded.as_ref().map_or(0, |l| l.session.row_count())
    }

    pub(crate) fn say(&mut self, n: Notice) {
        self.info = Some((n, self.now));
    }

    pub(crate) fn set(&mut self, col: usize, v: Value) {
        self.set_at(self.row, col, v);
    }

    fn set_at(&mut self, row: usize, col: usize, v: Value) {
        let Some(l) = &mut self.loaded else { return };
        match l.session.set(row, col, v) {
            Ok(()) => {
                self.error = None;
                let before = l.statuses.get(row).copied();
                l.refresh(row);
                let streak = quack_core::results::pass_streak(&l.statuses, row);
                if before != Some(Status::Pass) && streak > 0 && streak.is_multiple_of(10) {
                    self.say(Notice::new(Face::Roll, format!("{streak} passes in a row."), ""));
                }
            }
            Err(e) => self.error = Some(Notice::new(Face::Worried, "Couldn't log that edit.", e.to_string())),
        }
    }

    fn undo(&mut self) {
        let Some(l) = &mut self.loaded else { return };
        match l.session.undo() {
            Ok(Some((r, _))) => {
                l.refresh(r);
                self.row = r;
                self.bufs.clear();
                self.dirty.clear();
                self.error = None;
            }
            Ok(None) => self.say(Notice::new(Face::Open, "Nothing to undo.", "No edits are logged yet.")),
            Err(e) => self.error = Some(Notice::new(Face::Worried, "Couldn't undo.", e.to_string())),
        }
    }

    pub(crate) fn save(&mut self) {
        use crate::save_results::{self, Target};
        self.commit_all();
        let Some(l) = &self.loaded else { return };
        let target = save_results::target_of(&l.source);
        if target == Target::Xlsx {
            // The Save results window offers a copy or the original and shows what was written.
            self.info = None;
            self.error = None;
            self.save_dialog = Some(save_results::SaveDialog::new(&l.source));
            return;
        }
        let out = logic::results_path(&l.source, l.session.sheet().sheet_name.as_deref());
        match l.session.write_back(&out) {
            Ok(()) => {
                self.error = None;
                self.wink_until = Some(self.now + logic::WINK_SECS);
                let name = out.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                let left = l.result_col.map_or(0, |_| l.statuses.iter().filter(|s| **s == Status::Empty).count());
                let mut saved = format!("Saved as {name}, next to your sheet.");
                if target == Target::CsvCopyOnly {
                    saved += &format!(" {}", save_results::NOT_WRITABLE);
                }
                self.say(match left {
                    0 => Notice::new(Face::Wink, "Results written.", saved),
                    1 => Notice::new(Face::Nudge, "Results written.", format!("{saved} 1 row has no result yet.")),
                    n => Notice::new(Face::Nudge, "Results written.", format!("{saved} {n} rows have no result yet.")),
                });
            }
            Err(e) => self.error = Some(Notice::new(Face::Worried, "Couldn't write results.", e.to_string())),
        }
    }

    fn next_untouched(&mut self) {
        let Some(l) = &self.loaded else { return };
        match logic::next_untouched(&l.session.untouched_rows(), self.row) {
            Some(r) => self.go(r),
            None => self.say(Notice::new(Face::Open, "No untouched rows left.", "Every row has a result or an edit.")),
        }
    }

    pub(crate) fn apply(&mut self, a: Action) {
        // Any action dismisses the last status; the action may set a new one.
        self.info = None;
        if !matches!(a, Action::Undo) {
            self.commit_all();
        }
        match a {
            Action::Next => self.go(self.row + 1),
            Action::Prev => self.go(self.row.saturating_sub(1)),
            Action::SetResult(n) => self.pick_result(n),
            Action::Undo => self.undo(),
            Action::Save => self.save(),
        }
    }

    fn handle_keys(&mut self, ctx: &egui::Context) {
        if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::M)) {
            self.toggle_mini(ctx);
            return;
        }
        if self.row_count() == 0 || self.screen != Screen::Sheet {
            return;
        }
        let typing = ctx.egui_wants_keyboard_input();
        const KEYS: [(egui::Key, Key); 13] = [
            (egui::Key::J, Key::J),
            (egui::Key::K, Key::K),
            (egui::Key::Z, Key::Z),
            (egui::Key::S, Key::S),
            (egui::Key::Num1, Key::Num(1)),
            (egui::Key::Num2, Key::Num(2)),
            (egui::Key::Num3, Key::Num(3)),
            (egui::Key::Num4, Key::Num(4)),
            (egui::Key::Num5, Key::Num(5)),
            (egui::Key::Num6, Key::Num(6)),
            (egui::Key::Num7, Key::Num(7)),
            (egui::Key::Num8, Key::Num(8)),
            (egui::Key::Num9, Key::Num(9)),
        ];
        let actions: Vec<Action> = ctx.input(|i| {
            KEYS.iter()
                .filter(|(k, _)| i.key_pressed(*k))
                .filter_map(|(_, k)| logic::key_action(*k, i.modifiers.command, typing))
                .collect()
        });
        for a in actions {
            // Docked, only Write results stays available.
            if !self.mini || a == Action::Save {
                self.apply(a);
            }
        }
    }

    // ---------- Run row (Playwright) ----------

    pub(crate) fn pw_available(&self) -> bool {
        self.project.as_ref().is_some_and(|lp| lp.project.automation.playwright.is_some()) && self.loaded.as_ref().is_some_and(|l| l.run.is_some())
    }

    pub(crate) fn pw_running(&self) -> bool {
        self.pw.as_ref().is_some_and(|p| !p.finished)
    }

    fn log(&mut self, text: impl Into<String>, kind: LogKind) {
        if let Some(p) = &mut self.pw {
            logic::push_log(&mut p.log, (text.into(), kind));
        }
    }

    /// Run the Playwright test for the current row. Only called from the Run row button.
    pub(crate) fn run_row(&mut self, browser_override: Option<String>) {
        if self.pw_running() {
            return;
        }
        self.commit_all();
        let (Some(lp), Some(l)) = (self.project.clone(), self.loaded.as_ref()) else { return };
        let (Some(pw), Some(run)) = (lp.project.automation.playwright.clone(), l.run.as_ref()) else { return };
        let env = lp.project.environment(&run.info.environment).cloned();
        let schema = l.session.schema();
        let Some(id_col) = schema.id_column() else {
            self.error = Some(Notice::new(Face::Open, "This suite has no ID column.", "Run row needs the row's ID to find its test."));
            return;
        };
        let row = self.row;
        let row_id = l.session.cell_text(row, id_col.index).unwrap_or_default();
        let from_row = schema
            .columns
            .iter()
            .find(|c| c.name.eq_ignore_ascii_case("browser") && matches!(c.kind, ColumnKind::Enum { .. }))
            .and_then(|c| match l.session.value(row, c.index) {
                Ok(Value::Choice(v)) => Some(v),
                _ => None,
            });
        let from_row = browser_override.or(from_row);
        let browser = match logic::resolve_browser(logic::uses_browser(&pw), from_row.as_deref(), &self.default_browsers) {
            logic::BrowserChoice::Ask => {
                self.ask_browser = Some((String::new(), row));
                return;
            }
            logic::BrowserChoice::Use(b) => Some(b),
            logic::BrowserChoice::NotNeeded => None,
        };
        let built = pw.placeholders(&row_id, browser.as_deref(), env.as_ref()).and_then(|vars| Ok((pw.argv(&vars)?, pw.env_vars(&vars)?)));
        match built {
            Ok((argv, envv)) => {
                self.error = None;
                self.info = None;
                let mut log = VecDeque::new();
                logic::push_log(&mut log, (format!("$ {}", argv.join(" ")), LogKind::Cmd));
                let runner = Runner::spawn(&argv, &envv, &lp.root);
                self.pw = Some(PwState { runner, log, row, row_id, started: Instant::now(), finished: false });
            }
            Err(e) => {
                let m = match &e {
                    quack_core::Error::Project(m) => m.clone(),
                    e => e.to_string(),
                };
                self.error = Some(Notice::new(Face::Worried, "Couldn't build the command.", m));
            }
        }
    }

    /// Pull output from the running command into the log, and apply its result when it ends.
    fn poll_pw(&mut self) {
        let Some(p) = &mut self.pw else { return };
        if p.finished {
            return;
        }
        let msgs = p.runner.poll();
        let mut exit: Option<Option<i32>> = None;
        for m in msgs {
            match m {
                Msg::Line(t, err) => logic::push_log(&mut p.log, (t, if err { LogKind::Err } else { LogKind::Out })),
                Msg::Exit(c) => exit = Some(c),
                Msg::SpawnFailed(e) => {
                    logic::push_log(&mut p.log, (e.clone(), LogKind::Bad));
                    p.finished = true;
                    self.error = Some(Notice::new(Face::Worried, "Couldn't start the command.", format!("{e}. Is it installed, and on your PATH?")));
                    return;
                }
            }
        }
        if let Some(code) = exit {
            p.finished = true;
            let stopped = p.runner.was_stopped();
            let (row, row_id) = (p.row, p.row_id.clone());
            let lines: Vec<String> = p.log.iter().filter(|(_, k)| matches!(k, LogKind::Out | LogKind::Err)).map(|(t, _)| t.clone()).collect();
            let took = p.started.elapsed().as_secs() as i64;
            self.finish_row(row, &row_id, logic::exit_outcome(code, stopped), code, &lines, took);
        }
    }

    fn finish_row(&mut self, row: usize, row_id: &str, outcome: RunOutcome, code: Option<i32>, lines: &[String], took: i64) {
        let Some(l) = &self.loaded else { return };
        let (res_col, notes_col) = (l.result_col, logic::notes_column(l.session.schema()));
        let options = res_col.and_then(|c| match &l.session.schema().columns[c].kind {
            ColumnKind::Enum { options } => Some(options.clone()),
            _ => None,
        });
        let want = match outcome {
            RunOutcome::Pass => Some(Status::Pass),
            RunOutcome::Fail => Some(Status::Fail),
            RunOutcome::Stopped => None,
        };
        let code_text = code.map_or("a signal".to_string(), |c| c.to_string());
        let Some(want) = want else {
            self.log("Stopped. Nothing was logged.", LogKind::Dim);
            self.say(Notice::new(Face::Open, format!("Stopped {row_id}."), "No result was logged for it."));
            return;
        };
        let word = if want == Status::Pass { "Pass" } else { "Fail" };
        match (res_col, options.as_ref().and_then(|o| logic::result_option(o, want).cloned())) {
            (Some(c), Some(opt)) => {
                self.commit_all();
                self.set_at(row, c, Value::Choice(opt));
                if row == self.row {
                    self.bufs.remove(&c);
                }
                self.log(format!("Exit {code_text}. {row_id} set to {word}."), if want == Status::Pass { LogKind::Good } else { LogKind::Bad });
            }
            _ => self.log(format!("Exit {code_text}. This suite has no {word} option to set."), LogKind::Dim),
        }
        if want == Status::Fail
            && let (Some(n), Some(line)) = (notes_col, logic::last_error_line(lines))
        {
            let empty = self.loaded.as_ref().and_then(|l| l.session.value(row, n).ok()).is_none_or(|v| match v {
                Value::Empty => true,
                Value::Text(t) => t.trim().is_empty(),
                _ => false,
            });
            if empty {
                self.set_at(row, n, Value::Text(line));
                if row == self.row {
                    self.bufs.remove(&n);
                    self.dirty.remove(&n);
                }
            }
        }
        let (face, head) = if want == Status::Pass {
            (Face::Happy, format!("{row_id} passed in {}.", logic::format_duration(took)))
        } else {
            (Face::Worried, format!("{row_id} failed."))
        };
        self.say(Notice::new(face, head, if want == Status::Pass { "Result set to Pass." } else { "Result set to Fail. The last error line is in the notes." }));
    }

    // ---------- window and dock ----------

    /// A Compact card (320 × 236) plus its shadow; the smallest is a 220 × 48 pill.
    pub(crate) const FULL_SIZE: Vec2 = Vec2::new(324.0, 248.0);
    pub(crate) const MIN_SIZE: Vec2 = Vec2::new(224.0, 60.0);
    const SETUP_SIZE: Vec2 = Vec2::new(560.0, 720.0);

    pub(crate) fn monitor(ctx: &egui::Context) -> (f32, f32) {
        ctx.input(|i| i.viewport().monitor_size).map_or((1920.0, 1080.0), |v| (v.x, v.y))
    }

    pub(crate) fn outer(ctx: &egui::Context) -> Option<Rect> {
        ctx.input(|i| i.viewport().outer_rect)
    }

    pub(crate) fn toggle_mini(&mut self, ctx: &egui::Context) {
        if self.screen == Screen::Setup {
            return;
        }
        self.commit_all();
        // Without an outer rect (Wayland) the compositor owns placement: don't fight it.
        let outer = Self::outer(ctx);
        let mon = Self::monitor(ctx);
        let dock = Vec2::new(logic::DOCK_W, logic::DOCK_H);
        if self.mini {
            ctx.send_viewport_cmd(ViewportCommand::MinInnerSize(Self::MIN_SIZE));
            let (pos, size) = self.prev.take().unwrap_or((Pos2::ZERO, Self::FULL_SIZE));
            ctx.send_viewport_cmd(ViewportCommand::InnerSize(size));
            if let Some(o) = outer {
                let target = if pos == Pos2::ZERO {
                    let origin = logic::monitor_origin((o.center().x, o.center().y), mon);
                    Pos2::new(origin.0 + 40.0, origin.1 + 40.0)
                } else {
                    pos
                };
                ctx.send_viewport_cmd(ViewportCommand::OuterPosition(target));
            }
            self.mini = false;
        } else {
            let inner = ctx.input(|i| i.viewport().inner_rect);
            if let (Some(o), Some(i)) = (outer, inner) {
                self.prev = Some((o.min, i.size()));
            }
            self.seen = self.loaded.as_ref().map(|l| l.statuses.clone()).unwrap_or_default();
            self.active_at = self.now;
            ctx.send_viewport_cmd(ViewportCommand::MinInnerSize(dock));
            ctx.send_viewport_cmd(ViewportCommand::InnerSize(dock));
            if let Some(o) = outer {
                let origin = logic::monitor_origin((o.center().x, o.center().y), mon);
                let (x, y) = logic::dock_pos(origin, mon, (dock.x, dock.y), self.side, 0.0);
                ctx.send_viewport_cmd(ViewportCommand::OuterPosition(Pos2::new(x, y)));
            }
            self.mini = true;
        }
    }

    pub(crate) fn dock_face(&self) -> Face {
        let empty: &[Status] = &[];
        logic::dock_face(&DockInputs {
            running: self.pw_running(),
            wink_until: self.wink_until,
            now: self.now,
            active_at: self.active_at,
            statuses: self.loaded.as_ref().map_or(empty, |l| &l.statuses),
            seen: &self.seen,
        })
    }

    fn mini_ui(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let rect = ui.max_rect();
        let resp = ui.interact(rect, ui.scope_id().with("duck"), Sense::click_and_drag()).on_hover_cursor(egui::CursorIcon::PointingHand);
        let hovered = resp.hovered() || resp.dragged();
        self.art.dock(ui, self.dock_face(), rect, self.side == Side::Left, hovered);
        if let Some(l) = &self.loaded {
            let (done, total) = logic::progress(&l.statuses);
            let p = ui.painter();
            let g = p.layout_no_wrap(format!("{done}/{total}"), theme::nunito_xb(12.0), theme::INK);
            let size = g.size() + Vec2::new(14.0 + 4.0, 2.0 + 4.0);
            let x = if self.side == Side::Right { rect.left() + 2.0 } else { rect.right() - 2.0 - size.x };
            let pill = Rect::from_min_size(Pos2::new(x, rect.bottom() - 4.0 - size.y), size);
            let cr = CornerRadius::same(255);
            p.rect_filled(pill, cr, theme::DUCK);
            p.galley(pill.center() - g.size() / 2.0, g, theme::INK);
        }
        // Sleep and wink are driven by time, so wake up when they are due.
        if let Some(t) = self.wink_until.filter(|t| *t > self.now) {
            ctx.request_repaint_after(Duration::from_secs_f64(t - self.now + 0.05));
        }
        let idle_left = logic::SLEEP_AFTER_SECS - (self.now - self.active_at);
        if idle_left > 0.0 {
            ctx.request_repaint_after(Duration::from_secs_f64(idle_left + 0.05));
        }
        if self.pw_running() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        self.dock_drag(&ctx, &resp);
        if resp.clicked() && self.drag.is_none() {
            self.toggle_mini(&ctx);
        }
    }

    /// Dragging the duck moves the window; on release it docks to the nearest
    /// side of the monitor it is on.
    fn dock_drag(&mut self, ctx: &egui::Context, resp: &egui::Response) {
        if let Some(o) = self.track_move(ctx, resp) {
            let (side, (x, y)) = logic::snap_target((o.min.x, o.min.y), (logic::DOCK_W, logic::DOCK_H), Self::monitor(ctx), 0.0);
            self.side = side;
            ctx.send_viewport_cmd(ViewportCommand::OuterPosition(Pos2::new(x, y)));
        }
    }

    // ---------- header ----------

    fn header(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let w = ui.available_width();
        // Hover only: dragging the header's empty space falls through to the card, which moves the window.
        let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 30.0), Sense::hover());
        let rows = match (&self.loaded, self.screen) {
            (Some(l), Screen::Sheet) if l.session.row_count() > 0 => format!("Row {} of {}", self.row + 1, l.session.row_count()),
            (Some(_), Screen::Sheet) => "No rows".to_string(),
            _ => String::new(),
        };
        let mut right = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(egui::Layout::right_to_left(egui::Align::Center)));
        right.spacing_mut().item_spacing.x = 8.0;
        if widgets::icon_button(&mut right, 1).on_hover_text("Close").clicked() {
            self.commit_all();
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
        if self.screen != Screen::Setup && widgets::icon_button(&mut right, 0).on_hover_text("Minimize to duck (Ctrl+M)").clicked() {
            self.toggle_mini(&ctx);
        }
        if !rows.is_empty() {
            right.label(RichText::new(&rows).font(theme::nunito_xb(13.0)));
        }
        let left_rect = Rect::from_min_max(rect.min, Pos2::new((right.min_rect().left() - 8.0).max(rect.min.x + 60.0), rect.max.y));
        let mut left = ui.new_child(egui::UiBuilder::new().max_rect(left_rect).layout(egui::Layout::left_to_right(egui::Align::Center)));
        left.spacing_mut().item_spacing.x = 8.0;
        let (mark, _) = left.allocate_exact_size(Vec2::splat(28.0), Sense::hover());
        self.art.paint(&left, Img::Mark, mark);
        match self.screen {
            Screen::Welcome => {
                left.label(RichText::new("Quack").font(theme::display(17.0)));
            }
            Screen::Setup => {
                left.label(RichText::new("Set up a project").font(theme::display(17.0)));
            }
            _ => self.project_switcher(&mut left),
        }
    }

    /// The header's project switcher: project name, and a menu to move between projects.
    fn project_switcher(&mut self, ui: &mut Ui) {
        let quick = self.loaded.as_ref().filter(|l| l.run.is_none()).map(|l| l.file_name.clone());
        let in_project = self.project.is_some() && !(self.screen == Screen::Sheet && quick.is_some());
        let label = match (&self.project, &quick) {
            (Some(lp), _) if in_project => lp.project.name.clone().chars().take(40).collect::<String>().trim().to_string(),
            (_, Some(f)) => f.clone(),
            _ => "Quack".to_string(),
        };
        let label = if label.is_empty() { self.project.as_ref().map_or("Quack".into(), |lp| lp.project.id.clone()) } else { label };
        let resp = widgets::switcher(ui, &label, ui.available_width());
        let mut cmd = None;
        egui::Popup::menu(&resp).show(|ui| {
            ui.set_min_width(230.0);
            ui.spacing_mut().item_spacing.y = 2.0;
            if let Some(lp) = &self.project {
                let name = if lp.project.name.is_empty() { lp.project.id.clone() } else { lp.project.name.clone() };
                if widgets::menu_item(ui, &name, in_project).clicked() {
                    cmd = Some(Cmd::ProjectHome);
                    ui.close();
                }
            }
            if let Some(f) = &quick {
                widgets::menu_item(ui, &format!("Quick sheet: {f}"), !in_project);
            }
            for p in self.recent.iter().filter(|p| self.project.as_ref().is_none_or(|lp| lp.root != **p)) {
                let n = p.file_name().map_or_else(|| p.to_string_lossy().into_owned(), |s| s.to_string_lossy().into_owned());
                if widgets::menu_item(ui, &n, false).on_hover_text(p.to_string_lossy()).clicked() {
                    cmd = Some(Cmd::OpenRecent(p.clone()));
                    ui.close();
                }
            }
            ui.separator();
            if widgets::menu_item(ui, "Open another project\u{2026}", false).clicked() {
                cmd = Some(Cmd::OpenProjectDialog);
                ui.close();
            }
            if widgets::menu_item(ui, "Quick sheet\u{2026}", false).clicked() {
                cmd = Some(Cmd::QuickSheetDialog);
                ui.close();
            }
            if widgets::menu_item(ui, "Set up a project\u{2026}", false).clicked() {
                cmd = Some(Cmd::SetupDialog);
                ui.close();
            }
        });
        if cmd.is_some() {
            self.cmd = cmd;
        }
    }

    fn run_cmd(&mut self, ctx: &egui::Context, c: Cmd) {
        match c {
            Cmd::ProjectHome | Cmd::BackToProject => {
                self.drop_session();
                self.refresh_runs();
                self.set_screen(ctx, Screen::Project);
                if self.project.is_none() {
                    self.screen = Screen::Welcome;
                }
            }
            Cmd::OpenRecent(p) => {
                if !self.open_project_at(&p) && self.error.is_none() {
                    self.error = Some(Notice::new(Face::Worried, "That project isn't there any more.", p.to_string_lossy().into_owned()));
                    self.recent.retain(|r| *r != p);
                }
                self.after_project_nav(ctx);
            }
            Cmd::OpenProjectDialog => {
                if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                    if !self.open_project_at(&dir) && self.error.is_none() {
                        self.error = Some(Notice::new(Face::Open, "No Quack project in that folder.", "Set one up from the welcome screen."));
                    }
                    self.after_project_nav(ctx);
                }
            }
            Cmd::QuickSheetDialog => {
                self.set_screen(ctx, if self.loaded.is_some() { Screen::Sheet } else { self.screen });
                self.pick_file();
            }
            Cmd::SetupDialog => {
                self.drop_session();
                self.wizard = Some(Box::new(Wizard::new()));
                self.set_screen(ctx, Screen::Setup);
            }
            Cmd::StartRun(i) => {
                self.begin_start_run(i);
            }
            Cmd::BeginRun => self.do_start_run(),
            Cmd::Resume(id) => self.resume_run(&id),
            Cmd::EndRun => self.end_run(),
            Cmd::RunRow => self.run_row(None),
            Cmd::StopRow => {
                if let Some(p) = &self.pw {
                    p.runner.stop();
                }
            }
            Cmd::SetupDone(o) => match *o {
                setup::Outcome::None => {}
                setup::Outcome::Cancel => {
                    self.wizard = None;
                    let to = if self.project.is_some() { Screen::Project } else { Screen::Welcome };
                    self.set_screen(ctx, to);
                }
                setup::Outcome::Open(lp) => {
                    self.wizard = None;
                    self.set_screen(ctx, Screen::Project);
                    self.set_project(lp);
                }
                setup::Outcome::StartRun(lp) => {
                    self.wizard = None;
                    self.set_screen(ctx, Screen::Project);
                    self.set_project(lp);
                    self.begin_start_run(0);
                }
            },
        }
    }

    /// After opening a project from the header, make sure the right screen shows.
    fn after_project_nav(&mut self, ctx: &egui::Context) {
        if self.project.is_some() {
            self.set_screen(ctx, Screen::Project);
        } else if self.loaded.is_none() {
            self.set_screen(ctx, Screen::Welcome);
        }
    }

    // ---------- the sheet screen ----------

    fn title_gap(ui: &mut Ui) {
        ui.add_space(2.0);
    }

    fn row_strip(&mut self, ui: &mut Ui) {
        let Some(l) = &self.loaded else { return };
        let mut jump = None;
        let follow = self.strip_row != Some(self.row);
        let (w, h) = (30.0, 26.0);
        egui::ScrollArea::vertical().id_salt("strip").max_height(3.0 * h + 2.0 * 4.0 + 8.0).auto_shrink([false, true]).show(ui, |ui| {
            egui::Frame::new().inner_margin(egui::Margin::same(4)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::splat(4.0);
                    for (i, st) in l.statuses.iter().enumerate() {
                        let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click());
                        let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                        let (fill, fg) = theme::status_fill(*st);
                        let cr = CornerRadius::same(7);
                        let p = ui.painter();
                        if i == self.row {
                            // Current row: ink ring.
                            p.rect_stroke(rect.expand(1.0), CornerRadius::same(8), Stroke::new(2.0, theme::INK), StrokeKind::Outside);
                            if follow {
                                ui.scroll_to_rect(rect.expand(6.0), None);
                            }
                        }
                        let p = ui.painter();
                        p.rect_filled(rect, cr, fill);
                        p.text(rect.center(), Align2::CENTER_CENTER, i + 1, theme::nunito_b(12.0), fg);
                        if resp.clicked() {
                            jump = Some(i);
                        }
                    }
                });
            });
        });
        self.strip_row = Some(self.row);
        if let Some(j) = jump {
            self.go(j);
            self.info = None;
        }
    }

    /// The banner for what the session found when it opened. One at a time, most
    /// important first: set-aside session, orphaned edits, other ID column, no ID
    /// column, resumed edits.
    fn report_notice(&self) -> Option<(Notice, bool)> {
        let n = quack_core::results::open_notice(&self.loaded.as_ref()?.session)?;
        Some((Notice::new(if n.warn { Face::Worried } else { Face::Munch }, n.head, n.body), n.warn))
    }

    pub(crate) fn banners(&mut self, ui: &mut Ui) {
        // At most one: an error, else the status of the last action, else what the sheet reported.
        if let Some(e) = &self.error {
            if widgets::banner(ui, &mut self.art, e.face, true, &e.head, &e.body, true) {
                self.error = None;
            }
        } else if let Some((n, _)) = &self.info {
            if widgets::banner(ui, &mut self.art, n.face, false, &n.head, &n.body, true) {
                self.info = None;
            }
        } else if self.screen == Screen::Sheet
            && self.banner_open
            && let Some((n, warn)) = self.report_notice()
        {
            if widgets::banner(ui, &mut self.art, n.face, warn, &n.head, &n.body, true) {
                self.banner_open = false;
            }
            if let Some(l) = &self.loaded {
                let orphaned = &l.session.open_report().orphaned;
                if !orphaned.is_empty() {
                    egui::CollapsingHeader::new(widgets::small(&format!("See the {} edits", orphaned.len()))).id_salt("orph").show(ui, |ui| {
                        egui::ScrollArea::vertical().max_height(80.0).show(ui, |ui| {
                            for o in orphaned {
                                ui.label(widgets::small(&format!("{} / {}: {}", o.row_label, o.column, value_text(&o.value))));
                            }
                        });
                    });
                }
            }
        }
    }

    fn body(&mut self, ui: &mut Ui) {
        let Some(l) = &self.loaded else { return };
        let row = self.row;
        let result_col = l.result_col;
        let bufs = &mut self.bufs;
        let mut dirty_cols: Vec<usize> = vec![];
        let mut commit = false;
        let mut changes: Vec<(usize, Value)> = vec![];
        let mut errs: Vec<String> = vec![];
        egui::ScrollArea::vertical().id_salt("body").auto_shrink([false, false]).show(ui, |ui| {
            ui.set_width(ui.available_width());
            // Row ID and read-only details form one group.
            ui.scope(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for c in &l.session.schema().columns {
                    let text = l.session.cell_text(row, c.index).unwrap_or_default();
                    match &c.kind {
                        ColumnKind::Id => widgets::row_id(ui, &text),
                        ColumnKind::Info if !text.trim().is_empty() => widgets::info_line(ui, &c.name, &text),
                        _ => {}
                    }
                }
            });
            for c in &l.session.schema().columns {
                let kind = &c.kind;
                if matches!(kind, ColumnKind::Id | ColumnKind::Info) {
                    continue;
                }
                let cur = match l.session.value(row, c.index) {
                    Ok(v) => v,
                    Err(e) => {
                        errs.push(e.to_string());
                        continue;
                    }
                };
                let hint = match kind {
                    ColumnKind::Enum { options } if Some(c.index) == result_col => format!("choice, keys 1 to {}", options.len().min(9)),
                    ColumnKind::Enum { .. } => "choice".to_string(),
                    ColumnKind::Checklist { .. } => "checklist".to_string(),
                    _ => "text".to_string(),
                };
                let id = ui.scope_id().with(("f", row, c.index));
                ui.scope(|ui| {
                    ui.spacing_mut().item_spacing.y = 6.0;
                    widgets::label_caption(ui, &c.name, &hint);
                    let new = match kind {
                        ColumnKind::Enum { options } => widgets::enum_field(ui, id, options, &cur),
                        ColumnKind::Checklist { items } => widgets::checklist_field(ui, id, items, &cur),
                        _ => {
                            let buf = bufs.entry(c.index).or_insert_with(|| match &cur {
                                Value::Text(t) => t.clone(),
                                _ => String::new(),
                            });
                            let (ed, co) = widgets::text_field(ui, id, buf);
                            if ed {
                                dirty_cols.push(c.index);
                            }
                            commit |= co;
                            None
                        }
                    };
                    if let Some(v) = new {
                        changes.push((c.index, v));
                    }
                });
            }
        });
        if let Some(e) = errs.pop() {
            self.error = Some(Notice::new(Face::Worried, "Couldn't read a cell.", e));
        }
        self.dirty.extend(dirty_cols);
        if commit {
            self.commit_all();
        }
        for (col, v) in changes {
            self.info = None;
            self.set(col, v);
        }
    }

    /// Playwright output, dark and monospace.
    fn log_panel(&mut self, ui: &mut Ui) {
        let Some(p) = &self.pw else { return };
        let running = !p.finished;
        let head = format!("Playwright  {}  {}", p.row_id, if running { format!("running {}", logic::format_duration(p.started.elapsed().as_secs() as i64)) } else { "finished".into() });
        let mut hide = false;
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new(head).font(theme::nunito_xb(12.5)).color(theme::MUTED));
            if !running {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add(egui::Label::new(widgets::small("Hide log")).sense(Sense::click())).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        hide = true;
                    }
                });
            }
        });
        widgets::dark_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            egui::ScrollArea::vertical().id_salt("pwlog").max_height(118.0).min_scrolled_height(118.0).auto_shrink([false, false]).stick_to_bottom(true).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                for (t, k) in &p.log {
                    let c = match k {
                        LogKind::Cmd => theme::LOG_YELLOW,
                        LogKind::Out => theme::LOG_FG,
                        LogKind::Err => theme::LOG_RED,
                        LogKind::Good => theme::LOG_GREEN,
                        LogKind::Bad => theme::LOG_RED,
                        LogKind::Dim => theme::LOG_DIM,
                    };
                    ui.label(RichText::new(logic::strip_ansi(t)).font(widgets::mono(12.0)).color(c));
                }
            });
        });
        if hide {
            self.pw = None;
        }
    }

    fn sheet_footer(&mut self, ui: &mut Ui) {
        let mut act = None;
        let mut open = false;
        let mut untouched = false;
        let mut file_bug = false;
        let fail_row = self.row_is_fail();
        let run_mode = self.loaded.as_ref().is_some_and(|l| l.run.is_some());
        let pw_ok = self.pw_available();
        let running = self.pw_running();
        let mut cmd = None;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 10.0);
            if widgets::button(ui, "Write results", true).clicked() {
                act = Some(Action::Save);
            }
            if fail_row && widgets::button(ui, "File bug", false).on_hover_text("File this failure in OpenProject").clicked() {
                file_bug = true;
            }
            if pw_ok {
                if running {
                    if widgets::button(ui, "Stop", false).clicked() {
                        cmd = Some(Cmd::StopRow);
                    }
                } else if widgets::button(ui, "Run row", false).clicked() {
                    cmd = Some(Cmd::RunRow);
                }
            }
            if widgets::button(ui, "Back (K)", false).clicked() {
                act = Some(Action::Prev);
            }
            if widgets::button(ui, "Next (J)", false).clicked() {
                act = Some(Action::Next);
            }
            if widgets::button(ui, "Undo", false).clicked() {
                act = Some(Action::Undo);
            }
            if widgets::button(ui, "Next untouched", false).clicked() {
                untouched = true;
            }
            if run_mode {
                let armed = self.confirm_end.is_some_and(|t| self.now - t < 5.0);
                if widgets::button(ui, if armed { "Yes, end run" } else { "End run" }, armed).clicked() {
                    if armed {
                        cmd = Some(Cmd::EndRun);
                    } else {
                        self.confirm_end = Some(self.now);
                    }
                }
            } else if widgets::button(ui, "Open sheet", false).clicked() {
                open = true;
            }
        });
        if self.confirm_end.is_some_and(|t| self.now - t < 5.0) {
            widgets::muted(ui, "Press again to end the run. It can't be reopened.");
            ui.ctx().request_repaint_after(Duration::from_millis(500));
        }
        self.browser_prompt(ui);
        self.banners(ui);
        if let Some(a) = act {
            self.apply(a);
        }
        if untouched {
            self.info = None;
            self.next_untouched();
        }
        if file_bug {
            self.file_bug_for_card(ui.ctx());
        }
        if open {
            self.info = None;
            self.pick_file();
        }
        if cmd.is_some() {
            self.cmd = cmd;
        }
    }

    /// Ask once which browser (Playwright project) to use when nothing says.
    fn browser_prompt(&mut self, ui: &mut Ui) {
        let Some((text, row)) = &mut self.ask_browser else { return };
        let row = *row;
        let mut go = false;
        let mut cancel = false;
        egui::Frame::new().fill(theme::INFO_TINT).corner_radius(CornerRadius::same(16)).inner_margin(egui::Margin::symmetric(12, 10)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new("Which browser should Playwright use?").font(theme::nunito_xb(14.5)));
            widgets::muted(ui, "This row has no Browser value. Type a Playwright project name. Quack remembers it.");
            ui.horizontal_wrapped(|ui| {
                widgets::text_input(ui, ui.scope_id().with("ask-browser"), text, "chromium", 130.0);
                let ok = !text.trim().is_empty();
                if ui.add_enabled_ui(ok, |ui| widgets::button(ui, "Use and run", true)).inner.clicked() {
                    go = true;
                }
                if widgets::button(ui, "Cancel", false).clicked() {
                    cancel = true;
                }
            });
        });
        if cancel {
            self.ask_browser = None;
        } else if go {
            let b = text.trim().to_string();
            self.ask_browser = None;
            self.default_browsers = b.clone();
            self.row = row;
            self.run_row(Some(b));
        }
    }

    pub(crate) fn sheet_screen(&mut self, ui: &mut Ui) {
        egui::Panel::bottom("footer").frame(egui::Frame::NONE).show_separator_line(false).resizable(false).show(ui, |ui| {
            if self.pw.is_some() {
                self.log_panel(ui);
            }
            ui.add_space(12.0);
            self.sheet_footer(ui);
        });
        if self.row_count() == 0 {
            ui.add_space(20.0);
            ui.vertical_centered(|ui| ui.label("This sheet has a header but no data rows."));
            return;
        }
        Self::title_gap(ui);
        self.row_strip(ui);
        self.body(ui);
    }
}

impl Loaded {
    fn status_of(&self, row: usize) -> Status {
        match self.result_col {
            Some(c) => self.session.value(row, c).map(|v| logic::value_status(&v)).unwrap_or(Status::Empty),
            None => Status::Empty,
        }
    }

    fn refresh(&mut self, row: usize) {
        let s = self.status_of(row);
        if let Some(slot) = self.statuses.get_mut(row) {
            *slot = s;
        }
    }
}

impl eframe::App for QuackApp {
    fn clear_color(&self, _v: &egui::Visuals) -> [f32; 4] {
        Color32::TRANSPARENT.to_normalized_gamma_f32()
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        storage.set_string("tester", self.tester.clone());
        storage.set_string("default_browsers", self.default_browsers.clone());
        let recent: Vec<String> = self.recent.iter().map(|p| p.to_string_lossy().into_owned()).collect();
        storage.set_string("recent_projects", recent.join("\n"));
        if let Some(sz) = self.size {
            storage.set_string("window_size_v2", format!("{},{}", sz.x, sz.y));
        }
        let sheets: Vec<String> = self.recent_sheets.iter().map(|p| p.to_string_lossy().into_owned()).collect();
        storage.set_string("recent_sheets", sheets.join("\n"));
        self.card.save(storage);
        self.op.stored.save(storage);
        storage.set_string("opened_sheet", if self.opened_once { "1" } else { "0" }.into());
    }

    /// Closing from anywhere (Alt+F4, taskbar, the close button) keeps typed text
    /// and stops a command that is still running.
    fn on_exit(&mut self) {
        self.commit_all();
        if let Some(p) = &self.pw {
            p.runner.stop();
        }
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.now = ctx.input(|i| i.time);
        self.frames += 1;
        if ctx.input(|i| i.viewport().close_requested()) {
            // Quitting from the card must not lose unsaved edits in the main window.
            if self.leave_doc() {
                self.on_exit();
            } else {
                ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            }
        }
        self.main_window(&ctx);
        self.card_settings_window(&ctx);
        self.save_dialog_window(&ctx);
        self.bug_window(&ctx);
        if let Some(p) = self.want_card.take() {
            self.drop_run_for_quick();
            let tab = self.tabs.get(&p).cloned();
            self.open(p, tab);
            if self.mini {
                self.toggle_mini(&ctx);
            }
            ctx.send_viewport_cmd(ViewportCommand::Focus);
        }
        if ctx.input(|i| !i.events.is_empty() || i.pointer.is_moving()) {
            self.active_at = self.now;
        }
        if self.start_minimized && (Self::outer(&ctx).is_some() || self.frames > 5) {
            self.start_minimized = false;
            // Nothing has been looked at yet, so any recorded fail is news.
            self.toggle_mini(&ctx);
            self.seen.clear();
            // The saved size is for when it opens again.
            if let (Some(sz), Some(prev)) = (self.restore_size.take(), &mut self.prev) {
                prev.1 = sz;
            }
        }
        if !self.mini && !self.want_setup_size && self.screen != Screen::Setup {
            if let Some(sz) = self.restore_size.take() {
                ctx.send_viewport_cmd(ViewportCommand::InnerSize(sz.max(Self::MIN_SIZE)));
            } else if let Some(r) = ctx.input(|i| i.viewport().inner_rect) {
                if self.size != Some(r.size()) && self.card.per_sheet && let Some(l) = &self.loaded {
                    self.card.sizes.insert(l.source.to_string_lossy().into_owned(), crate::card::card_in(r.size()));
                }
                self.size = Some(r.size());
            }
        }
        if self.want_setup_size {
            // The window may not exist yet on the first frames: ask until it has the size.
            let w = ctx.input(|i| i.viewport().inner_rect).map(|r| r.width());
            if w.is_some_and(|w| (w - Self::SETUP_SIZE.x).abs() < 2.0) || self.frames > 60 {
                self.want_setup_size = false;
            } else {
                ctx.send_viewport_cmd(ViewportCommand::InnerSize(Self::SETUP_SIZE));
                ctx.request_repaint_after(Duration::from_millis(100));
            }
        }
        self.poll_pw();
        if self.pw_running() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        // The status of the last action goes away after 4 seconds.
        if let Some((_, at)) = &self.info {
            if logic::notice_expired(*at, self.now) {
                self.info = None;
            } else {
                ctx.request_repaint_after(Duration::from_secs_f64(logic::NOTICE_SECS - (self.now - at) + 0.05));
            }
        }
        self.handle_keys(&ctx);
        if self.mini {
            self.mini_ui(ui);
            return;
        }
        let full = ui.max_rect();
        // Quiet while the pointer is elsewhere: the whole card, shadow included, fades.
        let alpha = self.card_alpha(&ctx);
        ui.multiply_opacity(alpha);
        self.tick_advance(&ctx);
        let layout = crate::card::Preset::layout(crate::card::card_in(full.size()));
        let sheet_open = self.screen == Screen::Sheet && self.row_count() > 0;
        let pill = sheet_open && layout == crate::card::Preset::Pill;
        let compact = sheet_open && layout == crate::card::Preset::Compact;
        // White card on a soft floor shadow (brand: 0 14px 0 -6px), with room below for it.
        let panel = Rect::from_min_max(full.min + Vec2::splat(2.0), full.max - Vec2::new(2.0, 10.0));
        let cr = CornerRadius::same(if pill { 16 } else { 22 });
        let p = ui.painter();
        p.rect_filled(panel.shrink(6.0).translate(Vec2::new(0.0, 14.0)), cr, theme::SHADOW);
        p.rect_filled(panel, cr, theme::CARD);
        // The card's background moves the window; widgets on it take their own clicks.
        let card = ui.interact(panel, ui.scope_id().with("card"), Sense::click_and_drag());
        self.move_and_snap(&ctx, &card);
        if pill || compact {
            let inner = if pill { panel.shrink2(Vec2::new(10.0, 4.0)) } else { panel.shrink2(Vec2::new(14.0, 12.0)) };
            ui.scope_builder(egui::UiBuilder::new().max_rect(inner), |ui| if pill { self.pill_card(ui) } else { self.compact_card(ui) });
            self.resize_grips(ui);
            return;
        }
        ui.scope_builder(egui::UiBuilder::new().max_rect(panel.shrink(14.0)), |ui| {
            self.header(ui);
            match self.screen {
                Screen::Welcome => self.welcome_screen(ui),
                Screen::Setup => self.setup_screen(ui),
                Screen::Project => self.project_screen(ui),
                Screen::StartRun => self.start_run_screen(ui),
                Screen::Sheet => self.sheet_screen(ui),
                Screen::Summary => self.summary_screen(ui),
            }
        });
        self.resize_grips(ui);
        if let Some(c) = self.cmd.take() {
            self.run_cmd(&ctx, c);
        }
    }
}

pub(crate) fn value_text(v: &Value) -> String {
    match v {
        Value::Empty => String::new(),
        Value::Choice(s) | Value::Text(s) => s.clone(),
        Value::Checks(c) => c.join("; "),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sheet(dir: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("quack-overlay-test-{dir}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("plan.csv");
        std::fs::write(&p, "ID,Scenario,Result [enum: Pass|Fail],Notes\nTC-1,One,,\nTC-2,Two,,\n").unwrap();
        p
    }

    #[test]
    fn reopening_the_same_sheet_is_not_locked() {
        let p = sheet("reopen");
        let mut app = QuackApp::new(Some(p.clone()), None, false);
        assert!(app.loaded.is_some() && app.error.is_none());
        app.row = 1;
        app.open(p.clone(), None);
        assert!(app.error.is_none(), "{:?}", app.error.as_ref().map(|e| &e.head));
        assert_eq!(app.row, 1, "same sheet keeps its row");
        // A failed open brings the previous sheet back, still usable and unlocked by us.
        app.open(p.with_file_name("missing.csv"), None);
        assert!(app.error.is_some());
        assert_eq!(app.loaded.as_ref().map(|l| l.file_name.as_str()), Some("plan.csv"));
        assert_eq!(app.row, 1);
        // A second window really is locked out.
        assert!(matches!(QuackApp::try_open(&p, None), Err(quack_core::Error::Locked(_))));
    }

    #[test]
    fn buffered_text_is_committed_on_exit() {
        use eframe::App;
        let p = sheet("exit");
        let mut app = QuackApp::new(Some(p), None, false);
        let notes = app.loaded.as_ref().unwrap().session.schema().columns.iter().find(|c| c.name == "Notes").unwrap().index;
        app.bufs.insert(notes, "typed, not yet committed".into());
        app.dirty.insert(notes);
        app.on_exit();
        assert_eq!(app.loaded.as_ref().unwrap().session.value(0, notes).unwrap(), Value::Text("typed, not yet committed".into()));
    }

    #[test]
    fn status_clears_on_the_next_action() {
        let p = sheet("status");
        let mut app = QuackApp::new(Some(p), None, false);
        app.apply(Action::Undo);
        assert!(app.info.is_some(), "nothing to undo is announced");
        app.apply(Action::Next);
        assert!(app.info.is_none(), "and gone after the next action");
    }
}
