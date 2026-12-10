//! `quack init --yes` on a repo fixture writes only `.quack/project.toml`,
//! with the detected defaults; then a run can be started and closed.

use std::path::Path;
use std::process::Command;

use quack_core::{discover, Project, RunStatus, Runs};

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn files(root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(d).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                stack.push(p);
            } else {
                out.push(p.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/"));
            }
        }
    }
    out.sort();
    out
}

fn quack(args: &[&str], cwd: &Path, data: &Path) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_quack")).args(args).current_dir(cwd).env("QUACK_DATA_DIR", data).output().unwrap()
}

#[test]
fn init_yes_writes_only_the_project_file() {
    let repo = tempfile::TempDir::new().unwrap();
    let data = tempfile::TempDir::new().unwrap();
    let r = repo.path();
    let sha = "4f2c1a9e0b5d6c7f8a9b0c1d2e3f4a5b6c7d8e9f";
    write(&r.join(".git/HEAD"), "ref: refs/heads/main\n");
    write(&r.join(".git/refs/heads/main"), &format!("{sha}\n"));
    write(&r.join(".git/config"), "[remote \"origin\"]\n\turl = git@github.com:acme/pond.git\n");
    write(&r.join("package.json"), r#"{ "name": "pond-web" }"#);
    write(&r.join("playwright.config.ts"), "export default { use: { baseURL: 'http://localhost:4321' } };\n");
    write(&r.join("qa/checkout_regression.csv"), "ID,Scenario,Browser,Result,Notes\nTC-1,a,Chrome,,\nTC-2,b,Firefox,,\nTC-3,c,Chrome,,\n");
    let before = files(r);

    let out = quack(&["init", "--yes", "--path", r.to_str().unwrap()], r, data.path());
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{stdout}\n{}", String::from_utf8_lossy(&out.stderr));
    assert!(stdout.contains("id = \"pond-web\""), "prints the toml: {stdout}");

    let mut after = files(r);
    after.retain(|f| !before.contains(f));
    assert_eq!(after, [".quack/project.toml"]);

    let lp = discover(r).unwrap().load().unwrap();
    assert!(lp.warnings.is_empty());
    let p: &Project = &lp.project;
    assert_eq!((p.id.as_str(), p.name.as_str()), ("pond-web", "pond-web"));
    let s = p.suite("checkout-regression").unwrap();
    assert_eq!(s.sheet, "qa/checkout_regression.csv");
    assert_eq!((s.id_column.as_deref(), s.result_column.as_deref()), (Some("ID"), Some("Result")));
    let local = p.environment("local").unwrap();
    assert_eq!(local.url.as_deref(), Some("http://localhost:4321"));
    assert_eq!(local.build.as_ref().unwrap().git.as_deref(), Some("HEAD"));
    let pw = p.automation.playwright.as_ref().unwrap();
    assert_eq!(pw.config.as_deref(), Some("playwright.config.ts"));

    // a second init changes nothing
    let toml = std::fs::read_to_string(r.join(".quack/project.toml")).unwrap();
    let again = quack(&["init", "--yes", "--path", r.to_str().unwrap()], r, data.path());
    assert!(again.status.success() && String::from_utf8_lossy(&again.stdout).contains("already exists"));
    assert_eq!(std::fs::read_to_string(r.join(".quack/project.toml")).unwrap(), toml);

    // start and close a run from a subfolder; the build comes from .git
    let start = quack(&["run", "start", "--suite", "checkout-regression", "--env", "local", "--tester", "lance"], &r.join("qa"), data.path());
    assert!(start.status.success(), "{}", String::from_utf8_lossy(&start.stderr));
    let id = String::from_utf8_lossy(&start.stdout).trim().to_string();
    assert!(id.ends_with("-checkout-regression-local-1"), "{id}");
    let runs = Runs::in_dir(data.path(), "pond-web").unwrap();
    assert_eq!(runs.get(&id).unwrap().build.as_deref(), Some("4f2c1a9"));
    let close = quack(&["run", "close", &id], r, data.path());
    assert!(close.status.success(), "{}", String::from_utf8_lossy(&close.stderr));
    assert!(String::from_utf8_lossy(&close.stdout).contains("untouched 3"));
    assert_eq!(runs.get(&id).unwrap().status, RunStatus::Closed);
    let list = quack(&["runs"], r, data.path());
    assert!(String::from_utf8_lossy(&list.stdout).contains(&id));
    assert_eq!(files(r).len(), before.len() + 1, "runs live outside the repo");

    let mcp = quack(&["mcp"], r, data.path());
    assert!(String::from_utf8_lossy(&mcp.stdout).contains("not yet available"));
}
