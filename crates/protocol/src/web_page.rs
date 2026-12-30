use serde::{Deserialize, Serialize};
use typeshare::typeshare;

use crate::{ChatId, ProjectId, TaskId, TerminalId, WebPageId};

/// A web page that something in a chat or a terminal offers, such as a site in development.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebPage {
    pub id: WebPageId,
    pub project_id: Option<ProjectId>,
    pub task_id: Option<TaskId>,
    /// The chat whose agent started it.
    pub chat_id: Option<ChatId>,
    /// The terminal it was started in.
    pub terminal_id: Option<TerminalId>,
    pub port: u16,
    /// Only the server's own machine can open it.
    pub only_local: bool,
    /// False once it is gone. A client can forget it.
    pub open: bool,
}
