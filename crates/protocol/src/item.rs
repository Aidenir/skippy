use serde::{Deserialize, Serialize};
use typeshare::typeshare;

use crate::{AgentId, Attachment, ChatId, ItemId, StandingAnswerNote, Timestamp, TurnId};

/// One entry in a chat.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub id: ItemId,
    pub chat_id: ChatId,
    /// Missing for a user message that no turn has picked up yet.
    pub turn_id: Option<TurnId>,
    /// The subagent item this belongs to. Missing for the main agent.
    pub parent_id: Option<ItemId>,
    /// Items are shown in this order. A waiting message moves when it is delivered.
    #[typeshare(serialized_as = "U53")]
    pub position: u64,
    pub created_at: Timestamp,
    pub content: ItemContent,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "camelCase")]
pub enum ItemContent {
    UserMessage(UserMessage),
    AgentMessage(AgentText),
    Thought(AgentText),
    ToolCall(ToolCall),
    Plan(Plan),
    Subagent(Subagent),
    Shell(BackgroundShell),
    AgentSwitch(AgentSwitch),
    StandingAnswer(StandingAnswerNote),
    /// Something Skipper or the agent tells the user, such as a restart.
    Notice(Notice),
    /// Agent output that has no form of its own here yet.
    Other(OtherContent),
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UserMessage {
    pub text: String,
    pub attachments: Vec<Attachment>,
    pub sender: Sender,
    pub delivery: Delivery,
}

/// Who wrote a message to the agent.
#[typeshare]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Sender {
    User,
    /// Skipper itself, such as a task's first message or a failing check.
    Skipper,
}

#[typeshare]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Delivery {
    /// Saved by the server, but the agent has not taken it in yet.
    Waiting,
    /// The agent has taken it in.
    Delivered,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentText {
    pub text: String,
    /// Anything the agent sent beside the text, such as an image.
    pub attachments: Vec<Block>,
    /// False while more text may be appended.
    pub complete: bool,
}

/// A piece of content from an agent or a tool.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "camelCase")]
pub enum Block {
    Text(TextBlock),
    Image(ImageBlock),
    Link(LinkBlock),
    Diff(DiffBlock),
    Other(OtherContent),
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextBlock {
    pub text: String,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageBlock {
    pub mime_type: String,
    /// Standard base64.
    pub data: String,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkBlock {
    pub uri: String,
    pub name: String,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffBlock {
    pub path: String,
    /// Missing for a new file.
    pub old_text: Option<String>,
    pub new_text: String,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OtherContent {
    /// The agent's own name for it.
    pub kind: String,
    /// The original, as JSON text.
    pub json: String,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolCall {
    /// The agent's own name for the tool, if it gives one.
    pub name: Option<String>,
    /// One line that says what the call does.
    pub title: String,
    pub kind: ToolKind,
    pub status: ToolStatus,
    pub content: Vec<Block>,
    pub locations: Vec<FileLocation>,
    /// The tool's input, as JSON text.
    pub input_json: Option<String>,
    /// The tool's output, as JSON text.
    pub output_json: Option<String>,
}

#[typeshare]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ToolKind {
    Read,
    Edit,
    Delete,
    Move,
    Search,
    Execute,
    Think,
    Fetch,
    SwitchMode,
    Other,
}

#[typeshare]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ToolStatus {
    /// Not started, for example because it waits for permission.
    Pending,
    Running,
    Succeeded,
    Failed,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileLocation {
    pub path: String,
    pub line: Option<u32>,
}

/// The agent's own to-do list. Each update replaces the whole list.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Plan {
    pub entries: Vec<PlanEntry>,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanEntry {
    pub text: String,
    pub priority: PlanPriority,
    pub status: PlanStatus,
}

#[typeshare]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PlanPriority {
    High,
    Medium,
    Low,
}

#[typeshare]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PlanStatus {
    Pending,
    InProgress,
    Completed,
}

/// An agent started by the chat's agent. Its own items have this item as parent.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Subagent {
    pub title: String,
    pub status: WorkStatus,
}

/// A command the agent left running beside its turn.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackgroundShell {
    pub command: String,
    pub status: WorkStatus,
    pub output: String,
    pub exit_code: Option<i32>,
}

#[typeshare]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WorkStatus {
    Running,
    Succeeded,
    Failed,
    /// Ended by the user, the agent or a crash.
    Stopped,
}

/// Another agent took over the chat.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentSwitch {
    pub from: AgentId,
    pub to: AgentId,
    /// What the new agent was told about the chat so far.
    pub brief: String,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Notice {
    pub level: NoticeLevel,
    pub text: String,
}

#[typeshare]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NoticeLevel {
    Info,
    Warning,
    Error,
}
