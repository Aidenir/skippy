//! What every kind of agent is translated to and from.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use skipper_protocol::{
    Agent, AgentId, Answer, ContextUsage, ItemContent, ItemId, RequestContent, TurnEndReason,
    TurnStart,
};

use crate::asks_first::Act;
use crate::plan_limits::{LimitsAnswer, LimitsQuestion};

/// What an agent is told after it was cut off, if it has to be told to go on.
pub const RECOVERY_TEXT: &str = "You were interrupted because your process ended. Commands that \
    were running have stopped. Check what was finished, and continue where you left off.";

/// Translates between one kind of agent and Skipper.
///
/// A driver keeps nothing in memory. What it needs to remember goes in `state`,
/// which is saved together with the events, so another server process can carry on
/// at the exact same line.
pub trait Driver: Send + Sync {
    fn agent(&self) -> Agent;

    /// How to start the agent. `resume` continues an earlier conversation.
    fn launch(&self, folder: &str, resume: Option<&str>) -> Launch;

    /// What a new process is told first, for agents that need more than a command line.
    fn begin(&self, _folder: &str, _resume: Option<&str>) -> Beginning {
        Beginning::default()
    }

    /// Messages wait until the agent is ready.
    fn phase(&self, _state: &Value) -> Phase {
        Phase::Ready
    }

    /// Translates one line of output. A line it cannot read should become a notice
    /// or be skipped, and must not stop the chat.
    fn read(&self, state: &mut Value, line: &str) -> Vec<AgentEvent>;

    /// The input that gives the agent a user message. It is sent as soon as the agent is
    /// ready, also during a turn. The agent has it once `AgentEvent::MessageTaken` arrives.
    ///
    /// Here and below, `state` is what the driver saved so far.
    fn message(&self, state: &Value, id: &ItemId, text: &str) -> String;

    /// The input that answers a request. `key` is the agent's own name for it.
    fn answer(&self, state: &Value, key: &str, content: &RequestContent, answer: &Answer)
    -> String;

    /// The input that interrupts the running turn.
    fn interrupt(&self, state: &Value) -> String;

    /// The input that makes a resumed agent pick up the turn it was cut off in, for
    /// agents that do not do so by themselves. Either way a turn has to start, because
    /// the chat counts as working until then.
    fn recover(&self, state: &Value) -> Option<String>;

    /// How to ask for the limits of the user's plan, for agents that have them. `folder`
    /// is one where nothing of the user's is.
    fn limits_question(&self, _folder: &Path) -> Option<LimitsQuestion> {
        None
    }

    /// Nothing when this line is not the answer. The answer can be that there are none.
    fn read_limits(&self, _line: &str) -> Option<Option<LimitsAnswer>> {
        None
    }
}

#[derive(Debug, Clone, Default)]
pub struct Beginning {
    pub state: Value,
    pub input: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// The agent cannot take messages yet.
    Starting,
    Ready,
    /// The agent runs but is of no use, so its process has to end.
    Broken,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Launch {
    pub program: String,
    pub arguments: Vec<String>,
    pub environment: BTreeMap<String, String>,
    /// Variables of the server that the agent must not get.
    pub without: Vec<String>,
    pub folder: String,
}

/// Something an agent did. Keys are the agent's own names for things, and only have
/// to be unique within one run of the agent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum AgentEvent {
    /// The name that continues this conversation later.
    Conversation {
        resume_id: String,
    },
    /// The conversation it was told to continue is gone, so the next start is a new one.
    ConversationLost,
    TurnStarted {
        by: TurnStart,
    },
    TurnEnded {
        reason: TurnEndReason,
        message: Option<String>,
    },
    MessageTaken {
        id: ItemId,
    },
    /// The agent dropped a message it was given, so it has to be given again.
    MessageLost {
        id: ItemId,
    },
    /// Input that the driver itself wants to give.
    Send {
        input: String,
    },
    /// More text for a message or thought, which is created if it is new.
    Text {
        key: String,
        parent: Option<String>,
        thought: bool,
        text: String,
    },
    TextDone {
        key: String,
    },
    /// More output from a background shell.
    ShellOutput {
        key: String,
        text: String,
    },
    /// Creates or replaces an item.
    Item {
        key: String,
        parent: Option<String>,
        content: ItemContent,
    },
    Asked {
        key: String,
        /// The subagent that asks.
        parent: Option<String>,
        tool_call: Option<String>,
        content: RequestContent,
        /// What the agent would do, if the user can allow that once and for all. Empty for a
        /// real question.
        #[serde(default)]
        acts: Vec<Act>,
    },
    /// The agent no longer waits for an answer.
    Withdrawn {
        key: String,
    },
    Context {
        usage: ContextUsage,
    },
}

/// The agents this server offers.
#[derive(Clone, Default)]
pub struct Drivers(Vec<Arc<dyn Driver>>);

impl Drivers {
    pub fn add(&mut self, driver: impl Driver + 'static) {
        self.0.push(Arc::new(driver));
    }

    pub fn agents(&self) -> Vec<Agent> {
        self.0.iter().map(|driver| driver.agent()).collect()
    }

    pub fn find(&self, id: &AgentId) -> Option<Arc<dyn Driver>> {
        self.0
            .iter()
            .find(|driver| driver.agent().id == *id)
            .cloned()
    }

    pub fn get(&self, id: &AgentId) -> Result<Arc<dyn Driver>> {
        self.find(id)
            .ok_or_else(|| anyhow::anyhow!("the agent {} is not available", id.0))
    }
}
