//! A tiny local OpenProject stand-in: records every request, answers from a closure.
#![allow(dead_code)]
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine;

#[derive(Debug, Clone)]
pub struct Recorded {
    pub method: String,
    /// Path and query, as sent.
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Recorded {
    pub fn path(&self) -> &str {
        self.url.split('?').next().unwrap_or("")
    }
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
    pub fn query(&self, name: &str) -> Option<String> {
        let q = self.url.split_once('?')?.1;
        q.split('&').find_map(|kv| {
            let (k, v) = kv.split_once('=')?;
            (k == name).then(|| percent_decode(v))
        })
    }
    pub fn json(&self) -> serde_json::Value {
        serde_json::from_slice(&self.body).expect("request body is JSON")
    }
}

pub struct Reply {
    pub status: u16,
    pub body: String,
    pub delay: Duration,
}

impl Reply {
    pub fn json(status: u16, body: serde_json::Value) -> Self {
        Reply { status, body: body.to_string(), delay: Duration::ZERO }
    }
    pub fn error(status: u16, message: &str) -> Self {
        Self::json(status, serde_json::json!({ "_type": "Error", "errorIdentifier": "urn:openproject-org:api:v3:errors:Test", "message": message }))
    }
    pub fn text(status: u16, body: &str) -> Self {
        Reply { status, body: body.into(), delay: Duration::ZERO }
    }
    pub fn after(mut self, d: Duration) -> Self {
        self.delay = d;
        self
    }
}

pub struct Mock {
    pub base_url: String,
    pub requests: Arc<Mutex<Vec<Recorded>>>,
    server: Arc<tiny_http::Server>,
}

impl Mock {
    pub fn start(handler: impl Fn(&Recorded) -> Reply + Send + Sync + 'static) -> Mock {
        let server = Arc::new(tiny_http::Server::http("127.0.0.1:0").expect("bind"));
        let port = server.server_addr().to_ip().expect("ip").port();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let handler = Arc::new(handler);
        let (s, r) = (server.clone(), requests.clone());
        std::thread::spawn(move || {
            for mut req in s.incoming_requests() {
                let (handler, r) = (handler.clone(), r.clone());
                std::thread::spawn(move || {
                    let mut body = Vec::new();
                    let _ = req.as_reader().read_to_end(&mut body);
                    let rec = Recorded {
                        method: req.method().to_string(),
                        url: req.url().to_string(),
                        headers: req.headers().iter().map(|h| (h.field.to_string(), h.value.to_string())).collect(),
                        body,
                    };
                    r.lock().unwrap().push(rec.clone());
                    let reply = handler(&rec);
                    std::thread::sleep(reply.delay);
                    let header = tiny_http::Header::from_bytes("Content-Type", "application/hal+json; charset=utf-8").unwrap();
                    let _ = req.respond(tiny_http::Response::from_string(reply.body).with_status_code(reply.status).with_header(header));
                });
            }
        });
        Mock { base_url: format!("http://127.0.0.1:{port}"), requests, server }
    }

    pub fn recorded(&self) -> Vec<Recorded> {
        self.requests.lock().unwrap().clone()
    }
}

impl Drop for Mock {
    fn drop(&mut self) {
        self.server.unblock();
    }
}

pub const KEY: &str = "opapi-test-key-1234567890";

pub fn basic_for(key: &str) -> String {
    format!("Basic {}", base64::engine::general_purpose::STANDARD.encode(format!("apikey:{key}")))
}

pub fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' if i + 2 < b.len() => {
                out.push(u8::from_str_radix(&s[i + 1..i + 3], 16).unwrap());
                i += 3;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8(out).unwrap()
}

/// A server that behaves like a small OpenProject: project `qa` (id 12) with types Task, Bug.
pub fn happy(rec: &Recorded) -> Reply {
    use serde_json::json;
    match (rec.method.as_str(), rec.path()) {
        ("GET", "/api/v3/users/me") => Reply::json(200, json!({ "_type": "User", "id": 5, "name": "Sam Tester", "login": "sam" })),
        ("GET", "/api/v3/projects/qa") | ("GET", "/api/v3/projects/12") => Reply::json(
            200,
            json!({ "_type": "Project", "id": 12, "identifier": "qa", "name": "QA Regression", "_links": { "self": { "href": "/api/v3/projects/12" } } }),
        ),
        ("GET", "/api/v3/projects/12/types") => Reply::json(
            200,
            json!({ "_type": "Collection", "total": 2, "_embedded": { "elements": [
                { "_type": "Type", "id": 1, "name": "Task", "_links": { "self": { "href": "/api/v3/types/1" } } },
                { "_type": "Type", "id": 7, "name": "Bug", "_links": { "self": { "href": "/api/v3/types/7" } } },
            ] } }),
        ),
        ("POST", "/api/v3/work_packages") => Reply::json(201, json!({ "_type": "WorkPackage", "id": 77, "subject": "x" })),
        ("POST", "/api/v3/work_packages/77/attachments") => Reply::json(201, json!({ "_type": "Attachment", "id": 3, "fileName": "shot.png" })),
        ("GET", "/api/v3/work_packages") => Reply::json(200, json!({ "_type": "WorkPackages", "total": 0, "_embedded": { "elements": [] } })),
        _ => Reply::error(404, "The requested resource could not be found."),
    }
}
