//! Runs: one pass of one suite on one environment and build.
//!
//! Layout, under the app data folder ([`data_dir`]):
//! `projects/<project-id>/runs/<run-id>/{run.toml, session.db, evidence/}`.
//! Run ids are readable: `YYYY-MM-DD-<suite>-<env>-<n>` (local date, `n`
//! counts from 1 per prefix). Nothing is written into the repo.

use std::path::{Path, PathBuf};

use rusqlite::Connection;
use serde::{Deserialize, Serialize};

use crate::project::{git_dirs, LoadedProject, Project};
use crate::{ColumnKind, Error, OpenOptions, Result, Session, Value};

fn rerr(msg: impl Into<String>) -> Error {
    Error::Run(msg.into())
}

/// The app data folder: `$QUACK_DATA_DIR` if set, else Linux
/// `~/.local/share/quack`, macOS `~/Library/Application Support/quack`,
/// Windows `%APPDATA%\quack`.
pub fn data_dir() -> Option<PathBuf> {
    match std::env::var_os("QUACK_DATA_DIR") {
        Some(d) if !d.is_empty() => Some(PathBuf::from(d)),
        _ => directories::BaseDirs::new().map(|b| b.data_dir().join("quack")),
    }
}

/// (local date `YYYY-MM-DD`, UTC RFC 3339 with milliseconds), from SQLite's
/// clock so no date crate is needed.
fn now() -> Result<(String, String)> {
    let c = Connection::open_in_memory()?;
    Ok(c.query_row("SELECT date('now','localtime'), strftime('%Y-%m-%dT%H:%M:%fZ','now')", [], |r| {
        Ok((r.get(0)?, r.get(1)?))
    })?)
}

fn seconds_between(a: &str, b: &str) -> Option<i64> {
    let c = Connection::open_in_memory().ok()?;
    c.query_row("SELECT CAST(round((julianday(?2) - julianday(?1)) * 86400) AS INTEGER)", [a, b], |r| r.get(0)).ok()?
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RunStatus {
    Open,
    Closed,
}

/// Counts per row, written to `run.toml` when the run is closed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunSummary {
    pub total: usize,
    pub pass: usize,
    pub fail: usize,
    pub blocked: usize,
    pub skip: usize,
    /// Rows with a result outside the four above.
    pub other: usize,
    /// Rows without a result (with no result column: rows whose editable
    /// cells are all empty).
    pub untouched: usize,
    /// From `started_at` to `ended_at`.
    pub duration_secs: i64,
}

/// `run.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunInfo {
    pub id: String,
    pub project: String,
    pub suite: String,
    pub environment: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build: Option<String>,
    pub tester: String,
    /// UTC, RFC 3339 with milliseconds.
    pub started_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<String>,
    pub status: RunStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<RunSummary>,
}

impl RunInfo {
    /// (date, n) parsed from the id, for ordering runs started together.
    fn order_key(&self) -> (&str, &str, u64) {
        let n = self.id.rsplit_once('-').and_then(|(_, n)| n.parse().ok()).unwrap_or(0);
        (self.started_at.as_str(), self.id.get(..10).unwrap_or(""), n)
    }
}

/// Count pass/fail/blocked/skip per row from `result_column` (else the
/// first choice column named like result/status/outcome). Matching is
/// case-insensitive and accepts `Passed`, `Failed`, `Skipped`. Without any
/// result column every edited row counts as `other`.
pub fn summarize(session: &Session, result_column: Option<&str>) -> RunSummary {
    let schema = session.schema();
    let by_name = |n: &str| schema.columns.iter().find(|c| c.name.eq_ignore_ascii_case(n.trim()));
    let col = result_column.and_then(by_name).or_else(|| {
        schema.columns.iter().find(|c| {
            matches!(c.kind, ColumnKind::Enum { .. })
                && c.name.to_ascii_lowercase().split(|ch: char| !ch.is_alphanumeric()).any(|w| ["result", "status", "outcome"].contains(&w))
        })
    });
    let untouched: std::collections::HashSet<usize> = session.untouched_rows().into_iter().collect();
    let mut s = RunSummary { total: session.row_count(), ..RunSummary::default() };
    for r in 0..session.row_count() {
        let result = col.and_then(|c| match session.value(r, c.index).ok()? {
            Value::Choice(t) | Value::Text(t) => Some(t.trim().to_ascii_lowercase()),
            _ => None,
        });
        match result.as_deref() {
            Some("pass" | "passed") => s.pass += 1,
            Some("fail" | "failed") => s.fail += 1,
            Some("blocked") => s.blocked += 1,
            Some("skip" | "skipped") => s.skip += 1,
            Some(t) if crate::results::status_of(t) != crate::results::Status::Empty => s.other += 1,
            _ if col.is_some() || untouched.contains(&r) => s.untouched += 1,
            _ => s.other += 1,
        }
    }
    s
}

/// Short sha of `HEAD` for the repo at or above `root`, read from `.git`
/// files (worktrees and packed refs included) without running git. `None`
/// when there is no repo or `HEAD` cannot be resolved.
pub fn build_from_git(root: &Path) -> Option<String> {
    let g = git_dirs(root)?;
    let head = std::fs::read_to_string(g.git_dir.join("HEAD")).ok()?;
    let head = head.trim();
    let sha = match head.strip_prefix("ref:") {
        Some(r) => {
            let r = r.trim();
            [&g.git_dir, &g.common_dir]
                .iter()
                .find_map(|d| std::fs::read_to_string(d.join(r)).ok())
                .map(|s| s.trim().to_string())
                .or_else(|| {
                    let packed = std::fs::read_to_string(g.common_dir.join("packed-refs")).ok()?;
                    packed.lines().find_map(|l| {
                        let (sha, name) = l.split_once(' ')?;
                        (name.trim() == r).then(|| sha.to_string())
                    })
                })?
        }
        None => head.to_string(),
    };
    (sha.len() >= 40 && sha.chars().all(|c| c.is_ascii_hexdigit())).then(|| sha[..7].to_ascii_lowercase())
}

fn valid_run_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 200 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn write_atomic(path: &Path, text: &str) -> Result<()> {
    let tmp = path.with_extension(format!("toml.quack-tmp-{}", std::process::id()));
    std::fs::write(&tmp, text).and_then(|()| std::fs::rename(&tmp, path)).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })?;
    Ok(())
}

/// The runs of one project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Runs {
    dir: PathBuf,
    project_id: String,
}

impl Runs {
    /// Runs of `project_id` under [`data_dir`].
    pub fn new(project_id: &str) -> Result<Runs> {
        let base = data_dir().ok_or_else(|| rerr("no app data folder (set QUACK_DATA_DIR)"))?;
        Runs::in_dir(&base, project_id)
    }

    /// Runs of `project_id` under an explicit data folder.
    pub fn in_dir(data_dir: &Path, project_id: &str) -> Result<Runs> {
        if !valid_run_id(project_id) {
            return Err(rerr(format!("invalid project id {project_id:?}")));
        }
        Ok(Runs { dir: data_dir.join("projects").join(project_id).join("runs"), project_id: project_id.into() })
    }

    /// `.../projects/<project-id>/runs`.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// `.../runs/<run-id>`; errors on an id that is not a plain name.
    pub fn run_dir(&self, run_id: &str) -> Result<PathBuf> {
        if !valid_run_id(run_id) {
            return Err(rerr(format!("invalid run id {run_id:?}")));
        }
        Ok(self.dir.join(run_id))
    }

    /// The run's session store (`session.db`).
    pub fn session_path(&self, run_id: &str) -> Result<PathBuf> {
        Ok(self.run_dir(run_id)?.join("session.db"))
    }

    /// The run's evidence folder (screenshots, logs).
    pub fn evidence_dir(&self, run_id: &str) -> Result<PathBuf> {
        Ok(self.run_dir(run_id)?.join("evidence"))
    }

    /// Start a run: checks that the suite and environment exist, picks the
    /// next free id for today, creates the folder (atomically, so two
    /// concurrent starts never share one) and writes `run.toml`.
    pub fn create(&self, project: &Project, suite: &str, environment: &str, build: Option<&str>, tester: &str) -> Result<RunInfo> {
        if project.id != self.project_id {
            return Err(rerr(format!("project {:?} is not {:?}", project.id, self.project_id)));
        }
        if project.suite(suite).is_none() {
            return Err(rerr(format!("no suite {suite:?} in project {:?}", project.id)));
        }
        if project.environment(environment).is_none() {
            return Err(rerr(format!("no environment {environment:?} in project {:?}", project.id)));
        }
        let (date, started_at) = now()?;
        std::fs::create_dir_all(&self.dir)?;
        let prefix = format!("{date}-{suite}-{environment}-");
        let mut n = std::fs::read_dir(&self.dir)?
            .filter_map(|e| e.ok()?.file_name().to_str()?.strip_prefix(&prefix)?.parse::<u64>().ok())
            .max()
            .unwrap_or(0)
            + 1;
        let (id, dir) = loop {
            let id = format!("{prefix}{n}");
            let dir = self.run_dir(&id)?;
            match std::fs::create_dir(&dir) {
                Ok(()) => break (id, dir),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => n += 1,
                Err(e) => return Err(e.into()),
            }
        };
        std::fs::create_dir(dir.join("evidence"))?;
        let info = RunInfo {
            id,
            project: project.id.clone(),
            suite: suite.into(),
            environment: environment.into(),
            build: build.map(str::trim).filter(|b| !b.is_empty()).map(String::from),
            tester: tester.into(),
            started_at,
            ended_at: None,
            status: RunStatus::Open,
            summary: None,
        };
        self.write(&info)?;
        Ok(info)
    }

    fn write(&self, info: &RunInfo) -> Result<()> {
        let text = toml::to_string_pretty(info).map_err(|e| rerr(e.to_string()))?;
        write_atomic(&self.run_dir(&info.id)?.join("run.toml"), &text)
    }

    /// Read one run's `run.toml`.
    pub fn get(&self, run_id: &str) -> Result<RunInfo> {
        let file = self.run_dir(run_id)?.join("run.toml");
        let text = match std::fs::read_to_string(&file) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(rerr(format!("no run {run_id:?}"))),
            r => r?,
        };
        let info: RunInfo = toml::from_str(&text).map_err(|e| rerr(format!("{}: {e}", file.display())))?;
        if info.id != run_id {
            return Err(rerr(format!("{} names run {:?}", file.display(), info.id)));
        }
        Ok(info)
    }

    /// All runs, newest first. Folders without a readable `run.toml` are skipped.
    pub fn list(&self) -> Result<Vec<RunInfo>> {
        let rd = match std::fs::read_dir(&self.dir) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            r => r?,
        };
        let mut runs: Vec<RunInfo> =
            rd.filter_map(|e| e.ok()?.file_name().into_string().ok()).filter_map(|id| self.get(&id).ok()).collect();
        runs.sort_by(|a, b| b.order_key().cmp(&a.order_key()));
        Ok(runs)
    }

    /// Open the run's session: loads the suite's sheet, applies the suite's
    /// overrides and keys rows by its `id_column`. The store is the run's
    /// `session.db`. Errors if the run is closed.
    pub fn open(&self, project: &LoadedProject, run_id: &str) -> Result<Session> {
        let info = self.get(run_id)?;
        if info.status == RunStatus::Closed {
            return Err(rerr(format!("run {run_id:?} is closed")));
        }
        let suite = project.project.suite(&info.suite).ok_or_else(|| {
            rerr(format!("run {run_id:?} uses suite {:?}, which is no longer in the project", info.suite))
        })?;
        let (sheet, schema) = project.load_suite(&suite.id)?;
        let opts = OpenOptions { id_column: suite.id_column.clone() };
        Session::open_with(sheet, schema, &self.session_path(run_id)?, &opts)
    }

    /// End a run: stores the summary from `session` (which must be this
    /// run's session) and marks it closed. Errors if already closed.
    pub fn close(&self, run_id: &str, session: &Session, result_column: Option<&str>) -> Result<RunInfo> {
        let mut info = self.get(run_id)?;
        if info.status == RunStatus::Closed {
            return Err(rerr(format!("run {run_id:?} is already closed")));
        }
        if session.store_path() != self.session_path(run_id)? {
            return Err(rerr(format!("the session given is not run {run_id:?}'s session")));
        }
        let (_, ended_at) = now()?;
        let mut summary = summarize(session, result_column);
        summary.duration_secs = seconds_between(&info.started_at, &ended_at).unwrap_or(0).max(0);
        info.ended_at = Some(ended_at);
        info.status = RunStatus::Closed;
        info.summary = Some(summary);
        self.write(&info)?;
        Ok(info)
    }
}
