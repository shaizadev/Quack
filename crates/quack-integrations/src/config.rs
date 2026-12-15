//! `[integrations.openproject]` in `.quack/project.toml`:
//!
//! ```toml
//! [integrations.openproject]
//! base_url = "https://openproject.example.com"   # https only (http allowed for localhost)
//! project = "qa-regression"                       # identifier (the short name in the address) or numeric id
//! type = "Bug"                                    # optional, default "Bug" (`type_name` also works)
//! api_key_ref = "keychain:quack/openproject"      # optional; a reference, never the key itself
//! ```
//!
//! The key itself is in the OS keychain (see [`crate::keychain`]).

use quack_core::Project;
use serde::Deserialize;
use ureq::http::Uri;

use crate::error::{Error, Result};

/// Key of the integration table in `project.toml`.
pub const INTEGRATION_KEY: &str = "openproject";
pub const DEFAULT_TYPE: &str = "Bug";
pub const DEFAULT_API_KEY_REF: &str = "keychain:quack/openproject";

/// Where to file bugs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenProjectConfig {
    /// Normalised: scheme and host, optional path prefix, no trailing `/` or `/api/v3`.
    pub base_url: String,
    /// Project identifier or numeric id.
    pub project: String,
    /// Name of the work package type to create, matched case-insensitively.
    pub type_name: String,
    /// `keychain:<name>` reference. The key is looked up by the server's host
    /// (see [`crate::keychain`]); this value is kept so `project.toml`
    /// round-trips and follows the repo's "references only" rule.
    pub api_key_ref: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Raw {
    base_url: String,
    project: String,
    #[serde(default, alias = "type")]
    type_name: Option<String>,
    #[serde(default)]
    api_key_ref: Option<String>,
}

impl OpenProjectConfig {
    /// Settings with the defaults (`Bug`, default key reference), validated.
    pub fn new(base_url: &str, project: &str) -> Result<Self> {
        Self::build(base_url.to_string(), project.to_string(), None, None)
    }

    fn build(base_url: String, project: String, type_name: Option<String>, api_key_ref: Option<String>) -> Result<Self> {
        let base_url = normalize_base_url(&base_url)?;
        let project = project.trim().to_string();
        if project.is_empty() || project.len() > 100 || !project.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
            return Err(Error::Config(format!(
                "The OpenProject project {project:?} must be its identifier (letters, digits, '-' or '_', the short name in the project's address) or its numeric id."
            )));
        }
        let type_name = type_name.map_or_else(|| DEFAULT_TYPE.to_string(), |t| t.trim().to_string());
        if type_name.is_empty() || type_name.chars().count() > 255 {
            return Err(Error::Config("The OpenProject work package type must be 1-255 characters (default \"Bug\").".into()));
        }
        let api_key_ref = api_key_ref.map_or_else(|| DEFAULT_API_KEY_REF.to_string(), |r| r.trim().to_string());
        if !api_key_ref.strip_prefix("keychain:").is_some_and(|n| !n.trim().is_empty()) {
            return Err(Error::Config(format!(
                "api_key_ref must be a keychain reference like \"{DEFAULT_API_KEY_REF}\", never the key itself."
            )));
        }
        Ok(Self { base_url, project, type_name, api_key_ref })
    }

    /// Read the settings from a table (the value of `[integrations.openproject]`).
    pub fn from_table(table: &toml::Table) -> Result<Self> {
        let raw: Raw = table
            .clone()
            .try_into()
            .map_err(|e: toml::de::Error| Error::Config(format!("[integrations.openproject] in project.toml: {}", e.message())))?;
        Self::build(raw.base_url, raw.project, raw.type_name, raw.api_key_ref)
    }

    /// The OpenProject settings of a project: `Ok(None)` when it has none.
    pub fn from_project(project: &Project) -> Result<Option<Self>> {
        project.integrations.get(INTEGRATION_KEY).map(Self::from_table).transpose()
    }

    /// `host` or `host:port`, for messages and the keychain account.
    pub fn host(&self) -> String {
        host_of(&self.base_url).unwrap_or_else(|_| self.base_url.clone())
    }

    /// `<base>/api/v3<path>`; `path` starts with `/`.
    pub fn api_url(&self, path: &str) -> String {
        format!("{}/api/v3{}", self.base_url, path)
    }

    /// The page of a work package in the browser.
    pub fn work_package_url(&self, id: u64) -> String {
        format!("{}/work_packages/{id}", self.base_url)
    }
}

fn is_local_host(host: &str) -> bool {
    let h = host.to_ascii_lowercase();
    h == "localhost" || h.ends_with(".localhost") || h == "[::1]" || h.starts_with("127.") && h.split('.').count() == 4
}

/// Check and normalise an OpenProject address: `https://`, or `http://` only
/// for localhost; no credentials, query or fragment in it; a trailing slash
/// or `/api/v3` is dropped.
pub fn normalize_base_url(input: &str) -> Result<String> {
    let bad = |why: &str| Error::Config(format!("The OpenProject address {input:?} {why}."));
    let text = input.trim();
    if text.is_empty() {
        return Err(Error::Config("The OpenProject address is empty.".into()));
    }
    if text.contains('#') || text.contains('?') {
        return Err(bad("must be just the server's address, without ? or #"));
    }
    let uri: Uri = text.parse().map_err(|_| bad("is not a valid web address"))?;
    let scheme = uri.scheme_str().ok_or_else(|| bad("must start with https://"))?.to_ascii_lowercase();
    let authority = uri.authority().ok_or_else(|| bad("has no server name"))?;
    if authority.as_str().contains('@') {
        return Err(bad("must not contain a user name or password; the API key goes in the keychain"));
    }
    let host = authority.host();
    if host.is_empty() {
        return Err(bad("has no server name"));
    }
    match scheme.as_str() {
        "https" => {}
        "http" if is_local_host(host) => {}
        "http" => return Err(bad("must use https://; the API key would travel unencrypted (http:// is only allowed for localhost)")),
        _ => return Err(bad("must start with https://")),
    }
    let path = uri.path().trim_end_matches('/');
    let path = path.strip_suffix("/api/v3").unwrap_or(path);
    Ok(format!("{scheme}://{}{path}", authority.as_str().to_ascii_lowercase()))
}

/// `host[:port]` of a (valid) base URL.
pub(crate) fn host_of(base_url: &str) -> Result<String> {
    let base = normalize_base_url(base_url)?;
    let uri: Uri = base.parse().map_err(|_| Error::Config(format!("Not a valid address: {base_url:?}")))?;
    Ok(uri.authority().map(|a| a.as_str().to_string()).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(s: &str) -> toml::Table {
        s.parse().unwrap()
    }

    #[test]
    fn defaults_and_alias() {
        let c = OpenProjectConfig::from_table(&table("base_url = \"https://op.example.com/\"\nproject = \"qa\"")).unwrap();
        assert_eq!(c.base_url, "https://op.example.com");
        assert_eq!(c.type_name, "Bug");
        assert_eq!(c.api_key_ref, DEFAULT_API_KEY_REF);
        let c = OpenProjectConfig::from_table(&table("base_url = \"https://op.example.com\"\nproject = \"7\"\ntype = \"Defect\"")).unwrap();
        assert_eq!(c.type_name, "Defect");
        let c = OpenProjectConfig::from_table(&table("base_url = \"https://op.example.com\"\nproject = \"7\"\ntype_name = \"Fehler\"")).unwrap();
        assert_eq!(c.type_name, "Fehler");
    }

    #[test]
    fn unknown_and_missing_keys_are_errors() {
        assert!(OpenProjectConfig::from_table(&table("base_url = \"https://a.b\"")).is_err());
        assert!(OpenProjectConfig::from_table(&table("base_url = \"https://a.b\"\nproject = \"p\"\ncolour = 1")).is_err());
    }

    #[test]
    fn rejects_http_except_localhost() {
        let e = normalize_base_url("http://op.example.com").unwrap_err();
        assert!(e.to_string().contains("https"), "{e}");
        assert!(normalize_base_url("http://localhost:8080").is_ok());
        assert!(normalize_base_url("http://127.0.0.1:3000").is_ok());
        assert!(normalize_base_url("http://[::1]:3000").is_ok());
        assert!(normalize_base_url("http://127.0.0.1.evil.com").is_err());
        assert!(normalize_base_url("http://localhost.evil.com").is_err());
        assert!(normalize_base_url("ftp://op.example.com").is_err());
        assert!(normalize_base_url("op.example.com").is_err());
    }

    #[test]
    fn rejects_credentials_query_fragment() {
        assert!(normalize_base_url("https://user:pw@op.example.com").is_err());
        assert!(normalize_base_url("https://op.example.com/?a=1").is_err());
        assert!(normalize_base_url("https://op.example.com/#x").is_err());
    }

    #[test]
    fn normalises() {
        assert_eq!(normalize_base_url("  HTTPS://OP.Example.com:8443/  ").unwrap(), "https://op.example.com:8443");
        assert_eq!(normalize_base_url("https://op.example.com/openproject/api/v3/").unwrap(), "https://op.example.com/openproject");
    }

    #[test]
    fn rejects_bad_project_type_and_ref() {
        for p in ["", "a/b", "a b", "../x", "a?b"] {
            assert!(OpenProjectConfig::new("https://a.b", p).is_err(), "{p:?}");
        }
        let t = table("base_url = \"https://a.b\"\nproject = \"p\"\napi_key_ref = \"opapi-123\"");
        assert!(OpenProjectConfig::from_table(&t).is_err());
    }

    #[test]
    fn reads_from_a_project_and_keeps_secret_rules() {
        let text = "id = \"shop\"\n[integrations.openproject]\nbase_url = \"https://op.example.com\"\nproject = \"qa\"\napi_key_ref = \"keychain:quack/openproject\"\n";
        let (p, _) = Project::parse(text).unwrap();
        let c = OpenProjectConfig::from_project(&p).unwrap().unwrap();
        assert_eq!(c.project, "qa");
        let (none, _) = Project::parse("id = \"shop\"").unwrap();
        assert!(OpenProjectConfig::from_project(&none).unwrap().is_none());
        // quack-core refuses a literal key before we ever see it.
        let literal = "id = \"shop\"\n[integrations.openproject]\nbase_url = \"https://a.b\"\nproject = \"qa\"\napi_key = \"opapi-123\"\n";
        assert!(Project::parse(literal).is_err());
    }

    #[test]
    fn urls() {
        let c = OpenProjectConfig::new("https://op.example.com/sub/", "qa").unwrap();
        assert_eq!(c.api_url("/users/me"), "https://op.example.com/sub/api/v3/users/me");
        assert_eq!(c.work_package_url(42), "https://op.example.com/sub/work_packages/42");
        assert_eq!(c.host(), "op.example.com");
        let c = OpenProjectConfig::new("http://localhost:8080", "qa").unwrap();
        assert_eq!(c.host(), "localhost:8080");
    }
}
