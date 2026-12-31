//! Reads what changed in a worktree, with git. Nothing in the worktree is touched.

use std::collections::{BTreeMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use skipper_protocol::{
    ChangedFile, ChangedFiles, ChangedLine, ChangesPlace, Failure, FailureReason, FileChange,
    FileChangeContent, FileChangeKind, Hunk, LineKind, PullRequest, PullRequestId, Query,
    QueryOutcome, TextChange, WorktreeId, WorktreeState,
};
use tokio::io::AsyncReadExt;

use crate::git::{Place, main_commit, worktree_place};
use crate::github::{changes_in, with_account};
use crate::runner::Server;

const TIMEOUT: Duration = Duration::from_secs(60);
pub(crate) const MAX_FILES: usize = 1000;
/// More than this is no use to read, and slow to show.
pub(crate) const MAX_CHANGE_BYTES: usize = 512 * 1024;
/// Git does not compare the text of files above this either.
const MAX_FILE_BYTES: u64 = 8 * 1024 * 1024;
const MAX_LIST_BYTES: usize = 32 * 1024 * 1024;

/// The user's and the repository's own settings do not change what this gets, and no
/// program they name is started to show a difference.
const DIFF: [&str; 11] = [
    "-c",
    "core.bigFileThreshold=8m",
    "diff",
    "--ignore-submodules=dirty",
    "--submodule=short",
    "--no-ext-diff",
    "--no-textconv",
    "--no-color",
    "--no-relative",
    "--find-renames",
    "--unified=3",
];

/// How many pull requests stay in memory, so that going through the files of one asks
/// GitHub only once.
const KEPT: usize = 4;

/// The files of the pull requests that were read last.
#[derive(Default)]
pub struct ReadChanges(Mutex<VecDeque<(Version, Arc<Changes>)>>);

/// The files in the order of their paths, and whether there are more.
type Changes = (Vec<FileChange>, bool);

/// The target can change without a new commit.
#[derive(Clone, PartialEq, Eq)]
struct Version {
    pull_request: PullRequestId,
    commit: String,
    target: String,
}

/// Answers `ChangedFiles` and `FileChange`.
pub async fn answer(server: &Server, query: &Query) -> Result<QueryOutcome> {
    let (place, path) = match query {
        Query::ChangedFiles(query) => (&query.place, None),
        Query::FileChange(query) => (&query.place, Some(query.path.as_str())),
        _ => bail!("this is not about changes"),
    };
    match place {
        ChangesPlace::Worktree(id) => in_worktree(server, id, path).await,
        ChangesPlace::PullRequest(id) => in_pull_request(server, id, path).await,
    }
}

async fn in_worktree(server: &Server, id: &WorktreeId, path: Option<&str>) -> Result<QueryOutcome> {
    let found = server.store.read(|tx| {
        let Some(worktree) = tx.worktree(id)? else {
            return Ok(None);
        };
        let repository = tx.repository(&worktree.repository_id)?;
        Ok(repository.map(|repository| (worktree, repository)))
    })?;
    let Some((worktree, repository)) = found else {
        return Ok(failed(
            FailureReason::NotFound,
            "There is no such worktree.",
        ));
    };
    let folder = Path::new(&worktree.folder);
    let is_there = matches!(
        worktree.state,
        WorktreeState::Ready | WorktreeState::Kept(_)
    );
    if !is_there || !folder.is_dir() {
        let message = "The worktree is not there.";
        return Ok(failed(FailureReason::WrongState, message));
    }
    let repository = Path::new(&repository.folder);
    Ok(match path {
        None => QueryOutcome::ChangedFiles(changed_files(repository, folder).await?),
        Some(path) => one_file(file_change(repository, folder, path).await?),
    })
}

async fn in_pull_request(
    server: &Server,
    id: &PullRequestId,
    path: Option<&str>,
) -> Result<QueryOutcome> {
    let Some(pull) = server.store.read(|tx| tx.pull_request(id))? else {
        let message = "There is no such pull request.";
        return Ok(failed(FailureReason::NotFound, message));
    };
    // The list is always read again, because it can change without a new commit: others
    // can merge a part of it.
    let changes = match pull_request_changes(server, &pull, path.is_some()).await? {
        Ok(changes) => changes,
        Err(message) => return Ok(failed(FailureReason::WrongState, &message)),
    };
    let (files, has_more) = &*changes;
    Ok(match path {
        None => QueryOutcome::ChangedFiles(ChangedFiles {
            files: files.iter().map(|change| change.file.clone()).collect(),
            has_more: *has_more,
        }),
        Some(path) => one_file(files.iter().find(|it| it.file.path == path).cloned()),
    })
}

/// Returns what is in the way, in words for the user, when GitHub does not show them.
async fn pull_request_changes(
    server: &Server,
    pull: &PullRequest,
    can_be_kept: bool,
) -> Result<Result<Arc<Changes>, String>> {
    let version = pull.details.as_ref().map(|details| Version {
        pull_request: pull.id.clone(),
        commit: details.commit.clone(),
        target: details.target_branch.clone(),
    });
    let kept = || {
        server
            .read_changes
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    };
    if can_be_kept
        && let Some(version) = &version
        && let Some((_, changes)) = kept().iter().find(|(kept, _)| kept == version)
    {
        return Ok(Ok(changes.clone()));
    }
    let gh = with_account(server, &server.github).await?;
    let changes = match changes_in(&gh, &pull.repository, pull.number).await {
        Ok(changes) => Arc::new(changes),
        Err(problem) => return Ok(Err(format!("GitHub does not show the changes: {problem}."))),
    };
    if let Some(version) = version {
        let mut kept = kept();
        kept.retain(|(old, _)| old.pull_request != version.pull_request);
        kept.push_front((version, changes.clone()));
        kept.truncate(KEPT);
    }
    Ok(Ok(changes))
}

fn one_file(change: Option<FileChange>) -> QueryOutcome {
    match change {
        Some(change) => QueryOutcome::FileChange(change),
        None => failed(FailureReason::NotFound, "This file did not change."),
    }
}

fn failed(reason: FailureReason, message: &str) -> QueryOutcome {
    QueryOutcome::Failed(Failure {
        reason,
        message: message.to_owned(),
    })
}

/// Everything since the branch left the main branch, also what is not committed.
pub async fn changed_files(repository: &Path, folder: &Path) -> Result<ChangedFiles> {
    let looked = Looked::at(repository, folder).await?;
    looked.files().await
}

/// Returns nothing when that file did not change.
pub async fn file_change(
    repository: &Path,
    folder: &Path,
    path: &str,
) -> Result<Option<FileChange>> {
    let looked = Looked::at(repository, folder).await?;
    let all = looked.files().await?;
    let Some(file) = all.files.into_iter().find(|file| file.path == path) else {
        return Ok(None);
    };
    let content = looked.content(&file).await?;
    Ok(Some(FileChange { file, content }))
}

/// Git leaves out files it does not know yet. So they are noted in a copy of its index,
/// where agents do not notice.
struct Looked<'a> {
    folder: &'a Path,
    place: Place,
    /// Where the branch left the main branch.
    base: String,
    index: tempfile::TempDir,
}

impl<'a> Looked<'a> {
    async fn at(repository: &Path, folder: &'a Path) -> Result<Self> {
        let main = main_commit(repository).await?;
        let index = tempfile::tempdir()?;
        let mut looked = Self {
            folder,
            place: worktree_place(repository, folder).await?,
            base: String::new(),
            index,
        };
        let base = looked.text(&["merge-base", "HEAD", &main]).await;
        // Without a common start, everything is new since the last commit.
        looked.base = match base {
            Ok(base) => base,
            Err(_) => looked.text(&["rev-parse", "--verify", "HEAD"]).await?,
        };
        let own = looked.place.git_dir.join("index");
        if own.exists() {
            tokio::fs::copy(&own, looked.index()).await?;
        }
        let note = ["add", "--intent-to-add", "--ignore-errors", "--", "."];
        // A file that cannot be read is no reason to show nothing.
        let _ = looked.run(&note, MAX_LIST_BYTES).await;
        Ok(looked)
    }

    fn index(&self) -> PathBuf {
        self.index.path().join("index")
    }

    async fn files(&self) -> Result<ChangedFiles> {
        let mut arguments = DIFF.to_vec();
        arguments.extend(["--raw", "--numstat", "-z", &self.base, "--"]);
        let output = self.whole(&arguments).await?;
        let mut files = read_list(&output)?;
        let has_more = files.len() > MAX_FILES;
        files.truncate(MAX_FILES);
        let uncommitted = self.uncommitted().await?;
        for file in &mut files {
            let is_open = |path: &String| uncommitted.contains(path);
            file.uncommitted = is_open(&file.path) || file.old_path.as_ref().is_some_and(is_open);
        }
        Ok(ChangedFiles { files, has_more })
    }

    async fn uncommitted(&self) -> Result<HashSet<String>> {
        let mut arguments = DIFF.to_vec();
        arguments.extend(["--no-renames", "--name-only", "-z", "HEAD", "--"]);
        let output = self.whole(&arguments).await?;
        Ok(texts(&output).map(str::to_owned).collect())
    }

    async fn content(&self, file: &ChangedFile) -> Result<FileChangeContent> {
        let now = std::fs::symlink_metadata(self.folder.join(&file.path));
        let before = file.old_path.as_ref().unwrap_or(&file.path);
        let before = self
            .text(&["cat-file", "-s", &format!("{}:{before}", self.base)])
            .await;
        let before = before.ok().and_then(|size| size.parse().ok()).unwrap_or(0);
        if now.map_or(0, |about| about.len()).max(before) > MAX_FILE_BYTES {
            return Ok(FileChangeContent::TooLarge);
        }
        let mut arguments = DIFF.to_vec();
        // A path also means everything in a folder of that name, so others can come before.
        let skip = format!("--skip-to={}", file.path);
        arguments.extend(["--patch", &skip, &self.base, "--", &file.path]);
        arguments.extend(file.old_path.as_deref());
        let (patch, is_cut) = self.run(&arguments, MAX_CHANGE_BYTES).await?;
        let patch = String::from_utf8_lossy(&patch);
        let own = first_file(&patch);
        if is_cut && own.len() == patch.len() {
            return Ok(FileChangeContent::TooLarge);
        }
        Ok(read_patch(own))
    }

    async fn text(&self, arguments: &[&str]) -> Result<String> {
        let output = self.whole(arguments).await?;
        Ok(String::from_utf8_lossy(&output).trim_end().to_owned())
    }

    async fn whole(&self, arguments: &[&str]) -> Result<Vec<u8>> {
        let (output, is_cut) = self.run(arguments, MAX_LIST_BYTES).await?;
        if is_cut {
            bail!("there are too many changes to list");
        }
        Ok(output)
    }

    /// Stops after `limit`, and returns whether git had more to say.
    async fn run(&self, arguments: &[&str], limit: usize) -> Result<(Vec<u8>, bool)> {
        let mut command = tokio::process::Command::from(self.place.command(arguments));
        let mut child = command
            .env("GIT_INDEX_FILE", self.index())
            .env("GIT_LITERAL_PATHSPECS", "1")
            .env("GIT_OPTIONAL_LOCKS", "0")
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()?;
        let mut output = Vec::new();
        let mut stdout = child.stdout.take().context("git has no output")?;
        let read = async {
            let mut start = (&mut stdout).take(limit as u64 + 1);
            start.read_to_end(&mut output).await?;
            if output.len() > limit {
                return Ok(None);
            }
            anyhow::Ok(Some(child.wait().await?))
        };
        let status = tokio::time::timeout(TIMEOUT, read)
            .await
            .context("git took too long")??;
        match status {
            None => Ok((output, true)),
            Some(status) if status.success() => Ok((output, false)),
            Some(_) => bail!("git could not read the changes"),
        }
    }
}

fn texts(output: &[u8]) -> impl Iterator<Item = &str> {
    // A name that is not valid text cannot be asked for, so it is left out.
    let parts = output.split(|byte| *byte == 0);
    parts.map(|part| std::str::from_utf8(part).unwrap_or_default())
}

/// Reads `--raw --numstat -z`. First comes an entry such as `:100644 100644 a1 b2 M` with
/// its path for every file, and then its numbers of lines. A renamed file has two paths.
fn read_list(output: &[u8]) -> Result<Vec<ChangedFile>> {
    let mut files: BTreeMap<String, ChangedFile> = BTreeMap::new();
    let mut parts = texts(output);
    while let Some(part) = parts.next() {
        if let Some(about) = part.strip_prefix(':') {
            let status = about.rsplit(' ').next().unwrap_or_default();
            let first = parts.next().context("a path is missing")?;
            let kind = match status.chars().next() {
                Some('A') => FileChangeKind::Added,
                Some('D') => FileChangeKind::Deleted,
                Some('R') => FileChangeKind::Renamed,
                _ => FileChangeKind::Modified,
            };
            let (path, old_path) = if kind == FileChangeKind::Renamed {
                let path = parts.next().context("a path is missing")?;
                (path, Some(first.to_owned()))
            } else {
                (first, None)
            };
            // During a merge, git lists a file with conflicts twice.
            if path.is_empty() || (status == "U" && files.contains_key(path)) {
                continue;
            }
            let file = ChangedFile {
                path: path.to_owned(),
                old_path,
                kind,
                added_lines: None,
                removed_lines: None,
                uncommitted: false,
            };
            files.insert(path.to_owned(), file);
        } else if let [added, removed, path] = part.splitn(3, '\t').collect::<Vec<_>>()[..] {
            let path = if path.is_empty() {
                parts.next();
                parts.next().context("a path is missing")?
            } else {
                path
            };
            if let Some(file) = files.get_mut(path) {
                // A dash when it is not text.
                file.added_lines = added.parse().ok();
                file.removed_lines = removed.parse().ok();
            }
        }
    }
    Ok(files.into_values().collect())
}

/// Others can follow, such as what is in a folder of the same name. A file that became a
/// link comes in two parts with the same first line.
fn first_file(patch: &str) -> &str {
    let first = patch.lines().next().unwrap_or_default();
    let mut starts = patch.match_indices("\ndiff --git ").map(|(at, _)| at + 1);
    let end = starts.find(|start| patch[*start..].lines().next() != Some(first));
    &patch[..end.unwrap_or(patch.len())]
}

/// Reads the patch of one file, from git or from GitHub.
pub(crate) fn read_patch(patch: &str) -> FileChangeContent {
    let mut hunks: Vec<Hunk> = Vec::new();
    // The names and modes at the top.
    let mut is_heading = true;
    for line in patch.lines() {
        if let Some(hunk) = read_hunk(line) {
            hunks.push(hunk);
            is_heading = false;
            continue;
        }
        is_heading |= line.starts_with("diff --git ");
        if is_heading && line.starts_with("Binary files ") {
            return FileChangeContent::Binary;
        }
        let Some(hunk) = hunks.last_mut().filter(|_| !is_heading) else {
            continue;
        };
        let kind = match line.chars().next() {
            Some('+') => LineKind::Added,
            Some('-') => LineKind::Removed,
            // Says that the file does not end with a line break.
            Some('\\') => continue,
            _ => LineKind::Unchanged,
        };
        hunk.lines.push(ChangedLine {
            kind,
            text: line.get(1..).unwrap_or_default().to_owned(),
        });
    }
    FileChangeContent::Text(TextChange { hunks })
}

/// Reads a line such as `@@ -12,3 +12,4 @@ fn main() {`.
fn read_hunk(line: &str) -> Option<Hunk> {
    let (place, heading) = line.strip_prefix("@@ -")?.split_once(" @@")?;
    let (old, new) = place.split_once(" +")?;
    let start = |range: &str| range.split(',').next()?.parse().ok();
    let heading = heading.trim();
    Some(Hunk {
        old_start: start(old)?,
        new_start: start(new)?,
        heading: (!heading.is_empty()).then(|| heading.to_owned()),
        lines: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_patch() {
        let patch = "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1,2 +1,2 @@ fn main() {\n \
                     same\n--- gone\n+@@ -1 +1 @@\r\n\n\\ No newline at end of file\n@@ -9 +9,0 @@\n-x\n";
        let FileChangeContent::Text(change) = read_patch(patch) else {
            panic!("it is text");
        };
        let line = |kind, text: &str| ChangedLine {
            kind,
            text: text.into(),
        };
        let expected = [
            Hunk {
                old_start: 1,
                new_start: 1,
                heading: Some("fn main() {".into()),
                lines: vec![
                    line(LineKind::Unchanged, "same"),
                    line(LineKind::Removed, "-- gone"),
                    line(LineKind::Added, "@@ -1 +1 @@"),
                    line(LineKind::Unchanged, ""),
                ],
            },
            Hunk {
                old_start: 9,
                new_start: 9,
                heading: None,
                lines: vec![line(LineKind::Removed, "x")],
            },
        ];
        assert_eq!(change.hunks, expected);
    }
}
