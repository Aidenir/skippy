use serde::{Deserialize, Serialize};
use typeshare::typeshare;

use crate::{ProjectId, TaskId, TicketId, Timestamp};

/// A piece of a project's work. Not called `Task`, because Swift already has one.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectTask {
    pub id: TaskId,
    pub project_id: ProjectId,
    /// Set for a subtask.
    pub parent_id: Option<TaskId>,
    pub title: String,
    /// What has to be done, in Markdown.
    pub description: String,
    /// The ticket may not have been read yet. Then there is no ticket with this id.
    pub ticket_id: Option<TicketId>,
    /// Worked out by the server from the task's agents, pull requests and ticket.
    pub status: TaskStatus,
    /// What an agent last reported, in one line.
    pub progress: Option<String>,
    /// Set when the user or an agent closed the task.
    pub closed: Option<TaskClosure>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[typeshare]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TaskStatus {
    NotStarted,
    Working,
    /// An agent asks something, or could not go on.
    NeedsYou,
    /// Work has begun, but no agent is busy and no pull request is open.
    Paused,
    /// A pull request is open.
    InReview,
    /// Every open pull request can be merged.
    ReadyToMerge,
    Done,
    Canceled,
}

#[typeshare]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TaskClosure {
    Done,
    Canceled,
}
