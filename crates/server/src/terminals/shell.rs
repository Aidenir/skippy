//! Which shell runs in a terminal, and how it starts and ends.

use std::collections::BTreeMap;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use nix::sys::signal::{Signal, kill};
use nix::unistd::{Pid, User, getsid, getuid};

/// How long programs get to end by themselves.
const POLITE: Duration = Duration::from_secs(2);

/// The user's own shell.
pub fn user_shell() -> String {
    let from_environment = std::env::var("SHELL").ok();
    let from_account = || {
        let user = User::from_uid(getuid()).ok()??;
        Some(user.shell.to_str()?.to_owned())
    };
    from_environment
        .filter(|shell| is_program(shell))
        .or_else(|| from_account().filter(|shell| is_program(shell)))
        .unwrap_or_else(|| "/bin/sh".into())
}

fn is_program(path: &str) -> bool {
    Path::new(path).is_absolute() && Path::new(path).is_file()
}

pub fn name_of(shell: &str) -> &str {
    shell.rsplit('/').next().unwrap_or(shell)
}

/// What the shell gets on top of the server's own environment.
pub fn environment() -> BTreeMap<String, String> {
    let mut environment: BTreeMap<String, String> = [
        ("TERM", "xterm-256color"),
        ("COLORTERM", "truecolor"),
        ("TERM_PROGRAM", "Skipper"),
        ("TERM_PROGRAM_VERSION", env!("CARGO_PKG_VERSION")),
    ]
    .map(|(name, value)| (name.to_owned(), value.to_owned()))
    .into();
    // A server that was not started from a terminal has no language, and programs then
    // show everything but English letters as question marks.
    let is_set = |name| std::env::var_os(name).is_some_and(|value| !value.is_empty());
    if !["LC_ALL", "LC_CTYPE", "LANG"].into_iter().any(is_set) {
        let language = if cfg!(target_os = "macos") {
            "UTF-8"
        } else {
            "C.UTF-8"
        };
        environment.insert("LC_CTYPE".into(), language.into());
    }
    environment
}

/// Variables of the server that say something untrue about the new terminal.
pub const WITHOUT: [&str; 9] = [
    "CLAUDECODE",
    "COLUMNS",
    "LINES",
    "NO_COLOR",
    "STY",
    "TERMCAP",
    "TERM_SESSION_ID",
    "TMUX",
    "TMUX_PANE",
];

/// Becomes the shell, in charge of the terminal that is its input. This runs in a
/// process of its own, because taking charge has to happen just before the shell starts.
pub fn become_shell(shell: &Path) -> Result<()> {
    nix::unistd::setsid()?;
    rustix::process::ioctl_tiocsctty(std::io::stdin()).context("could not take the terminal")?;
    let name = shell.file_name().context("the shell has no name")?;
    // The dash asks for a login shell, which reads the user's own settings. Without it
    // the programs the user installed are not found.
    let mut dashed = std::ffi::OsString::from("-");
    dashed.push(name);
    Err(Command::new(shell).arg0(dashed).exec()).context("could not start the shell")
}

/// Ends the shell and everything that was started in it.
pub async fn end_session(shell: Pid) {
    for process in session(shell) {
        let _ = kill(process, Signal::SIGHUP);
        // Something that is paused does not notice otherwise.
        let _ = kill(process, Signal::SIGCONT);
    }
    let deadline = Instant::now() + POLITE;
    while Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(30)).await;
        if session(shell).is_empty() {
            return;
        }
    }
    for process in session(shell) {
        let _ = kill(process, Signal::SIGKILL);
    }
}

fn session(shell: Pid) -> Vec<Pid> {
    all_processes()
        .into_iter()
        .map(Pid::from_raw)
        .filter(|process| getsid(Some(*process)) == Ok(shell))
        .collect()
}

fn all_processes() -> Vec<i32> {
    if let Ok(entries) = std::fs::read_dir(PathBuf::from("/proc")) {
        return entries
            .flatten()
            .filter_map(|entry| entry.file_name().to_str()?.parse().ok())
            .collect();
    }
    let listed = Command::new("/bin/ps").args(["-A", "-o", "pid="]).output();
    let listed = listed.map(|output| output.stdout).unwrap_or_default();
    String::from_utf8_lossy(&listed)
        .split_whitespace()
        .filter_map(|number| number.parse().ok())
        .collect()
}
