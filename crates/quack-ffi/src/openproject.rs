//! OpenProject for the Mac app: settings, the API key in the keychain, test
//! connection, duplicate search and filing a bug. Everything here blocks on
//! the network or the disk: call it from a background queue, never from the
//! main actor.
//!
//! Settings live in the project (`[integrations.openproject]` of the
//! `.quack/project.toml` above the sheet) when the sheet is in one, else in
//! `<app data dir>/openproject.toml` (`base_url`, `project`, `type`), which
//! quick sheets share.
use std::path::{Path, PathBuf};

use quack_integrations::{self as qi, BugDraft, ErrorKind, OpenProjectConfig};

use crate::SheetSession;

/// What went wrong, as `quack_integrations::ErrorKind`, with a message that
/// is ready to show as it is.
#[derive(Debug, uniffi::Error)]
pub enum OpenProjectError {
    Config { message: String },
    Keychain { message: String },
    /// OpenProject refused the key: ask for a new one.
    Auth { message: String },
    Permission { message: String },
    NotFound { message: String },
    /// OpenProject rejected the bug; the message carries its own words.
    Validation { message: String },
    Network { message: String },
    Server { message: String },
    File { message: String },
}

impl OpenProjectError {
    pub fn message(&self) -> &str {
        match self {
            Self::Config { message }
            | Self::Keychain { message }
            | Self::Auth { message }
            | Self::Permission { message }
            | Self::NotFound { message }
            | Self::Validation { message }
            | Self::Network { message }
            | Self::Server { message }
            | Self::File { message } => message,
        }
    }

    fn config(message: impl Into<String>) -> Self {
        Self::Config { message: message.into() }
    }
}

impl std::fmt::Display for OpenProjectError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.message())
    }
}

impl std::error::Error for OpenProjectError {}

const AUTH: &str = "OpenProject didn't accept the API key. Make a new one under My account \u{2192} Access tokens.";
const NETWORK: &str = "Can't reach OpenProject. Check the address or your connection.";
const NOT_SET_UP: &str = "OpenProject isn't set up yet. Add its address and your project in Settings.";

/// Quack's wording for what OpenProject (or the setup) said: the same words as the Windows app.
fn message_of(e: &qi::Error) -> String {
    use qi::Error as E;
    match e {
        E::NoApiKey { .. } => "Save your OpenProject API key in Settings first.".into(),
        E::ProjectNotFound { project, host } => format!("Can't find the project '{project}' on {host}. Check the project identifier (the short name in its address) and that your account can see it."),
        E::TypeNotFound { type_name, available, .. } => format!("The project has no work package type called '{type_name}'. It offers: {}.", available.join(", ")),
        E::NotOpenProject { .. } => "That address doesn't look like OpenProject. Check the address in Settings.".into(),
        E::Validation(m) => format!("OpenProject didn't accept the bug: {m}"),
        E::Tls { host, .. } => format!("Can't make a secure connection to {host}. If your company uses its own certificate, the operating system needs to trust it."),
        E::Redirected { location, .. } => format!("OpenProject is at another address now ({location}). Use that address in Settings."),
        E::RateLimited => "OpenProject is getting too many requests. Wait a moment, then try again.".into(),
        e => match e.kind() {
            ErrorKind::Auth => AUTH.into(),
            ErrorKind::Permission => "Your OpenProject account isn't allowed to do that. Ask a project admin for the right role.".into(),
            ErrorKind::NotFound => "Can't find that in OpenProject. Check the address and the project in Settings.".into(),
            ErrorKind::Network => NETWORK.into(),
            ErrorKind::Server => "OpenProject had a problem on its side. Try again in a bit.".into(),
            // Config, Keychain, File: the integration's own sentence already says what to do.
            _ => e.to_string(),
        },
    }
}

impl From<qi::Error> for OpenProjectError {
    fn from(e: qi::Error) -> Self {
        let message = message_of(&e);
        match e.kind() {
            ErrorKind::Config => Self::Config { message },
            ErrorKind::Keychain => Self::Keychain { message },
            ErrorKind::Auth => Self::Auth { message },
            ErrorKind::Permission => Self::Permission { message },
            ErrorKind::NotFound => Self::NotFound { message },
            ErrorKind::Validation => Self::Validation { message },
            ErrorKind::Network => Self::Network { message },
            ErrorKind::Server => Self::Server { message },
            ErrorKind::File => Self::File { message },
        }
    }
}

type Result<T> = std::result::Result<T, OpenProjectError>;

/// Where bugs go. `type_name` is "Bug" unless set.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct OpenProjectSettings {
    pub base_url: String,
    pub project: String,
    pub type_name: String,
    /// These came from the sheet's `.quack/project.toml`, not the app's settings file.
    pub from_project: bool,
}

/// An open bug that already starts with the row's ID.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ExistingBugInfo {
    pub id: u64,
    /// What OpenProject shows as the number, without the `#`.
    pub display_id: String,
    pub subject: String,
    pub status: String,
    pub url: String,
}

/// A bug that was just filed.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FiledBug {
    pub id: u64,
    pub url: String,
    pub subject: String,
    /// The bug exists but its attachment didn't go up (ready to show).
    pub attachment_error: Option<String>,
}

/// What Quack knows about a failed row (`SheetSession::bug_draft`). Empty text is left out of the bug.
#[derive(Debug, Clone, Default, PartialEq, Eq, uniffi::Record)]
pub struct BugDraftInfo {
    pub row_id: String,
    pub scenario: String,
    pub steps: String,
    pub expected: String,
    pub actual: String,
    pub result: String,
    pub sheet: String,
    pub tab: String,
    pub attachment: Option<String>,
}

impl From<BugDraftInfo> for BugDraft {
    fn from(d: BugDraftInfo) -> Self {
        BugDraft {
            row_id: d.row_id,
            scenario: d.scenario,
            steps: d.steps,
            expected: d.expected,
            actual: d.actual,
            result: d.result,
            sheet: d.sheet,
            tab: d.tab,
            attachment: d.attachment,
            ..Default::default()
        }
    }
}

fn settings_of(c: &OpenProjectConfig, from_project: bool) -> OpenProjectSettings {
    OpenProjectSettings { base_url: c.base_url.clone(), project: c.project.clone(), type_name: c.type_name.clone(), from_project }
}

fn table(base_url: &str, project: &str, type_name: &str) -> toml::Table {
    let mut t = toml::Table::new();
    t.insert("base_url".into(), base_url.into());
    t.insert("project".into(), project.into());
    if !type_name.trim().is_empty() {
        t.insert("type".into(), type_name.into());
    }
    t
}

fn file_in(dir: &Path) -> PathBuf {
    dir.join("openproject.toml")
}

fn app_dir() -> Result<PathBuf> {
    quack_core::data_dir().ok_or_else(|| OpenProjectError::config("Quack can't find a folder to keep its settings in."))
}

fn project_of(sheet: Option<&str>) -> Result<Option<quack_core::LoadedProject>> {
    let Some(loc) = sheet.and_then(|s| quack_core::discover(Path::new(s))) else { return Ok(None) };
    loc.load().map(Some).map_err(|e| OpenProjectError::config(e.to_string()))
}

fn config_in(dir: &Path, sheet: Option<&str>) -> Result<Option<(OpenProjectConfig, bool)>> {
    if let Some(lp) = project_of(sheet)?
        && let Some(c) = OpenProjectConfig::from_project(&lp.project)?
    {
        return Ok(Some((c, true)));
    }
    let file = file_in(dir);
    let text = match std::fs::read_to_string(&file) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(OpenProjectError::config(format!("Quack couldn't read its OpenProject settings ({e})."))),
    };
    let t: toml::Table = text
        .parse()
        .map_err(|_| OpenProjectError::config(format!("Quack couldn't read {}. Save the OpenProject settings again to replace it.", file.display())))?;
    Ok(Some((OpenProjectConfig::from_table(&t)?, false)))
}

fn config_of(sheet: Option<&str>) -> Result<OpenProjectConfig> {
    config_in(&app_dir()?, sheet)?.map(|(c, _)| c).ok_or_else(|| OpenProjectError::config(NOT_SET_UP))
}

fn save_in(dir: &Path, base_url: &str, project: &str, type_name: &str, sheet: Option<&str>) -> Result<OpenProjectSettings> {
    let c = OpenProjectConfig::from_table(&table(base_url, project, type_name))?;
    let fail = |e: std::io::Error| OpenProjectError::config(format!("Quack couldn't save the OpenProject settings ({e})."));
    if let Some(mut lp) = project_of(sheet)? {
        let mut t = table(&c.base_url, &c.project, &c.type_name);
        if let Some(r) = lp.project.integrations.get("openproject").and_then(|o| o.get("api_key_ref")) {
            t.insert("api_key_ref".into(), r.clone());
        }
        lp.project.integrations.insert("openproject".into(), t);
        lp.project.save(&lp.root).map_err(|e| OpenProjectError::config(e.to_string()))?;
        return Ok(settings_of(&c, true));
    }
    std::fs::create_dir_all(dir).map_err(fail)?;
    let file = file_in(dir);
    let tmp = dir.join(format!(".openproject.toml.quack-tmp-{}", std::process::id()));
    let text = toml::to_string_pretty(&table(&c.base_url, &c.project, &c.type_name)).map_err(|e| OpenProjectError::config(e.to_string()))?;
    std::fs::write(&tmp, text).and_then(|()| std::fs::rename(&tmp, &file)).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        fail(e)
    })?;
    Ok(settings_of(&c, false))
}

#[uniffi::export]
impl SheetSession {
    /// A bug for `row`, filled in from the sheet: ID, scenario, steps, expected, and the tester's notes as what happened.
    pub fn bug_draft(&self, row: u32) -> BugDraftInfo {
        use quack_core::ColumnKind;
        let st = self.lock();
        let (s, row) = (&st.session, row as usize);
        let cols = &s.schema().columns;
        let text = |c: &quack_core::Column| s.cell_text(row, c.index).unwrap_or_default().trim().to_string();
        let named = |kind: fn(&ColumnKind) -> bool, starts: &str| cols.iter().find(|c| kind(&c.kind) && c.name.to_lowercase().starts_with(starts)).map(&text).unwrap_or_default();
        let info = |k: &ColumnKind| matches!(k, ColumnKind::Info);
        let id = cols.iter().find(|c| matches!(c.kind, ColumnKind::Id)).map(&text).unwrap_or_default();
        let scenario = cols
            .iter()
            .filter(|c| info(&c.kind) && !["expected", "step"].iter().any(|p| c.name.to_lowercase().starts_with(p)))
            .map(&text)
            .find(|t| !t.is_empty())
            .unwrap_or_default();
        let actual = cols.iter().filter(|c| matches!(c.kind, ColumnKind::Text)).map(&text).find(|t| !t.is_empty()).unwrap_or_default();
        let result = st.result_col.map(|c| s.cell_text(row, c).unwrap_or_default()).unwrap_or_default();
        BugDraftInfo {
            // A sheet without IDs: the row number still makes a title that duplicates can be found by.
            row_id: if id.is_empty() { format!("Row {}", row + 1) } else { id },
            scenario,
            steps: named(info, "step"),
            expected: named(info, "expected"),
            actual,
            result,
            sheet: st.source.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            tab: s.sheet().sheet_name.clone().unwrap_or_default(),
            attachment: None,
        }
    }
}

/// The OpenProject settings for a sheet: its project's, else the app's. `None` when not set up.
#[uniffi::export]
pub fn openproject_settings(sheet: Option<String>) -> Result<Option<OpenProjectSettings>> {
    Ok(config_in(&app_dir()?, sheet.as_deref())?.map(|(c, p)| settings_of(&c, p)))
}

/// Check and save the settings: into the sheet's project when it has one, else the app's file.
/// Returns them as saved (address tidied, type defaulted).
#[uniffi::export]
pub fn openproject_save_settings(base_url: String, project: String, type_name: String, sheet: Option<String>) -> Result<OpenProjectSettings> {
    save_in(&app_dir()?, &base_url, &project, &type_name, sheet.as_deref())
}

/// Whether a key is saved in the keychain for this server.
#[uniffi::export]
pub fn openproject_has_key(base_url: String) -> Result<bool> {
    Ok(qi::get_api_key(&base_url)?.is_some())
}

/// Keep the key in the keychain (macOS Keychain), never in a file.
#[uniffi::export]
pub fn openproject_save_key(base_url: String, key: String) -> Result<()> {
    Ok(qi::store_api_key(&base_url, &key)?)
}

#[uniffi::export]
pub fn openproject_remove_key(base_url: String) -> Result<()> {
    Ok(qi::delete_api_key(&base_url)?)
}

/// Try the saved key, project and type; returns the name of the user the key belongs to.
#[uniffi::export]
pub fn openproject_test(base_url: String, project: String, type_name: String) -> Result<String> {
    let c = OpenProjectConfig::from_table(&table(&base_url, &project, &type_name))?;
    Ok(qi::openproject::test_setup(&c)?.name)
}

/// Open bugs whose title starts with the row's ID.
#[uniffi::export]
pub fn openproject_find_duplicates(sheet: Option<String>, row_id: String) -> Result<Vec<ExistingBugInfo>> {
    let found = qi::openproject::find_duplicates(&config_of(sheet.as_deref())?, &row_id)?;
    Ok(found.into_iter().map(|b| ExistingBugInfo { id: b.id, display_id: b.display_id, subject: b.subject, status: b.status, url: b.url }).collect())
}

/// File a Bug from a failed row.
#[uniffi::export]
pub fn openproject_file_bug(sheet: Option<String>, draft: BugDraftInfo) -> Result<FiledBug> {
    let b = qi::openproject::file_bug(&config_of(sheet.as_deref())?, &draft.into())?;
    Ok(FiledBug { id: b.id, url: b.url, subject: b.subject, attachment_error: b.attachment_error })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_file_round_trip_and_defaults() {
        let d = tempfile::TempDir::new().unwrap();
        assert_eq!(config_in(d.path(), None).unwrap(), None);
        let s = save_in(d.path(), " https://OP.example.com/ ", "qa-regression", "", None).unwrap();
        assert_eq!((s.base_url.as_str(), s.type_name.as_str(), s.from_project), ("https://op.example.com", "Bug", false));
        let (c, from_project) = config_in(d.path(), None).unwrap().unwrap();
        assert_eq!((c.project.as_str(), from_project), ("qa-regression", false));
        save_in(d.path(), "https://op.example.com", "qa", "Defect", None).unwrap();
        assert_eq!(config_in(d.path(), None).unwrap().unwrap().0.type_name, "Defect");
    }

    #[test]
    fn bad_settings_are_config_errors_and_nothing_is_written() {
        let d = tempfile::TempDir::new().unwrap();
        let e = save_in(d.path(), "http://op.example.com", "qa", "", None).unwrap_err();
        assert!(matches!(e, OpenProjectError::Config { .. }), "{e}");
        assert!(e.to_string().contains("https"));
        assert!(!file_in(d.path()).exists());
    }

    #[test]
    fn a_project_wins_over_the_app_file_and_keeps_its_other_keys() {
        let d = tempfile::TempDir::new().unwrap();
        let repo = tempfile::TempDir::new().unwrap();
        std::fs::create_dir_all(repo.path().join(".quack")).unwrap();
        std::fs::write(
            repo.path().join(".quack/project.toml"),
            "id = \"shop\"\n[integrations.openproject]\nbase_url = \"https://proj.example.com\"\nproject = \"p1\"\napi_key_ref = \"keychain:quack/openproject\"\n",
        )
        .unwrap();
        let sheet = repo.path().join("plan.csv").to_string_lossy().into_owned();
        save_in(d.path(), "https://app.example.com", "app", "", None).unwrap();
        let (c, from_project) = config_in(d.path(), Some(&sheet)).unwrap().unwrap();
        assert_eq!((c.base_url.as_str(), from_project), ("https://proj.example.com", true));
        // Elsewhere the app's file is used.
        assert_eq!(config_in(d.path(), Some("/nowhere/x.csv")).unwrap().unwrap().0.project, "app");
        // Saving with a sheet in the project edits the project.
        let s = save_in(d.path(), "https://proj.example.com", "p2", "Bug", Some(&sheet)).unwrap();
        assert!(s.from_project);
        let text = std::fs::read_to_string(repo.path().join(".quack/project.toml")).unwrap();
        assert!(text.contains("p2") && text.contains("keychain:quack/openproject"), "{text}");
    }

    #[test]
    fn errors_carry_the_wording_for_the_person() {
        let auth: OpenProjectError = qi::Error::Unauthorized { host: "op.example.com".into() }.into();
        assert!(matches!(&auth, OpenProjectError::Auth { message } if message == AUTH));
        let net: OpenProjectError = qi::Error::Timeout { host: "op.example.com".into() }.into();
        assert!(matches!(&net, OpenProjectError::Network { message } if message == NETWORK));
        let offline: OpenProjectError = qi::Error::Offline { host: "x".into(), detail: "dns".into() }.into();
        assert!(matches!(offline, OpenProjectError::Network { message } if message == NETWORK));
        let v: OpenProjectError = qi::Error::Validation("Subject can't be blank.".into()).into();
        assert!(matches!(&v, OpenProjectError::Validation { message } if message == "OpenProject didn't accept the bug: Subject can't be blank."));
        let no_key: OpenProjectError = qi::Error::NoApiKey { host: "x".into() }.into();
        assert!(matches!(no_key, OpenProjectError::Config { message } if message == "Save your OpenProject API key in Settings first."));
    }
}
