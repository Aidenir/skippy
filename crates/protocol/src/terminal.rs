use serde::{Deserialize, Serialize};
use typeshare::typeshare;

use crate::{ProjectId, TaskId, TerminalId, Timestamp, WorktreeId};

/// A shell on the server. It keeps running when the app or the server stops.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Terminal {
    pub id: TerminalId,
    pub project_id: Option<ProjectId>,
    pub task_id: Option<TaskId>,
    pub title: String,
    /// Where it was opened.
    pub folder: String,
    pub columns: u16,
    pub rows: u16,
    pub state: TerminalState,
    pub created_at: Timestamp,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "camelCase")]
pub enum TerminalState {
    Running,
    /// The shell ended by itself.
    Exited(TerminalExit),
    /// The machine restarted, or the shell was killed from outside.
    Lost,
    /// The user closed it. A client can forget it.
    Closed,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalExit {
    /// Missing when a signal ended it.
    pub code: Option<i32>,
}

/// Where a terminal opens.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "camelCase")]
pub enum TerminalPlace {
    /// An absolute path on the server.
    Folder(String),
    Worktree(WorktreeId),
    /// The folder of the project's own chat.
    Project(ProjectId),
}

/// Starts sending a terminal's bytes on this connection, as binary frames.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AttachTerminal {
    pub terminal_id: TerminalId,
    /// Chosen by the client, and not in use on this connection. It names the
    /// terminal in the binary frames.
    pub channel: u32,
    /// How much output the client already has, to get only the rest. The server
    /// can start over instead.
    #[typeshare(serialized_as = "Option<U53>")]
    pub after: Option<u64>,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DetachTerminal {
    pub channel: u32,
}

/// Nothing more follows on this channel, and the client can use the number again.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalDetached {
    pub channel: u32,
    pub reason: DetachReason,
}

#[typeshare]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DetachReason {
    /// The client asked for it.
    Requested,
    /// The shell has ended, and all its output has been sent.
    Ended,
    NotFound,
    /// The channel is already in use, or this server has no terminals yet.
    Unsupported,
}
