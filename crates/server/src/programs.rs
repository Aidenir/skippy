//! Finds the agents that the user installed.

use std::ffi::OsStr;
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
    let home = std::env::home_dir().unwrap_or_default();
    find_in(name, &path, &home).unwrap_or_else(|| name.into())
}

fn find_in(name: &str, path: &OsStr, home: &Path) -> Option<PathBuf> {
    // A server that a service manager started has a short PATH.
    let usual = [
        home.join(".local/bin"),
        // Where OpenCode's own installer puts it.
        home.join(".opencode/bin"),
        "/opt/homebrew/bin".into(),
        "/usr/local/bin".into(),
    ];
    std::env::split_paths(path)
        .chain(usual)
        .chain(nvm_folders(home))
        .map(|folder| folder.join(name))
        .find(|program| program.is_file())
        .map(|program| absolute(&program))
}

/// Where nvm keeps what was installed with npm, the newest Node first. Each version has its
/// own, and a PATH only has that of the one in use.
fn nvm_folders(home: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(home.join(".nvm/versions/node")) else {
        return Vec::new();
    };
    let mut versions: Vec<(semver::Version, PathBuf)> = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name();
            let version = name.to_str()?.strip_prefix('v')?.parse().ok()?;
            Some((version, entry.path().join("bin")))
        })
        .collect();
    versions.sort_by(|a, b| b.cmp(a));
    versions.into_iter().map(|(_, folder)| folder).collect()
}

/// Agents start in the chat's folder, where a relative path would mean something else.
/// Links stay as they are, because an update of the agent changes where they lead.
fn absolute(path: &Path) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.to_owned())
}

/// The server's PATH with the program's own folder added. An agent installed with npm
/// needs the `node` beside it, which a short PATH does not have.
pub fn path_with(program: &Path) -> String {
    add_folder_of(program, std::env::var("PATH").unwrap_or_default())
}

fn add_folder_of(program: &Path, path: String) -> String {
    match program.parent().and_then(Path::to_str) {
        Some(folder) if !folder.is_empty() => {
            if path.split(':').any(|known| known == folder) {
                path
            } else if path.is_empty() {
                folder.to_owned()
            } else if program.with_file_name("node").is_file() {
                // The agent may not work with another Node that comes earlier.
                format!("{folder}:{path}")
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

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    fn add(program: &Path, text: &str) {
        std::fs::create_dir_all(program.parent().unwrap()).unwrap();
        std::fs::write(program, text).unwrap();
        std::fs::set_permissions(program, PermissionsExt::from_mode(0o755)).unwrap();
    }

    #[test]
    fn an_agent_of_another_node_version_runs_with_that_node() {
        let home = tempfile::tempdir().unwrap();
        let bin = |version: &str| {
            home.path()
                .join(format!(".nvm/versions/node/{version}/bin"))
        };
        for version in ["v9.1.0", "v22.23.2", "v24.19.0"] {
            add(
                &bin(version).join("node"),
                &format!("#!/bin/sh\necho {version}\n"),
            );
        }
        for version in ["v9.1.0", "v22.23.2"] {
            add(&bin(version).join("pi"), "#!/usr/bin/env node\n");
        }
        // The user's shell uses the newest one, which has no such agent.
        let path = format!("{}:/usr/bin:/bin", bin("v24.19.0").display());

        let pi = find_in("pi", OsStr::new(&path), home.path()).unwrap();
        assert_eq!(pi, bin("v22.23.2").join("pi"));
        let output = std::process::Command::new(&pi)
            .env("PATH", add_folder_of(&pi, path.clone()))
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&output.stdout), "v22.23.2\n");

        // One that the user's shell finds comes first, with the PATH as it is.
        add(&bin("v24.19.0").join("pi"), "");
        let pi = find_in("pi", OsStr::new(&path), home.path()).unwrap();
        assert_eq!(pi, bin("v24.19.0").join("pi"));
        assert_eq!(add_folder_of(&pi, path.clone()), path);
        assert_eq!(
            find_in("no-such-agent", OsStr::new(&path), home.path()),
            None
        );
    }

    #[test]
    fn a_program_without_its_own_node_changes_no_order() {
        let home = tempfile::tempdir().unwrap();
        let program = home.path().join(".local/bin/claude");
        add(&program, "");
        let found = find_in("claude", OsStr::new("/usr/bin"), home.path()).unwrap();
        assert_eq!(found, program);
        let path = add_folder_of(&found, "/usr/bin".to_owned());
        assert_eq!(
            path,
            format!("/usr/bin:{}/.local/bin", home.path().display())
        );
    }
}
