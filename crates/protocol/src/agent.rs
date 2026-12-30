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
    /// The agent can take in files and images that are sent with a message.
    pub attachments: bool,
    /// A message it has not taken in yet can still be edited or removed.
    pub edit_waiting: bool,
    /// The agent can propose a plan before it changes anything.
    pub plan_first: bool,
    /// How freely it can be told to act.
    pub access: Vec<Access>,
}

/// How freely an agent acts. Whatever it may not do by itself, it asks for.
#[typeshare]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Access {
    /// Asks before every change.
    Ask,
    /// Changes files in the chat's folder freely, and asks for the rest.
    Folder,
    /// Never asks. No server offers this yet.
    Full,
}

/// How an agent works in a chat.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatSettings {
    /// The id of a model. The agent's own default when missing.
    pub model: Option<String>,
    /// One of the model's effort levels. The agent's own default when missing.
    pub effort: Option<String>,
    pub access: Access,
    /// The agent proposes a plan and waits until the user agrees.
    pub plan_first: bool,
}

impl Default for ChatSettings {
    fn default() -> Self {
        Self {
            model: None,
            effort: None,
            access: Access::Folder,
            plan_first: false,
        }
    }
}

/// What an agent offers right now, in its own words. It can change with every update of
/// the agent, so clients ask again now and then.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentOptions {
    pub models: Vec<Model>,
    pub commands: Vec<AgentCommand>,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Model {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    /// From low to high. Empty when the effort cannot be chosen.
    pub effort_levels: Vec<String>,
    pub default_effort: Option<String>,
    /// The agent uses this one when no model is chosen.
    pub is_default: bool,
}

/// A command or skill of the agent. A message that starts with `/` and the name runs it.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentCommand {
    /// Without the slash.
    pub name: String,
    pub description: String,
    /// What to write after the name, such as `[file]`.
    pub argument_hint: Option<String>,
}
