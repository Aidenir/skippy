use serde::{Deserialize, Serialize};
use typeshare::typeshare;

use crate::{PullRequestId, WorktreeId};

/// Where to read changes.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "camelCase")]
pub enum ChangesPlace {
    /// Everything since it left the main branch, also what is not committed.
    Worktree(WorktreeId),
    /// What GitHub shows for it.
    PullRequest(PullRequestId),
}

/// The files that differ. What changed in one is read separately.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangedFiles {
    /// In the order of their paths.
    pub files: Vec<ChangedFile>,
    /// There are more files than the server lists.
    pub has_more: bool,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangedFile {
    /// From the top folder of the repository.
    pub path: String,
    /// Set when the file was renamed.
    pub old_path: Option<String>,
    pub kind: FileChangeKind,
    /// Missing for a file that is not text.
    pub added_lines: Option<u32>,
    pub removed_lines: Option<u32>,
    /// Some of it is not committed. Always false in a pull request.
    pub uncommitted: bool,
}

#[typeshare]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FileChangeKind {
    Added,
    Modified,
    Deleted,
    Renamed,
}

/// What changed in one file.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileChange {
    pub file: ChangedFile,
    pub content: FileChangeContent,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "camelCase")]
pub enum FileChangeContent {
    /// Without hunks when only the name or the permissions changed.
    Text(TextChange),
    /// Not text, such as an image.
    Binary,
    TooLarge,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextChange {
    pub hunks: Vec<Hunk>,
}

/// Changed lines that are close together, with a few unchanged ones around them.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Hunk {
    /// The number of the first line in the old file. The other lines count on from it.
    pub old_start: u32,
    pub new_start: u32,
    /// What the lines are part of, such as a function, if git knows.
    pub heading: Option<String>,
    pub lines: Vec<ChangedLine>,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangedLine {
    pub kind: LineKind,
    /// Without the line break.
    pub text: String,
}

#[typeshare]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LineKind {
    Unchanged,
    Added,
    Removed,
}
