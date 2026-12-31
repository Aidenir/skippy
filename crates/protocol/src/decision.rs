use serde::{Deserialize, Serialize};
use typeshare::typeshare;

use crate::{DecisionId, ProjectId, PullRequestId, QuestionOption, TaskId, Timestamp};

/// Something Skipper itself asks the user. What agents ask is a `Request`.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Decision {
    pub id: DecisionId,
    pub kind: DecisionKind,
    /// The question, in one line.
    pub text: String,
    /// What the user should know to answer, in Markdown.
    pub details: Option<String>,
    /// What someone else wrote that this is about. Shown as their words, not Skipper's.
    pub quote: Option<Quote>,
    /// The words of several people, if the question is about all of them. `quote` is missing
    /// then. Each must be shown with its author. `details` only has links to them then, for
    /// clients that do not know this list, and is not shown beside it.
    #[serde(default)]
    pub quotes: Vec<Quote>,
    /// The first one is what Skipper suggests.
    pub options: Vec<QuestionOption>,
    pub project_id: Option<ProjectId>,
    pub task_id: Option<TaskId>,
    pub pull_request_id: Option<PullRequestId>,
    pub created_at: Timestamp,
    pub state: DecisionState,
}

/// What a decision is about. A client can show any of them in the same way.
#[typeshare]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DecisionKind {
    /// The automatic fixes of a pull request did not help.
    FixesFailed,
    /// An agent wants to do more than the user asked for.
    WiderScope,
    /// A pull request has conflicts with its target branch.
    Conflicts,
    /// Someone who cannot push commented on a pull request.
    OutsideComment,
    /// An agent wants to start a ticket outside the project's own.
    RelatedTicket,
    /// Automatic work is paused, because the plan with an agent is used up.
    PlanLimit,
    Other,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Quote {
    pub author: String,
    pub text: String,
    pub url: Option<String>,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "camelCase")]
pub enum DecisionState {
    Open,
    Answered(DecisionAnswer),
    /// It no longer matters, for example because the pull request was closed.
    Withdrawn,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DecisionAnswer {
    pub option_id: String,
}
