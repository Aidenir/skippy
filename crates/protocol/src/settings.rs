use serde::{Deserialize, Serialize};
use typeshare::typeshare;

use crate::AgentId;

/// What the user chose for this server. All devices share it.
#[typeshare]
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerSettings {
    /// Where new chats start. Missing until the user picks one, because an agent changes
    /// files in its chat's folder without asking.
    pub start_folder: Option<String>,
    /// The agent that a client suggests for new chats and projects.
    pub default_agent_id: Option<AgentId>,
}
