//! Runs one command in the background and streams its output lines.
//! No shell: the program and its arguments are passed as they are. Nothing
//! here starts on its own; the UI calls [`Runner::spawn`] when the tester
//! presses a button.
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Debug)]
pub enum Msg {
    /// A line of output; `true` when it came from stderr.
    Line(String, bool),
    /// The command ended; `None` when it was ended by a signal.
    Exit(Option<i32>),
    /// The command could not be started at all.
    SpawnFailed(String),
}

pub struct Runner {
    rx: Receiver<Msg>,
    child: Arc<Mutex<Option<Child>>>,
    stopped: Arc<AtomicBool>,
    pub finished: bool,
}

#[cfg(windows)]
fn program(p: &str) -> String {
    // CreateProcess does not find `npx.cmd` from "npx".
    if matches!(p, "npx" | "npm" | "pnpm" | "yarn") { format!("{p}.cmd") } else { p.to_string() }
}
#[cfg(not(windows))]
fn program(p: &str) -> String {
    p.to_string()
}

fn pump(src: impl std::io::Read + Send + 'static, err: bool, tx: Sender<Msg>, open: Arc<AtomicUsize>) {
    std::thread::spawn(move || {
        for line in BufReader::new(src).split(b'\n') {
            let Ok(bytes) = line else { break };
            let text = String::from_utf8_lossy(&bytes).trim_end_matches('\r').to_string();
            if tx.send(Msg::Line(text, err)).is_err() {
                break;
            }
        }
        open.fetch_sub(1, Ordering::SeqCst);
    });
}

impl Runner {
    /// Start `argv` in `cwd` with `env` added. Returns at once; output and the
    /// exit arrive through [`Runner::poll`].
    pub fn spawn(argv: &[String], env: &[(String, String)], cwd: &Path) -> Runner {
        let (tx, rx) = channel();
        let child = Arc::new(Mutex::new(None));
        let stopped = Arc::new(AtomicBool::new(false));
        let r = Runner { rx, child: child.clone(), stopped: stopped.clone(), finished: false };
        let Some((prog, args)) = argv.split_first() else {
            let _ = tx.send(Msg::SpawnFailed("empty command".into()));
            return r;
        };
        let mut cmd = Command::new(program(prog));
        cmd.args(args).envs(env.iter().map(|(k, v)| (k, v))).current_dir(cwd).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
        let spawned = cmd.spawn();
        match spawned {
            Err(e) => {
                let _ = tx.send(Msg::SpawnFailed(format!("{prog}: {e}")));
            }
            Ok(mut c) => {
                let open = Arc::new(AtomicUsize::new(2));
                if let Some(o) = c.stdout.take() {
                    pump(o, false, tx.clone(), open.clone());
                } else {
                    open.fetch_sub(1, Ordering::SeqCst);
                }
                if let Some(e) = c.stderr.take() {
                    pump(e, true, tx.clone(), open.clone());
                } else {
                    open.fetch_sub(1, Ordering::SeqCst);
                }
                *child.lock().unwrap() = Some(c);
                std::thread::spawn(move || {
                    let code = loop {
                        let status = match child.lock().unwrap().as_mut() {
                            Some(c) => c.try_wait(),
                            None => Ok(None),
                        };
                        match status {
                            Ok(Some(s)) => break s.code(),
                            Ok(None) => {}
                            Err(_) => break None,
                        }
                        std::thread::sleep(Duration::from_millis(40));
                    };
                    // Let the readers drain; after a Stop, a grandchild may hold the pipe open.
                    let wait = if stopped.load(Ordering::SeqCst) { 25 } else { 100 };
                    for _ in 0..wait {
                        if open.load(Ordering::SeqCst) == 0 {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(20));
                    }
                    let _ = tx.send(Msg::Exit(code));
                });
            }
        }
        r
    }

    /// Everything that arrived since the last call.
    pub fn poll(&mut self) -> Vec<Msg> {
        let msgs: Vec<Msg> = self.rx.try_iter().collect();
        if msgs.iter().any(|m| matches!(m, Msg::Exit(_) | Msg::SpawnFailed(_))) {
            self.finished = true;
        }
        msgs
    }

    pub fn was_stopped(&self) -> bool {
        self.stopped.load(Ordering::SeqCst)
    }

    /// End the command and everything it started.
    pub fn stop(&self) {
        self.stopped.store(true, Ordering::SeqCst);
        if let Some(c) = self.child.lock().unwrap().as_mut() {
            #[cfg(unix)]
            {
                // The whole process group, so `npx` takes its node child with it.
                let _ = Command::new("kill").args(["-TERM", "--", &format!("-{}", c.id())]).status();
            }
            #[cfg(windows)]
            {
                let _ = Command::new("taskkill").args(["/T", "/F", "/PID", &c.id().to_string()]).status();
            }
            let _ = c.kill();
        }
    }
}

impl Drop for Runner {
    fn drop(&mut self) {
        if !self.finished {
            self.stop();
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn run(argv: &[&str], env: &[(&str, &str)]) -> (Vec<(String, bool)>, Option<i32>) {
        let argv: Vec<String> = argv.iter().map(|s| s.to_string()).collect();
        let env: Vec<(String, String)> = env.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        let mut r = Runner::spawn(&argv, &env, &std::env::temp_dir());
        let (mut lines, mut code) = (vec![], Some(-99));
        for _ in 0..300 {
            for m in r.poll() {
                match m {
                    Msg::Line(l, e) => lines.push((l, e)),
                    Msg::Exit(c) => code = c,
                    Msg::SpawnFailed(e) => panic!("{e}"),
                }
            }
            if r.finished {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        (lines, code)
    }

    #[test]
    fn streams_output_and_reports_the_exit_code() {
        let (lines, code) = run(&["sh", "-c", "echo out; echo oops >&2; exit 3"], &[]);
        assert_eq!(code, Some(3));
        assert!(lines.contains(&("out".into(), false)) && lines.contains(&("oops".into(), true)), "{lines:?}");
        assert_eq!(run(&["true"], &[]).1, Some(0));
    }

    #[test]
    fn passes_arguments_and_env_without_a_shell() {
        let (lines, _) = run(&["printenv", "QUACK_T"], &[("QUACK_T", "a b; echo hacked")]);
        assert_eq!(lines, vec![("a b; echo hacked".to_string(), false)]);
        // A "; rm" in an argument stays one argument.
        let (lines, _) = run(&["echo", "x; echo hacked"], &[]);
        assert_eq!(lines, vec![("x; echo hacked".to_string(), false)]);
    }

    #[test]
    fn a_missing_program_is_reported() {
        let mut r = Runner::spawn(&["definitely-not-a-program-quack".into()], &[], &std::env::temp_dir());
        let m = r.poll();
        assert!(matches!(m.as_slice(), [Msg::SpawnFailed(_)]), "{m:?}");
        assert!(r.finished);
    }

    #[test]
    fn stop_kills_the_command_and_its_children() {
        let mut r = Runner::spawn(&["sh".into(), "-c".into(), "sleep 30 & wait".into()], &[], &std::env::temp_dir());
        std::thread::sleep(Duration::from_millis(200));
        let t = std::time::Instant::now();
        r.stop();
        let mut exited = false;
        for _ in 0..200 {
            if r.poll().iter().any(|m| matches!(m, Msg::Exit(_))) {
                exited = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(exited && r.was_stopped() && t.elapsed() < Duration::from_secs(5));
    }
}
