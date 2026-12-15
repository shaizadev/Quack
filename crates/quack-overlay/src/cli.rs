//! Command line: `quack-overlay [SHEET|FOLDER] [--sheet NAME] [--start-minimized] [--setup DIR]`,
//! plus `--version`, `--self-test` and `--help`.
use std::path::PathBuf;

pub const USAGE: &str = "Usage: quack-overlay [SHEET|FOLDER] [--sheet NAME] [--start-minimized] [--setup DIR]
       quack-overlay --version | --self-test | --help";

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Cli {
    pub path: Option<PathBuf>,
    pub sheet: Option<String>,
    pub start_minimized: bool,
    pub setup_dir: Option<PathBuf>,
    pub version: bool,
    pub self_test: bool,
    pub help: bool,
}

impl Cli {
    /// Anything starting with `-` is an option, never a sheet path: an unknown one is an error.
    pub fn parse(args: &[String]) -> Result<Cli, String> {
        let mut cli = Cli::default();
        let mut it = args.iter();
        while let Some(a) = it.next() {
            if let Some(name) = a.strip_prefix("--sheet=") {
                cli.sheet = Some(name.to_string());
                continue;
            }
            match a.as_str() {
                "--version" | "-V" => cli.version = true,
                "--self-test" => cli.self_test = true,
                "--help" | "-h" => cli.help = true,
                "--start-minimized" => cli.start_minimized = true,
                "--setup" => cli.setup_dir = Some(it.next().ok_or("--setup needs a folder.")?.into()),
                "--sheet" => cli.sheet = Some(it.next().ok_or("--sheet needs a tab name.")?.clone()),
                // A Windows or macOS launcher may add its own switches; they are not ours to judge.
                s if s.starts_with("-psn_") => {}
                s if s.len() > 1 && s.starts_with('-') => return Err(format!("Unknown option {s}.")),
                s => {
                    if cli.path.is_none() {
                        cli.path = Some(s.into());
                    }
                }
            }
        }
        Ok(cli)
    }
}

pub fn version_line() -> String {
    format!("quack-overlay {}", env!("CARGO_PKG_VERSION"))
}

/// A Windows GUI program has no console; flags that print need the one it was started from.
#[cfg(windows)]
pub fn attach_console() {
    use std::os::windows::io::IntoRawHandle;

    use windows_sys::Win32::System::Console::{AttachConsole, GetStdHandle, SetStdHandle, ATTACH_PARENT_PROCESS, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE};
    // SAFETY: plain Win32 calls; the handle from CONOUT$ is leaked on purpose (it lives as long as the process).
    unsafe {
        AttachConsole(ATTACH_PARENT_PROCESS);
        // Output redirected to a file or pipe already has handles; a bare console does not.
        for which in [STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
            let h = GetStdHandle(which);
            if h.is_null() || h as isize == -1 {
                if let Ok(f) = std::fs::OpenOptions::new().write(true).open("CONOUT$") {
                    SetStdHandle(which, f.into_raw_handle());
                }
            }
        }
    }
}

#[cfg(not(windows))]
pub fn attach_console() {}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(v: &[&str]) -> Result<Cli, String> {
        Cli::parse(&v.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn a_sheet_and_its_tab() {
        let c = parse(&["x.xlsx", "--sheet", "QA"]).unwrap();
        assert_eq!((c.path, c.sheet), (Some("x.xlsx".into()), Some("QA".into())));
        let c = parse(&["--sheet=B", "y.csv"]).unwrap();
        assert_eq!((c.path, c.sheet), (Some("y.csv".into()), Some("B".into())));
        assert_eq!(parse(&[]).unwrap(), Cli::default());
        assert!(parse(&["--start-minimized", "z.csv"]).unwrap().start_minimized);
    }

    #[test]
    fn version_self_test_and_help_are_flags_not_paths() {
        for (flag, check) in [("--version", (true, false, false)), ("-V", (true, false, false)), ("--self-test", (false, true, false)), ("--help", (false, false, true))] {
            let c = parse(&[flag]).unwrap();
            assert_eq!((c.version, c.self_test, c.help), check, "{flag}");
            assert_eq!(c.path, None, "{flag} must not become a sheet path");
        }
    }

    #[test]
    fn unknown_flags_are_refused_not_opened_as_files() {
        assert_eq!(parse(&["--selftest"]), Err("Unknown option --selftest.".into()));
        assert!(parse(&["sheet.csv", "--wat"]).is_err());
        assert!(parse(&["--sheet"]).is_err() && parse(&["--setup"]).is_err());
        // A real file that is just called oddly is still reachable with a path.
        assert_eq!(parse(&["./-odd.csv"]).unwrap().path, Some("./-odd.csv".into()));
        assert!(parse(&["-psn_0_12345", "a.csv"]).is_ok());
    }

    #[test]
    fn setup_takes_a_folder() {
        assert_eq!(parse(&["--setup", "/tmp/repo"]).unwrap().setup_dir, Some("/tmp/repo".into()));
    }

    #[test]
    fn the_version_line_names_the_crate_version() {
        assert_eq!(version_line(), format!("quack-overlay {}", env!("CARGO_PKG_VERSION")));
    }
}
