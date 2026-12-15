//! The OpenProject API v3 client. Blocking: call it off the UI thread.
//!
//! Verified against the official API docs (https://www.openproject.org/docs/api/):
//! * auth: HTTP Basic, user `apikey`, the token as password
//! * `GET /api/v3/users/me`
//! * `GET /api/v3/projects/{id}` and `GET /api/v3/projects/{id}/types`
//! * `POST /api/v3/work_packages` (project and type as `_links`)
//! * `POST /api/v3/work_packages/{id}/attachments` (`multipart/form-data`,
//!   parts `metadata` as JSON with `fileName`, then `file`)
//! * `GET /api/v3/work_packages?filters=[...]` (filters `project`, `status`, `subject`)

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine;
use serde_json::{Value, json};
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

use crate::config::OpenProjectConfig;
use crate::draft::{BugDraft, subject_prefix};
use crate::error::{Error, Result};
use crate::keychain;

/// Time to wait for any one request.
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
/// Time to wait for an attachment upload (screenshots are bigger than JSON).
pub const UPLOAD_TIMEOUT: Duration = Duration::from_secs(60);
/// Largest attachment Quack will try (OpenProject's own default limit is far lower).
pub const ATTACHMENT_MAX_BYTES: u64 = 50 * 1024 * 1024;
/// How many matches the duplicate search reads.
const DUPLICATE_PAGE: &str = "100";

/// Who the API key belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CurrentUser {
    pub id: u64,
    pub name: String,
    pub login: String,
}

/// An OpenProject project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectInfo {
    pub id: u64,
    pub identifier: String,
    pub name: String,
    /// The API path of the project as the server writes it (`/api/v3/projects/12`).
    pub href: String,
}

/// A work package type (Bug, Task, ...).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkType {
    pub id: u64,
    pub name: String,
    pub href: String,
}

/// A bug that was just filed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreatedBug {
    pub id: u64,
    /// The work package's page in the browser.
    pub url: String,
    pub subject: String,
    /// Set when the bug exists but the attachment could not be uploaded
    /// (the message is ready to show). `None` when there was no attachment or it went up.
    pub attachment_error: Option<String>,
}

/// An open work package whose subject starts with the row's ID.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExistingBug {
    pub id: u64,
    /// What OpenProject shows as the number (`123`, or `PROJ-123` with semantic identifiers).
    pub display_id: String,
    pub subject: String,
    pub status: String,
    pub url: String,
}

pub struct Client {
    config: OpenProjectConfig,
    /// `Basic ...`; the key is in here, so this type never prints it.
    auth: String,
    agent: ureq::Agent,
    upload_timeout: Duration,
}

impl fmt::Debug for Client {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Client").field("config", &self.config).field("auth", &"<hidden>").finish()
    }
}

struct Reply {
    status: u16,
    location: Option<String>,
    body: String,
}

impl Client {
    /// A client with the key given by the caller.
    pub fn new(config: OpenProjectConfig, api_key: &str) -> Result<Self> {
        Self::with_timeout(config, api_key, REQUEST_TIMEOUT)
    }

    /// Like [`Client::new`] with a custom request timeout (uploads get four times as long).
    pub fn with_timeout(config: OpenProjectConfig, api_key: &str, timeout: Duration) -> Result<Self> {
        let key = api_key.trim();
        if key.is_empty() {
            return Err(Error::NoApiKey { host: config.host() });
        }
        // Re-check what the config promises, in case a caller built the struct by hand.
        let config = OpenProjectConfig::new(&config.base_url, &config.project).map(|c| OpenProjectConfig {
            type_name: config.type_name.clone(),
            api_key_ref: config.api_key_ref.clone(),
            ..c
        })?;
        // ring is deprecated upstream only for lacking post-quantum key exchange; fine for talking to OpenProject.
        #[allow(deprecated)]
        let provider = rustls::crypto::ring::default_provider();
        let tls = TlsConfig::builder()
            .provider(TlsProvider::Rustls)
            .root_certs(RootCerts::PlatformVerifier)
            .unversioned_rustls_crypto_provider(Arc::new(provider))
            .build();
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(timeout))
            .http_status_as_error(false)
            // Never follow a redirect with the key attached; say where it points instead.
            .max_redirects(0)
            .max_redirects_will_error(false)
            .user_agent(format!("Quack/{}", env!("CARGO_PKG_VERSION")))
            .tls_config(tls)
            .build()
            .into();
        let auth = format!("Basic {}", base64::engine::general_purpose::STANDARD.encode(format!("apikey:{key}")));
        Ok(Self { config, auth, agent, upload_timeout: timeout.saturating_mul(4) })
    }

    /// A client with the key from the OS keychain.
    pub fn from_keychain(config: OpenProjectConfig) -> Result<Self> {
        let key = keychain::get_api_key(&config.base_url)?.ok_or_else(|| Error::NoApiKey { host: config.host() })?;
        Self::new(config, &key)
    }

    pub fn config(&self) -> &OpenProjectConfig {
        &self.config
    }

    // ---- the API ----

    /// Ask who the key belongs to. A good "Test connection" button.
    pub fn test_connection(&self) -> Result<CurrentUser> {
        let v = self.get("/users/me", &[], || Error::NotOpenProject { url: self.config.api_url("/users/me") })?;
        let name = str_of(&v, "name");
        if name.is_empty() && v.get("id").is_none() {
            return Err(Error::NotOpenProject { url: self.config.api_url("/users/me") });
        }
        Ok(CurrentUser { id: v["id"].as_u64().unwrap_or(0), name, login: str_of(&v, "login") })
    }

    /// Look the configured project up by identifier or id.
    pub fn find_project(&self) -> Result<ProjectInfo> {
        let project = self.config.project.clone();
        let host = self.config.host();
        let v = self.get(&format!("/projects/{project}"), &[], || Error::ProjectNotFound { project: project.clone(), host })?;
        let id = v["id"].as_u64().ok_or_else(|| Error::NotOpenProject { url: self.config.api_url("/projects") })?;
        Ok(ProjectInfo {
            id,
            identifier: str_of(&v, "identifier"),
            name: str_of(&v, "name"),
            href: href_of(&v).unwrap_or_else(|| format!("/api/v3/projects/{id}")),
        })
    }

    /// The work package types a project offers.
    pub fn project_types(&self, project: &ProjectInfo) -> Result<Vec<WorkType>> {
        let (p, host) = (self.config.project.clone(), self.config.host());
        let v = self.get(&format!("/projects/{}/types", project.id), &[], || Error::ProjectNotFound { project: p, host })?;
        let elements = v["_embedded"]["elements"].as_array().ok_or_else(|| Error::NotOpenProject { url: self.config.api_url("/projects") })?;
        Ok(elements
            .iter()
            .filter_map(|t| {
                let id = t["id"].as_u64()?;
                Some(WorkType { id, name: str_of(t, "name"), href: href_of(t).unwrap_or_else(|| format!("/api/v3/types/{id}")) })
            })
            .collect())
    }

    /// The configured type (default "Bug"), matched case-insensitively among
    /// the types the project offers.
    pub fn find_type(&self, project: &ProjectInfo) -> Result<WorkType> {
        let want = self.config.type_name.trim().to_lowercase();
        let types = self.project_types(project)?;
        match types.iter().find(|t| t.name.trim().to_lowercase() == want) {
            Some(t) => Ok(t.clone()),
            None => Err(Error::TypeNotFound {
                type_name: self.config.type_name.clone(),
                project: if project.name.is_empty() { self.config.project.clone() } else { project.name.clone() },
                available: types.into_iter().map(|t| t.name).collect(),
            }),
        }
    }

    /// File a bug for a failed row, then upload its screenshot if there is one.
    /// If only the upload fails, the bug is still returned, with
    /// [`CreatedBug::attachment_error`] set.
    pub fn create_bug(&self, draft: &BugDraft) -> Result<CreatedBug> {
        draft.validate()?;
        // Read the attachment first: a missing screenshot should not leave half a bug behind.
        let attachment = draft.attachment.as_deref().filter(|p| !p.trim().is_empty()).map(read_attachment).transpose()?;
        let project = self.find_project()?;
        let kind = self.find_type(&project)?;
        let subject = draft.subject();
        let body = json!({
            "subject": subject,
            "description": { "format": "markdown", "raw": draft.description() },
            "_links": {
                "project": { "href": project.href },
                "type": { "href": kind.href },
            },
        });
        let v = self.post_json("/work_packages", &body)?;
        let id = v["id"].as_u64().ok_or_else(|| Error::NotOpenProject { url: self.config.api_url("/work_packages") })?;
        let attachment_error = attachment.and_then(|(name, bytes)| self.upload(id, &name, &bytes).err().map(|e| e.to_string()));
        Ok(CreatedBug { id, url: self.config.work_package_url(id), subject, attachment_error })
    }

    /// Upload a file to an existing work package.
    pub fn upload_attachment(&self, work_package_id: u64, path: &str) -> Result<()> {
        let (name, bytes) = read_attachment(path)?;
        self.upload(work_package_id, &name, &bytes)
    }

    /// Open work packages in the configured project whose subject starts with
    /// `"<row_id>:"`, so the UI can offer "already filed as #123".
    pub fn find_open_duplicates(&self, row_id: &str) -> Result<Vec<ExistingBug>> {
        let prefix = subject_prefix(row_id);
        if prefix == ":" {
            return Ok(Vec::new());
        }
        let project = self.find_project()?;
        let filters = json!([
            { "status": { "operator": "o", "values": null } },
            { "project": { "operator": "=", "values": [project.id.to_string()] } },
            { "subject": { "operator": "~", "values": [prefix.clone()] } },
        ])
        .to_string();
        let host = self.config.host();
        let v = self.get(
            "/work_packages",
            &[("filters", &filters), ("pageSize", DUPLICATE_PAGE), ("sortBy", "[[\"id\",\"asc\"]]")],
            || Error::NotOpenProject { url: format!("{host}/api/v3/work_packages") },
        )?;
        let elements = v["_embedded"]["elements"].as_array().ok_or_else(|| Error::NotOpenProject { url: self.config.api_url("/work_packages") })?;
        // "contains" matched on the server; keep only the ones that start with the row id.
        Ok(elements
            .iter()
            .filter_map(|w| {
                let subject = str_of(w, "subject");
                if !subject.trim_start().starts_with(&prefix) {
                    return None;
                }
                let id = w["id"].as_u64()?;
                let display = w["displayId"].as_str().map_or_else(|| id.to_string(), String::from);
                let status = w["_links"]["status"]["title"].as_str().unwrap_or_default().to_string();
                Some(ExistingBug { id, display_id: display, subject, status, url: self.config.work_package_url(id) })
            })
            .collect())
    }

    // ---- plumbing ----

    fn upload(&self, id: u64, name: &str, bytes: &[u8]) -> Result<()> {
        let boundary = boundary();
        let body = multipart(&boundary, name, bytes);
        let url = self.config.api_url(&format!("/work_packages/{id}/attachments"));
        let sent = self
            .agent
            .post(&url)
            .config()
            .timeout_global(Some(self.upload_timeout))
            .build()
            .header("Authorization", &self.auth)
            .header("Accept", "application/hal+json, application/json")
            .header("Content-Type", format!("multipart/form-data; boundary={boundary}"))
            .send(&body[..]);
        let reply = self.reply(sent)?;
        self.check(reply, || Error::Attachment("OpenProject could not find the bug to attach the file to.".into())).map(|_| ())
    }

    fn get(&self, path: &str, query: &[(&str, &str)], not_found: impl FnOnce() -> Error) -> Result<Value> {
        let mut req = self
            .agent
            .get(self.config.api_url(path))
            .header("Authorization", &self.auth)
            .header("Accept", "application/hal+json, application/json");
        for (k, v) in query {
            req = req.query(*k, *v);
        }
        let reply = self.reply(req.call())?;
        self.check(reply, not_found)
    }

    fn post_json(&self, path: &str, body: &Value) -> Result<Value> {
        let url = self.config.api_url(path);
        let sent = self
            .agent
            .post(&url)
            .header("Authorization", &self.auth)
            .header("Accept", "application/hal+json, application/json")
            .header("Content-Type", "application/json")
            .send(body.to_string().as_bytes());
        let reply = self.reply(sent)?;
        self.check(reply, || Error::NotOpenProject { url })
    }

    fn reply(&self, sent: std::result::Result<ureq::http::Response<ureq::Body>, ureq::Error>) -> Result<Reply> {
        let mut resp = sent.map_err(|e| self.network_error(e))?;
        let status = resp.status().as_u16();
        let location = resp.headers().get("location").and_then(|l| l.to_str().ok()).map(String::from);
        let body = resp.body_mut().read_to_string().map_err(|e| self.network_error(e))?;
        Ok(Reply { status, location, body })
    }

    /// 2xx with a JSON body is the value; everything else becomes a clear error.
    fn check(&self, r: Reply, not_found: impl FnOnce() -> Error) -> Result<Value> {
        let host = self.config.host();
        let message = api_message(&r.body);
        match r.status {
            200..=299 => serde_json::from_str(&r.body).map_err(|_| Error::NotOpenProject { url: self.config.base_url.clone() }),
            300..=399 => Err(Error::Redirected { host, location: r.location.unwrap_or_else(|| "another address".into()) }),
            401 => Err(Error::Unauthorized { host }),
            403 => Err(Error::Forbidden { message: message.unwrap_or_default() }),
            // A 404 that is not OpenProject's own JSON error means the address is wrong.
            404 if message.is_some() => Err(not_found()),
            404 => Err(Error::NotOpenProject { url: self.config.base_url.clone() }),
            400 | 422 => Err(Error::Validation(message.unwrap_or_else(|| format!("HTTP {}", r.status)))),
            429 => Err(Error::RateLimited),
            500..=599 => Err(Error::Server { status: r.status, message: message.unwrap_or_default() }),
            s => Err(Error::Unexpected { status: s, message: message.unwrap_or_default() }),
        }
    }

    fn network_error(&self, e: ureq::Error) -> Error {
        let host = self.config.host();
        match e {
            ureq::Error::Timeout(_) => Error::Timeout { host },
            ureq::Error::HostNotFound => Error::Offline { host, detail: "no such server".into() },
            ureq::Error::ConnectionFailed => Error::Offline { host, detail: "connection refused".into() },
            ureq::Error::Tls(m) => Error::Tls { host, detail: m.to_string() },
            ureq::Error::Rustls(e) => Error::Tls { host, detail: e.to_string() },
            ureq::Error::Io(io) => {
                if io.get_ref().is_some_and(|inner| inner.is::<rustls::Error>()) {
                    Error::Tls { host, detail: io.to_string() }
                } else if matches!(io.kind(), std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock) {
                    Error::Timeout { host }
                } else {
                    Error::Offline { host, detail: io.to_string() }
                }
            }
            ureq::Error::BodyExceedsLimit(_) => Error::NotOpenProject { url: self.config.base_url.clone() },
            other => Error::Offline { host, detail: other.to_string() },
        }
    }
}

/// Look for the API's own message: `message`, plus every `_embedded.errors[].message`.
fn api_message(body: &str) -> Option<String> {
    let v: Value = serde_json::from_str(body).ok()?;
    if v["_type"].as_str() != Some("Error") && v.get("message").is_none() {
        return None;
    }
    let mut parts: Vec<String> = Vec::new();
    let mut push = |m: &str| {
        let m = m.trim();
        if !m.is_empty() && !parts.iter().any(|p| p == m) {
            parts.push(m.to_string());
        }
    };
    if let Some(m) = v["message"].as_str() {
        push(m);
    }
    for e in v["_embedded"]["errors"].as_array().into_iter().flatten() {
        if let Some(m) = e["message"].as_str() {
            push(m);
        }
    }
    Some(parts.join(" "))
}

fn str_of(v: &Value, key: &str) -> String {
    v[key].as_str().unwrap_or_default().to_string()
}

fn href_of(v: &Value) -> Option<String> {
    v["_links"]["self"]["href"].as_str().map(String::from)
}

fn read_attachment(path: &str) -> Result<(String, Vec<u8>)> {
    let p = std::path::Path::new(path.trim());
    let meta = std::fs::metadata(p).map_err(|e| Error::Attachment(format!("I could not open the attachment {}: {e}", p.display())))?;
    if !meta.is_file() {
        return Err(Error::Attachment(format!("The attachment {} is not a file.", p.display())));
    }
    if meta.len() > ATTACHMENT_MAX_BYTES {
        return Err(Error::Attachment(format!("The attachment {} is too big ({} MB; the limit is {} MB).", p.display(), meta.len() / 1_048_576, ATTACHMENT_MAX_BYTES / 1_048_576)));
    }
    let bytes = std::fs::read(p).map_err(|e| Error::Attachment(format!("I could not read the attachment {}: {e}", p.display())))?;
    let name = p.file_name().map_or_else(|| "attachment".to_string(), |n| n.to_string_lossy().into_owned());
    Ok((name, bytes))
}

fn content_type(name: &str) -> &'static str {
    match name.rsplit('.').next().map(str::to_ascii_lowercase).as_deref() {
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("bmp") => "image/bmp",
        Some("mp4") => "video/mp4",
        Some("webm") => "video/webm",
        Some("txt" | "log") => "text/plain",
        Some("json") => "application/json",
        Some("pdf") => "application/pdf",
        _ => "application/octet-stream",
    }
}

/// A boundary string that will not appear in the file (128 bits from the clock, process and a counter).
fn boundary() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let mix = |x: u64| {
        let mut x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
        x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        x ^ (x >> 31)
    };
    format!("quack{:016x}{:016x}", mix(nanos ^ n), mix(u64::from(std::process::id()) ^ n.rotate_left(32)))
}

fn multipart(boundary: &str, file_name: &str, bytes: &[u8]) -> Vec<u8> {
    let meta = json!({ "fileName": file_name }).to_string();
    // Header values cannot hold quotes or line breaks; the real name travels in the JSON part.
    let safe: String = file_name.chars().map(|c| if c == '"' || c.is_control() { '_' } else { c }).collect();
    let mut out = Vec::with_capacity(bytes.len() + 512);
    out.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"metadata\"\r\nContent-Type: application/json\r\n\r\n{meta}\r\n").as_bytes());
    out.extend_from_slice(
        format!("--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{safe}\"\r\nContent-Type: {}\r\n\r\n", content_type(file_name)).as_bytes(),
    );
    out.extend_from_slice(bytes);
    out.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_message_reads_single_and_multiple_errors() {
        let one = r#"{"_type":"Error","errorIdentifier":"x","message":"Subject can't be blank."}"#;
        assert_eq!(api_message(one).as_deref(), Some("Subject can't be blank."));
        let many = r#"{"_type":"Error","message":"Multiple field constraints have been violated.","_embedded":{"errors":[{"message":"Type can't be blank."},{"message":"Subject can't be blank."}]}}"#;
        assert_eq!(api_message(many).unwrap(), "Multiple field constraints have been violated. Type can't be blank. Subject can't be blank.");
        assert_eq!(api_message("<html>login</html>"), None);
    }

    #[test]
    fn multipart_has_metadata_then_file() {
        let b = multipart("BND", "shot \"1\".png", b"\x89PNG");
        let s = String::from_utf8_lossy(&b);
        assert!(s.starts_with("--BND\r\nContent-Disposition: form-data; name=\"metadata\""));
        assert!(s.contains("{\"fileName\":\"shot \\\"1\\\".png\"}"));
        assert!(s.contains("name=\"file\"; filename=\"shot _1_.png\"\r\nContent-Type: image/png"));
        assert!(s.ends_with("\r\n--BND--\r\n"));
    }

    #[test]
    fn boundaries_differ() {
        assert_ne!(boundary(), boundary());
    }
}
