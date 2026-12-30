use serde::{Deserialize, Serialize};
use typeshare::typeshare;

use crate::{AgentId, ChatId, ChatSettings, ProjectId, TaskId, Timestamp, TurnId};

/// A chat with an agent. The chat belongs to Skipper, not to the agent.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Chat {
    pub id: ChatId,
    /// Missing for a quick chat.
    pub project_id: Option<ProjectId>,
    /// Only set together with the project. The project's own chat has no task.
    pub task_id: Option<TaskId>,
    pub title: String,
    /// The agent that gets the next message.
    pub agent_id: AgentId,
    /// Takes over when the running turn has ended.
    pub next_agent_id: Option<AgentId>,
    /// A change counts from the next message.
    pub settings: ChatSettings,
    /// The folder on the server that the agent works in.
    pub folder: String,
    pub status: ChatStatus,
    pub archived: bool,
    /// How full the agent's context is, if it reports that.
    pub context: Option<ContextUsage>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[typeshare]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ChatStatus {
    Idle,
    Working,
    /// A request is open, or the chat waits until a repository is trusted.
    NeedsYou,
    /// The agent could not go on by itself. A new message starts it again.
    Failed,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextUsage {
    #[typeshare(serialized_as = "U53")]
    pub used_tokens: u64,
    #[typeshare(serialized_as = "U53")]
    pub size_tokens: u64,
    /// What the conversation has cost so far, for agents that charge per use.
    pub cost: Option<Cost>,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Cost {
    pub amount: f64,
    /// ISO 4217, such as `USD`.
    pub currency: String,
}

/// One stretch of work by an agent. A turn does not always follow a user message.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Turn {
    pub id: TurnId,
    pub chat_id: ChatId,
    pub agent_id: AgentId,
    pub started_by: TurnStart,
    pub started_at: Timestamp,
    /// Missing while the turn is running.
    pub end: Option<TurnEnd>,
}

#[typeshare]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TurnStart {
    /// The user sent a message.
    Message,
    /// The agent started by itself, for example when a background shell ended.
    Agent,
    /// The agent continued after it was cut off.
    Recovery,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnEnd {
    pub reason: TurnEndReason,
    pub at: Timestamp,
    /// What went wrong, in words for the user.
    pub message: Option<String>,
}

#[typeshare]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TurnEndReason {
    Finished,
    /// The user interrupted it.
    Interrupted,
    MaxTokens,
    MaxRequests,
    Refused,
    /// The agent reported an error.
    Failed,
    /// The agent's process ended during the turn.
    AgentLost,
}
