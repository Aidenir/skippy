use serde::{Deserialize, Serialize};
use typeshare::typeshare;

use crate::{AgentId, Answer, ChatId, DeviceId, Item, ItemId, Request, RequestId, Timestamp, Turn};

/// Something the client wants done.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "camelCase")]
pub enum Command {
    CreateChat(CreateChat),
    RenameChat(RenameChat),
    ArchiveChat(ArchiveChat),
    SendMessage(SendMessage),
    Interrupt(Interrupt),
    AnswerRequest(AnswerRequest),
    RemoveDevice(RemoveDevice),
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateChat {
    pub agent_id: AgentId,
    /// An absolute path on the server.
    pub folder: String,
    /// Taken from the first message when missing.
    pub title: Option<String>,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RenameChat {
    pub chat_id: ChatId,
    pub title: String,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchiveChat {
    pub chat_id: ChatId,
    /// False brings the chat back.
    pub archived: bool,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SendMessage {
    pub chat_id: ChatId,
    pub text: String,
}

/// Interrupts the chat's running turn.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Interrupt {
    pub chat_id: ChatId,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnswerRequest {
    pub request_id: RequestId,
    pub answer: Answer,
}

/// Removes a paired device and cuts its connections.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoveDevice {
    pub device_id: DeviceId,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "camelCase")]
pub enum CommandOutcome {
    Done,
    ChatCreated(ChatCreated),
    /// The message is saved, so it survives a restart from here on.
    MessageSaved(MessageSaved),
    Failed(Failure),
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatCreated {
    pub chat_id: ChatId,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MessageSaved {
    pub item_id: ItemId,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Failure {
    pub reason: FailureReason,
    /// In words for the user.
    pub message: String,
}

#[typeshare]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FailureReason {
    NotFound,
    /// The values do not make sense, such as a folder that does not exist.
    Invalid,
    /// Not possible right now, such as answering a closed request.
    WrongState,
    /// The agent cannot do this.
    Unsupported,
    /// Something went wrong in the server.
    Internal,
}

/// Something the client wants to know, that is not in the event stream.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "camelCase")]
pub enum Query {
    ChatItems(ChatItemsQuery),
    Devices,
}

/// Asks for the newest items of a chat, or for those before a position.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatItemsQuery {
    pub chat_id: ChatId,
    #[typeshare(serialized_as = "Option<U53>")]
    pub before: Option<u64>,
    /// The server may return fewer.
    pub limit: u32,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "camelCase")]
pub enum QueryOutcome {
    ChatItems(ChatItems),
    Devices(Devices),
    Failed(Failure),
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatItems {
    pub chat_id: ChatId,
    /// Oldest first.
    pub items: Vec<Item>,
    /// The turns these items belong to, also those that ended.
    pub turns: Vec<Turn>,
    /// What the agent asked in those turns, also when it is answered. The newest page
    /// adds what is open, and what was asked outside a turn.
    pub requests: Vec<Request>,
    /// There are older items than these.
    pub has_more: bool,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Devices {
    pub devices: Vec<Device>,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Device {
    pub id: DeviceId,
    pub name: String,
    pub paired_at: Timestamp,
    pub last_used_at: Option<Timestamp>,
    /// This is the device that asked.
    pub is_this_device: bool,
}
