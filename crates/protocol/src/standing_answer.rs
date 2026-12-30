use serde::{Deserialize, Serialize};
use typeshare::typeshare;

use crate::{ChatId, ItemId, ProjectId, StandingAnswerId, TaskId, Timestamp};

/// Something Skipper asks about first, unless the user has said that it need not.
#[typeshare]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AskedFirst {
    /// Merging a pull request that is ready. One that is not ready is always asked about.
    Merge,
    PushToMainBranch,
    /// The rules on GitHub that protect a branch.
    ChangeBranchRules,
    /// Starting tickets outside the project's own ticket and its subtickets.
    RelatedTickets,
    /// Such as adding a repository to a project.
    WiderScope,
    /// Going on after the usual number of failed fixes.
    MoreFixAttempts,
    ReplyToReviewers,
    /// Automatic work past a plan's limit, which can cost extra.
    PaidUsage,
}

/// Where a standing answer counts. The narrowest one wins.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "camelCase")]
pub enum AnswerPlace {
    Chat(ChatId),
    Task(TaskId),
    Project(ProjectId),
    /// Everything on this server.
    Server,
}

/// The user's lasting answer to something Skipper would ask first. There is at most one
/// for each action and place.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StandingAnswer {
    pub id: StandingAnswerId,
    pub action: AskedFirst,
    pub place: AnswerPlace,
    /// False to ask first here, although a wider answer allows it.
    pub allowed: bool,
    /// What the user wrote in a chat. Missing when they chose it in an app.
    pub words: Option<UsersWords>,
    pub given_at: Timestamp,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsersWords {
    pub chat_id: ChatId,
    pub item_id: ItemId,
    pub text: String,
}

/// What the user can make lasting while they answer a question.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LastingChoice {
    pub action: AskedFirst,
    pub place: AnswerPlace,
}

/// Shows in a chat that a standing answer was given or taken back there.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StandingAnswerNote {
    /// As it was then. To undo it, remove it by its id.
    pub answer: StandingAnswer,
    pub removed: bool,
}

/// Gives a standing answer, or replaces the one for the same action and place.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetStandingAnswer {
    pub action: AskedFirst,
    pub place: AnswerPlace,
    pub allowed: bool,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoveStandingAnswer {
    pub standing_answer_id: StandingAnswerId,
}

/// It is gone, so a wider answer counts again, or Skipper asks.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StandingAnswerRemoved {
    pub standing_answer_id: StandingAnswerId,
}
