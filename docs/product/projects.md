# Quack: projects, repos and setup

Status: concept, 2026-12-10. Supersedes "open a file, store a `.quack.db` next to it" as the main flow; that stays as **Quick sheet** mode.

## The problem with "just open a file"

A real QA team has more than one sheet, more than one environment, a repo with Playwright tests, a Jira project and several testers. Opening a file and writing a database beside it gives none of that: no shared setup, no idea which build was tested, no link between a row and its test, and sessions that live in random folders. Quack needs a project model.

## The model

```
Workspace (this computer, you)
└── Project            one product under test, usually one git repo
    ├── Suites         test-case sheets (CSV, XLSX, ODS, Google Sheet later)
    ├── Environments   where you test: local, staging, a desktop build
    ├── Automation     Playwright config, tag pattern, command
    ├── Integrations   Jira / Linear / GitHub project keys
    └── Runs           one pass of one suite on one environment and build
        └── Rows       results, checks, notes, evidence, per test case
```

- **Workspace**: your install. Holds your name, your projects list, secrets in the OS keychain (Claude API key, Jira token), preferences. Never committed anywhere.
- **Project**: defined by `.quack/project.toml` in the repo root (or a package folder in a monorepo). Committed, so every tester and CI get the same setup. A project without a repo is allowed: the file then lives in the workspace.
- **Suite**: one sheet + worksheet + how to read it (ID column, result column, column overrides) + where results go.
- **Environment**: a named target with a base URL or app, how to recognise its window, and how to find the build/version being tested.
- **Run**: the unit of testing. "Checkout regression on staging, build 4f2c1a9, started by Lance." Holds the session log (today's SQLite), evidence and a summary. Runs are local by default and exportable; team sync comes later.

## What lives where

| Thing | Where | Committed? |
|---|---|---|
| Project config | `<repo>/.quack/project.toml` | Yes |
| Suite sheets | wherever they already are (`qa/*.xlsx`), referenced by path | Yours to decide |
| Playwright tests tagged `@row:ID` | the repo's tests | Yes |
| Runs, session logs, evidence | `~/.local/share/quack/projects/<project-id>/runs/<run-id>/` (macOS: Application Support, Windows: %APPDATA%) | No |
| Your name, defaults, recent projects | `~/.config/quack/config.toml` | No |
| Secrets (Claude key, Jira token) | OS keychain, referenced by name | Never |

Nothing Quack-private is written into the repo except `.quack/project.toml`, so no `.gitignore` edits are needed.

## `.quack/project.toml`

```toml
id = "pond-supply-web"
name = "Pond Supply web"

[[suite]]
id = "checkout"
name = "Checkout regression"
sheet = "qa/checkout_regression.xlsx"
worksheet = "Regression"          # optional; if missing, the first with an ID and a result column, else the first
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
```

Rules: unknown keys are kept and warned about, never dropped. Paths are relative to the repo root. `{...}` placeholders are expanded by Quack, never by a shell.

## Setup flow (first run)

1. **Welcome.** Quack waves. Three choices: *Set up a project from a repo* (recommended), *Just open a sheet* (Quick sheet mode, today's behaviour), *Open an existing project*.
2. **Pick the repo.** Choose a folder. Quack finds the git root and remote, reads the project name from `package.json`/`Cargo.toml`/folder, finds `playwright.config.*`, and lists candidate sheets (`*.xlsx|*.csv|*.ods` under `qa/`, `tests/`, `docs/`, root). If `.quack/project.toml` already exists, it skips to step 6.
3. **Add suites.** Tick the sheets to use. For each one, pick the worksheet, then see the column preview: every column with its inferred kind (ID, info, choice, checklist, text), editable inline. Quack insists on an ID column for any suite you want to automate, and explains why in one line ("Results follow the ID, so you can re-sort the sheet safely").
4. **Add environments.** Local is pre-filled from a running dev server it can see on a common port (5173, 3000, 8080) or from `playwright.config` `baseURL`. Add staging by URL. Optional: "Pick the window" to bind an environment to a browser tab or desktop app window.
5. **Automation (optional).** Quack runs `npx playwright test --list` once, finds tests tagged `@row:ID`, and shows coverage per suite ("12 of 40 rows automated"). It shows the one-line reporter config to add; it does not edit `playwright.config` itself.
6. **Review and save.** Shows the `.quack/project.toml` it will write, as text. Save writes only that file. Done screen: "Start your first run".

Also available headless: `quack init` asks the same questions in the terminal and writes the same file.

## Starting a run (every day)

- The overlay's header shows the **project** and lets you switch projects. Quack picks the project automatically when the focused window matches one of its environments (browser URL prefix, app window title), or the repo of the focused editor.
- **Start run** asks three things, each pre-filled: suite, environment, build (from `git HEAD` or the environment's version URL). The run gets a readable id like `2026-12-10-checkout-staging-1`.
- Rows show their automation status: a small Playwright badge on rows with a tagged test. *Run row* and *Run all automated* use the project's command with the environment's URL.
- Ending a run shows the summary (pass/fail/blocked/skip, coverage, duration), offers write-back per the suite's rule, and bug export for failed rows.

## Monorepos and many repos

- A monorepo can have several `.quack/project.toml` files, one per package. Quack uses the nearest one above the opened sheet or the focused editor's file.
- One product across several repos: the project lives in the repo that owns the tests; suites can point to sheets anywhere by absolute path or (later) by URL.

## Team features (later, not v1)

- Shared runs: several testers split one run's rows; assignment by row range or tag.
- Sync of run results to a small Quack server or to the sheet itself (results column) so the team sees one board.
- CI: `quack run --suite checkout --env staging --headless` runs the automated rows and uploads the run.

## What changes in the code

- `quack-core` gains `project` (parse/validate/write `project.toml`, discover nearest project, expand placeholders) and `run` (create/list/close runs, run metadata, summary). `Session` moves under `run`; its store path comes from the run, not from the sheet's folder.
- Quick sheet mode keeps `store_path_for` next to the file.
- The overlay gains: welcome/setup screens, project switcher, start-run dialog, run summary.
- New CLI binary `quack` (`init`, `run`, `mcp`).
