use serde::{Deserialize, Serialize};
use typeshare::typeshare;

use crate::{
    Chat, ChatId, Command, CommandId, CommandOutcome, Hello, Item, ItemId, LogId, Pair, Paired,
    Query, QueryId, QueryOutcome, Refused, Request, SignIn, Timestamp, Turn, Welcome,
};

/// Everything a client can send.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "camelCase")]
pub enum ClientMessage {
    Pair(Pair),
    SignIn(SignIn),
    /// Allowed once per connection, after signing in.
    Subscribe(Subscribe),
    Command(CommandCall),
    Query(QueryCall),
}

/// Everything a server can send.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "camelCase")]
pub enum ServerMessage {
    Hello(Hello),
    Paired(Paired),
    Welcome(Welcome),
    Refused(Refused),
    Snapshot(Snapshot),
    Event(Event),
    /// Everything up to the time of subscribing has been sent.
    CaughtUp,
    CommandResult(CommandResult),
    QueryResult(QueryResult),
}

/// Starts the event stream.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Subscribe {
    /// The last event the client saw. Missing on first use.
    pub after: Option<Cursor>,
}

/// A place in a server's event log.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Cursor {
    pub log_id: LogId,
    #[typeshare(serialized_as = "U53")]
    pub seq: u64,
}

/// Replaces everything the client knows about this server.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub cursor: Cursor,
    /// All chats, without their items.
    pub chats: Vec<Chat>,
    pub running_turns: Vec<Turn>,
    pub open_requests: Vec<Request>,
}

/// One numbered change. Numbers only go up, but can skip.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Event {
    #[typeshare(serialized_as = "U53")]
    pub seq: u64,
    pub at: Timestamp,
    pub change: Change,
}

/// Except for appended text, each change carries the whole new value.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "camelCase")]
pub enum Change {
    Chat(Chat),
    Turn(Turn),
    Item(Item),
    TextAppended(TextAppended),
    Request(Request),
}

/// Adds to the text of a message or thought, or to the output of a shell.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextAppended {
    pub chat_id: ChatId,
    pub item_id: ItemId,
    pub text: String,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandCall {
    pub id: CommandId,
    pub command: Command,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandResult {
    pub id: CommandId,
    pub outcome: CommandOutcome,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueryCall {
    pub id: QueryId,
    pub query: Query,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueryResult {
    pub id: QueryId,
    pub outcome: QueryOutcome,
}
