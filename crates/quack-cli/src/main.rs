//! `quack`: headless setup and runs. Everything here is a thin layer over
//! quack-core; nothing is read from the network and no process is spawned.

use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use quack_core::{
    apply_overrides, build_from_git, detect, discover, infer_schema, load, parse_header_hint, ColumnKind,
    ColumnOverride, Detection, LoadOptions, LoadedProject, OverrideKind, Runs, Schema, Suite,
};

#[derive(Parser)]
#[command(name = "quack", version, about = "Quack: test-case sheets as an overlay")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Set up `.quack/project.toml` for a repo (writes only that file).
    Init {
        /// Project folder; default: the git root of the current folder, else the current folder.
        #[arg(long)]
        path: Option<PathBuf>,
        /// Accept every detected default without asking.
        #[arg(long)]
        yes: bool,
    },
    /// List the project's runs, newest first.
    Runs {
        /// A folder inside the project; default: the current folder.
        #[arg(long)]
        project: Option<PathBuf>,
    },
    /// Start or close a run.
    Run {
        #[command(subcommand)]
        cmd: RunCmd,
    },
    /// MCP server (not yet available).
    Mcp,
}

#[derive(Subcommand)]
enum RunCmd {
    /// Start a run and print its id.
    Start {
        #[arg(long)]
        suite: String,
        #[arg(long)]
        env: String,
        /// Build under test; default: from the environment's `build` (git HEAD).
        #[arg(long)]
        build: Option<String>,
        /// Default: $USER / $USERNAME.
        #[arg(long)]
        tester: Option<String>,
        #[arg(long)]
        project: Option<PathBuf>,
    },
    /// Close a run and print its summary.
    Close {
        run_id: String,
        #[arg(long)]
        project: Option<PathBuf>,
    },
}

type Res<T> = Result<T, String>;

fn main() -> ExitCode {
    let cli = Cli::parse();
    let res = match cli.cmd {
        Cmd::Init { path, yes } => init(path, yes),
        Cmd::Runs { project } => list_runs(project),
        Cmd::Run { cmd: RunCmd::Start { suite, env, build, tester, project } } => {
            start_run(project, &suite, &env, build, tester)
        }
        Cmd::Run { cmd: RunCmd::Close { run_id, project } } => close_run(project, &run_id),
        Cmd::Mcp => {
            println!("quack mcp: not yet available");
            return ExitCode::from(2);
        }
    };
    match res {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("quack: {e}");
            ExitCode::FAILURE
        }
    }
}

fn cwd() -> Res<PathBuf> {
    std::env::current_dir().map_err(|e| format!("current folder: {e}"))
}

fn open_project(dir: Option<PathBuf>) -> Res<LoadedProject> {
    let dir = match dir {
        Some(d) => d,
        None => cwd()?,
    };
    let loc = discover(&dir).ok_or_else(|| format!("no .quack/project.toml at or above {} (run `quack init`)", dir.display()))?;
    let lp = loc.load().map_err(|e| e.to_string())?;
    for w in &lp.warnings {
        eprintln!("warning: {w}");
    }
    Ok(lp)
}

fn list_runs(project: Option<PathBuf>) -> Res<()> {
    let lp = open_project(project)?;
    let runs = Runs::new(&lp.project.id).map_err(|e| e.to_string())?.list().map_err(|e| e.to_string())?;
    if runs.is_empty() {
        println!("no runs yet for {}", lp.project.id);
    }
    for r in runs {
        let summary = r.summary.map_or_else(String::new, |s| {
            format!("  pass {} fail {} blocked {} skip {} untouched {}", s.pass, s.fail, s.blocked, s.skip, s.untouched)
        });
        let status = format!("{:?}", r.status).to_lowercase();
        println!("{}  {status}  build {}  {}  {}{summary}", r.id, r.build.as_deref().unwrap_or("-"), r.tester, r.started_at);
    }
    Ok(())
}

fn start_run(project: Option<PathBuf>, suite: &str, env: &str, build: Option<String>, tester: Option<String>) -> Res<()> {
    let lp = open_project(project)?;
    let environment = lp.project.environment(env).ok_or_else(|| format!("no environment {env:?}"))?;
    let build = build.or_else(|| {
        let src = environment.build.as_ref()?;
        if src.git.is_some() {
            build_from_git(&lp.root)
        } else {
            eprintln!("note: build from {} is not fetched by the CLI; pass --build", src.http.as_deref().unwrap_or("?"));
            None
        }
    });
    let tester = tester
        .or_else(|| std::env::var("USER").ok())
        .or_else(|| std::env::var("USERNAME").ok())
        .unwrap_or_else(|| "unknown".into());
    let runs = Runs::new(&lp.project.id).map_err(|e| e.to_string())?;
    let run = runs.create(&lp.project, suite, env, build.as_deref(), &tester).map_err(|e| e.to_string())?;
    println!("{}", run.id);
    Ok(())
}

fn close_run(project: Option<PathBuf>, run_id: &str) -> Res<()> {
    let lp = open_project(project)?;
    let runs = Runs::new(&lp.project.id).map_err(|e| e.to_string())?;
    let session = runs.open(&lp, run_id).map_err(|e| e.to_string())?;
    let info = runs.get(run_id).map_err(|e| e.to_string())?;
    let result_column = lp.project.suite(&info.suite).and_then(|s| s.result_column.clone());
    let closed = runs.close(run_id, &session, result_column.as_deref()).map_err(|e| e.to_string())?;
    let s = closed.summary.unwrap_or_default();
    println!(
        "{run_id} closed: {} rows, pass {}, fail {}, blocked {}, skip {}, other {}, untouched {} ({}s)",
        s.total, s.pass, s.fail, s.blocked, s.skip, s.other, s.untouched, s.duration_secs
    );
    Ok(())
}

// ---------- init ----------

struct Prompt {
    yes: bool,
}

impl Prompt {
    /// Ask with a default; `--yes` or end of input takes the default.
    fn ask(&self, question: &str, default: &str) -> String {
        if self.yes {
            return default.to_string();
        }
        print!("{question} [{default}]: ");
        let _ = std::io::stdout().flush();
        let mut line = String::new();
        match std::io::stdin().lock().read_line(&mut line) {
            Ok(n) if n > 0 && !line.trim().is_empty() => line.trim().to_string(),
            _ => default.to_string(),
        }
    }

    fn confirm(&self, question: &str, default: bool) -> bool {
        let a = self.ask(question, if default { "Y/n" } else { "y/N" });
        match a.to_ascii_lowercase().as_str() {
            "y" | "yes" => true,
            "n" | "no" => false,
            _ => default,
        }
    }
}

fn kind_label(k: &ColumnKind) -> String {
    match k {
        ColumnKind::Id => "id".into(),
        ColumnKind::Info => "info".into(),
        ColumnKind::Text => "text".into(),
        ColumnKind::Enum { options } => format!("choice: {}", options.join("|")),
        ColumnKind::Checklist { items } => format!("checklist: {}", items.join("|")),
    }
}

/// `Name=enum: a|b` style override typed at the prompt.
fn parse_override(s: &str) -> Option<(String, ColumnOverride)> {
    let (name, kind) = s.split_once('=')?;
    let (_, parsed) = parse_header_hint(&format!("x [{}]", kind.trim()));
    let (kind, options, items) = match parsed? {
        ColumnKind::Id => (OverrideKind::Id, None, None),
        ColumnKind::Info => (OverrideKind::Info, None, None),
        ColumnKind::Text => (OverrideKind::Text, None, None),
        ColumnKind::Enum { options } => (OverrideKind::Enum, Some(options), None),
        ColumnKind::Checklist { items } => (OverrideKind::Checklist, None, Some(items)),
    };
    Some((name.trim().to_string(), ColumnOverride { kind, options, items, extra: Default::default() }))
}

fn print_columns(schema: &Schema) {
    for c in &schema.columns {
        println!("      {:<24} {}", c.name, kind_label(&c.kind));
    }
}

/// Step 3 for one sheet: worksheet, column preview, ID column, overrides.
fn configure_suite(det: &Detection, rel: &str, taken: &[&str], p: &Prompt) -> Res<Option<Suite>> {
    let (mut suite, sheet, _) = det.suite_for(rel, taken).map_err(|e| format!("{rel}: {e}"))?;
    if let Some(first) = &sheet.sheet_name {
        let ws = p.ask("    worksheet", first);
        if &ws != first {
            let opts = LoadOptions { sheet: Some(ws.clone()), ..LoadOptions::default() };
            let other = load(&det.root.join(rel), &opts).map_err(|e| format!("{rel}: {e}"))?;
            let schema = infer_schema(&other);
            suite.worksheet = Some(ws);
            suite.id_column = schema.id_column().map(|c| c.name.clone());
        }
    }
    let opts = LoadOptions { sheet: suite.worksheet.clone(), ..LoadOptions::default() };
    let loaded = load(&det.root.join(rel), &opts).map_err(|e| format!("{rel}: {e}"))?;
    let inferred = infer_schema(&loaded);
    if !inferred.columns.iter().any(|c| c.editable()) {
        println!("    no column for the tester to fill; skipped");
        return Ok(None);
    }
    println!("    columns:");
    print_columns(&apply_overrides(&inferred, &suite));
    let id = p.ask("    ID column (results follow the ID, so you can re-sort the sheet safely)", suite.id_column.as_deref().unwrap_or(""));
    suite.id_column = Some(id).filter(|s| !s.is_empty());
    if suite.id_column.is_none() {
        println!("    note: without an ID column this suite cannot be linked to Playwright tests");
    }
    loop {
        let o = p.ask("    override a column (Name=kind, e.g. Browser=enum: Chrome|Firefox; blank to finish)", "");
        if o.is_empty() {
            break;
        }
        match parse_override(&o) {
            Some((name, ov)) => {
                suite.columns.insert(name, ov);
            }
            None => println!("    not understood; kinds are id, info, text, enum: a|b, checklist: a|b"),
        }
    }
    let missing = suite.missing_columns(&inferred);
    if !missing.is_empty() {
        println!("    warning: not in the sheet: {}", missing.join(", "));
    }
    Ok(Some(suite))
}

/// A dev server on a common local port, by a TCP connect to localhost only.
fn probe_dev_server() -> Option<String> {
    use std::net::{Ipv4Addr, SocketAddr, TcpStream};
    [5173, 3000, 8080].into_iter().find_map(|port| {
        let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
        TcpStream::connect_timeout(&addr, std::time::Duration::from_millis(150)).ok().map(|_| format!("http://localhost:{port}"))
    })
}

fn init(path: Option<PathBuf>, yes: bool) -> Res<()> {
    let p = Prompt { yes };
    let root = match path {
        Some(d) => d,
        None => {
            let here = cwd()?;
            detect(&here).git_root.unwrap_or(here)
        }
    };
    if !root.is_dir() {
        return Err(format!("{} is not a folder", root.display()));
    }
    // Step 2: pick the repo.
    let det = detect(&root);
    println!("Project folder: {}", det.root.display());
    if let Some(g) = &det.git_root {
        println!("  git root: {}", g.display());
    }
    if let Some(r) = &det.remote {
        println!("  remote:   {r}");
    }
    if let Some(c) = &det.playwright_config {
        println!("  playwright: {c}{}", det.base_url.as_deref().map_or(String::new(), |u| format!(" (baseURL {u})")));
    }
    if let Some(existing) = &det.existing {
        // Step 6 directly: show what is there, write nothing.
        let text = std::fs::read_to_string(&existing.file).map_err(|e| e.to_string())?;
        println!("\n{} already exists:\n\n{text}", existing.file.display());
        return Ok(());
    }

    let local = det.base_url.clone().or_else(probe_dev_server);
    let mut project = det.project(local.as_deref());
    project.name = p.ask("Project name", &det.name);
    project.id = p.ask("Project id", &det.id);

    // Step 3: suites.
    if det.sheets.is_empty() {
        println!("No sheets found under qa/, tests/, docs/ or the root; add [[suite]] entries later.");
    }
    for rel in &det.sheets {
        println!("\nSheet {rel}");
        if !p.confirm("  use it as a suite?", true) {
            continue;
        }
        let taken: Vec<&str> = project.suites.iter().map(|s| s.id.as_str()).collect();
        match configure_suite(&det, rel, &taken, &p) {
            Ok(Some(s)) => project.suites.push(s),
            Ok(None) => {}
            Err(e) => println!("  skipped: {e}"),
        }
    }

    // Step 4: environments.
    let url = p.ask("\nLocal URL (blank for none)", local.as_deref().unwrap_or(""));
    if url.is_empty() {
        project.environments.retain(|e| e.id != "local");
    } else if let Some(e) = project.environments.iter_mut().find(|e| e.id == "local") {
        e.url = Some(url.clone());
        e.window = Some(quack_core::WindowMatch { url_prefix: Some(url), ..Default::default() });
    } else {
        let mut e = env_for("local", &url);
        e.build = det.git_root.as_ref().map(|_| quack_core::BuildSource { git: Some("HEAD".into()), ..Default::default() });
        project.environments.push(e);
    }
    let staging = p.ask("Staging URL (blank to skip)", "");
    if !staging.is_empty() {
        project.environments.push(env_for("staging", &staging));
    }

    // Step 5: automation.
    if let Some(pw) = &project.automation.playwright {
        println!(
            "\nPlaywright: tag tests with {} so rows link to them. Coverage needs `npx playwright test --list`, which init does not run.",
            pw.tag.replace("{id}", "<ID>")
        );
    }

    // Step 6: review and save.
    let text = project.to_toml().map_err(|e| e.to_string())?;
    let file = root.join(quack_core::PROJECT_FILE);
    println!("\n{}:\n\n{text}", file.display());
    if !p.confirm("Write it?", true) {
        println!("Nothing written.");
        return Ok(());
    }
    let written = project.save(&root).map_err(|e| e.to_string())?;
    println!("Wrote {}. Start your first run: quack run start --suite <suite> --env <env>", rel_display(&written));
    Ok(())
}

fn env_for(id: &str, url: &str) -> quack_core::Environment {
    quack_core::Environment {
        id: id.into(),
        url: Some(url.into()),
        window: Some(quack_core::WindowMatch { url_prefix: Some(url.into()), ..Default::default() }),
        build: None,
        extra: Default::default(),
    }
}

fn rel_display(p: &Path) -> String {
    std::env::current_dir().ok().and_then(|c| p.strip_prefix(c).ok().map(|r| r.display().to_string())).unwrap_or_else(|| p.display().to_string())
}
