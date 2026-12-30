use serde::{Deserialize, Serialize};
use typeshare::typeshare;

use crate::{ChatId, ItemId, ProjectId, PullRequestId, TaskId, TicketId, Timestamp};

/// Best match first.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchResults {
    pub results: Vec<SearchResult>,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchResult {
    pub target: SearchTarget,
    /// The title of what was found. For a message, that of its chat.
    pub title: Vec<SearchText>,
    /// The part of the text that matches, when it is not the title.
    pub excerpt: Option<Vec<SearchText>>,
    pub updated_at: Timestamp,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "camelCase")]
pub enum SearchTarget {
    Project(ProjectId),
    Task(TaskId),
    Chat(ChatId),
    Message(MessageTarget),
    Ticket(TicketId),
    PullRequest(PullRequestId),
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MessageTarget {
    pub chat_id: ChatId,
    pub item_id: ItemId,
    /// The item's place in the chat, to read the items around it.
    #[typeshare(serialized_as = "U53")]
    pub position: u64,
}

/// A piece of a text. All pieces together are the whole.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchText {
    pub text: String,
    /// The user searched for this piece.
    pub matches: bool,
}
