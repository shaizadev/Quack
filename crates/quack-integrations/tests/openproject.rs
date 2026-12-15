mod common;

use std::time::{Duration, Instant};

use common::*;
use quack_integrations::{BugDraft, Client, Error, ErrorKind, OpenProjectConfig};
use serde_json::json;

fn client(mock: &Mock) -> Client {
    client_for(mock, "qa", "Bug")
}

fn client_for(mock: &Mock, project: &str, type_name: &str) -> Client {
    let mut config = OpenProjectConfig::new(&mock.base_url, project).unwrap();
    config.type_name = type_name.into();
    Client::with_timeout(config, KEY, Duration::from_secs(5)).unwrap()
}

fn draft() -> BugDraft {
    BugDraft {
        row_id: "TC-12".into(),
        scenario: "Pay with an expired card".into(),
        steps: "1. Add item\n2. Pay".into(),
        expected: "A clear error".into(),
        actual: "Spinner forever".into(),
        result: "Fail".into(),
        environment: "staging".into(),
        build: "a1b2c3d".into(),
        run_id: "run-1".into(),
        tester: "sam".into(),
        sheet: "checkout.xlsx".into(),
        tab: "Payments".into(),
        attachment: None,
    }
}

#[test]
fn test_connection_returns_the_name_and_sends_basic_auth_and_user_agent() {
    let mock = Mock::start(happy);
    let user = client(&mock).test_connection().unwrap();
    assert_eq!((user.id, user.name.as_str(), user.login.as_str()), (5, "Sam Tester", "sam"));
    let reqs = mock.recorded();
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0].path(), "/api/v3/users/me");
    assert_eq!(reqs[0].header("authorization"), Some(basic_for(KEY).as_str()));
    assert_eq!(reqs[0].header("user-agent"), Some(concat!("Quack/", env!("CARGO_PKG_VERSION"))));
}

#[test]
fn wrong_key_is_a_401_in_plain_words_and_never_shows_the_key() {
    let mock = Mock::start(|_| Reply::error(401, "You need to be authenticated to access this resource."));
    let e = client(&mock).test_connection().unwrap_err();
    assert!(matches!(e, Error::Unauthorized { .. }), "{e:?}");
    assert_eq!(e.kind(), ErrorKind::Auth);
    let text = e.to_string();
    assert!(text.contains("did not accept the API key") && text.contains("Access tokens"), "{text}");
    assert!(!text.contains(KEY) && !format!("{e:?}").contains(KEY));
}

#[test]
fn no_permission_is_a_403() {
    let mock = Mock::start(|r| match r.method.as_str() {
        "POST" => Reply::error(403, "You are not allowed to add work packages to this project."),
        _ => happy(r),
    });
    let e = client(&mock).create_bug(&draft()).unwrap_err();
    assert!(matches!(e, Error::Forbidden { .. }), "{e:?}");
    assert_eq!(e.kind(), ErrorKind::Permission);
    assert!(e.to_string().contains("not allowed to add work packages"), "{e}");
}

#[test]
fn validation_errors_carry_the_apis_message() {
    let mock = Mock::start(|r| match r.method.as_str() {
        "POST" => Reply::json(
            422,
            json!({ "_type": "Error", "errorIdentifier": "urn:openproject-org:api:v3:errors:MultipleErrors",
                    "message": "Multiple field constraints have been violated.",
                    "_embedded": { "errors": [ { "_type": "Error", "message": "Priority can't be blank." } ] } }),
        ),
        _ => happy(r),
    });
    let e = client(&mock).create_bug(&draft()).unwrap_err();
    assert!(matches!(e, Error::Validation(_)), "{e:?}");
    assert_eq!(e.kind(), ErrorKind::Validation);
    let text = e.to_string();
    assert!(text.contains("Multiple field constraints") && text.contains("Priority can't be blank."), "{text}");
}

#[test]
fn a_slow_server_times_out() {
    let mock = Mock::start(|_| Reply::json(200, json!({ "id": 1, "name": "x" })).after(Duration::from_millis(1500)));
    let c = Client::with_timeout(OpenProjectConfig::new(&mock.base_url, "qa").unwrap(), KEY, Duration::from_millis(250)).unwrap();
    let start = Instant::now();
    let e = c.test_connection().unwrap_err();
    assert!(matches!(e, Error::Timeout { .. }), "{e:?}");
    assert_eq!(e.kind(), ErrorKind::Network);
    assert!(start.elapsed() < Duration::from_millis(1400), "gave up at the timeout, not when the server answered");
    assert!(e.to_string().contains("did not answer in time"));
}

#[test]
fn a_closed_port_is_offline() {
    let port = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let config = OpenProjectConfig::new(&format!("http://127.0.0.1:{port}"), "qa").unwrap();
    let e = Client::with_timeout(config, KEY, Duration::from_secs(2)).unwrap().test_connection().unwrap_err();
    assert!(matches!(e, Error::Offline { .. }), "{e:?}");
    assert!(e.to_string().contains("could not reach OpenProject"), "{e}");
}

#[test]
fn something_that_is_not_openproject_is_named_as_such() {
    let mock = Mock::start(|_| Reply::text(200, "<html>Sign in</html>"));
    let e = client(&mock).test_connection().unwrap_err();
    assert!(matches!(e, Error::NotOpenProject { .. }), "{e:?}");
    let mock = Mock::start(|_| Reply::text(404, "<html>Not found</html>"));
    let e = client(&mock).find_project().unwrap_err();
    assert!(matches!(e, Error::NotOpenProject { .. }), "{e:?}");
}

#[test]
fn a_redirect_is_not_followed_with_the_key() {
    let mock = Mock::start(|_| Reply::text(302, ""));
    let e = client(&mock).test_connection().unwrap_err();
    assert!(matches!(e, Error::Redirected { .. }), "{e:?}");
    assert_eq!(mock.recorded().len(), 1);
}

#[test]
fn project_lookup_by_identifier_and_not_found() {
    let mock = Mock::start(happy);
    let p = client(&mock).find_project().unwrap();
    assert_eq!((p.id, p.identifier.as_str(), p.name.as_str(), p.href.as_str()), (12, "qa", "QA Regression", "/api/v3/projects/12"));
    let e = client_for(&mock, "nope", "Bug").find_project().unwrap_err();
    assert!(matches!(e, Error::ProjectNotFound { .. }), "{e:?}");
    assert_eq!(e.kind(), ErrorKind::NotFound);
    assert!(e.to_string().contains("\"nope\"") && e.to_string().contains("identifier"), "{e}");
}

#[test]
fn type_lookup_ignores_case_and_lists_the_choices_when_missing() {
    let mock = Mock::start(happy);
    let c = client_for(&mock, "qa", "bUg");
    let t = c.find_type(&c.find_project().unwrap()).unwrap();
    assert_eq!((t.id, t.name.as_str()), (7, "Bug"));
    let c = client_for(&mock, "qa", "Defect");
    let e = c.find_type(&c.find_project().unwrap()).unwrap_err();
    match &e {
        Error::TypeNotFound { available, .. } => assert_eq!(available, &["Task", "Bug"]),
        other => panic!("{other:?}"),
    }
    assert!(e.to_string().contains("\"Defect\"") && e.to_string().contains("Task, Bug"), "{e}");
}

#[test]
fn create_bug_posts_subject_markdown_description_project_and_type() {
    let mock = Mock::start(happy);
    let bug = client(&mock).create_bug(&draft()).unwrap();
    assert_eq!(bug.id, 77);
    assert_eq!(bug.url, format!("{}/work_packages/77", mock.base_url));
    assert_eq!(bug.subject, "TC-12: Pay with an expired card");
    assert_eq!(bug.attachment_error, None);

    let reqs = mock.recorded();
    let post = reqs.iter().find(|r| r.method == "POST").unwrap();
    assert_eq!(post.path(), "/api/v3/work_packages");
    assert!(post.header("content-type").unwrap().starts_with("application/json"));
    let body = post.json();
    assert_eq!(body["subject"], "TC-12: Pay with an expired card");
    assert_eq!(body["description"]["format"], "markdown");
    let raw = body["description"]["raw"].as_str().unwrap();
    for part in ["## Steps", "## Expected", "A clear error", "## Actual", "Spinner forever", "## Result", "Fail", "staging", "a1b2c3d", "run-1", "sam", "checkout.xlsx, tab Payments"] {
        assert!(raw.contains(part), "missing {part:?} in {raw}");
    }
    assert_eq!(body["_links"]["project"]["href"], "/api/v3/projects/12");
    assert_eq!(body["_links"]["type"]["href"], "/api/v3/types/7");
    // Every request carried the key; none of them put it in the URL.
    for r in &reqs {
        assert_eq!(r.header("authorization"), Some(basic_for(KEY).as_str()));
        assert!(!r.url.contains(KEY));
    }
}

#[test]
fn a_long_scenario_is_cut_to_the_subject_limit() {
    let mock = Mock::start(happy);
    let mut d = draft();
    d.scenario = "long ".repeat(200);
    let bug = client(&mock).create_bug(&d).unwrap();
    assert_eq!(bug.subject.chars().count(), 255);
    let post = mock.recorded().into_iter().find(|r| r.method == "POST").unwrap();
    assert_eq!(post.json()["subject"].as_str().unwrap().chars().count(), 255);
}

#[test]
fn attachment_is_uploaded_after_the_bug_exists() {
    let dir = tempfile::tempdir().unwrap();
    let shot = dir.path().join("shot.png");
    let png = b"\x89PNG\r\n\x1a\nFAKEPIXELS";
    std::fs::write(&shot, png).unwrap();
    let mock = Mock::start(happy);
    let mut d = draft();
    d.attachment = Some(shot.to_string_lossy().into_owned());
    let bug = client(&mock).create_bug(&d).unwrap();
    assert_eq!(bug.id, 77);
    assert_eq!(bug.attachment_error, None);

    let reqs = mock.recorded();
    let posts: Vec<_> = reqs.iter().filter(|r| r.method == "POST").collect();
    assert_eq!(posts.len(), 2);
    assert_eq!(posts[0].path(), "/api/v3/work_packages");
    let up = posts[1];
    assert_eq!(up.path(), "/api/v3/work_packages/77/attachments");
    let ct = up.header("content-type").unwrap();
    let boundary = ct.strip_prefix("multipart/form-data; boundary=").expect(ct);
    let body = &up.body;
    let text = String::from_utf8_lossy(body);
    assert!(text.starts_with(&format!("--{boundary}\r\nContent-Disposition: form-data; name=\"metadata\"")));
    assert!(text.contains("{\"fileName\":\"shot.png\"}"));
    assert!(text.contains("name=\"file\"; filename=\"shot.png\"\r\nContent-Type: image/png\r\n\r\n"));
    assert!(body.windows(png.len()).any(|w| w == png), "raw file bytes are in the body");
    assert!(text.ends_with(&format!("\r\n--{boundary}--\r\n")));
    assert_eq!(up.header("authorization"), Some(basic_for(KEY).as_str()));
}

#[test]
fn a_failed_upload_keeps_the_bug_and_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let shot = dir.path().join("big.png");
    std::fs::write(&shot, b"x").unwrap();
    let mock = Mock::start(|r| {
        if r.path().ends_with("/attachments") { Reply::error(422, "File is too large (maximum size is 5242880 Bytes).") } else { happy(r) }
    });
    let mut d = draft();
    d.attachment = Some(shot.to_string_lossy().into_owned());
    let bug = client(&mock).create_bug(&d).unwrap();
    assert_eq!(bug.id, 77);
    let why = bug.attachment_error.expect("upload failure is reported");
    assert!(why.contains("File is too large"), "{why}");
}

#[test]
fn a_missing_attachment_file_fails_before_anything_is_filed() {
    let mock = Mock::start(happy);
    let mut d = draft();
    d.attachment = Some("/definitely/not/here.png".into());
    let e = client(&mock).create_bug(&d).unwrap_err();
    assert!(matches!(e, Error::Attachment(_)), "{e:?}");
    assert_eq!(e.kind(), ErrorKind::File);
    assert!(mock.recorded().is_empty(), "no request was made");
}

#[test]
fn a_draft_without_a_row_id_is_refused_locally() {
    let mock = Mock::start(happy);
    let e = client(&mock).create_bug(&BugDraft::default()).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::Config);
    assert!(mock.recorded().is_empty());
}

#[test]
fn duplicate_search_filters_by_project_status_and_subject_and_keeps_only_prefix_matches() {
    let mock = Mock::start(|r| {
        if r.path() == "/api/v3/work_packages" && r.method == "GET" {
            Reply::json(
                200,
                json!({ "_type": "WorkPackages", "total": 3, "_embedded": { "elements": [
                    { "id": 101, "subject": "TC-12: Pay with an expired card", "_links": { "status": { "title": "In progress" } } },
                    { "id": 102, "displayId": "QA-102", "subject": "TC-12: Another symptom", "_links": { "status": { "title": "New" } } },
                    { "id": 103, "subject": "Re-test TC-12: not ours", "_links": { "status": { "title": "New" } } },
                ] } }),
            )
        } else {
            happy(r)
        }
    });
    let found = client(&mock).find_open_duplicates("TC-12").unwrap();
    assert_eq!(found.iter().map(|b| b.id).collect::<Vec<_>>(), [101, 102]);
    assert_eq!(found[0].display_id, "101");
    assert_eq!(found[1].display_id, "QA-102");
    assert_eq!(found[0].status, "In progress");
    assert_eq!(found[0].url, format!("{}/work_packages/101", mock.base_url));

    let req = mock.recorded().into_iter().find(|r| r.path() == "/api/v3/work_packages").unwrap();
    let filters: serde_json::Value = serde_json::from_str(&req.query("filters").expect("filters param")).unwrap();
    let f = filters.as_array().unwrap();
    assert!(f.iter().any(|x| x["status"]["operator"] == "o"), "open only: {filters}");
    assert!(f.iter().any(|x| x["project"]["operator"] == "=" && x["project"]["values"] == json!(["12"])), "{filters}");
    assert!(f.iter().any(|x| x["subject"]["operator"] == "~" && x["subject"]["values"] == json!(["TC-12:"])), "{filters}");
}

#[test]
fn duplicate_search_with_no_matches_and_blank_id() {
    let mock = Mock::start(happy);
    assert!(client(&mock).find_open_duplicates("TC-12").unwrap().is_empty());
    let before = mock.recorded().len();
    assert!(client(&mock).find_open_duplicates("  ").unwrap().is_empty());
    assert_eq!(mock.recorded().len(), before, "a blank id asks nothing");
}

#[test]
fn server_errors_and_rate_limits_are_named() {
    let mock = Mock::start(|_| Reply::error(500, "boom"));
    let e = client(&mock).test_connection().unwrap_err();
    assert!(matches!(e, Error::Server { status: 500, .. }), "{e:?}");
    let mock = Mock::start(|_| Reply::text(429, ""));
    assert!(matches!(client(&mock).test_connection().unwrap_err(), Error::RateLimited));
}

#[test]
fn debug_output_never_contains_the_key() {
    let mock = Mock::start(happy);
    let c = client(&mock);
    assert!(!format!("{c:?}").contains(KEY));
    assert!(!format!("{c:?}").contains(&basic_for(KEY)[6..]));
}

#[test]
fn http_to_a_real_host_is_refused_before_any_request() {
    let e = OpenProjectConfig::new("http://openproject.example.com", "qa").unwrap_err();
    assert_eq!(e.kind(), ErrorKind::Config);
    assert!(e.to_string().contains("https"), "{e}");
}

#[test]
fn an_empty_key_is_refused() {
    let config = OpenProjectConfig::new("https://op.example.com", "qa").unwrap();
    assert!(matches!(Client::new(config, "  ").unwrap_err(), Error::NoApiKey { .. }));
}

#[test]
fn urls_are_built_under_the_base_path() {
    let mock = Mock::start(|r| {
        if r.path() == "/openproject/api/v3/users/me" { Reply::json(200, json!({ "id": 1, "name": "Pat" })) } else { Reply::error(404, "nope") }
    });
    let config = OpenProjectConfig::new(&format!("{}/openproject/", mock.base_url), "qa").unwrap();
    let c = Client::with_timeout(config, KEY, Duration::from_secs(5)).unwrap();
    assert_eq!(c.test_connection().unwrap().name, "Pat");
}
