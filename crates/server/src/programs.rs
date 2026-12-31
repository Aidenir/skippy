//! Finds the agents that the user installed.

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result};

/// Where `name` is, unless the user said where. Searched for at every start, so that
/// installing an agent needs no restart.
pub fn find_program(name: &str, given: Option<&Path>) -> PathBuf {
    if let Some(program) = given {
        return absolute(program);
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    // A server that a service manager started has a short PATH.
    let home = std::env::home_dir().unwrap_or_default();
    let usual = [
        home.join(".local/bin"),
        // Where OpenCode's own installer puts it.
        home.join(".opencode/bin"),
        "/opt/homebrew/bin".into(),
        "/usr/local/bin".into(),
    ];
    std::env::split_paths(&path)
        .chain(usual)
        .map(|folder| folder.join(name))
        .find(|program| program.is_file())
        .map(|program| absolute(&program))
        .unwrap_or_else(|| name.into())
}

/// Agents start in the chat's folder, where a relative path would mean something else.
/// Links stay as they are, because an update of the agent changes where they lead.
fn absolute(path: &Path) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.to_owned())
}

/// The server's PATH with the program's own folder added. An agent installed with npm
/// needs the `node` beside it, which a short PATH does not have.
pub fn path_with(program: &Path) -> String {
    let path = std::env::var("PATH").unwrap_or_default();
    match program.parent().and_then(Path::to_str) {
        Some(folder) if !folder.is_empty() => {
            if path.split(':').any(|known| known == folder) {
                path
            } else if path.is_empty() {
                folder.to_owned()
            } else {
                format!("{path}:{folder}")
            }
        }
        _ => path,
    }
}

/// What the program answers to `--version`.
pub async fn version_output(program: &Path) -> Result<String> {
    let output = tokio::process::Command::new(program)
        .arg("--version")
        .env("PATH", path_with(program))
        .kill_on_drop(true)
        .output();
    let output = tokio::time::timeout(Duration::from_secs(20), output)
        .await
        .context("it did not answer")??;
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}
