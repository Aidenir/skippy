use serde::{Deserialize, Serialize};
use typeshare::typeshare;

use crate::{AgentId, ChatSettings};

/// What the user chose for this server. All devices share it.
#[typeshare]
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerSettings {
    /// Where new chats start. Missing until the user picks one, because an agent changes
    /// files in its chat's folder without asking.
    pub start_folder: Option<String>,
    /// All folders the user starts chats and projects in, with `start_folder` among them.
    /// Each has a file `SKIPPER.md` that says what the folder is about.
    #[serde(default)]
    pub start_folders: Vec<String>,
    /// The agent that a client suggests for new chats and projects.
    pub default_agent_id: Option<AgentId>,
    /// How new chats begin, for the agents where the user chose that.
    pub agent_defaults: Vec<AgentDefaults>,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentDefaults {
    pub agent_id: AgentId,
    pub settings: ChatSettings,
}
