use serde::{Deserialize, Serialize};
use typeshare::typeshare;

use crate::{ProjectId, RepositoryId, TaskId, Timestamp, WorktreeId};

/// A separate checkout that agents work in. Skipper makes and removes them.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Worktree {
    pub id: WorktreeId,
    pub project_id: ProjectId,
    pub task_id: Option<TaskId>,
    pub repository_id: RepositoryId,
    pub folder: String,
    pub branch: String,
    pub state: WorktreeState,
    /// Missing when the repository has no setup command.
    pub setup: Option<WorktreeSetup>,
    pub created_at: Timestamp,
}

/// How the repository's setup command went.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "camelCase")]
pub enum WorktreeSetup {
    Running,
    Done,
    Failed(SetupFailure),
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetupFailure {
    pub message: String,
    /// The last part of what the command printed.
    pub output: String,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "camelCase")]
pub enum WorktreeState {
    Creating,
    Ready,
    /// The work is over, but the worktree has something that is not pushed.
    Kept(KeptWorktree),
    /// It could not be made.
    Failed(WorktreeFailure),
    /// A client can forget it.
    Removed,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeptWorktree {
    /// What is not pushed, in words for the user.
    pub message: String,
    /// Stands for exactly what would get lost, for `RemoveWorktree.discard`. Missing if the
    /// worktree cannot be removed that way.
    pub snapshot: Option<String>,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeFailure {
    pub message: String,
}
