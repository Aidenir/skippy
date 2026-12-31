//! Runs git the way a careful user would: without questions, and never forcing anything.

use std::ffi::OsStr;
use std::io::ErrorKind;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use sha2::{Digest, Sha256};
use skipper_protocol::{GitHubRepository, KeptWorktree};

use crate::identity::hex;
use crate::programs::find_program;

const LOCAL_TIMEOUT: Duration = Duration::from_secs(120);
const NETWORK_TIMEOUT: Duration = Duration::from_secs(300);
const CLONE_TIMEOUT: Duration = Duration::from_secs(60 * 60);
/// Git would look inside submodules with their own settings. It never removes a worktree
/// that has any, so nothing in them gets lost, as long as it is not forced to.
const STATUS: [&str; 3] = ["status", "--porcelain", "--ignore-submodules=dirty"];

/// What git says about a folder in a repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checkout {
    /// The main checkout, also when the folder is in a worktree.
    pub folder: PathBuf,
    pub github: Option<GitHubRepository>,
}

fn command(folder: &Path, arguments: &[&str]) -> std::process::Command {
    let mut command = std::process::Command::new("git");
    command
        .arg("-C")
        .arg(folder)
        // Names a program that git starts to find changes. It only saves time.
        .args(["-c", "core.fsmonitor=false"])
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
    output_of(command(folder, arguments), arguments[0], timeout).await
}

async fn output_of(
    command: std::process::Command,
    name: &str,
    timeout: Duration,
) -> Result<String> {
    let output = bytes_of(command, name, timeout).await?;
    Ok(String::from_utf8_lossy(&output).trim().to_owned())
}

async fn bytes_of(
    command: std::process::Command,
    name: &str,
    timeout: Duration,
) -> Result<Vec<u8>> {
    let mut command = tokio::process::Command::from(command);
    let output = tokio::time::timeout(timeout, command.kill_on_drop(true).output())
        .await
        .with_context(|| format!("git {name} took too long"))??;
    if !output.status.success() {
        let error = String::from_utf8_lossy(&output.stderr);
        bail!("{}", error.trim());
    }
    Ok(output.stdout)
}

/// What git keeps about a worktree, from the repository that it was made from. An agent can
/// change everything inside the worktree, also what leads to its repository, and settings
/// in a repository can start programs. So git is never asked to find it from there.
pub(crate) async fn worktree_place(repository: &Path, folder: &Path) -> Result<Place> {
    if folder.symlink_metadata()?.is_symlink() {
        bail!("the worktree was replaced by a link");
    }
    let find = ["rev-parse", "--path-format=absolute", "--git-common-dir"];
    let common = git(repository, &find, LOCAL_TIMEOUT).await?;
    let known = std::fs::read_dir(Path::new(&common).join("worktrees"));
    let real = folder.canonicalize()?;
    for entry in known.into_iter().flatten() {
        let git_dir = entry?.path();
        let Ok(file) = std::fs::read_to_string(git_dir.join("gitdir")) else {
            continue;
        };
        // The path of the file `.git` in the worktree.
        let place = Path::new(file.trim_end()).parent();
        if place.and_then(|place| place.canonicalize().ok()).as_ref() == Some(&real) {
            return Ok(Place {
                git_dir,
                folder: folder.to_owned(),
            });
        }
    }
    bail!("the repository does not know this worktree")
}

pub(crate) struct Place {
    pub git_dir: PathBuf,
    folder: PathBuf,
}

impl Place {
    pub fn command(&self, arguments: &[&str]) -> std::process::Command {
        let mut command = command(&self.folder, arguments);
        command
            .env("GIT_DIR", &self.git_dir)
            .env("GIT_WORK_TREE", &self.folder);
        command
    }

    async fn git(&self, arguments: &[&str]) -> Result<String> {
        output_of(self.command(arguments), arguments[0], LOCAL_TIMEOUT).await
    }

    async fn bytes(&self, arguments: &[&str]) -> Result<Vec<u8>> {
        bytes_of(self.command(arguments), arguments[0], LOCAL_TIMEOUT).await
    }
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

/// Keeps a file in this folder out of commits, without a change to the repository's own
/// files. Does nothing outside a repository.
pub(crate) fn exclude(folder: &Path, name: &str) -> Result<()> {
    let ask = ["rev-parse", "--show-prefix", "--git-path", "info/exclude"];
    let output = command(folder, &ask).output()?;
    if !output.status.success() {
        return Ok(());
    }
    let text = String::from_utf8(output.stdout)?;
    let (prefix, path) = text.trim_end().split_once('\n').context("no such path")?;
    let path = folder.join(path);
    let line = format!("/{prefix}{name}");
    let known = std::fs::read_to_string(&path).unwrap_or_default();
    if known.lines().any(|known| known == line) {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let start = if known.is_empty() || known.ends_with('\n') {
        ""
    } else {
        "\n"
    };
    let mut file = std::fs::File::options()
        .append(true)
        .create(true)
        .open(&path)?;
    std::io::Write::write_all(&mut file, format!("{start}{line}\n").as_bytes())?;
    Ok(())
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
    if let Ok(place) = worktree_place(repository, folder).await
        && place
            .git(&["symbolic-ref", "HEAD"])
            .await
            .is_ok_and(|head| head == reference)
        && place
            .git(&STATUS)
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
    // What is on origin belongs to someone, and a pull request from it would seem to be
    // the task's own.
    if commit(format!("refs/remotes/origin/{branch}"))
        .await
        .is_ok()
    {
        bail!("there already is a branch called {branch} on origin");
    }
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

/// What would be lost if the worktree was removed.
pub async fn unpushed(repository: &Path, folder: &Path) -> Result<Option<KeptWorktree>> {
    let place = worktree_place(repository, folder).await?;
    // Before the words, so that a change in between counts as a change.
    let snapshot = snapshot(&place).await?;
    let changes = place.git(&STATUS).await?;
    let commits = ["rev-list", "--count", "HEAD", "--not", "--remotes"];
    let commits = place.git(&commits).await?;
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
    Ok((!parts.is_empty()).then(|| KeptWorktree {
        message: format!("It has {}.", parts.join(" and ")),
        snapshot,
    }))
}

/// Different after any change to what is not committed, and after new commits. Goes by when
/// files changed instead of reading them all. Nothing if there are submodules: their changes
/// are not looked at, and removing by force would lose them.
async fn snapshot(place: &Place) -> Result<Option<String>> {
    let index = place.bytes(&["ls-files", "--stage", "-z"]).await?;
    let mut entries = index.split(|byte| *byte == 0);
    let modules = std::fs::read_dir(place.git_dir.join("modules"));
    if entries.any(|entry| entry.starts_with(b"160000 "))
        || modules.is_ok_and(|mut modules| modules.next().is_some())
    {
        return Ok(None);
    }
    let head = place.bytes(&["rev-parse", "HEAD"]).await?;
    let mut list = STATUS.to_vec();
    list.extend(["-z", "--no-renames", "--untracked-files=all"]);
    let status = place.bytes(&list).await?;
    let folder = place.folder.clone();
    let files = tokio::task::spawn_blocking(move || {
        let mut hash = Sha256::new();
        for part in [&index, &head, &status] {
            hash.update((part.len() as u64).to_le_bytes());
            hash.update(part);
        }
        // Two letters and a space, then the path.
        for entry in status.split(|byte| *byte == 0).filter(|it| it.len() > 3) {
            add_file(&mut hash, &folder.join(OsStr::from_bytes(&entry[3..])))?;
        }
        anyhow::Ok(hex(&hash.finalize()))
    });
    Ok(Some(files.await??))
}

/// Never follows links. A folder is listed as one entry if it is a repository of its own.
fn add_file(hash: &mut Sha256, path: &Path) -> Result<()> {
    let about = match path.symlink_metadata() {
        Ok(about) => about,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    hash.update(path.as_os_str().as_bytes());
    let numbers = [
        about.ino() as i64,
        about.len() as i64,
        about.mode() as i64,
        about.mtime(),
        about.mtime_nsec(),
        about.ctime(),
        about.ctime_nsec(),
    ];
    hash.update([0]);
    for number in numbers {
        hash.update(number.to_le_bytes());
    }
    if about.is_dir() {
        let entries = std::fs::read_dir(path)?;
        let mut paths = entries
            .map(|entry| Ok(entry?.path()))
            .collect::<Result<Vec<_>>>()?;
        paths.sort();
        for path in paths {
            add_file(hash, &path)?;
        }
    }
    Ok(())
}

/// Without `force`, git itself refuses this when files changed. The branch stays.
pub async fn remove_worktree(repository: &Path, folder: &Path, force: bool) -> Result<()> {
    if !folder.exists() {
        git(repository, &["worktree", "prune"], LOCAL_TIMEOUT).await?;
        return Ok(());
    }
    let path = folder.to_str().context("the path is not valid text")?;
    let mut remove = vec!["worktree", "remove"];
    if force {
        remove.push("--force");
    }
    remove.push(path);
    git(repository, &remove, LOCAL_TIMEOUT).await?;
    Ok(())
}

/// Copies a repository into a new folder. Never asks for a password, because nobody would
/// see the question.
pub async fn clone(address: &str, folder: &Path) -> Result<()> {
    let parent = folder.parent().context("the folder has no parent")?;
    let path = folder.to_str().context("the path is not valid text")?;
    // The login of `gh`, if git has none of its own.
    let helper = find_program("gh", None).to_str().map(|gh| {
        let gh = gh.replace('\'', r"'\''");
        format!("credential.https://github.com.helper=!'{gh}' auth git-credential")
    });
    let mut arguments = Vec::new();
    if let Some(helper) = &helper {
        arguments.extend(["-c", helper]);
    }
    arguments.extend(["clone", "--quiet", "--", address, path]);
    output_of(command(parent, &arguments), "clone", CLONE_TIMEOUT).await?;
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

        // Someone else's branch is not taken over, also if it was only just pushed.
        run(
            &tree,
            &["push", "-q", origin_text, "HEAD:refs/heads/theirs"],
        )
        .await;
        let taken = add_worktree(&here, &place.join("theirs"), "theirs").await;
        assert!(taken.unwrap_err().to_string().contains("on origin"));
        assert!(!place.join("theirs").exists());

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
