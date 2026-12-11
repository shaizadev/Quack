//! Projects: `.quack/project.toml` (see `docs/product/projects.md`).
//!
//! * Unknown keys are kept (round-tripped by [`Project::to_toml`]) and
//!   reported as warnings by [`Project::parse`]; they are never dropped.
//! * Paths are relative to the project root (the folder holding `.quack/`);
//!   absolute paths are allowed.
//! * Secrets are only ever `keychain:<name>` references. A literal value
//!   under a secret-looking key (`token`, `password`, `api_key`, ...) or a
//!   value that looks like a known token format is rejected.
//! * `{...}` placeholders are expanded by Quack as data, never by a shell:
//!   commands are split into argv first ([`command_argv`]), then each word
//!   is expanded.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::{infer_schema, load, ColumnKind, Error, LoadOptions, Result, Schema, Sheet};

/// Where the project file lives, relative to the project root.
pub const PROJECT_FILE: &str = ".quack/project.toml";

fn perr(msg: impl Into<String>) -> Error {
    Error::Project(msg.into())
}

/// The contents of `.quack/project.toml`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Project {
    /// Slug (`[A-Za-z0-9][A-Za-z0-9_-]*`): names the project's data folder.
    pub id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(default, rename = "suite", skip_serializing_if = "Vec::is_empty")]
    pub suites: Vec<Suite>,
    #[serde(default, rename = "environment", skip_serializing_if = "Vec::is_empty")]
    pub environments: Vec<Environment>,
    #[serde(default, skip_serializing_if = "Automation::is_empty")]
    pub automation: Automation,
    /// Service name -> settings (`jira`, `linear`, `github`), kept as written.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub integrations: BTreeMap<String, toml::Table>,
    /// Unknown top-level keys, preserved.
    #[serde(flatten)]
    pub extra: toml::Table,
}

/// One test-case sheet and how to read it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Suite {
    /// Slug, used in run ids.
    pub id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// Path to the sheet, relative to the project root (or absolute).
    pub sheet: String,
    /// Worksheet name; when missing, the first with an ID and a result column, else the first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worksheet: Option<String>,
    /// Column that identifies a test case. Always wins over inference.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id_column: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result_column: Option<String>,
    #[serde(default, skip_serializing_if = "WriteBack::is_none")]
    pub write_back: WriteBack,
    /// Column name (header without hint) -> forced kind.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub columns: BTreeMap<String, ColumnOverride>,
    #[serde(flatten)]
    pub extra: toml::Table,
}

/// Where a run's results go when it ends.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WriteBack {
    ResultsColumn,
    ResultsFile,
    #[default]
    None,
}

impl WriteBack {
    fn is_none(&self) -> bool {
        *self == WriteBack::None
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OverrideKind {
    Id,
    Info,
    Text,
    Enum,
    Checklist,
}

/// `columns."Browser" = { kind = "enum", options = ["Chrome", "Firefox"] }`.
/// A checklist takes `items` (or `options`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ColumnOverride {
    pub kind: OverrideKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub options: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub items: Option<Vec<String>>,
    #[serde(flatten)]
    pub extra: toml::Table,
}

impl ColumnOverride {
    /// The column kind this override forces. Call on a validated project.
    pub fn column_kind(&self) -> ColumnKind {
        let list = || self.items.clone().or_else(|| self.options.clone()).unwrap_or_default();
        match self.kind {
            OverrideKind::Id => ColumnKind::Id,
            OverrideKind::Info => ColumnKind::Info,
            OverrideKind::Text => ColumnKind::Text,
            OverrideKind::Enum => ColumnKind::Enum { options: self.options.clone().unwrap_or_default() },
            OverrideKind::Checklist => ColumnKind::Checklist { items: list() },
        }
    }
}

/// A named target: local, staging, a desktop build.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Environment {
    /// Slug, used in run ids.
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<WindowMatch>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build: Option<BuildSource>,
    #[serde(flatten)]
    pub extra: toml::Table,
}

/// How to recognise the environment's window.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct WindowMatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url_prefix: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(flatten)]
    pub extra: toml::Table,
}

/// How to find the build under test: `{ git = "HEAD" }` or
/// `{ http = "https://.../version", json = "commit" }`. Exactly one of
/// `git`/`http`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct BuildSource {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub http: Option<String>,
    /// Field of the JSON response holding the build id (`http` only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub json: Option<String>,
    #[serde(flatten)]
    pub extra: toml::Table,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Automation {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub playwright: Option<Playwright>,
    #[serde(flatten)]
    pub extra: toml::Table,
}

impl Automation {
    fn is_empty(&self) -> bool {
        self.playwright.is_none() && self.extra.is_empty()
    }
}

fn default_tag() -> String {
    "@row:{id}".into()
}
fn default_command() -> String {
    "npx playwright test --grep {tag}".into()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Playwright {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config: Option<String>,
    /// Tag that links a test to a row; `{id}` is the row's id.
    #[serde(default = "default_tag")]
    pub tag: String,
    /// Command template, split into argv without a shell.
    #[serde(default = "default_command")]
    pub command: String,
    /// Extra environment variables for the command (values are templates).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    #[serde(flatten)]
    pub extra: toml::Table,
}

impl Default for Playwright {
    fn default() -> Self {
        Self { config: None, tag: default_tag(), command: default_command(), env: BTreeMap::new(), extra: toml::Table::new() }
    }
}

/// Values for `{id}`, `{tag}`, `{browser}`, `{environment.url}`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Placeholders {
    pub id: Option<String>,
    pub tag: Option<String>,
    pub browser: Option<String>,
    pub environment_url: Option<String>,
}

/// Expand `{id}`, `{tag}`, `{browser}`, `{environment.url}` in `template`.
/// `{{` and `}}` are literal braces. A brace group that is not a placeholder
/// name (`[a-z_.]+`, e.g. the regex `\d{3}`) is kept as is. A known-looking
/// name without a value, or an unknown name, is an error. Values are
/// inserted verbatim and never re-expanded.
pub fn expand(template: &str, vars: &Placeholders) -> Result<String> {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(i) = rest.find(['{', '}']) {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        if tail.starts_with("{{") || tail.starts_with("}}") {
            out.push_str(&tail[..1]);
            rest = &tail[2..];
            continue;
        }
        if let Some(after) = tail.strip_prefix('}') {
            out.push('}');
            rest = after;
            continue;
        }
        let name_end = tail[1..].find('}').map(|j| j + 1);
        let name = name_end.map(|j| &tail[1..j]);
        match name {
            Some(n) if !n.is_empty() && n.chars().all(|c| c.is_ascii_lowercase() || c == '_' || c == '.') => {
                let value = match n {
                    "id" => &vars.id,
                    "tag" => &vars.tag,
                    "browser" => &vars.browser,
                    "environment.url" => &vars.environment_url,
                    _ => return Err(perr(format!("unknown placeholder {{{n}}} in {template:?}"))),
                };
                let v = value.as_deref().ok_or_else(|| perr(format!("placeholder {{{n}}} has no value")))?;
                out.push_str(v);
                rest = &tail[n.len() + 2..];
            }
            _ => {
                out.push('{');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    Ok(out)
}

/// Split a command template into words (POSIX shell quoting rules, no shell
/// is ever run) and expand placeholders inside each word, so a value with
/// spaces or quotes stays one argument.
pub fn command_argv(template: &str, vars: &Placeholders) -> Result<Vec<String>> {
    let words = shlex::split(template).ok_or_else(|| perr(format!("unbalanced quotes in command {template:?}")))?;
    if words.is_empty() {
        return Err(perr("empty command"));
    }
    words.iter().map(|w| expand(w, vars)).collect()
}

impl Playwright {
    /// Placeholders for one row: `{id}`, `{tag}` (from [`Playwright::tag`]),
    /// `{browser}`, `{environment.url}`.
    pub fn placeholders(&self, id: &str, browser: Option<&str>, env: Option<&Environment>) -> Result<Placeholders> {
        let mut vars = Placeholders {
            id: Some(id.to_string()),
            tag: None,
            browser: browser.map(String::from),
            environment_url: env.and_then(|e| e.url.clone()),
        };
        vars.tag = Some(expand(&self.tag, &vars)?);
        Ok(vars)
    }

    /// argv for running one row's test, e.g.
    /// `["npx","playwright","test","--grep","@row:TC-1","--project","chromium"]`.
    pub fn argv(&self, vars: &Placeholders) -> Result<Vec<String>> {
        command_argv(&self.command, vars)
    }

    /// The `env` table with placeholders expanded.
    pub fn env_vars(&self, vars: &Placeholders) -> Result<Vec<(String, String)>> {
        self.env.iter().map(|(k, v)| Ok((k.clone(), expand(v, vars)?))).collect()
    }
}

fn valid_slug(s: &str) -> bool {
    s.len() <= 64
        && s.chars().next().is_some_and(|c| c.is_ascii_alphanumeric())
        && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Make a slug from free text: lowercase ASCII letters/digits, other runs become `-`.
pub(crate) fn slugify(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    let out: String = out.trim_end_matches('-').chars().take(64).collect();
    let out = out.trim_end_matches('-').to_string();
    if out.is_empty() { "project".into() } else { out }
}

const SECRET_WORDS: [&str; 9] =
    ["token", "secret", "password", "passwd", "apikey", "credential", "credentials", "pat", "auth"];
const TOKEN_PREFIXES: [&str; 9] =
    ["ghp_", "gho_", "ghs_", "github_pat_", "glpat-", "xoxb-", "xoxp-", "sk-ant-", "ATATT"];

fn secret_key(key: &str) -> bool {
    let k = key.to_ascii_lowercase();
    let words: Vec<&str> = k.split(['_', '-', '.', ' ']).filter(|w| !w.is_empty()).collect();
    words.iter().any(|w| SECRET_WORDS.contains(w))
        || ["api_key", "api-key", "access_key", "private_key", "secret_key"].iter().any(|s| k.ends_with(s))
}

/// Reject literal secrets anywhere in the document.
fn check_secrets(path: &str, v: &toml::Value) -> Result<()> {
    match v {
        toml::Value::Table(t) => {
            for (k, v) in t {
                let p = if path.is_empty() { k.clone() } else { format!("{path}.{k}") };
                if secret_key(k)
                    && let toml::Value::String(s) = v
                        && !s.strip_prefix("keychain:").is_some_and(|n| !n.trim().is_empty()) {
                            return Err(perr(format!(
                                "{p} must be a keychain reference like \"keychain:quack/{k}\", not a literal secret"
                            )));
                        }
                check_secrets(&p, v)?;
            }
        }
        toml::Value::Array(a) => {
            for (i, v) in a.iter().enumerate() {
                check_secrets(&format!("{path}[{i}]"), v)?;
            }
        }
        toml::Value::String(s) if TOKEN_PREFIXES.iter().any(|p| s.trim().starts_with(p)) => {
            return Err(perr(format!("{path} looks like a literal token; store it in the keychain and use \"keychain:<name>\"")));
        }
        _ => {}
    }
    Ok(())
}

fn unknown(out: &mut Vec<String>, at: &str, extra: &toml::Table) {
    for k in extra.keys() {
        let p = if at.is_empty() { k.clone() } else { format!("{at}.{k}") };
        out.push(format!("unknown key {p:?} (kept)"));
    }
}

impl Project {
    /// Parse and validate. Returns the project and warnings (unknown keys,
    /// kept as they are).
    pub fn parse(text: &str) -> Result<(Project, Vec<String>)> {
        let raw: toml::Table = toml::from_str(text).map_err(|e| perr(e.to_string()))?;
        check_secrets("", &toml::Value::Table(raw.clone()))?;
        let project: Project = raw.try_into().map_err(|e: toml::de::Error| perr(e.to_string()))?;
        project.validate()?;
        Ok((project.clone(), project.warnings()))
    }

    /// Read and parse a `project.toml`.
    pub fn load(file: &Path) -> Result<(Project, Vec<String>)> {
        let text = std::fs::read_to_string(file)?;
        Project::parse(&text).map_err(|e| match e {
            Error::Project(m) => perr(format!("{}: {m}", file.display())),
            e => e,
        })
    }

    /// Serialize (unknown keys included). Validates first.
    pub fn to_toml(&self) -> Result<String> {
        self.validate()?;
        check_secrets("", &toml::Value::try_from(self).map_err(|e| perr(e.to_string()))?)?;
        toml::to_string_pretty(self).map_err(|e| perr(e.to_string()))
    }

    /// Write `<root>/.quack/project.toml` (temp file + rename). Writes no
    /// other file. Returns the file's path.
    pub fn save(&self, root: &Path) -> Result<PathBuf> {
        let text = self.to_toml()?;
        let file = root.join(PROJECT_FILE);
        let dir = file.parent().expect("PROJECT_FILE has a parent");
        std::fs::create_dir_all(dir)?;
        let tmp = dir.join(format!(".project.toml.quack-tmp-{}", std::process::id()));
        std::fs::write(&tmp, text).and_then(|()| std::fs::rename(&tmp, &file)).inspect_err(|_| {
            let _ = std::fs::remove_file(&tmp);
        })?;
        Ok(file)
    }

    /// Warnings for unknown keys, e.g. `unknown key "suite[0].colour" (kept)`.
    pub fn warnings(&self) -> Vec<String> {
        let mut w = Vec::new();
        unknown(&mut w, "", &self.extra);
        for (i, s) in self.suites.iter().enumerate() {
            let at = format!("suite[{i}]");
            unknown(&mut w, &at, &s.extra);
            for (name, c) in &s.columns {
                unknown(&mut w, &format!("{at}.columns.{name:?}"), &c.extra);
            }
        }
        for (i, e) in self.environments.iter().enumerate() {
            let at = format!("environment[{i}]");
            unknown(&mut w, &at, &e.extra);
            if let Some(win) = &e.window {
                unknown(&mut w, &format!("{at}.window"), &win.extra);
            }
            if let Some(b) = &e.build {
                unknown(&mut w, &format!("{at}.build"), &b.extra);
            }
        }
        unknown(&mut w, "automation", &self.automation.extra);
        if let Some(p) = &self.automation.playwright {
            unknown(&mut w, "automation.playwright", &p.extra);
        }
        w
    }

    /// Check ids, references and templates.
    pub fn validate(&self) -> Result<()> {
        let slug = |what: &str, s: &str| {
            if valid_slug(s) {
                Ok(())
            } else {
                Err(perr(format!("{what} {s:?} must be 1-64 letters, digits, '-' or '_', starting with a letter or digit")))
            }
        };
        slug("project id", &self.id)?;
        let mut seen = HashSet::new();
        for s in &self.suites {
            slug("suite id", &s.id)?;
            if !seen.insert(s.id.as_str()) {
                return Err(perr(format!("duplicate suite id {:?}", s.id)));
            }
            if s.sheet.trim().is_empty() {
                return Err(perr(format!("suite {:?} has no sheet", s.id)));
            }
            for (field, v) in [("id_column", &s.id_column), ("result_column", &s.result_column), ("worksheet", &s.worksheet)] {
                if v.as_deref().is_some_and(|v| v.trim().is_empty()) {
                    return Err(perr(format!("suite {:?}: {field} is empty", s.id)));
                }
            }
            for (name, c) in &s.columns {
                let list = match c.kind {
                    OverrideKind::Enum => c.options.as_ref(),
                    OverrideKind::Checklist => c.items.as_ref().or(c.options.as_ref()),
                    _ => continue,
                };
                if list.is_none_or(|l| l.iter().all(|o| o.trim().is_empty())) {
                    return Err(perr(format!("suite {:?}: column {name:?} needs a non-empty option list", s.id)));
                }
            }
        }
        let mut seen = HashSet::new();
        for e in &self.environments {
            slug("environment id", &e.id)?;
            if !seen.insert(e.id.as_str()) {
                return Err(perr(format!("duplicate environment id {:?}", e.id)));
            }
            if let Some(b) = &e.build {
                if b.git.is_some() == b.http.is_some() {
                    return Err(perr(format!("environment {:?}: build needs exactly one of git or http", e.id)));
                }
                if b.json.is_some() && b.http.is_none() {
                    return Err(perr(format!("environment {:?}: build.json needs build.http", e.id)));
                }
            }
        }
        if let Some(p) = &self.automation.playwright {
            let probe = Placeholders {
                id: Some("X-1".into()),
                tag: Some("@row:X-1".into()),
                browser: Some("b".into()),
                environment_url: Some("http://x".into()),
            };
            expand(&p.tag, &probe)?;
            command_argv(&p.command, &probe)?;
            p.env_vars(&probe)?;
        }
        Ok(())
    }

    pub fn suite(&self, id: &str) -> Option<&Suite> {
        self.suites.iter().find(|s| s.id == id)
    }

    pub fn environment(&self, id: &str) -> Option<&Environment> {
        self.environments.iter().find(|e| e.id == id)
    }
}

/// Where a project file was found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectLocation {
    /// Project root: the folder that holds `.quack/`.
    pub root: PathBuf,
    /// `<root>/.quack/project.toml`.
    pub file: PathBuf,
}

/// A parsed project with its root.
#[derive(Debug, Clone, PartialEq)]
pub struct LoadedProject {
    pub root: PathBuf,
    pub project: Project,
    /// Unknown keys, kept.
    pub warnings: Vec<String>,
}

impl ProjectLocation {
    pub fn load(&self) -> Result<LoadedProject> {
        let (project, warnings) = Project::load(&self.file)?;
        Ok(LoadedProject { root: self.root.clone(), project, warnings })
    }
}

/// The nearest `.quack/project.toml` at or above `start` (a file or a
/// folder). In a monorepo the closest package wins.
pub fn discover(start: &Path) -> Option<ProjectLocation> {
    let start = std::path::absolute(start).ok()?;
    let first = if start.is_file() { start.parent()? } else { &start };
    first.ancestors().find_map(|dir| {
        let file = dir.join(PROJECT_FILE);
        file.is_file().then(|| ProjectLocation { root: dir.to_path_buf(), file })
    })
}

impl LoadedProject {
    /// A project path (relative to the root, or absolute) as a full path.
    pub fn resolve(&self, path: &str) -> PathBuf {
        self.root.join(path)
    }

    /// Load a suite's sheet and its schema: inference, then the suite's
    /// overrides ([`apply_overrides`]).
    pub fn load_suite(&self, suite_id: &str) -> Result<(Sheet, Schema)> {
        let suite = self.project.suite(suite_id).ok_or_else(|| perr(format!("no suite {suite_id:?}")))?;
        let opts = LoadOptions { sheet: suite.worksheet.clone(), ..LoadOptions::default() };
        let sheet = load(&self.resolve(&suite.sheet), &opts)?;
        let schema = apply_overrides(&infer_schema(&sheet), suite);
        Ok((sheet, schema))
    }
}

fn find_column(schema: &Schema, name: &str) -> Option<usize> {
    let name = name.trim();
    let exact = schema.columns.iter().find(|c| c.name == name);
    exact.or_else(|| schema.columns.iter().find(|c| c.name.eq_ignore_ascii_case(name))).map(|c| c.index)
}

/// Apply a suite's column overrides to an inferred schema: each override
/// forces its column's kind; `id_column` becomes the only `Id` column
/// (other `Id` columns become `Info`); `result_column`, when not overridden
/// and not already a choice, becomes Pass/Fail/Blocked/Skip. Names match
/// exactly, else case-insensitively; names not in the sheet are ignored
/// (see [`Suite::missing_columns`]).
pub fn apply_overrides(schema: &Schema, suite: &Suite) -> Schema {
    let mut out = schema.clone();
    let mut overridden = HashSet::new();
    for (name, o) in &suite.columns {
        if let Some(i) = find_column(&out, name) {
            out.columns[i].kind = o.column_kind();
            overridden.insert(i);
        }
    }
    if let Some(id) = suite.id_column.as_deref().and_then(|n| find_column(&out, n)) {
        for c in &mut out.columns {
            if c.index == id {
                c.kind = ColumnKind::Id;
            } else if c.kind == ColumnKind::Id {
                c.kind = ColumnKind::Info;
            }
        }
    }
    if let Some(r) = suite.result_column.as_deref().and_then(|n| find_column(&out, n))
        && !overridden.contains(&r) && !matches!(out.columns[r].kind, ColumnKind::Enum { .. }) && Some(r) != suite.id_column.as_deref().and_then(|n| find_column(&out, n)) {
            out.columns[r].kind =
                ColumnKind::Enum { options: ["Pass", "Fail", "Blocked", "Skip"].map(String::from).to_vec() };
        }
    out
}

impl Suite {
    /// Column names this suite refers to (`id_column`, `result_column`,
    /// overrides) that the schema does not have.
    pub fn missing_columns(&self, schema: &Schema) -> Vec<String> {
        let named = self.id_column.iter().chain(&self.result_column).chain(self.columns.keys());
        let mut out: Vec<String> = named.filter(|n| find_column(schema, n).is_none()).cloned().collect();
        out.dedup();
        out
    }
}

// ---------- detection for `quack init` and the setup screen ----------

/// What setup found in a folder. Reads local files only; no network, no
/// processes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Detection {
    /// The folder the project would live in.
    pub root: PathBuf,
    pub git_root: Option<PathBuf>,
    /// `origin` (else first) remote URL, with any `user:password@` removed.
    pub remote: Option<String>,
    /// From `package.json`, `Cargo.toml`, else the folder name.
    pub name: String,
    /// Suggested project id (slug of `name`).
    pub id: String,
    /// `playwright.config.*` relative to `root`.
    pub playwright_config: Option<String>,
    /// `baseURL` from the Playwright config, if written as a literal.
    pub base_url: Option<String>,
    /// Candidate sheets (`csv|xlsx|xls|ods` under `qa/`, `tests/`, `docs/`
    /// and the root), relative to `root` with `/` separators.
    pub sheets: Vec<String>,
    /// Set when `root/.quack/project.toml` already exists.
    pub existing: Option<ProjectLocation>,
}

pub(crate) struct GitDirs {
    pub git_dir: PathBuf,
    pub common_dir: PathBuf,
    pub work_root: PathBuf,
}

/// Find `.git` at or above `start` (a folder, or a `gitdir:` file for worktrees).
pub(crate) fn git_dirs(start: &Path) -> Option<GitDirs> {
    let start = std::path::absolute(start).ok()?;
    start.ancestors().find_map(|dir| {
        let dot = dir.join(".git");
        let git_dir = if dot.is_dir() {
            dot
        } else if dot.is_file() {
            let text = std::fs::read_to_string(&dot).ok()?;
            let p = text.lines().find_map(|l| l.strip_prefix("gitdir:"))?.trim();
            dir.join(p)
        } else {
            return None;
        };
        let common_dir = std::fs::read_to_string(git_dir.join("commondir"))
            .ok()
            .map_or_else(|| git_dir.clone(), |c| git_dir.join(c.trim()));
        Some(GitDirs { git_dir, common_dir, work_root: dir.to_path_buf() })
    })
}

fn strip_userinfo(url: &str) -> String {
    match url.split_once("://") {
        Some((scheme, rest)) => {
            let (host_part, path) = rest.split_once('/').map_or((rest, None), |(h, p)| (h, Some(p)));
            let host = host_part.rsplit_once('@').map_or(host_part, |(_, h)| h);
            match path {
                Some(p) => format!("{scheme}://{host}/{p}"),
                None => format!("{scheme}://{host}"),
            }
        }
        None => url.to_string(),
    }
}

fn git_remote(config: &str) -> Option<String> {
    let mut section = String::new();
    let mut found: Vec<(String, String)> = Vec::new();
    for line in config.lines().map(str::trim) {
        if line.starts_with('[') {
            section = line.trim_matches(['[', ']']).to_string();
        } else if let Some(name) = section.strip_prefix("remote ")
            && let Some((k, v)) = line.split_once('=')
                && k.trim() == "url" {
                    found.push((name.trim_matches('"').to_string(), v.trim().to_string()));
                }
    }
    let pick = found.iter().find(|(n, _)| n == "origin").or(found.first())?;
    Some(strip_userinfo(&pick.1))
}

fn project_name(root: &Path) -> String {
    if let Some(n) = std::fs::read_to_string(root.join("package.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v.get("name")?.as_str().map(String::from))
        .filter(|n| !n.trim().is_empty())
    {
        return n;
    }
    if let Some(n) = std::fs::read_to_string(root.join("Cargo.toml"))
        .ok()
        .and_then(|t| t.parse::<toml::Table>().ok())
        .and_then(|t| t.get("package")?.get("name")?.as_str().map(String::from))
    {
        return n;
    }
    root.file_name().map_or_else(|| "project".into(), |n| n.to_string_lossy().into_owned())
}

/// First quoted string after `baseURL` (e.g. `baseURL: process.env.X ?? 'http://localhost:3000'`).
fn base_url(config: &str) -> Option<String> {
    config.lines().filter(|l| !l.trim_start().starts_with("//")).find_map(|line| {
        let after = &line[line.find("baseURL")? + "baseURL".len()..];
        let start = after.find(['\'', '"', '`'])?;
        let q = after[start..].chars().next()?;
        let body = &after[start + 1..];
        let url = &body[..body.find(q)?];
        (url.starts_with("http://") || url.starts_with("https://")).then(|| url.to_string())
    })
}

fn find_sheets(root: &Path) -> Vec<String> {
    fn walk(root: &Path, dir: &Path, depth: usize, out: &mut Vec<String>) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        let mut entries: Vec<_> = rd.filter_map(|e| e.ok()).collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') || name == "node_modules" || name == "target" {
                continue;
            }
            let path = e.path();
            if path.is_dir() {
                if depth > 0 {
                    walk(root, &path, depth - 1, out);
                }
            } else if !name.starts_with("~$")
                && path.extension().and_then(|x| x.to_str()).is_some_and(|x| {
                    ["csv", "xlsx", "xls", "ods"].contains(&x.to_ascii_lowercase().as_str())
                })
                && let Ok(rel) = path.strip_prefix(root) {
                    let rel: Vec<String> = rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
                    out.push(rel.join("/"));
                }
        }
    }
    let mut out = Vec::new();
    walk(root, root, 0, &mut out);
    for sub in ["qa", "tests", "docs"] {
        walk(root, &root.join(sub), 3, &mut out);
    }
    out.truncate(100);
    out
}

/// Inspect `root` for setup (steps 2 and 4 of the setup flow).
pub fn detect(root: &Path) -> Detection {
    let root = std::path::absolute(root).unwrap_or_else(|_| root.to_path_buf());
    let git = git_dirs(&root);
    let remote = git.as_ref().and_then(|g| std::fs::read_to_string(g.common_dir.join("config")).ok()).and_then(|c| git_remote(&c));
    let playwright_config = ["ts", "js", "mjs", "cjs", "mts", "cts"]
        .iter()
        .map(|x| format!("playwright.config.{x}"))
        .find(|f| root.join(f).is_file());
    let base_url = playwright_config.as_ref().and_then(|f| std::fs::read_to_string(root.join(f)).ok()).and_then(|t| base_url(&t));
    let name = project_name(&root);
    let existing = Some(root.join(PROJECT_FILE)).filter(|f| f.is_file()).map(|file| ProjectLocation { root: root.clone(), file });
    Detection {
        git_root: git.map(|g| g.work_root),
        remote,
        id: slugify(&name),
        name,
        playwright_config,
        base_url,
        sheets: find_sheets(&root),
        existing,
        root,
    }
}

impl Detection {
    /// A project with the detected defaults and no suites: a `local`
    /// environment when a URL is known (`base_url`, else `local_url`), with
    /// `build = { git = "HEAD" }` in a git repo, and Playwright automation
    /// when a config exists. Add suites with [`Detection::suite_for`].
    pub fn project(&self, local_url: Option<&str>) -> Project {
        let url = self.base_url.as_deref().or(local_url);
        let environments = url
            .map(|u| Environment {
                id: "local".into(),
                url: Some(u.to_string()),
                window: Some(WindowMatch { url_prefix: Some(u.to_string()), ..Default::default() }),
                build: self.git_root.as_ref().map(|_| BuildSource { git: Some("HEAD".into()), ..Default::default() }),
                extra: toml::Table::new(),
            })
            .into_iter()
            .collect();
        let playwright = self.playwright_config.as_ref().map(|c| Playwright {
            config: Some(c.clone()),
            command: "npx playwright test --grep {tag} --project {browser}".into(),
            env: BTreeMap::from([("BASE_URL".to_string(), "{environment.url}".to_string())]),
            ..Playwright::default()
        });
        Project {
            id: self.id.clone(),
            name: self.name.clone(),
            suites: Vec::new(),
            environments,
            automation: Automation { playwright, extra: toml::Table::new() },
            integrations: BTreeMap::new(),
            extra: toml::Table::new(),
        }
    }

    /// A suite for a candidate sheet (path relative to `root`), reading it
    /// to fill `worksheet`, `id_column` and `result_column` from inference.
    /// `taken` are suite ids already used.
    pub fn suite_for(&self, sheet: &str, taken: &[&str]) -> Result<(Suite, Sheet, Schema)> {
        let loaded = load(&self.root.join(sheet), &LoadOptions::default())?;
        let schema = infer_schema(&loaded);
        let stem = Path::new(sheet).file_stem().map_or_else(|| "suite".into(), |s| s.to_string_lossy().into_owned());
        let base = slugify(&stem);
        let mut id = base.clone();
        let mut n = 2;
        while taken.contains(&id.as_str()) {
            id = format!("{base}-{n}");
            n += 1;
        }
        let result_column = schema
            .columns
            .iter()
            .find(|c| {
                matches!(c.kind, ColumnKind::Enum { .. })
                    && c.name.to_ascii_lowercase().split(|ch: char| !ch.is_alphanumeric()).any(|w| ["result", "status", "outcome"].contains(&w))
            })
            .map(|c| c.name.clone());
        let suite = Suite {
            id,
            name: stem.replace(['_', '-'], " "),
            sheet: sheet.to_string(),
            worksheet: loaded.sheet_name.clone(),
            id_column: schema.id_column().map(|c| c.name.clone()),
            write_back: if result_column.is_some() { WriteBack::ResultsColumn } else { WriteBack::None },
            result_column,
            columns: BTreeMap::new(),
            extra: toml::Table::new(),
        };
        Ok((suite, loaded, schema))
    }
}
