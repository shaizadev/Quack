//! Pure logic: no display and no quack-core calls required.
use std::path::{Path, PathBuf};

use quack_core::{ColumnKind, Schema, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Pass,
    Fail,
    Blocked,
    Skip,
    Empty,
    Other,
}

/// Map a result cell's text to a status (case-insensitive, prefix match).
pub fn status_of(text: &str) -> Status {
    let t = text.trim().to_lowercase();
    if t.is_empty() {
        return Status::Empty;
    }
    match t.as_str() {
        s if s.starts_with("pass") => Status::Pass,
        s if s.starts_with("fail") => Status::Fail,
        s if s.starts_with("block") => Status::Blocked,
        s if s.starts_with("skip") => Status::Skip,
        _ => Status::Other,
    }
}

/// Column index of the first Enum column whose name contains result/status.
pub fn result_column(schema: &Schema) -> Option<usize> {
    schema
        .columns
        .iter()
        .find(|c| {
            let n = c.name.to_lowercase();
            matches!(c.kind, ColumnKind::Enum { .. }) && (n.contains("result") || n.contains("status"))
        })
        .map(|c| c.index)
}

pub fn value_status(v: &Value) -> Status {
    match v {
        Value::Choice(s) | Value::Text(s) => status_of(s),
        _ => Status::Empty,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Next,
    Prev,
    SetResult(usize),
    Undo,
    Save,
}

/// Plain key press, as a layer-independent description.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    J,
    K,
    Num(u8),
    Z,
    S,
}

/// Map a key press to an action. `typing` means a text field has focus.
pub fn key_action(key: Key, ctrl: bool, typing: bool) -> Option<Action> {
    if ctrl {
        return match key {
            // While typing, Ctrl+Z belongs to the text field's own undo.
            Key::Z if !typing => Some(Action::Undo),
            Key::S => Some(Action::Save),
            _ => None,
        };
    }
    if typing {
        return None;
    }
    match key {
        Key::J => Some(Action::Next),
        Key::K => Some(Action::Prev),
        Key::Num(n @ 1..=9) => Some(Action::SetResult(n as usize - 1)),
        _ => None,
    }
}

/// File-name-safe sheet name. Same rule as quack-core's `store_path_for`:
/// characters outside `[alphanumeric _ - . space]` (this covers the Windows-illegal
/// `< > : " / \ | ? *` and control characters) become `_`, the name is cut to
/// 48 characters, and if that changed it `~<8 hex>` of a hash of the exact
/// name is appended so two different worksheets never share a file.
pub fn safe_sheet_name(sheet: &str) -> String {
    let mut safe: String = sheet
        .chars()
        .take(48)
        .map(|c| if c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | ' ') { c } else { '_' })
        .collect();
    if safe != sheet || safe.is_empty() {
        let mut h: u32 = 0x811c9dc5;
        for b in sheet.bytes() {
            h = (h ^ u32::from(b)).wrapping_mul(0x01000193);
        }
        safe.push_str(&format!("~{h:08x}"));
    }
    safe
}

/// `<full file name>[.<sheet>].results.csv` next to the source. Built with
/// OsString so non-UTF-8 names survive; the sheet name is sanitised.
pub fn results_path(src: &Path, sheet: Option<&str>) -> PathBuf {
    let mut name = src.file_name().map(|s| s.to_os_string()).unwrap_or_else(|| "sheet".into());
    if let Some(sh) = sheet {
        name.push(".");
        name.push(safe_sheet_name(sh));
    }
    name.push(".results.csv");
    src.with_file_name(name)
}

/// Parse CLI args: `path [--sheet NAME]`.
pub fn parse_args(args: &[String]) -> (Option<PathBuf>, Option<String>) {
    let (mut path, mut sheet) = (None, None);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a == "--start-minimized" {
            continue;
        } else if a == "--setup" {
            it.next();
        } else if a == "--sheet" {
            sheet = it.next().cloned();
        } else if let Some(s) = a.strip_prefix("--sheet=") {
            sheet = Some(s.to_string());
        } else if path.is_none() {
            path = Some(PathBuf::from(a));
        }
    }
    (path, sheet)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

/// Top-left of the monitor that contains `center`, for monitors of size `mon`
/// laid out on a grid (what a viewport's outer rect and monitor size allow;
/// egui does not expose the monitor's own origin). Negative origins work.
pub fn monitor_origin(center: (f32, f32), mon: (f32, f32)) -> (f32, f32) {
    let cell = |c: f32, m: f32| if m > 0.0 { (c / m).floor() * m } else { 0.0 };
    (cell(center.0, mon.0), cell(center.1, mon.1))
}

/// Absolute top-left that docks a window of `win` size at `side` of the monitor
/// at `origin` with size `mon`, vertically centred, `margin` px from the edge.
pub fn dock_pos(origin: (f32, f32), mon: (f32, f32), win: (f32, f32), side: Side, margin: f32) -> (f32, f32) {
    let x = match side {
        Side::Left => margin,
        Side::Right => (mon.0 - win.0 - margin).max(0.0),
    };
    (origin.0 + x, origin.1 + ((mon.1 - win.1) / 2.0).max(0.0))
}

/// Nearest screen edge for a window whose left edge is at `rel_x`, measured
/// from the monitor's left edge.
pub fn snap_side(rel_x: f32, win_w: f32, mon_w: f32) -> Side {
    if rel_x + win_w / 2.0 < mon_w / 2.0 { Side::Left } else { Side::Right }
}

/// Keep a docked y (relative to the monitor top) inside the monitor.
pub fn clamp_y(y: f32, win_h: f32, mon_h: f32) -> f32 {
    y.clamp(0.0, (mon_h - win_h).max(0.0))
}

/// Where a dragged dock ends up: the nearest side of the monitor it is on, its
/// y kept inside that monitor. `outer_min` and the result are absolute.
pub fn snap_target(outer_min: (f32, f32), win: (f32, f32), mon: (f32, f32), margin: f32) -> (Side, (f32, f32)) {
    let origin = monitor_origin((outer_min.0 + win.0 / 2.0, outer_min.1 + win.1 / 2.0), mon);
    let side = snap_side(outer_min.0 - origin.0, win.0, mon.0);
    let (x, _) = dock_pos(origin, mon, win, side, margin);
    (side, (x, origin.1 + clamp_y(outer_min.1 - origin.1, win.1, mon.1)))
}

/// Which duck face the dock shows. Maps to `brand/mascot/face-*.svg`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Face {
    Open,
    Think,
    Happy,
    Worried,
    Sleep,
    Wink,
}

pub const SLEEP_AFTER_SECS: f64 = 300.0;
pub const WINK_SECS: f64 = 2.0;
pub const NOTICE_SECS: f64 = 4.0;

pub struct DockInputs<'a> {
    /// A run is in progress (reserved: nothing sets it yet).
    pub running: bool,
    /// Time until which the duck winks after a successful write.
    pub wink_until: Option<f64>,
    pub now: f64,
    /// Time of the last user activity.
    pub active_at: f64,
    pub statuses: &'a [Status],
    /// Row statuses when the overlay was minimized; fails not in here are unseen.
    pub seen: &'a [Status],
}

/// Every row has a result and every result is Pass.
pub fn all_passed(statuses: &[Status]) -> bool {
    !statuses.is_empty() && statuses.iter().all(|s| *s == Status::Pass)
}

/// A row is Fail now that was not Fail when the tester last looked.
pub fn unseen_fail(statuses: &[Status], seen: &[Status]) -> bool {
    statuses.iter().enumerate().any(|(i, s)| *s == Status::Fail && seen.get(i) != Some(&Status::Fail))
}

/// Priority: wink (just wrote), think (running), worried (unseen fail), happy
/// (all rows done and passed: a finished sheet stays happy), sleep (idle 5
/// minutes and not finished), else open.
pub fn dock_face(i: &DockInputs) -> Face {
    if i.wink_until.is_some_and(|t| i.now < t) {
        Face::Wink
    } else if i.running {
        Face::Think
    } else if unseen_fail(i.statuses, i.seen) {
        Face::Worried
    } else if all_passed(i.statuses) {
        Face::Happy
    } else if i.now - i.active_at >= SLEEP_AFTER_SECS {
        Face::Sleep
    } else {
        Face::Open
    }
}

/// A status message set at `set_at` is gone `NOTICE_SECS` later.
pub fn notice_expired(set_at: f64, now: f64) -> bool {
    now - set_at >= NOTICE_SECS
}

/// Index of the option that equals `current`, ignoring case and surrounding space.
pub fn selected_option(options: &[String], current: &str) -> Option<usize> {
    let c = current.trim().to_lowercase();
    if c.is_empty() {
        return None;
    }
    options.iter().position(|o| o.trim().to_lowercase() == c)
}

/// Banner text for a set-aside session: (what happened, what it means).
/// `file` is the name the old session was kept under.
pub fn stale_banner(reason: &quack_core::StaleReason, file: &str) -> (String, String) {
    use quack_core::StaleReason::*;
    match reason {
        DifferentSource => ("Set aside a session from another file".into(), format!("It belonged to a file with a different name. It is kept as {file}, and this sheet starts clean.")),
        DifferentSheet => ("Set aside a session from another worksheet".into(), format!("It is kept as {file}, and this worksheet starts clean.")),
        SchemaVersion(v) => ("Set aside a session this Quack can't read".into(), format!("It uses store version {v}. It is kept as {file}, and this sheet starts clean.")),
        LegacyLayout => ("Set aside a session from an older layout".into(), format!("The sheet changed shape since it was written. It is kept as {file}.")),
        Unreadable => ("Set aside a session that wouldn't open".into(), format!("It is kept as {file}, untouched, and this sheet starts clean.")),
    }
}

/// (rows with a non-empty result, total rows).
pub fn progress(statuses: &[Status]) -> (usize, usize) {
    (statuses.iter().filter(|s| **s != Status::Empty).count(), statuses.len())
}

/// Next row after `cur` among `untouched`, wrapping around.
pub fn next_untouched(untouched: &[usize], cur: usize) -> Option<usize> {
    untouched.iter().copied().find(|&r| r > cur).or_else(|| untouched.iter().copied().find(|&r| r != cur))
}


// ---------- setup wizard ----------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Repo,
    Suites,
    Columns,
    Environments,
    Automation,
    Review,
}

impl Step {
    pub const ALL: [Step; 6] = [Step::Repo, Step::Suites, Step::Columns, Step::Environments, Step::Automation, Step::Review];

    pub fn label(self) -> &'static str {
        match self {
            Step::Repo => "Pick the repo",
            Step::Suites => "Choose suites",
            Step::Columns => "Check columns",
            Step::Environments => "Add environments",
            Step::Automation => "Automation",
            Step::Review => "Review and save",
        }
    }

    /// 1-based.
    pub fn number(self) -> usize {
        Step::ALL.iter().position(|s| *s == self).unwrap_or(0) + 1
    }
}

/// What the wizard knows when it decides where Next goes.
#[derive(Debug, Clone, Copy, Default)]
pub struct WizardFacts {
    pub repo_chosen: bool,
    /// `.quack/project.toml` already exists in the chosen folder.
    pub existing: bool,
    pub picked_sheets: usize,
    pub env_count: usize,
    /// Playwright automation is switched on for the project.
    pub automating: bool,
    /// Suites without an ID column.
    pub suites_without_id: usize,
}

/// The step after `step`, or why there is none yet.
pub fn next_step(step: Step, f: &WizardFacts) -> Result<Step, &'static str> {
    match step {
        Step::Repo if !f.repo_chosen => Err("Pick the folder of your repo first."),
        Step::Repo if f.existing => Ok(Step::Review),
        Step::Repo => Ok(Step::Suites),
        Step::Suites if f.picked_sheets == 0 => Err("Tick at least one sheet."),
        Step::Suites => Ok(Step::Columns),
        Step::Columns if f.automating && f.suites_without_id > 0 => {
            Err("Automation needs an ID column in every suite. Pick one above.")
        }
        Step::Columns => Ok(Step::Environments),
        Step::Environments if f.env_count == 0 => Err("Add at least one environment to test on."),
        Step::Environments => Ok(Step::Automation),
        Step::Automation => Ok(Step::Review),
        Step::Review => Err("This is the last step."),
    }
}

/// The step before `step` (`None` on the first).
pub fn prev_step(step: Step, existing: bool) -> Option<Step> {
    match step {
        Step::Repo => None,
        Step::Suites => Some(Step::Repo),
        Step::Columns => Some(Step::Suites),
        Step::Environments => Some(Step::Columns),
        Step::Automation => Some(Step::Environments),
        Step::Review if existing => Some(Step::Repo),
        Step::Review => Some(Step::Automation),
    }
}

/// Same rule as quack-core's slugs: `[A-Za-z0-9][A-Za-z0-9_-]*`, up to 64.
pub fn valid_slug(s: &str) -> bool {
    s.len() <= 64
        && s.chars().next().is_some_and(|c| c.is_ascii_alphanumeric())
        && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KindPill {
    Id,
    Info,
    Choice,
    Checklist,
    Text,
}

impl KindPill {
    pub const ALL: [KindPill; 5] = [KindPill::Id, KindPill::Info, KindPill::Choice, KindPill::Checklist, KindPill::Text];

    pub fn label(self) -> &'static str {
        match self {
            KindPill::Id => "ID",
            KindPill::Info => "info",
            KindPill::Choice => "choice",
            KindPill::Checklist => "checklist",
            KindPill::Text => "text",
        }
    }
}

pub fn pill_of(kind: &ColumnKind) -> KindPill {
    match kind {
        ColumnKind::Id => KindPill::Id,
        ColumnKind::Info => KindPill::Info,
        ColumnKind::Enum { .. } => KindPill::Choice,
        ColumnKind::Checklist { .. } => KindPill::Checklist,
        ColumnKind::Text => KindPill::Text,
    }
}

/// Distinct non-empty values in order of first appearance, at most `max`;
/// `split` also breaks each cell on `;` (checklist cells).
pub fn options_from_values(values: &[String], split: bool, max: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for v in values {
        let parts: Vec<&str> = if split { v.split(';').collect() } else { vec![v.as_str()] };
        for p in parts {
            let p = p.trim();
            if !p.is_empty() && !out.iter().any(|o| o == p) && out.len() < max {
                out.push(p.to_string());
            }
        }
    }
    out
}

/// Make `col` a `pill` column of `suite` (what the tester picked in setup).
/// `values` are the column's cells, used to build a new choice or checklist.
/// ID is the suite's `id_column`; the others are column overrides.
pub fn set_column_kind(suite: &mut quack_core::Suite, col: &quack_core::Column, pill: KindPill, values: &[String]) {
    use quack_core::{ColumnOverride, OverrideKind};
    let name = col.name.clone();
    if pill == KindPill::Id {
        suite.id_column = Some(name.clone());
        suite.columns.remove(&name);
        return;
    }
    if suite.id_column.as_deref() == Some(name.as_str()) {
        suite.id_column = None;
    }
    let (kind, options, items) = match pill {
        KindPill::Info => (OverrideKind::Info, None, None),
        KindPill::Text => (OverrideKind::Text, None, None),
        KindPill::Choice => {
            let from = match &col.kind {
                ColumnKind::Enum { options } => options.clone(),
                ColumnKind::Checklist { items } => items.clone(),
                _ => options_from_values(values, false, 12),
            };
            let o = if from.is_empty() { vec!["Yes".to_string(), "No".to_string()] } else { from };
            (OverrideKind::Enum, Some(o), None)
        }
        _ => {
            let from = match &col.kind {
                ColumnKind::Checklist { items } => items.clone(),
                ColumnKind::Enum { options } => options.clone(),
                _ => options_from_values(values, true, 12),
            };
            let o = if from.is_empty() { vec!["Done".to_string()] } else { from };
            (OverrideKind::Checklist, None, Some(o))
        }
    };
    suite.columns.insert(name, ColumnOverride { kind, options, items, extra: Default::default() });
}

/// Pick (or clear) the result column; results then go back in that column.
pub fn set_result_column(suite: &mut quack_core::Suite, name: Option<&str>) {
    suite.result_column = name.map(String::from);
    suite.write_back = if name.is_some() { quack_core::WriteBack::ResultsColumn } else { quack_core::WriteBack::None };
}

// ---------- start run and run summary ----------

/// Banner text (what happened, what it means) for a run that would not open.
pub fn open_error_banner(e: &quack_core::Error) -> (String, String) {
    use quack_core::Error::*;
    match e {
        Locked(_) => ("This run is already open in another Quack window.".into(), "Close that window, then try again.".into()),
        StoreIncompatible { reason, .. } => (
            "This run's log can't be used.".into(),
            format!("{}. The old log was set aside, nothing was deleted.", capitalise(&reason.to_string())),
        ),
        Run(m) => ("Couldn't open that run.".into(), capitalise(m)),
        Project(m) => ("This project has a problem.".into(), capitalise(m)),
        e => ("Couldn't open that run.".into(), capitalise(&e.to_string())),
    }
}

fn capitalise(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or_else(String::new, |f| f.to_uppercase().collect::<String>() + c.as_str())
}

/// When the session keys rows by a different column than the suite's ID
/// column, say so: (keyed by, suite says). `None` when they agree or either is unknown.
pub fn id_column_mismatch(keyed_by: Option<&str>, schema_id: Option<&str>) -> Option<(String, String)> {
    match (keyed_by, schema_id) {
        (Some(k), Some(s)) if !k.eq_ignore_ascii_case(s) => Some((k.to_string(), s.to_string())),
        _ => None,
    }
}

/// "42s", "3m 05s", "1h 02m".
pub fn format_duration(secs: i64) -> String {
    let s = secs.max(0);
    match s {
        0..=59 => format!("{s}s"),
        60..=3599 => format!("{}m {:02}s", s / 60, s % 60),
        _ => format!("{}h {:02}m", s / 3600, (s % 3600) / 60),
    }
}

/// The build to prefill for an environment: the short git sha when it reads
/// its build from git, else empty. Nothing is fetched from the network.
pub fn build_default(lp: &quack_core::LoadedProject, env: usize) -> String {
    let from_git = lp.project.environments.get(env).and_then(|e| e.build.as_ref()).is_some_and(|b| b.git.is_some());
    if from_git { quack_core::build_from_git(&lp.root).unwrap_or_default() } else { String::new() }
}

/// "12 pass, 2 fail, 1 untouched, 3m 05s": counts that are zero are left out
/// (except pass and fail).
pub fn summary_line(s: &quack_core::RunSummary) -> String {
    let mut parts = vec![format!("{} pass", s.pass), format!("{} fail", s.fail)];
    for (n, label) in [(s.blocked, "blocked"), (s.skip, "skip"), (s.other, "other"), (s.untouched, "untouched")] {
        if n > 0 {
            parts.push(format!("{n} {label}"));
        }
    }
    parts.push(format_duration(s.duration_secs));
    parts.join(", ")
}

/// Open runs first (they can be resumed), then closed ones; newest first
/// within each; at most `limit`.
pub fn recent_runs(mut runs: Vec<quack_core::RunInfo>, limit: usize) -> Vec<quack_core::RunInfo> {
    runs.sort_by(|a, b| {
        let open = |r: &quack_core::RunInfo| r.status != quack_core::RunStatus::Open;
        open(a).cmp(&open(b)).then_with(|| b.started_at.cmp(&a.started_at)).then_with(|| b.id.cmp(&a.id))
    });
    runs.truncate(limit);
    runs
}

// ---------- Run row (Playwright) ----------

/// Which browser to run a row with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BrowserChoice {
    /// The command does not use `{browser}`.
    NotNeeded,
    Use(String),
    /// Nothing to go on: ask the tester once.
    Ask,
}

/// Does any template of this Playwright setup use `{browser}`?
pub fn uses_browser(pw: &quack_core::Playwright) -> bool {
    std::iter::once(&pw.command).chain(std::iter::once(&pw.tag)).chain(pw.env.values()).any(|t| t.contains("{browser}"))
}

/// The row's Browser cell wins; else the first entry of the configured
/// default list (`"chromium, firefox"`); else ask.
pub fn resolve_browser(needed: bool, row_value: Option<&str>, defaults: &str) -> BrowserChoice {
    if !needed {
        return BrowserChoice::NotNeeded;
    }
    if let Some(v) = row_value.map(str::trim).filter(|v| !v.is_empty()) {
        return BrowserChoice::Use(v.to_string());
    }
    match defaults.split([',', ';']).map(str::trim).find(|d| !d.is_empty()) {
        Some(d) => BrowserChoice::Use(d.to_string()),
        None => BrowserChoice::Ask,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunOutcome {
    Pass,
    Fail,
    /// The tester pressed Stop: log nothing.
    Stopped,
}

/// Exit code to outcome. A process ended by a signal (no code) failed.
pub fn exit_outcome(code: Option<i32>, stopped: bool) -> RunOutcome {
    match (code, stopped) {
        (_, true) => RunOutcome::Stopped,
        (Some(0), _) => RunOutcome::Pass,
        _ => RunOutcome::Fail,
    }
}

/// Drop terminal colour codes (`ESC [ ... letter`).
pub fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c == '\u{1b}' {
            if it.peek() == Some(&'[') {
                it.next();
                for n in it.by_ref() {
                    if n.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// The line to keep as the failure note: the last one mentioning an error,
/// else the last non-empty line. Colour codes removed, cut to 240 characters.
pub fn last_error_line(lines: &[String]) -> Option<String> {
    let clean: Vec<String> = lines.iter().map(|l| strip_ansi(l).trim().to_string()).filter(|l| !l.is_empty()).collect();
    let pick = clean.iter().rev().find(|l| l.to_lowercase().contains("error")).or_else(|| clean.last())?;
    Some(if pick.chars().count() > 240 { pick.chars().take(239).collect::<String>() + "\u{2026}" } else { pick.clone() })
}

/// At most this many lines are kept in the log panel.
pub const LOG_MAX: usize = 200;

pub fn push_log<T>(log: &mut std::collections::VecDeque<T>, item: T) {
    while log.len() >= LOG_MAX {
        log.pop_front();
    }
    log.push_back(item);
}

/// The option of a result column that means `want` (e.g. "Passed" for Pass).
pub fn result_option(options: &[String], want: Status) -> Option<&String> {
    options.iter().find(|o| status_of(o) == want)
}

/// Where a failing run's last error line goes: the first Text column named
/// like notes/comments, else the first Text column.
pub fn notes_column(schema: &Schema) -> Option<usize> {
    let text = || schema.columns.iter().filter(|c| c.kind == ColumnKind::Text);
    text()
        .find(|c| {
            let n = c.name.to_lowercase();
            n.contains("note") || n.contains("comment")
        })
        .or_else(|| text().next())
        .map(|c| c.index)
}

/// A free local port check list for the dev server probe, in order.
pub const COMMON_PORTS: [u16; 3] = [5173, 3000, 8080];


// ---------- the peeking dock ----------

pub const DOCK_W: f32 = 72.0;
pub const DOCK_H: f32 = 116.0;
/// The peek art slides out (and back) over this long.
pub const PEEK_SLIDE_SECS: f64 = 0.18;
/// How long the pointer must have been away before the duck slides back.
pub const PEEK_LEAVE_SECS: f64 = 0.4;

/// UV x-range of a texture: flipped for a mirrored draw.
pub fn mirror_uv(mirror: bool) -> (f32, f32) {
    if mirror { (1.0, 0.0) } else { (0.0, 1.0) }
}

/// The art is drawn for the right screen edge; on the left it is mirrored.
pub fn mirrored_for(side: Side) -> bool {
    side == Side::Left
}

/// Horizontal offsets (peek art, face) in px for slide progress `t` (0 = peeking,
/// 1 = out). The peek art slides toward the screen edge and out of view, the
/// face comes in from it; both move toward `-x` on the left side.
pub fn peek_offsets(side: Side, t: f32, width: f32) -> (f32, f32) {
    let t = t.clamp(0.0, 1.0);
    let sign = if side == Side::Right { 1.0 } else { -1.0 };
    (sign * t * width, sign * (1.0 - t) * width)
}

/// Hover state of the peeking dock: `t` is the slide progress.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PeekState {
    pub t: f32,
    /// When the pointer last left, while the duck is (or is going) out.
    pub left_at: Option<f64>,
    pub last: f64,
}

impl PeekState {
    pub fn new(now: f64) -> Self {
        Self { t: 0.0, left_at: None, last: now }
    }

    /// Advance to `now`. Hover slides out over [`PEEK_SLIDE_SECS`]; after the
    /// pointer has been away [`PEEK_LEAVE_SECS`] it slides back over the same
    /// time. With `reduce_motion` the art swaps without sliding (same delay).
    pub fn step(self, hovered: bool, now: f64, reduce_motion: bool) -> PeekState {
        let dt = (now - self.last).max(0.0);
        let rate = (dt / PEEK_SLIDE_SECS) as f32;
        let mut s = PeekState { last: now, ..self };
        if hovered {
            s.left_at = None;
            s.t = if reduce_motion { 1.0 } else { (s.t + rate).min(1.0) };
        } else if s.t > 0.0 {
            let since = *s.left_at.get_or_insert(now);
            if now - since >= PEEK_LEAVE_SECS {
                s.t = if reduce_motion { 0.0 } else { (s.t - rate).max(0.0) };
            }
        } else {
            s.left_at = None;
        }
        if s.t <= 0.0 && !hovered {
            s.left_at = None;
        }
        s
    }

    /// Still moving or waiting to slide back: keep repainting.
    pub fn animating(&self, hovered: bool) -> bool {
        hovered || self.t > 0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use quack_core::Column;

    fn schema() -> Schema {
        let en = |i, n: &str| Column { index: i, name: n.into(), kind: ColumnKind::Enum { options: vec!["Pass".into()] } };
        Schema { columns: vec![en(0, "Priority"), en(1, "Test Result"), en(2, "Status")] }
    }

    #[test]
    fn statuses() {
        assert_eq!(status_of("Pass"), Status::Pass);
        assert_eq!(status_of(" FAILED "), Status::Fail);
        assert_eq!(status_of("blocked"), Status::Blocked);
        assert_eq!(status_of("Skip"), Status::Skip);
        assert_eq!(status_of(""), Status::Empty);
        assert_eq!(status_of("maybe"), Status::Other);
        assert_eq!(value_status(&Value::Empty), Status::Empty);
        assert_eq!(value_status(&Value::Choice("Pass".into())), Status::Pass);
    }

    #[test]
    fn finds_result_column() {
        assert_eq!(result_column(&schema()), Some(1));
        assert_eq!(result_column(&Schema { columns: vec![] }), None);
    }

    #[test]
    fn keys() {
        assert_eq!(key_action(Key::J, false, false), Some(Action::Next));
        assert_eq!(key_action(Key::K, false, false), Some(Action::Prev));
        assert_eq!(key_action(Key::Num(3), false, false), Some(Action::SetResult(2)));
        assert_eq!(key_action(Key::Num(0), false, false), None);
        assert_eq!(key_action(Key::J, false, true), None);
        assert_eq!(key_action(Key::Z, true, false), Some(Action::Undo));
        assert_eq!(key_action(Key::Z, true, true), None);
        assert_eq!(key_action(Key::S, true, true), Some(Action::Save));
        assert_eq!(key_action(Key::J, true, false), None);
    }

    #[test]
    fn paths() {
        assert_eq!(results_path(Path::new("/a/b/plan.xlsx"), None), PathBuf::from("/a/b/plan.xlsx.results.csv"));
        assert_eq!(results_path(Path::new("/a/b/plan.csv"), None), PathBuf::from("/a/b/plan.csv.results.csv"));
        assert_eq!(results_path(Path::new("plan.xlsx"), Some("Sheet 2")), PathBuf::from("plan.xlsx.Sheet 2.results.csv"));
        let r = results_path(Path::new("plan.xlsx"), Some("QA/1")).to_string_lossy().into_owned();
        assert!(r.starts_with("plan.xlsx.QA_1~") && r.ends_with(".results.csv"), "{r}");
    }

    #[cfg(unix)]
    #[test]
    fn non_utf8_names() {
        use std::os::unix::ffi::OsStrExt;
        let p = PathBuf::from(std::ffi::OsStr::from_bytes(b"/a/\xff.csv"));
        let r = results_path(&p, None);
        assert_eq!(r.as_os_str().as_bytes(), b"/a/\xff.csv.results.csv");
    }

    #[test]
    fn sanitises_sheet_names() {
        assert_eq!(safe_sheet_name("Sheet 1"), "Sheet 1");
        assert_eq!(safe_sheet_name("Q3-plan_v2.final"), "Q3-plan_v2.final");
        for bad in ["a<b", "a>b", "a:b", "a\"b", "a/b", "a\\b", "a|b", "a?b", "a*b", "a\u{1}b", "a\nb", "a\0b"] {
            let s = safe_sheet_name(bad);
            assert!(s.starts_with("a_b~"), "{bad:?} -> {s}");
            assert!(!s.chars().any(|c| "<>:\"/\\|?*".contains(c) || c.is_control()), "{s}");
        }
        // Different exact names never collapse into one file.
        assert_ne!(safe_sheet_name("a/b"), safe_sheet_name("a|b"));
        assert_eq!(safe_sheet_name("x:y"), safe_sheet_name("x:y"));
        let long = safe_sheet_name(&"n".repeat(80));
        assert!(long.starts_with(&"n".repeat(48)) && long.contains('~') && long.len() < 60);
        assert!(safe_sheet_name("").contains('~'));
        let r = results_path(Path::new("C:/qa/plan.xlsx"), Some("A<B>:C?")).to_string_lossy().into_owned();
        assert!(!r.contains(['<', '>', '?']) && r.ends_with(".results.csv"), "{r}");
    }

    #[test]
    fn docking() {
        let (m, w) = ((1920.0, 1080.0), (88.0, 88.0));
        assert_eq!(dock_pos((0.0, 0.0), m, w, Side::Right, 8.0), (1824.0, 496.0));
        assert_eq!(dock_pos((0.0, 0.0), m, w, Side::Left, 8.0), (8.0, 496.0));
        assert_eq!(snap_side(100.0, 88.0, 1920.0), Side::Left);
        assert_eq!(snap_side(1000.0, 88.0, 1920.0), Side::Right);
        assert_eq!(clamp_y(-5.0, 88.0, 1080.0), 0.0);
        assert_eq!(clamp_y(2000.0, 88.0, 1080.0), 992.0);
    }

    #[test]
    fn docking_on_a_second_monitor() {
        let (m, w) = ((1920.0, 1080.0), (88.0, 88.0));
        // Monitor to the right (origin 1920,0), to the left (-1920,0), below (0,1080).
        assert_eq!(monitor_origin((2500.0, 300.0), m), (1920.0, 0.0));
        assert_eq!(monitor_origin((-100.0, 300.0), m), (-1920.0, 0.0));
        assert_eq!(monitor_origin((300.0, 1500.0), m), (0.0, 1080.0));
        assert_eq!(monitor_origin((10.0, 10.0), (0.0, 0.0)), (0.0, 0.0));
        assert_eq!(dock_pos((1920.0, 0.0), m, w, Side::Left, 8.0), (1928.0, 496.0));
        assert_eq!(dock_pos((1920.0, 0.0), m, w, Side::Right, 8.0), (3744.0, 496.0));
        assert_eq!(dock_pos((-1920.0, 1080.0), m, w, Side::Right, 8.0), (-96.0, 1576.0));
        // Dropped in the right half of the second monitor: snaps to its right edge, not to monitor 1.
        assert_eq!(snap_target((3500.0, 200.0), w, m, 8.0), (Side::Right, (3744.0, 200.0)));
        // Left half of a monitor in a lower row: its left edge, y kept.
        assert_eq!(snap_target((2000.0, 5000.0), w, m, 8.0), (Side::Left, (1928.0, 5000.0)));
        // Monitor at negative x.
        assert_eq!(snap_target((-1900.0, 50.0), w, m, 8.0), (Side::Left, (-1912.0, 50.0)));
        // First monitor behaves as before.
        assert_eq!(snap_target((1000.0, -20.0), w, m, 8.0), (Side::Right, (1824.0, 0.0)));
    }

    fn dock(statuses: &[Status], seen: &[Status], now: f64, active_at: f64) -> DockInputs<'static> {
        let leak = |s: &[Status]| -> &'static [Status] { Box::leak(s.to_vec().into_boxed_slice()) };
        DockInputs { running: false, wink_until: None, now, active_at, statuses: leak(statuses), seen: leak(seen) }
    }

    #[test]
    fn face_selection() {
        use Status::*;
        assert_eq!(dock_face(&dock(&[Pass, Empty], &[Pass, Empty], 10.0, 0.0)), Face::Open);
        assert_eq!(dock_face(&dock(&[], &[], 10.0, 0.0)), Face::Open);
        // Everything done and passed.
        assert_eq!(dock_face(&dock(&[Pass, Pass], &[Pass, Pass], 10.0, 0.0)), Face::Happy);
        // Rows with a result are Pass but one row is not done: not happy.
        assert_eq!(dock_face(&dock(&[Pass, Empty], &[], 10.0, 0.0)), Face::Open);
        // Done but not all Pass: not happy.
        assert_eq!(dock_face(&dock(&[Pass, Skip], &[], 10.0, 0.0)), Face::Open);
        assert_eq!(dock_face(&dock(&[Pass, Other], &[], 10.0, 0.0)), Face::Open);
        // A fail the tester has not seen since minimizing.
        assert_eq!(dock_face(&dock(&[Pass, Fail], &[Pass, Empty], 10.0, 0.0)), Face::Worried);
        assert_eq!(dock_face(&dock(&[Pass, Fail], &[], 10.0, 0.0)), Face::Worried);
        // A fail that was already there when minimizing is not news.
        assert_eq!(dock_face(&dock(&[Pass, Fail], &[Pass, Fail], 10.0, 0.0)), Face::Open);
        assert!(!unseen_fail(&[Fail], &[Fail]));
        assert!(unseen_fail(&[Fail, Fail], &[Fail]));
        // Sleep after 5 minutes idle, not before.
        assert_eq!(dock_face(&dock(&[Empty], &[Empty], 299.9, 0.0)), Face::Open);
        assert_eq!(dock_face(&dock(&[Empty], &[Empty], 300.0, 0.0)), Face::Sleep);
        assert_eq!(dock_face(&dock(&[Pass, Skip], &[Pass, Skip], 400.0, 0.0)), Face::Sleep);
        // A finished sheet with every row Pass stays happy, however long it is left.
        assert_eq!(dock_face(&dock(&[Pass, Pass], &[Pass, Pass], 4000.0, 0.0)), Face::Happy);
        // An unseen fail wakes the duck up worried.
        assert_eq!(dock_face(&dock(&[Fail], &[], 400.0, 0.0)), Face::Worried);
        // Think while running; wink for 2 seconds after a write, over everything else.
        let mut d = dock(&[Fail], &[], 400.0, 0.0);
        d.running = true;
        assert_eq!(dock_face(&d), Face::Think);
        d.wink_until = Some(401.0);
        assert_eq!(dock_face(&d), Face::Wink);
        d.now = 401.0;
        assert_eq!(dock_face(&d), Face::Think);
    }

    #[test]
    fn notices_expire() {
        assert!(!notice_expired(10.0, 10.0));
        assert!(!notice_expired(10.0, 13.99));
        assert!(notice_expired(10.0, 14.0));
        assert!(notice_expired(10.0, 99.0));
    }

    #[test]
    fn options_match_case_insensitively() {
        let o: Vec<String> = ["Pass", "Fail", "Blocked"].map(String::from).to_vec();
        assert_eq!(selected_option(&o, "PASS"), Some(0));
        assert_eq!(selected_option(&o, "fail"), Some(1));
        assert_eq!(selected_option(&o, " Blocked "), Some(2));
        assert_eq!(selected_option(&o, "maybe"), None);
        assert_eq!(selected_option(&o, ""), None);
    }

    #[test]
    fn stale_banners_name_the_kept_file() {
        use quack_core::StaleReason::*;
        for r in [DifferentSource, DifferentSheet, SchemaVersion("9".into()), LegacyLayout, Unreadable] {
            let (head, body) = stale_banner(&r, "plan.csv.quack.db.old");
            assert!(!head.is_empty() && body.contains("plan.csv.quack.db.old"), "{r:?}");
            assert!(!head.contains("Error") && !head.contains('!'));
        }
        assert!(stale_banner(&SchemaVersion("9".into()), "x").1.contains('9'));
    }

    #[test]
    fn progress_counts() {
        let v = [Status::Pass, Status::Empty, Status::Fail, Status::Other];
        assert_eq!(progress(&v), (3, 4));
        assert_eq!(progress(&[]), (0, 0));
    }

    #[test]
    fn args() {
        let a = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(parse_args(&a(&["x.xlsx", "--sheet", "QA"])), (Some("x.xlsx".into()), Some("QA".into())));
        assert_eq!(parse_args(&a(&["--sheet=B", "y.csv"])), (Some("y.csv".into()), Some("B".into())));
        assert_eq!(parse_args(&a(&[])), (None, None));
        assert_eq!(parse_args(&a(&["--start-minimized", "z.csv"])), (Some("z.csv".into()), None));
    }

    #[test]
    fn untouched_wraps() {
        assert_eq!(next_untouched(&[1, 4], 1), Some(4));
        assert_eq!(next_untouched(&[1, 4], 4), Some(1));
        assert_eq!(next_untouched(&[2], 2), None);
        assert_eq!(next_untouched(&[], 0), None);
    }
}

#[cfg(test)]
mod project_tests {
    use super::*;
    use quack_core::{apply_overrides, infer_schema, Sheet};
    use std::collections::VecDeque;

    fn facts() -> WizardFacts {
        WizardFacts { repo_chosen: true, picked_sheets: 1, env_count: 1, ..Default::default() }
    }

    #[test]
    fn wizard_walks_forward_and_back() {
        let f = facts();
        let mut s = Step::Repo;
        let mut seen = vec![s];
        while let Ok(n) = next_step(s, &f) {
            s = n;
            seen.push(s);
        }
        assert_eq!(seen, Step::ALL.to_vec());
        assert_eq!(s.number(), 6);
        let mut back = vec![s];
        while let Some(p) = prev_step(s, false) {
            s = p;
            back.push(s);
        }
        back.reverse();
        assert_eq!(back, Step::ALL.to_vec());
    }

    #[test]
    fn wizard_blocks_with_a_reason() {
        let none = WizardFacts::default();
        assert!(next_step(Step::Repo, &none).is_err());
        assert!(next_step(Step::Suites, &WizardFacts { picked_sheets: 0, ..facts() }).unwrap_err().contains("sheet"));
        assert!(next_step(Step::Environments, &WizardFacts { env_count: 0, ..facts() }).is_err());
        // Automation insists on an ID column; without automation it does not.
        let no_id = WizardFacts { automating: true, suites_without_id: 1, ..facts() };
        assert!(next_step(Step::Columns, &no_id).unwrap_err().contains("ID column"));
        assert_eq!(next_step(Step::Columns, &WizardFacts { automating: false, ..no_id }), Ok(Step::Environments));
        assert!(next_step(Step::Review, &facts()).is_err());
    }

    #[test]
    fn an_existing_project_skips_to_review() {
        let f = WizardFacts { existing: true, ..facts() };
        assert_eq!(next_step(Step::Repo, &f), Ok(Step::Review));
        assert_eq!(prev_step(Step::Review, true), Some(Step::Repo));
        assert_eq!(prev_step(Step::Review, false), Some(Step::Automation));
        assert_eq!(prev_step(Step::Repo, false), None);
    }

    #[test]
    fn slugs() {
        assert!(valid_slug("staging") && valid_slug("pond-supply_2"));
        assert!(!valid_slug("") && !valid_slug("-x") && !valid_slug("a b") && !valid_slug("a/b") && !valid_slug(&"a".repeat(65)));
    }

    fn sheet() -> Sheet {
        let h = ["ID", "Scenario", "Result", "Notes", "Browser"].map(String::from).to_vec();
        let rows = [["TC-1", "One", "Pass", "", "Chrome"], ["TC-2", "Two", "", "slow", "Firefox"], ["TC-3", "Three", "Fail", "", "Chrome"]]
            .iter()
            .map(|r| r.map(String::from).to_vec())
            .collect();
        Sheet { source: "x.csv".into(), sheet_name: None, headers: h, rows }
    }

    fn suite() -> quack_core::Suite {
        quack_core::Suite {
            id: "x".into(),
            name: String::new(),
            sheet: "x.csv".into(),
            worksheet: None,
            id_column: None,
            result_column: None,
            write_back: quack_core::WriteBack::None,
            columns: Default::default(),
            extra: Default::default(),
        }
    }

    fn col(s: &quack_core::Schema, n: &str) -> quack_core::Column {
        s.columns.iter().find(|c| c.name == n).unwrap().clone()
    }

    #[test]
    fn changing_a_column_kind_re_renders_through_apply_overrides() {
        let sh = sheet();
        let inferred = infer_schema(&sh);
        let vals = |n: &str| -> Vec<String> {
            let i = col(&inferred, n).index;
            sh.rows.iter().map(|r| r[i].clone()).collect()
        };
        let mut su = suite();
        // Browser -> choice built from its values; Scenario -> text; Notes -> info.
        set_column_kind(&mut su, &col(&inferred, "Browser"), KindPill::Choice, &vals("Browser"));
        set_column_kind(&mut su, &col(&inferred, "Scenario"), KindPill::Text, &vals("Scenario"));
        set_column_kind(&mut su, &col(&inferred, "Notes"), KindPill::Info, &vals("Notes"));
        let s = apply_overrides(&inferred, &su);
        assert_eq!(col(&s, "Browser").kind, ColumnKind::Enum { options: vec!["Chrome".into(), "Firefox".into()] });
        assert_eq!(pill_of(&col(&s, "Scenario").kind), KindPill::Text);
        assert_eq!(pill_of(&col(&s, "Notes").kind), KindPill::Info);
        // ID: pick another column; the old one is demoted to info by the core.
        set_column_kind(&mut su, &col(&inferred, "Scenario"), KindPill::Id, &vals("Scenario"));
        assert_eq!(su.id_column.as_deref(), Some("Scenario"));
        assert!(!su.columns.contains_key("Scenario"));
        let s = apply_overrides(&inferred, &su);
        assert_eq!(pill_of(&col(&s, "Scenario").kind), KindPill::Id);
        assert_ne!(pill_of(&col(&s, "ID").kind), KindPill::Id);
        // Taking ID away from the id column leaves the suite without one.
        set_column_kind(&mut su, &col(&inferred, "Scenario"), KindPill::Text, &vals("Scenario"));
        assert_eq!(su.id_column, None);
        // Result column: choose, then clear.
        set_result_column(&mut su, Some("Result"));
        assert_eq!(su.write_back, quack_core::WriteBack::ResultsColumn);
        assert!(matches!(col(&apply_overrides(&inferred, &su), "Result").kind, ColumnKind::Enum { .. }));
        set_result_column(&mut su, None);
        assert_eq!((su.result_column, su.write_back), (None, quack_core::WriteBack::None));
    }

    #[test]
    fn options_come_from_the_values() {
        let v: Vec<String> = ["A; B", "", "B;C", " a "].map(String::from).to_vec();
        assert_eq!(options_from_values(&v, true, 12), ["A", "B", "C", "a"]);
        assert_eq!(options_from_values(&v, false, 2), ["A; B", "B;C"]);
        assert!(options_from_values(&[], false, 5).is_empty());
        // No values at all: a column still becomes a usable choice or checklist.
        let c = quack_core::Column { index: 0, name: "X".into(), kind: ColumnKind::Text };
        let mut su = suite();
        set_column_kind(&mut su, &c, KindPill::Choice, &[]);
        assert_eq!(su.columns["X"].column_kind(), ColumnKind::Enum { options: vec!["Yes".into(), "No".into()] });
        set_column_kind(&mut su, &c, KindPill::Checklist, &[]);
        assert!(matches!(su.columns["X"].column_kind(), ColumnKind::Checklist { items } if !items.is_empty()));
    }

    #[test]
    fn browser_comes_from_the_row_then_the_default_then_we_ask() {
        assert_eq!(resolve_browser(false, Some("Chrome"), "x"), BrowserChoice::NotNeeded);
        assert_eq!(resolve_browser(true, Some(" Firefox "), "chromium"), BrowserChoice::Use("Firefox".into()));
        assert_eq!(resolve_browser(true, Some(""), "chromium, firefox"), BrowserChoice::Use("chromium".into()));
        assert_eq!(resolve_browser(true, None, " , webkit"), BrowserChoice::Use("webkit".into()));
        assert_eq!(resolve_browser(true, None, ""), BrowserChoice::Ask);
        assert_eq!(resolve_browser(true, Some("  "), " ; "), BrowserChoice::Ask);
        let mut pw = quack_core::Playwright::default();
        assert!(!uses_browser(&pw));
        pw.command = "npx playwright test --project {browser}".into();
        assert!(uses_browser(&pw));
        pw.command = "x".into();
        pw.env.insert("B".into(), "{browser}".into());
        assert!(uses_browser(&pw));
    }

    #[test]
    fn exit_codes_map_to_results() {
        assert_eq!(exit_outcome(Some(0), false), RunOutcome::Pass);
        assert_eq!(exit_outcome(Some(1), false), RunOutcome::Fail);
        assert_eq!(exit_outcome(Some(127), false), RunOutcome::Fail);
        assert_eq!(exit_outcome(None, false), RunOutcome::Fail);
        // Stop wins, even if the process happened to finish at the same moment.
        assert_eq!(exit_outcome(None, true), RunOutcome::Stopped);
        assert_eq!(exit_outcome(Some(0), true), RunOutcome::Stopped);
        let opts: Vec<String> = ["Passed", "Failed", "Blocked"].map(String::from).to_vec();
        assert_eq!(result_option(&opts, Status::Pass).map(String::as_str), Some("Passed"));
        assert_eq!(result_option(&opts, Status::Skip), None);
    }

    #[test]
    fn last_error_line_prefers_errors() {
        let l = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(last_error_line(&l(&[])), None);
        assert_eq!(last_error_line(&l(&["", "  "])), None);
        let out = l(&["Running 1 test", "Error: expect(received).toHaveText(expected)", "  at checkout.spec.ts:12", "", "  1 failed", ""]);
        assert_eq!(last_error_line(&out).as_deref(), Some("Error: expect(received).toHaveText(expected)"));
        // No "error" anywhere: the last non-empty line.
        assert_eq!(last_error_line(&l(&["a", "b  ", ""])).as_deref(), Some("b"));
        // Colour codes are removed.
        assert_eq!(last_error_line(&l(&["\u{1b}[31mError: boom\u{1b}[39m"])).as_deref(), Some("Error: boom"));
        assert_eq!(strip_ansi("\u{1b}[1;32mok\u{1b}[0m"), "ok");
        // Long lines are cut.
        let long = last_error_line(&l(&[&format!("Error: {}", "x".repeat(500))])).unwrap();
        assert_eq!(long.chars().count(), 240);
        assert!(long.ends_with('\u{2026}'));
    }

    #[test]
    fn log_keeps_the_last_200_lines() {
        let mut log = VecDeque::new();
        for i in 0..500 {
            push_log(&mut log, i);
        }
        assert_eq!(log.len(), LOG_MAX);
        assert_eq!((log.front(), log.back()), (Some(&300), Some(&499)));
    }

    #[test]
    fn notes_column_prefers_notes() {
        let c = |i, n: &str, k| quack_core::Column { index: i, name: n.into(), kind: k };
        let s = Schema { columns: vec![c(0, "ID", ColumnKind::Id), c(1, "Steps", ColumnKind::Text), c(2, "Tester notes", ColumnKind::Text)] };
        assert_eq!(notes_column(&s), Some(2));
        let s = Schema { columns: vec![c(0, "ID", ColumnKind::Id), c(1, "Steps", ColumnKind::Text)] };
        assert_eq!(notes_column(&s), Some(1));
        let s = Schema { columns: vec![c(0, "ID", ColumnKind::Id)] };
        assert_eq!(notes_column(&s), None);
    }

    fn run(id: &str, started: &str, status: quack_core::RunStatus) -> quack_core::RunInfo {
        quack_core::RunInfo {
            id: id.into(),
            project: "p".into(),
            suite: "s".into(),
            environment: "e".into(),
            build: None,
            tester: "t".into(),
            started_at: started.into(),
            ended_at: None,
            status,
            summary: None,
        }
    }

    #[test]
    fn recent_runs_put_open_runs_first_then_newest() {
        use quack_core::RunStatus::{Closed, Open};
        let runs = vec![
            run("2026-12-09-a-1", "2026-12-09T10:00:00.000Z", Closed),
            run("2026-12-10-a-1", "2026-12-10T08:00:00.000Z", Closed),
            run("2026-12-08-a-1", "2026-12-08T08:00:00.000Z", Open),
            run("2026-12-10-a-2", "2026-12-10T09:00:00.000Z", Closed),
            run("2026-12-10-b-1", "2026-12-10T07:00:00.000Z", Open),
        ];
        let ids: Vec<String> = recent_runs(runs.clone(), 10).into_iter().map(|r| r.id).collect();
        assert_eq!(ids, ["2026-12-10-b-1", "2026-12-08-a-1", "2026-12-10-a-2", "2026-12-10-a-1", "2026-12-09-a-1"]);
        assert_eq!(recent_runs(runs, 3).len(), 3);
        assert!(recent_runs(vec![], 3).is_empty());
    }

    #[test]
    fn run_texts() {
        assert_eq!(format_duration(-3), "0s");
        assert_eq!(format_duration(42), "42s");
        assert_eq!(format_duration(185), "3m 05s");
        assert_eq!(format_duration(3720), "1h 02m");
        let s = quack_core::RunSummary { total: 10, pass: 7, fail: 2, untouched: 1, duration_secs: 185, ..Default::default() };
        assert_eq!(summary_line(&s), "7 pass, 2 fail, 1 untouched, 3m 05s");
        assert_eq!(id_column_mismatch(Some("ID"), Some("id")), None);
        assert_eq!(id_column_mismatch(Some("Case"), Some("ID")), Some(("Case".into(), "ID".into())));
        assert_eq!(id_column_mismatch(None, Some("ID")), None);
        use quack_core::Error;
        for e in [
            Error::Locked("x".into()),
            Error::StoreIncompatible { path: "x".into(), reason: quack_core::StaleReason::Unreadable },
            Error::Run("run \"a\" is closed".into()),
            Error::Project("bad".into()),
        ] {
            let (h, b) = open_error_banner(&e);
            assert!(!h.is_empty() && !b.is_empty() && !h.contains("Error") && !b.contains("Error:"), "{h} / {b}");
        }
        assert!(open_error_banner(&Error::Locked("x".into())).0.contains("another Quack window"));
        assert!(open_error_banner(&Error::StoreIncompatible { path: "x".into(), reason: quack_core::StaleReason::DifferentSheet }).1.starts_with("It belongs to another worksheet"));
    }
}

#[cfg(test)]
mod peek_tests {
    use super::*;

    #[test]
    fn art_is_mirrored_on_the_left_only() {
        assert!(!mirrored_for(Side::Right));
        assert!(mirrored_for(Side::Left));
        assert_eq!(mirror_uv(false), (0.0, 1.0));
        assert_eq!(mirror_uv(true), (1.0, 0.0));
    }

    #[test]
    fn slide_offsets_follow_the_side() {
        assert_eq!(peek_offsets(Side::Right, 0.0, 72.0), (0.0, 72.0));
        assert_eq!(peek_offsets(Side::Right, 1.0, 72.0), (72.0, 0.0));
        assert_eq!(peek_offsets(Side::Left, 0.5, 72.0), (-36.0, -36.0));
        assert_eq!(peek_offsets(Side::Right, 9.0, 72.0), (72.0, 0.0));
    }

    #[test]
    fn hover_slides_out_waits_then_slides_back() {
        let mut s = PeekState::new(0.0);
        assert_eq!(s.t, 0.0);
        // Pointer enters at t=1.0: halfway out after 90ms, fully out after 180ms.
        s = s.step(false, 1.0, false);
        assert_eq!(s.t, 0.0);
        s = s.step(true, 1.0, false);
        assert_eq!(s.t, 0.0, "no time has passed yet");
        s = s.step(true, 1.09, false);
        assert!((s.t - 0.5).abs() < 0.01, "{}", s.t);
        s = s.step(true, 1.2, false);
        assert_eq!(s.t, 1.0);
        // Pointer leaves at 2.0: stays out for 400ms, then slides back over 180ms.
        s = s.step(false, 2.0, false);
        assert_eq!(s.t, 1.0);
        s = s.step(false, 2.39, false);
        assert_eq!(s.t, 1.0, "still within the 400ms grace");
        s = s.step(false, 2.49, false);
        assert!(s.t < 1.0 && s.t > 0.0, "{}", s.t);
        s = s.step(false, 2.7, false);
        assert_eq!(s.t, 0.0);
        assert_eq!(s.left_at, None);
        assert!(!s.animating(false));
        // Coming back before the grace ends cancels the slide back.
        let mut s = PeekState { t: 1.0, left_at: None, last: 5.0 };
        s = s.step(false, 5.0, false);
        s = s.step(false, 5.3, false);
        s = s.step(true, 5.31, false);
        assert_eq!((s.t, s.left_at), (1.0, None));
        s = s.step(false, 5.4, false);
        s = s.step(false, 5.7, false);
        assert_eq!(s.t, 1.0, "the grace restarted when the pointer left again");
    }

    #[test]
    fn reduced_motion_swaps_without_sliding() {
        let mut s = PeekState::new(0.0);
        s = s.step(true, 0.01, true);
        assert_eq!(s.t, 1.0);
        s = s.step(false, 1.0, true);
        assert_eq!(s.t, 1.0);
        s = s.step(false, 1.41, true);
        assert_eq!(s.t, 0.0);
    }
}
