use serde::{Deserialize, Serialize};
use typeshare::typeshare;

use crate::{ChatId, ItemId, LastingChoice, RequestId, Timestamp, TurnId};

/// Something an agent asked the user. It stays open until it is answered or
/// withdrawn, also when the server restarts.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Request {
    pub id: RequestId,
    pub chat_id: ChatId,
    pub turn_id: Option<TurnId>,
    /// The subagent item that asks. Missing when the main agent asks.
    pub subagent_id: Option<ItemId>,
    /// The tool call this is about.
    pub tool_call_id: Option<ItemId>,
    pub created_at: Timestamp,
    pub content: RequestContent,
    pub state: RequestState,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "camelCase")]
pub enum RequestContent {
    Permission(Permission),
    Questions(Questions),
    Plan(ProposedPlan),
}

/// What the agent would do. It changes nothing before the user agrees.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProposedPlan {
    /// Markdown.
    pub text: String,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Permission {
    /// What the agent wants to do, in one line.
    pub title: String,
    pub options: Vec<PermissionOption>,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PermissionOption {
    /// Unique within the request.
    pub id: String,
    pub label: String,
    pub kind: PermissionKind,
    /// Picking this one also gives this standing answer.
    pub lasting: Option<LastingChoice>,
}

#[typeshare]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PermissionKind {
    AllowOnce,
    AllowAlways,
    RejectOnce,
    RejectAlways,
}

/// One or more questions that are answered together.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Questions {
    pub questions: Vec<Question>,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Question {
    /// Unique within the request.
    pub id: String,
    pub text: String,
    pub options: Vec<QuestionOption>,
    /// More than one option can be picked.
    pub allows_several: bool,
    /// The user can answer in their own words.
    pub allows_text: bool,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuestionOption {
    /// Unique within the question.
    pub id: String,
    pub label: String,
    pub description: Option<String>,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "camelCase")]
pub enum RequestState {
    Open,
    Answered(Answer),
    /// The agent no longer needs an answer, for example because its turn ended.
    Withdrawn,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "camelCase")]
pub enum Answer {
    Permission(PermissionAnswer),
    Questions(QuestionsAnswer),
    Plan(PlanAnswer),
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanAnswer {
    /// Lets the agent begin, and turns `planFirst` off for the chat.
    pub approved: bool,
    /// What to change about the plan.
    pub note: Option<String>,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PermissionAnswer {
    pub option_id: String,
    /// Passed to the agent if it accepts a reason.
    pub note: Option<String>,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuestionsAnswer {
    /// One answer for each question.
    pub answers: Vec<QuestionAnswer>,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuestionAnswer {
    pub question_id: String,
    pub option_ids: Vec<String>,
    pub text: Option<String>,
}
