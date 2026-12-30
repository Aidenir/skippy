use serde::{Deserialize, Serialize};
use typeshare::typeshare;

use crate::{GitHubRepository, ProjectId, PullRequestId, TaskId, Timestamp};

/// A pull request on GitHub, as Skipper last read it.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequest {
    pub id: PullRequestId,
    pub project_id: ProjectId,
    pub task_id: Option<TaskId>,
    pub repository: GitHubRepository,
    pub number: u32,
    pub url: String,
    /// Missing until GitHub has been read.
    pub details: Option<PullRequestDetails>,
    /// Why GitHub does not show this pull request, in words for the user.
    pub problem: Option<String>,
    /// The user's command to merge, until it is merged.
    pub merge: Option<MergeProgress>,
    pub updated_at: Timestamp,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestDetails {
    pub title: String,
    pub state: PullRequestState,
    pub draft: bool,
    pub branch: String,
    pub target_branch: String,
    /// The hash of the latest commit.
    pub commit: String,
    pub checks: Vec<Check>,
    pub open_comments: Vec<ReviewComment>,
    /// Why it cannot be merged yet. An open pull request with none is ready.
    pub blockers: Vec<MergeBlocker>,
    /// What the repository allows.
    pub merge_methods: Vec<MergeMethod>,
    pub default_merge_method: Option<MergeMethod>,
}

#[typeshare]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PullRequestState {
    Open,
    Merged,
    Closed,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Check {
    pub name: String,
    pub status: CheckStatus,
    pub url: Option<String>,
    /// GitHub does not allow merging without it.
    pub required: bool,
}

#[typeshare]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CheckStatus {
    Running,
    Passed,
    Failed,
}

/// A review thread that is not resolved.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewComment {
    pub author: String,
    pub text: String,
    pub path: Option<String>,
    pub line: Option<u32>,
    pub url: String,
}

#[typeshare]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MergeBlocker {
    Draft,
    ChecksNotStarted,
    ChecksRunning,
    ChecksFailed,
    ChangesRequested,
    ReviewNeeded,
    OpenComments,
    Conflicts,
    BehindTarget,
    /// Another rule on GitHub.
    OtherRule,
    /// GitHub is still working it out.
    Unknown,
}

#[typeshare]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MergeMethod {
    Merge,
    Squash,
    Rebase,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "camelCase")]
pub enum MergeProgress {
    /// Saved, and on its way to GitHub.
    Requested,
    /// Not merged, with the reason in words for the user.
    Failed(MergeFailure),
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeFailure {
    pub message: String,
}
