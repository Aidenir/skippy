//! The user's own shell.

use std::path::Path;

use nix::unistd::{User, getuid};

/// Variables of the server that say something untrue about a new shell.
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
