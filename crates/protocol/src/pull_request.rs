use serde::{Deserialize, Serialize};
use typeshare::typeshare;

use crate::{ChatId, GitHubRepository, ProjectId, PullRequestId, TaskId, Timestamp};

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
    /// What Skipper does about its problems. Missing when there is nothing to fix.
    pub fix: Option<AutomaticFix>,
    /// Set when it was merged, but not by the user in Skipper. Stays until the user has
    /// seen it.
    pub outside_merge: Option<OutsideMerge>,
    pub updated_at: Timestamp,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OutsideMerge {
    /// Whose account on GitHub merged it.
    pub account: Option<String>,
    pub at: Timestamp,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestDetails {
    pub title: String,
    pub state: PullRequestState,
    pub draft: bool,
    /// Who opened it, when it comes from a repository that the user cannot change. Skipper
    /// does nothing by itself about such a pull request.
    pub outsider: Option<String>,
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
    /// Agents act by themselves only on comments from people who can. False when unknown.
    pub author_can_push: bool,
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
    /// It comes from a repository that the user cannot change.
    FromOutside,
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

/// Skipper's work on what stands in the way of merging.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutomaticFix {
    pub state: FixState,
    /// What is being fixed.
    pub problems: Vec<FixProblem>,
    /// Counts from 1.
    pub attempt: u32,
    /// Skipper asks after this many.
    pub max_attempts: u32,
    /// Where the agent works on it.
    pub chat_id: Option<ChatId>,
}

#[typeshare]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FixState {
    /// It waits until the agent has finished something else, or may start again.
    Waiting,
    Working,
    /// The agent is done, and GitHub has not judged the result yet.
    Checking,
    /// A decision is open.
    NeedsYou,
    /// The user said to leave it.
    Stopped,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "camelCase")]
pub enum FixProblem {
    Check(FailedCheck),
    Comment(FixedComment),
    /// Only when the user asked for it.
    Conflicts,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FailedCheck {
    pub name: String,
    pub url: Option<String>,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FixedComment {
    pub author: String,
    pub url: String,
}
