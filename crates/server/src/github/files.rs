//! Reads what changed in a pull request, as GitHub shows it.

use serde::Deserialize;
use skipper_protocol::{
    ChangedFile, FileChange, FileChangeContent, FileChangeKind, GitHubRepository, TextChange,
};

use super::gh::{Gh, Problem};
use crate::changes::{MAX_CHANGE_BYTES, MAX_FILES, read_patch};

const PAGE: usize = 100;
/// The hash that git gives a file without content.
const EMPTY: &str = "e69de29bb2d1d6434b8b29ae775ad8c2e48c5391";

#[derive(Deserialize)]
struct File {
    /// Missing for a file whose content GitHub does not know.
    sha: Option<String>,
    filename: String,
    previous_filename: Option<String>,
    status: String,
    additions: u32,
    deletions: u32,
    /// Missing when it is not text or too large.
    patch: Option<String>,
}

/// Returns the files in the order of their paths, and whether there are more.
pub async fn changes_in(
    gh: &Gh,
    repository: &GitHubRepository,
    number: u32,
) -> Result<(Vec<FileChange>, bool), Problem> {
    let path = format!("/repos/{}/pulls/{number}/files", repository.name);
    let mut files = Vec::new();
    let mut has_more = true;
    while has_more && files.len() < MAX_FILES {
        let page = (files.len() / PAGE + 1).to_string();
        let parameters = [("per_page", "100"), ("page", page.as_str())];
        let reply = gh.get(&repository.host, &path, &parameters, None).await?;
        let body = reply.map(|reply| reply.body).unwrap_or_default();
        let new: Vec<File> = serde_json::from_value(body)
            .map_err(|error| Problem::Refused(format!("Skipper cannot read it: {error}")))?;
        has_more = new.len() == PAGE;
        files.extend(new.into_iter().map(File::into_change));
    }
    files.sort_by(|one, other| one.file.path.cmp(&other.file.path));
    Ok((files, has_more))
}

impl File {
    fn into_change(self) -> FileChange {
        let is_same_text = self.additions + self.deletions == 0;
        let is_plain = matches!(self.status.as_str(), "renamed" | "changed")
            || self.sha.as_deref() == Some(EMPTY);
        let content = match &self.patch {
            Some(patch) if patch.len() > MAX_CHANGE_BYTES => FileChangeContent::TooLarge,
            Some(patch) => read_patch(patch),
            None if !is_same_text => FileChangeContent::TooLarge,
            None if is_plain => FileChangeContent::Text(TextChange { hunks: Vec::new() }),
            None => FileChangeContent::Binary,
        };
        let is_text = content != FileChangeContent::Binary;
        FileChange {
            file: ChangedFile {
                kind: match self.status.as_str() {
                    "added" | "copied" => FileChangeKind::Added,
                    "removed" => FileChangeKind::Deleted,
                    "renamed" => FileChangeKind::Renamed,
                    _ => FileChangeKind::Modified,
                },
                old_path: (self.previous_filename).filter(|_| self.status == "renamed"),
                path: self.filename,
                added_lines: is_text.then_some(self.additions),
                removed_lines: is_text.then_some(self.deletions),
                uncommitted: false,
            },
            content,
        }
    }
}
