use serde::{Deserialize, Serialize};
use typeshare::typeshare;

use crate::AgentId;

/// A kind of agent this server can run.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Agent {
    pub id: AgentId,
    pub name: String,
    pub abilities: AgentAbilities,
}

/// What an agent can do. Clients hide controls for what it cannot.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentAbilities {
    /// A running turn can be interrupted.
    pub interrupt: bool,
    /// A message sent during a turn joins that turn. Otherwise it waits.
    pub steer: bool,
    /// The agent can continue a conversation after its process ended.
    pub resume: bool,
}
