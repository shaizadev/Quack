//! Projects (`.quack/project.toml`) and runs (per-project session logs in
//! the app data folder). See docs/product/projects.md.

use std::path::Path;

use quack_core::*;
use tempfile::TempDir;

/// The example from docs/product/projects.md, verbatim.
const SPEC: &str = r#"
id = "pond-supply-web"
name = "Pond Supply web"

[[suite]]
id = "checkout"
name = "Checkout regression"
sheet = "qa/checkout_regression.xlsx"
worksheet = "Regression"          # optional, first sheet if missing
id_column = "ID"                   # required for automation links
result_column = "Result"
write_back = "results-column"      # results-column | results-file | none
columns."Browser" = { kind = "enum", options = ["Chrome", "Firefox", "Safari"] }
columns."Steps"   = { kind = "info" }

[[environment]]
id = "local"
url = "http://localhost:5173"
window = { url_prefix = "http://localhost:5173" }
build = { git = "HEAD" }

[[environment]]
id = "staging"
url = "https://staging.pondsupply.example"
window = { url_prefix = "https://staging.pondsupply.example" }
build = { http = "https://staging.pondsupply.example/version", json = "commit" }

[automation.playwright]
config = "playwright.config.ts"
tag = "@row:{id}"
command = "npx playwright test --grep {tag} --project {browser}"
env = { BASE_URL = "{environment.url}" }

[integrations.jira]
site = "pondsupply.atlassian.net"
project = "PS"
token = "keychain:quack/jira"      # a reference, never the token
"#;

fn spec() -> Project {
    let (p, warnings) = Project::parse(SPEC).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    p
}

fn project_err(text: &str) -> String {
    match Project::parse(text) {
        Err(Error::Project(m)) => m,
        other => panic!("expected a project error, got {other:?}"),
    }
}

#[test]
fn parses_the_spec_example() {
    let p = spec();
    assert_eq!((p.id.as_str(), p.name.as_str()), ("pond-supply-web", "Pond Supply web"));
    let s = p.suite("checkout").unwrap();
    assert_eq!(s.sheet, "qa/checkout_regression.xlsx");
    assert_eq!(s.worksheet.as_deref(), Some("Regression"));
    assert_eq!(s.id_column.as_deref(), Some("ID"));
    assert_eq!(s.result_column.as_deref(), Some("Result"));
    assert_eq!(s.write_back, WriteBack::ResultsColumn);
    assert_eq!(s.columns["Browser"].column_kind(), ColumnKind::Enum { options: vec!["Chrome".into(), "Firefox".into(), "Safari".into()] });
    assert_eq!(s.columns["Steps"].column_kind(), ColumnKind::Info);
    let local = p.environment("local").unwrap();
    assert_eq!(local.url.as_deref(), Some("http://localhost:5173"));
    assert_eq!(local.window.as_ref().unwrap().url_prefix.as_deref(), Some("http://localhost:5173"));
    assert_eq!(local.build.as_ref().unwrap().git.as_deref(), Some("HEAD"));
    let staging = p.environment("staging").unwrap().build.as_ref().unwrap();
    assert_eq!((staging.http.as_deref(), staging.json.as_deref()), (Some("https://staging.pondsupply.example/version"), Some("commit")));
    let pw = p.automation.playwright.as_ref().unwrap();
    assert_eq!(pw.config.as_deref(), Some("playwright.config.ts"));
    assert_eq!(pw.env["BASE_URL"], "{environment.url}");
    assert_eq!(p.integrations["jira"]["token"].as_str(), Some("keychain:quack/jira"));
    assert!(p.suite("nope").is_none() && p.environment("nope").is_none());
}

#[test]
fn round_trips_through_to_toml() {
    let p = spec();
    let text = p.to_toml().unwrap();
    let (again, warnings) = Project::parse(&text).unwrap();
    assert!(warnings.is_empty());
    assert_eq!(again, p);
    assert_eq!(again.to_toml().unwrap(), text, "writing is stable");
}

#[test]
fn unknown_keys_are_warned_and_kept() {
    let text = SPEC.replace("name = \"Pond Supply web\"", "name = \"Pond Supply web\"\nowner = \"qa-team\"\n[future]\nflag = true")
        .replace("result_column = \"Result\"", "result_column = \"Result\"\npriority = 2")
        .replace("window = { url_prefix = \"http://localhost:5173\" }", "window = { url_prefix = \"http://localhost:5173\", app = \"Pond\" }")
        .replace("columns.\"Steps\"   = { kind = \"info\" }", "columns.\"Steps\"   = { kind = \"info\", width = 3 }")
        .replace("config = \"playwright.config.ts\"", "config = \"playwright.config.ts\"\nworkers = 4");
    let (p, mut warnings) = Project::parse(&text).unwrap();
    warnings.sort();
    assert_eq!(
        warnings,
        [
            "unknown key \"automation.playwright.workers\" (kept)",
            "unknown key \"environment[0].window.app\" (kept)",
            "unknown key \"future\" (kept)",
            "unknown key \"owner\" (kept)",
            "unknown key \"suite[0].columns.\\\"Steps\\\".width\" (kept)",
            "unknown key \"suite[0].priority\" (kept)",
        ]
    );
    let out = p.to_toml().unwrap();
    let (again, w2) = Project::parse(&out).unwrap();
    assert_eq!(again, p);
    assert_eq!(w2.len(), 6);
    assert_eq!(again.extra["future"]["flag"].as_bool(), Some(true));
    assert_eq!(again.suites[0].extra["priority"].as_integer(), Some(2));
}

#[test]
fn literal_secrets_are_rejected() {
    let m = project_err(&SPEC.replace("\"keychain:quack/jira\"", "\"abc123secretvalue\""));
    assert!(m.contains("integrations.jira.token") && m.contains("keychain"), "{m}");
    // an empty reference is not a reference
    assert!(project_err(&SPEC.replace("\"keychain:quack/jira\"", "\"keychain:\"")).contains("keychain"));
    // any secret-looking key, anywhere (here the command's environment)
    let m = project_err(&SPEC.replace("env = { BASE_URL", "env = { API_TOKEN = \"hunter2\", BASE_URL"));
    assert!(m.contains("API_TOKEN"), "{m}");
    let m = project_err(&SPEC.replace("project = \"PS\"", "project = \"PS\"\npassword = \"pw\""));
    assert!(m.contains("password"), "{m}");
    // a token pasted under an innocent key
    let m = project_err(&SPEC.replace("project = \"PS\"", "project = \"ghp_abcdefghijklmnopqrstuvwxyz0123456789\""));
    assert!(m.contains("integrations.jira.project") && m.contains("token"), "{m}");
    // refusing to write one too
    let mut p = spec();
    p.integrations.get_mut("jira").unwrap().insert("token".into(), "plain".into());
    assert!(matches!(p.to_toml(), Err(Error::Project(_))));
}

#[test]
fn invalid_projects_are_rejected_precisely() {
    assert!(project_err(&SPEC.replace("id = \"pond-supply-web\"", "id = \"../evil\"")).contains("project id"));
    assert!(project_err(&SPEC.replace("id = \"staging\"", "id = \"local\"")).contains("duplicate environment id"));
    assert!(project_err(&SPEC.replace("{ kind = \"info\" }", "{ kind = \"enum\" }")).contains("option list"));
    assert!(project_err(&SPEC.replace("json = \"commit\"", "git = \"HEAD\"")).contains("exactly one"));
    assert!(project_err(&SPEC.replace("--project {browser}", "--project {brwoser}")).contains("unknown placeholder"));
    assert!(project_err(&SPEC.replace("--grep {tag}", "--grep '{tag}")).contains("unbalanced quotes"));
    assert!(project_err("id = 3").contains("id"));
}

#[test]
fn placeholders_expand_to_argv_without_a_shell() {
    let p = spec();
    let pw = p.automation.playwright.as_ref().unwrap();
    let env = p.environment("staging");
    // hostile values stay single, literal arguments
    let id = "TC-1; rm -rf ~ $(whoami) \"x\"";
    let vars = pw.placeholders(id, Some("chromium"), env).unwrap();
    assert_eq!(vars.tag.as_deref(), Some("@row:TC-1; rm -rf ~ $(whoami) \"x\""));
    let argv = pw.argv(&vars).unwrap();
    assert_eq!(
        argv,
        ["npx", "playwright", "test", "--grep", "@row:TC-1; rm -rf ~ $(whoami) \"x\"", "--project", "chromium"]
    );
    assert_eq!(pw.env_vars(&vars).unwrap(), [("BASE_URL".to_string(), "https://staging.pondsupply.example".to_string())]);
    // values are not re-expanded
    let vars = pw.placeholders("{browser}", Some("b"), env).unwrap();
    assert_eq!(pw.argv(&vars).unwrap()[4], "@row:{browser}");
    // quoting in the template is honoured, regex braces and {{ }} are literal
    let v = Placeholders { id: Some("A 1".into()), ..Placeholders::default() };
    assert_eq!(command_argv("run 'x {id} y' '\\d{3}' {{id}}", &v).unwrap(), ["run", "x A 1 y", "\\d{3}", "{id}"]);
    // a missing value is an error, not an empty argument
    let vars = pw.placeholders("TC-1", None, env).unwrap();
    assert!(matches!(pw.argv(&vars), Err(Error::Project(m)) if m.contains("{browser}")));
    assert!(expand("{nope}", &v).is_err());
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

#[test]
fn discover_finds_the_nearest_project() {
    let d = TempDir::new().unwrap();
    let root = d.path();
    write(&root.join(".quack/project.toml"), "id = \"mono\"");
    write(&root.join("packages/web/.quack/project.toml"), "id = \"web\"");
    write(&root.join("packages/web/qa/plan.csv"), "ID,Result\n");
    std::fs::create_dir_all(root.join("packages/api/src")).unwrap();

    let web = discover(&root.join("packages/web/qa/plan.csv")).unwrap();
    assert_eq!(web.root, root.join("packages/web"));
    assert_eq!(web.file, root.join("packages/web/.quack/project.toml"));
    assert_eq!(web.load().unwrap().project.id, "web");
    assert_eq!(discover(&root.join("packages/web")).unwrap().root, root.join("packages/web"));
    assert_eq!(discover(&root.join("packages/api/src")).unwrap().root, root);
    let empty = TempDir::new().unwrap();
    assert_eq!(discover(empty.path()), None);
}

#[test]
fn save_writes_only_the_project_file() {
    let d = TempDir::new().unwrap();
    let p = spec();
    let file = p.save(d.path()).unwrap();
    assert_eq!(file, d.path().join(".quack/project.toml"));
    let names: Vec<_> = std::fs::read_dir(d.path().join(".quack")).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(names, ["project.toml"]);
    assert_eq!(discover(d.path()).unwrap().load().unwrap().project, p);
}

#[test]
fn overrides_are_applied_to_an_inferred_schema() {
    let sheet = Sheet {
        source: "plan.csv".into(),
        sheet_name: None,
        headers: ["Key", "Ref", "Steps", "Browser", "Outcome2", "Done"].map(String::from).to_vec(),
        rows: vec![
            ["K-1", "R-1", "go", "Chrome", "", ""].map(String::from).to_vec(),
            ["K-2", "R-2", "go", "Chrome", "", ""].map(String::from).to_vec(),
            ["K-3", "R-3", "go", "Firefox", "", ""].map(String::from).to_vec(),
        ],
        header_row: 0,
    };
    let inferred = infer_schema(&sheet);
    assert_eq!(inferred.columns[0].kind, ColumnKind::Id);
    let (p, _) = Project::parse(
        r#"
id = "p"
[[suite]]
id = "s"
sheet = "plan.csv"
id_column = "ref"
result_column = "Done"
columns.Steps = { kind = "text" }
columns.browser = { kind = "enum", options = ["Chrome", "Firefox", "Safari"] }
columns.Missing = { kind = "info" }
"#,
    )
    .unwrap();
    let suite = &p.suites[0];
    let s = apply_overrides(&inferred, suite);
    let kinds: Vec<&ColumnKind> = s.columns.iter().map(|c| &c.kind).collect();
    assert_eq!(kinds[0], &ColumnKind::Info, "the inferred Id gives way to id_column");
    assert_eq!(kinds[1], &ColumnKind::Id);
    assert_eq!(kinds[2], &ColumnKind::Text);
    assert_eq!(kinds[3], &ColumnKind::Enum { options: vec!["Chrome".into(), "Firefox".into(), "Safari".into()] });
    assert_eq!(kinds[4], &inferred.columns[4].kind, "untouched");
    assert_eq!(kinds[5], &ColumnKind::Enum { options: ["Pass", "Fail", "Blocked", "Skip"].map(String::from).to_vec() });
    assert_eq!(s.id_column().unwrap().name, "Ref");
    assert_eq!(suite.missing_columns(&s), ["Missing"]);
}

// ---------- runs ----------

/// A project root with a CSV suite, loaded.
fn fixture() -> (TempDir, LoadedProject) {
    let d = TempDir::new().unwrap();
    write(
        &d.path().join("qa/checkout.csv"),
        "Case,Scenario,Result,Notes\nTC-1,a,,\nTC-2,b,,\nTC-3,c,,\nTC-4,d,,\nTC-5,e,,\nTC-6,f,,\n",
    );
    write(
        &d.path().join(".quack/project.toml"),
        r#"
id = "pond"
[[suite]]
id = "checkout"
sheet = "qa/checkout.csv"
id_column = "Case"
result_column = "Result"
[[environment]]
id = "local"
url = "http://localhost:5173"
[[environment]]
id = "staging"
"#,
    );
    let loaded = discover(d.path()).unwrap().load().unwrap();
    (d, loaded)
}

fn today() -> String {
    rusqlite::Connection::open_in_memory()
        .unwrap()
        .query_row("SELECT date('now','localtime')", [], |r| r.get(0))
        .unwrap()
}

#[test]
fn run_lifecycle_in_the_data_dir() {
    let (_proj, lp) = fixture();
    let data = TempDir::new().unwrap();
    // the only test that touches the process environment
    unsafe { std::env::set_var("QUACK_DATA_DIR", data.path()) };
    assert_eq!(data_dir().unwrap(), data.path());
    let runs = Runs::new("pond").unwrap();
    assert_eq!(runs.dir(), data.path().join("projects/pond/runs"));
    assert!(runs.list().unwrap().is_empty());

    let a = runs.create(&lp.project, "checkout", "local", Some("4f2c1a9"), "lance").unwrap();
    let b = runs.create(&lp.project, "checkout", "staging", None, "lance").unwrap();
    assert_eq!(a.id, format!("{}-checkout-local-1", today()));
    assert_eq!((a.status, a.build.as_deref(), a.tester.as_str()), (RunStatus::Open, Some("4f2c1a9"), "lance"));
    assert!(a.started_at.ends_with('Z') && a.started_at.len() == 24, "{}", a.started_at);
    let dir = runs.run_dir(&a.id).unwrap();
    assert!(dir.join("run.toml").is_file() && dir.join("evidence").is_dir());
    let listed: Vec<String> = runs.list().unwrap().into_iter().map(|r| r.id).collect();
    assert_eq!(listed, [b.id.clone(), a.id.clone()], "newest first");
    assert_eq!(runs.get(&a.id).unwrap(), a);

    let mut s = runs.open(&lp, &a.id).unwrap();
    assert_eq!(s.store_path(), dir.join("session.db"));
    assert_eq!(s.open_report().id_column.as_deref(), Some("Case"));
    for (r, v) in ["Pass", "Pass", "Fail", "Blocked", "Skip"].iter().enumerate() {
        s.set(r, 2, Value::Choice(v.to_string())).unwrap();
    }
    // a second opener of the same run is locked out
    assert!(matches!(runs.open(&lp, &a.id), Err(Error::Locked(_))));
    // closing with another run's session is refused
    let other = runs.open(&lp, &b.id).unwrap();
    assert!(matches!(runs.close(&a.id, &other, Some("Result")), Err(Error::Run(_))));

    let closed = runs.close(&a.id, &s, Some("Result")).unwrap();
    assert_eq!(closed.status, RunStatus::Closed);
    let sum = closed.summary.clone().unwrap();
    assert_eq!((sum.total, sum.pass, sum.fail, sum.blocked, sum.skip, sum.other, sum.untouched), (6, 2, 1, 1, 1, 0, 1));
    assert!(closed.ended_at.as_deref().unwrap() >= a.started_at.as_str());
    assert_eq!(runs.get(&a.id).unwrap(), closed, "written to run.toml");
    drop(s);
    assert!(matches!(runs.open(&lp, &a.id), Err(Error::Run(m)) if m.contains("closed")));
    // nothing was written into the project
    assert!(!lp.root.join("qa/checkout.csv.quack.db").exists());

    assert!(runs.create(&lp.project, "nope", "local", None, "x").is_err());
    assert!(runs.create(&lp.project, "checkout", "nope", None, "x").is_err());
    assert!(runs.run_dir("../x").is_err());
    assert!(matches!(runs.get("2000-01-01-x-y-1"), Err(Error::Run(m)) if m.contains("no run")));
}

#[test]
fn run_ids_count_per_day_suite_and_environment() {
    let (_proj, lp) = fixture();
    let data = TempDir::new().unwrap();
    let runs = Runs::in_dir(data.path(), "pond").unwrap();
    // an older day's run does not affect today's numbering
    std::fs::create_dir_all(runs.dir().join("2000-01-01-checkout-local-7")).unwrap();
    let ids: Vec<String> =
        (0..3).map(|_| runs.create(&lp.project, "checkout", "local", None, "t").unwrap().id).collect();
    let d = today();
    assert_eq!(ids, [1, 2, 3].map(|n| format!("{d}-checkout-local-{n}")));
    assert_eq!(runs.create(&lp.project, "checkout", "staging", None, "t").unwrap().id, format!("{d}-checkout-staging-1"));
    // a gap (deleted run) is never reused below the highest number
    std::fs::remove_dir_all(runs.run_dir(&ids[1]).unwrap()).unwrap();
    assert_eq!(runs.create(&lp.project, "checkout", "local", None, "t").unwrap().id, format!("{d}-checkout-local-4"));
    // the folder without run.toml is not listed
    assert_eq!(runs.list().unwrap().len(), 4);
}

#[test]
fn build_from_git_reads_dot_git_files() {
    let sha = "4f2c1a9e0b5d6c7f8a9b0c1d2e3f4a5b6c7d8e9f";
    let d = TempDir::new().unwrap();
    let repo = d.path().join("repo");
    assert_eq!(build_from_git(&repo), None);

    // loose ref, found from a subfolder
    write(&repo.join(".git/HEAD"), "ref: refs/heads/main\n");
    write(&repo.join(".git/refs/heads/main"), &format!("{sha}\n"));
    std::fs::create_dir_all(repo.join("packages/web")).unwrap();
    assert_eq!(build_from_git(&repo.join("packages/web")).as_deref(), Some("4f2c1a9"));

    // packed ref
    std::fs::remove_file(repo.join(".git/refs/heads/main")).unwrap();
    write(&repo.join(".git/packed-refs"), &format!("# pack-refs with: peeled\n{sha} refs/heads/main\n"));
    assert_eq!(build_from_git(&repo).as_deref(), Some("4f2c1a9"));

    // unresolvable ref
    write(&repo.join(".git/HEAD"), "ref: refs/heads/other\n");
    assert_eq!(build_from_git(&repo), None);

    // detached HEAD
    write(&repo.join(".git/HEAD"), &format!("{}\n", sha.to_uppercase()));
    assert_eq!(build_from_git(&repo).as_deref(), Some("4f2c1a9"));

    // a worktree: .git is a file pointing at the real git dir
    let wt = d.path().join("wt");
    write(&wt.join(".git"), &format!("gitdir: {}\n", repo.join(".git/worktrees/wt").display()));
    write(&repo.join(".git/worktrees/wt/HEAD"), "ref: refs/heads/main\n");
    write(&repo.join(".git/worktrees/wt/commondir"), "../..\n");
    assert_eq!(build_from_git(&wt).as_deref(), Some("4f2c1a9"));

    // garbage
    write(&repo.join(".git/HEAD"), "not a sha\n");
    assert_eq!(build_from_git(&repo), None);
}

#[test]
fn detect_reads_the_repo_without_running_anything() {
    let d = TempDir::new().unwrap();
    let root = d.path();
    write(&root.join(".git/config"), "[core]\n\tbare = false\n[remote \"upstream\"]\n\turl = https://example.com/u.git\n[remote \"origin\"]\n\turl = https://user:s3cret@github.com/acme/pond.git\n");
    write(&root.join(".git/HEAD"), "ref: refs/heads/main\n");
    write(&root.join("package.json"), r#"{ "name": "@acme/pond-web" }"#);
    write(&root.join("playwright.config.ts"), "export default {\n  use: {\n    // baseURL: 'http://old',\n    baseURL: process.env.BASE_URL ?? 'http://localhost:3000',\n  },\n};\n");
    write(&root.join("qa/checkout.csv"), "ID,Scenario,Result\nTC-1,a,\n");
    write(&root.join("docs/deep/a/b.ods"), "");
    write(&root.join("node_modules/x/qa.csv"), "");
    write(&root.join("plan.xlsx"), "");
    let det = detect(root);
    assert_eq!(det.git_root.as_deref(), Some(root));
    assert_eq!(det.remote.as_deref(), Some("https://github.com/acme/pond.git"));
    assert_eq!((det.name.as_str(), det.id.as_str()), ("@acme/pond-web", "acme-pond-web"));
    assert_eq!(det.playwright_config.as_deref(), Some("playwright.config.ts"));
    assert_eq!(det.base_url.as_deref(), Some("http://localhost:3000"));
    assert_eq!(det.sheets, ["plan.xlsx", "qa/checkout.csv", "docs/deep/a/b.ods"]);
    assert_eq!(det.existing, None);

    let mut p = det.project(None);
    let (suite, _, schema) = det.suite_for("qa/checkout.csv", &[]).unwrap();
    assert_eq!((suite.id.as_str(), suite.id_column.as_deref(), suite.result_column.as_deref()), ("checkout", Some("ID"), Some("Result")));
    assert_eq!(schema.columns.len(), 3);
    p.suites.push(suite);
    let text = p.to_toml().unwrap();
    let (again, w) = Project::parse(&text).unwrap();
    assert!(w.is_empty());
    assert_eq!(again.environments[0].url.as_deref(), Some("http://localhost:3000"));
    assert_eq!(again.environments[0].build.as_ref().unwrap().git.as_deref(), Some("HEAD"));
}
