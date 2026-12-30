//! Real git repositories to work in.

use std::path::{Path, PathBuf};
use std::process::Command;

pub fn git(folder: &Path, arguments: &[&str]) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(folder)
        .args(arguments)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {arguments:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

/// A checkout with one commit, and an `origin` beside it to push to.
pub fn repository(place: &Path, name: &str) -> PathBuf {
    let origin = place.join(format!("{name}-origin.git"));
    let folder = place.join(name);
    std::fs::create_dir_all(&folder).unwrap();
    git(
        place,
        &[
            "init",
            "-q",
            "--bare",
            "-b",
            "main",
            origin.to_str().unwrap(),
        ],
    );
    git(&folder, &["init", "-q", "-b", "main"]);
    git(&folder, &["config", "user.name", "Test"]);
    git(&folder, &["config", "user.email", "test@example.com"]);
    std::fs::write(folder.join("README.md"), format!("This is {name}\n")).unwrap();
    git(&folder, &["add", "."]);
    git(&folder, &["commit", "-q", "-m", "Start"]);
    git(
        &folder,
        &["remote", "add", "origin", origin.to_str().unwrap()],
    );
    git(&folder, &["push", "-q", "-u", "origin", "main"]);
    git(&folder, &["remote", "set-head", "origin", "main"]);
    folder.canonicalize().unwrap()
}

/// A checkout named `repo` with a commit that its `origin` does not have yet.
pub fn unpushed(place: &Path) -> PathBuf {
    let folder = repository(place, "repo");
    git(&folder, &["commit", "-q", "--allow-empty", "-m", "More"]);
    folder
}

/// Whether the branch on `origin` has everything from the checkout.
pub fn is_pushed(folder: &Path, branch: &str) -> bool {
    let pushed = git(
        folder,
        &["ls-remote", "origin", &format!("refs/heads/{branch}")],
    );
    pushed.starts_with(&git(folder, &["rev-parse", "HEAD"]))
}
