//! Runs git the way a careful user would: without questions, and never forcing anything.

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use skipper_protocol::GitHubRepository;

const LOCAL_TIMEOUT: Duration = Duration::from_secs(120);
const NETWORK_TIMEOUT: Duration = Duration::from_secs(300);

/// What git says about a folder in a repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checkout {
    /// The main checkout, also when the folder is in a worktree.
    pub folder: PathBuf,
    pub github: Option<GitHubRepository>,
}

pub(crate) fn command(folder: &Path, arguments: &[&str]) -> std::process::Command {
    let mut command = std::process::Command::new("git");
    command
        .arg("-C")
        .arg(folder)
        .args(arguments)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("LC_ALL", "C")
        // A server started from a git hook would otherwise work in that repository.
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .stdin(std::process::Stdio::null());
    command
}

async fn git(folder: &Path, arguments: &[&str], timeout: Duration) -> Result<String> {
    let mut command = tokio::process::Command::from(command(folder, arguments));
    let output = tokio::time::timeout(timeout, command.kill_on_drop(true).output())
        .await
        .with_context(|| format!("git {} took too long", arguments[0]))??;
    if !output.status.success() {
        let error = String::from_utf8_lossy(&output.stderr);
        bail!("{}", error.trim());
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

/// Finds the repository a folder is in. Quick, because it does not read any files' state.
pub fn find_checkout(folder: &Path) -> Option<Checkout> {
    let ask = |arguments: &[&str]| {
        let output = command(folder, arguments).output().ok()?;
        let text = String::from_utf8(output.stdout).ok()?;
        (output.status.success() && !text.trim().is_empty()).then(|| text.trim().to_owned())
    };
    // The first one listed is always the main checkout.
    let list = ask(&["worktree", "list", "--porcelain"])?;
    let mut lines = list.lines();
    let main = PathBuf::from(lines.next()?.strip_prefix("worktree ")?);
    if lines.next() == Some("bare") {
        return None;
    }
    let github = ask(&["remote", "get-url", "origin"]).and_then(|url| github_repository(&url));
    Some(Checkout {
        folder: main,
        github,
    })
}

/// Reads the address of a remote. Other hosts than `github.com` count when they have
/// `github` in their name, because a company names its own server freely.
pub fn github_repository(url: &str) -> Option<GitHubRepository> {
    let rest = match url.split_once("://") {
        Some((_, rest)) => rest.to_owned(),
        // git@github.com:example/website.git
        None => url.replacen(':', "/", 1),
    };
    let (host, path) = rest.split_once('/')?;
    let host = host.rsplit('@').next()?.split(':').next()?.to_lowercase();
    let path = path.trim_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    let (owner, name) = path.split_once('/')?;
    let is_github = host.contains("github") && !owner.is_empty() && !name.is_empty();
    (is_github && !name.contains('/')).then(|| GitHubRepository {
        host,
        name: path.to_owned(),
    })
}

/// The newest commit of the main branch that is known here. Does not use the network.
pub(crate) async fn main_commit(repository: &Path) -> Result<String> {
    let find = |name| {
        let arguments = ["rev-parse", "--verify", "--quiet", name];
        async move { git(repository, &arguments, LOCAL_TIMEOUT).await }
    };
    match find("refs/remotes/origin/HEAD^{commit}").await {
        Ok(commit) => Ok(commit),
        Err(_) => find("HEAD^{commit}").await,
    }
    .context("the repository has no commits yet")
}

/// Makes a worktree with a new branch, from the newest state of the main branch.
/// Works again after it was cut off half way.
pub async fn add_worktree(repository: &Path, folder: &Path, branch: &str) -> Result<()> {
    let reference = format!("refs/heads/{branch}");
    if git(folder, &["symbolic-ref", "HEAD"], LOCAL_TIMEOUT)
        .await
        .is_ok_and(|head| head == reference)
        && git(folder, &["status", "--porcelain"], LOCAL_TIMEOUT)
            .await
            .is_ok_and(|changes| changes.is_empty())
    {
        return Ok(());
    }
    let remotes = git(repository, &["remote"], LOCAL_TIMEOUT).await?;
    let mut start = "HEAD".to_owned();
    if remotes.lines().any(|remote| remote == "origin") {
        // Without a network, what was fetched last is still a good start.
        let _ = git(repository, &["fetch", "origin"], NETWORK_TIMEOUT).await;
        let head = ["symbolic-ref", "--short", "refs/remotes/origin/HEAD"];
        let mut main = git(repository, &head, LOCAL_TIMEOUT).await;
        if main.is_err() {
            // Missing when the repository was not cloned but made here.
            let find = ["remote", "set-head", "origin", "--auto"];
            let _ = git(repository, &find, NETWORK_TIMEOUT).await;
            main = git(repository, &head, LOCAL_TIMEOUT).await;
        }
        let branches = ["for-each-ref", "--count=1", "refs/remotes/origin"];
        start = match main {
            Ok(main) => main,
            // Nothing was ever pushed, so there is only what is here.
            Err(_) if git(repository, &branches, LOCAL_TIMEOUT).await?.is_empty() => start,
            Err(_) => bail!("could not find out which branch is the main one of origin"),
        };
    }
    let path = folder.to_str().context("the path is not valid text")?;
    if folder.exists() {
        // An earlier try was cut off. No agent has seen it yet. A second `--force` is
        // needed for one that git was still busy with.
        let remove = ["worktree", "remove", "--force", "--force", path];
        git(repository, &remove, LOCAL_TIMEOUT).await?;
    }
    let _ = git(repository, &["worktree", "prune"], LOCAL_TIMEOUT).await;
    let commit = |name: String| async move {
        let name = format!("{name}^{{commit}}");
        git(
            repository,
            &["rev-parse", "--verify", "--quiet", &name],
            LOCAL_TIMEOUT,
        )
        .await
    };
    let start = commit(start)
        .await
        .context("the repository has no commits yet")?;
    match commit(reference).await {
        // Left by an earlier try, or just as empty.
        Ok(tip) if tip == start => {
            git(
                repository,
                &["worktree", "add", path, branch],
                LOCAL_TIMEOUT,
            )
            .await?;
        }
        Ok(_) => bail!("there already is a branch called {branch}"),
        Err(_) => {
            // `--no-track`, so that a push does not go to the main branch.
            let add = ["worktree", "add", "--no-track", "-b", branch, path, &start];
            git(repository, &add, LOCAL_TIMEOUT).await?;
        }
    }
    Ok(())
}

/// What would be lost if the worktree was removed, in words for the user.
pub async fn unpushed(folder: &Path) -> Result<Option<String>> {
    let changes = git(folder, &["status", "--porcelain"], LOCAL_TIMEOUT).await?;
    let commits = git(
        folder,
        &["rev-list", "--count", "HEAD", "--not", "--remotes"],
        LOCAL_TIMEOUT,
    )
    .await?;
    let commits: u32 = commits.parse().context("git gave no number")?;
    let mut parts = Vec::new();
    match changes.lines().count() {
        0 => {}
        1 => parts.push("1 changed file that is not committed".to_owned()),
        count => parts.push(format!("{count} changed files that are not committed")),
    }
    match commits {
        0 => {}
        1 => parts.push("1 commit that is not pushed".to_owned()),
        count => parts.push(format!("{count} commits that are not pushed")),
    }
    Ok((!parts.is_empty()).then(|| format!("It has {}.", parts.join(" and "))))
}

/// Git itself refuses this when files changed. The branch stays.
pub async fn remove_worktree(repository: &Path, folder: &Path) -> Result<()> {
    if !folder.exists() {
        git(repository, &["worktree", "prune"], LOCAL_TIMEOUT).await?;
        return Ok(());
    }
    let path = folder.to_str().context("the path is not valid text")?;
    git(repository, &["worktree", "remove", path], LOCAL_TIMEOUT).await?;
    Ok(())
}

/// Whether git accepts this as the name of a branch.
pub fn is_branch_name(name: &str) -> bool {
    let check = std::process::Command::new("git")
        .args(["check-ref-format", "--branch", name])
        .output();
    // `--branch` also expands `@{-1}` and the like, which are not names.
    !name.starts_with('-') && !name.contains('@') && check.is_ok_and(|check| check.status.success())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn github_is_recognised_in_the_address_of_a_remote() {
        for (url, expected) in [
            ("git@github.com:example/website.git", Some("github.com")),
            ("https://github.com/example/website", Some("github.com")),
            (
                "https://token@github.com/example/website.git",
                Some("github.com"),
            ),
            (
                "ssh://git@github.example.com:22/example/website/",
                Some("github.example.com"),
            ),
            ("https://gitlab.com/example/website", None),
            ("https://github.com/example", None),
            ("/work/github/website", None),
            ("", None),
        ] {
            let found = github_repository(url);
            assert_eq!(
                found.as_ref().map(|found| found.host.as_str()),
                expected,
                "{url}"
            );
            assert!(
                found.is_none_or(|found| found.name == "example/website"),
                "{url}"
            );
        }
    }

    #[tokio::test]
    async fn a_worktree_starts_from_the_main_branch_of_origin() {
        let place = tempfile::tempdir().unwrap();
        let place = place.path();
        let (origin, here) = (place.join("origin.git"), place.join("here"));
        let run = async |folder: &Path, arguments: &[&str]| {
            git(folder, arguments, LOCAL_TIMEOUT).await.unwrap()
        };
        let origin_text = origin.to_str().unwrap();
        run(place, &["init", "-q", "--bare", "-b", "main", origin_text]).await;
        run(place, &["init", "-q", "-b", "main", "here"]).await;
        let commit = async |text: &str| {
            let name = ["-c", "user.name=Test", "-c", "user.email=test@example.com"];
            let rest = ["commit", "-q", "--allow-empty", "-m", text];
            run(&here, &[&name[..], &rest[..]].concat()).await;
            run(&here, &["rev-parse", "HEAD"]).await
        };
        let first = commit("first").await;
        run(&here, &["remote", "add", "origin", origin_text]).await;

        // Nothing was pushed yet.
        let tree = place.join("one");
        add_worktree(&here, &tree, "one").await.unwrap();
        assert_eq!(run(&tree, &["rev-parse", "HEAD"]).await, first);

        run(&here, &["push", "-q", "origin", "main"]).await;
        run(&here, &["checkout", "-q", "-b", "feature"]).await;
        commit("unrelated").await;
        // Not every version of git leaves it out.
        let _ = git(
            &here,
            &["remote", "set-head", "origin", "-d"],
            LOCAL_TIMEOUT,
        )
        .await;
        let tree = place.join("two");
        add_worktree(&here, &tree, "two").await.unwrap();
        assert_eq!(run(&tree, &["rev-parse", "HEAD"]).await, first);

        // It cannot be found without origin, and a guess could be wrong.
        run(
            &here,
            &["config", "remote.origin.followRemoteHEAD", "never"],
        )
        .await;
        run(&here, &["remote", "set-head", "origin", "-d"]).await;
        std::fs::remove_dir_all(&origin).unwrap();
        assert!(
            add_worktree(&here, &place.join("three"), "three")
                .await
                .is_err()
        );
    }

    #[test]
    fn names_of_branches_are_checked() {
        assert!(is_branch_name("fix/the-form"));
        for bad in ["", "-f", "a b", "a..b", "@{-1}", "x/", "HEAD~1"] {
            assert!(!is_branch_name(bad), "{bad}");
        }
    }
}
