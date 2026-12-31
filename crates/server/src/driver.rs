//! What every kind of agent is translated to and from.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use skipper_protocol::{
    Agent, AgentId, AgentOptions, Answer, Attachment, ChatSettings, ContextUsage, ItemContent,
    ItemId, RequestContent, TurnEndReason, TurnStart,
};

use crate::asks_first::Act;
use crate::plan_limits::{LimitsAnswer, LimitsQuestion};

/// What an agent is told that takes over while another one was working.
pub const GO_ON_TEXT: &str = "Check what was finished, and continue where it left off.";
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

    fn launch(&self, start: &Start) -> Launch;

    /// What a new process is told first, for agents that need more than a command line.
    fn begin(&self, _start: &Start) -> Beginning {
        Beginning::default()
    }

    /// Messages wait until the agent is ready.
    fn phase(&self, _state: &Value) -> Phase {
        Phase::Ready
    }

    /// Translates one line of output. A line it cannot read should become a notice
    /// or be skipped, and must not stop the chat.
    fn read(&self, state: &mut Value, line: &str) -> Vec<AgentEvent>;

    /// How long an agent has to be quiet until its turn counts as over, for agents that do not
    /// always say so.
    fn settles_after(&self, _state: &Value) -> Option<Duration> {
        None
    }

    /// Ends the turn after that.
    fn settle(&self, _state: &mut Value) -> Vec<AgentEvent> {
        Vec::new()
    }

    /// The input that gives the agent a user message. It is sent as soon as the agent is
    /// ready, also during a turn. The agent has it once `AgentEvent::MessageTaken` arrives.
    ///
    /// Here and below, `state` is what the driver saved so far.
    fn message(&self, state: &Value, message: &Message) -> String;

    /// The input that changes the settings of a running agent, for agents that are told
    /// apart from the next message. The driver can say in `state` that it is not ready until
    /// the agent has confirmed them, and then messages wait for that.
    fn configure(&self, _state: &mut Value, _old: &ChatSettings, _new: &ChatSettings) -> String {
        String::new()
    }

    /// Whether the model also reads what follows a command like this one. Then it can be told
    /// what happened in the chat before it.
    fn command_takes_notes(&self, _text: &str) -> bool {
        false
    }

    /// The input that asks for a message that the agent has not read yet. It answers with
    /// `MessageReturned` or `MessageKept`.
    fn take_back(&self, _state: &Value, _id: &ItemId) -> Option<String> {
        None
    }

    /// How to ask for what the agent offers, without starting a chat or using the plan.
    fn ask_options(&self) -> Option<AskOptions> {
        None
    }

    /// What to ask after the last line, for agents that tell one thing at a time.
    fn ask_more(&self, _heard: &mut Value, _folder: &str) -> Option<String> {
        None
    }

    /// Finds the answer to that in the output. `heard` is what the driver keeps between
    /// lines, for agents that answer in parts.
    fn read_options(&self, _heard: &mut Value, _line: &str) -> Option<AgentOptions> {
        None
    }

    /// How to ask a small, fast model about one message. It gets no tools and nothing else to
    /// see, and writes its answer as plain text. Without this, Skipper asks the user.
    fn judge(&self, _instructions: &str, _message: &str) -> Option<Judge> {
        None
    }

    /// The input that answers a request. `key` is the agent's own name for it.
    fn answer(&self, state: &Value, key: &str, content: &RequestContent, answer: &Answer)
    -> String;

    /// The input that interrupts the running turn.
    fn interrupt(&self, state: &Value) -> String;

    /// The input that makes a resumed agent pick up the turn it was cut off in, for
    /// agents that do not do so by themselves. Either way a turn has to start, because
    /// the chat counts as working until then. The settings are the chat's.
    fn recover(&self, state: &Value, text: &str, settings: &ChatSettings) -> Option<String>;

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

/// What the user, or Skipper itself, writes to the agent.
#[derive(Debug, Clone)]
pub struct Message<'a> {
    pub id: &'a ItemId,
    pub text: &'a str,
    pub files: Vec<SentFile>,
    pub settings: &'a ChatSettings,
}

/// An agent sees these pictures right away. It has to open other files itself.
const PICTURES: [&str; 4] = ["image/png", "image/jpeg", "image/gif", "image/webp"];
/// Larger ones do not fit in a request to a model.
const MAX_PICTURE_BYTES: u64 = 3_750_000;

impl Message<'_> {
    pub fn pictures(&self) -> impl Iterator<Item = &SentFile> {
        self.files.iter().filter(|file| {
            PICTURES.contains(&file.attachment.mime_type.as_str())
                && file.attachment.size_bytes <= MAX_PICTURE_BYTES
        })
    }

    /// The text, and where the files are. Also for pictures, because an agent may want to
    /// copy one.
    pub fn text_with_files(&self) -> String {
        if self.files.is_empty() {
            return self.text.to_owned();
        }
        let mut text = format!("{}\n\nThe user attached these files:", self.text);
        for file in &self.files {
            text.push_str(&format!(
                "\n- {}: {}",
                file.attachment.name,
                file.path.display()
            ));
        }
        text.trim_start().to_owned()
    }
}

#[derive(Debug, Clone)]
pub struct SentFile {
    pub attachment: Attachment,
    /// Where the agent can read it.
    pub path: PathBuf,
}

#[derive(Debug, Clone)]
pub struct Judge {
    /// Its folder is ignored.
    pub launch: Launch,
    /// All of its input, which ends after this.
    pub input: String,
}

#[derive(Debug, Clone)]
pub struct AskOptions {
    /// Its folder is ignored.
    pub launch: Launch,
    pub input: String,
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

/// What an agent is started for.
#[derive(Debug, Clone, Default)]
pub struct Start {
    pub folder: String,
    /// Continues an earlier conversation.
    pub resume: Option<String>,
    /// Missing when the agent is only asked something.
    pub project: Option<ProjectStart>,
    pub settings: ChatSettings,
    /// The folder with the files that users send, which the agent may read.
    pub attachments: String,
}

#[derive(Debug, Clone)]
pub struct ProjectStart {
    /// A chat outside a project. It only gets the tools for what the user allows.
    pub is_quick: bool,
    /// Goes beside the agent's own instructions, not in place of them.
    pub instructions: String,
    pub tools: ToolServer,
}

/// Skipper's own tools, as a server for the Model Context Protocol that the agent starts.
#[derive(Debug, Clone)]
pub struct ToolServer {
    pub program: String,
    pub arguments: Vec<String>,
    /// Holds the agent's key, which must not end up in the arguments of a program.
    pub environment: BTreeMap<String, String>,
    /// The same in the usual `mcpServers` form, in a file only the user can read.
    pub file: String,
}

impl ProjectStart {
    /// The instructions in a file only the user can read, for agents that want them so.
    pub fn instructions_file(&self) -> PathBuf {
        Path::new(&self.tools.file).with_file_name("instructions.md")
    }
}

impl ToolServer {
    pub fn to_json(&self) -> Value {
        serde_json::json!({ "mcpServers": { "skipper": {
            "command": self.program,
            "args": self.arguments,
            "env": self.environment,
        }}})
    }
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
    /// The agent let go of a message without reading it.
    MessageReturned {
        id: ItemId,
    },
    /// The agent was asked for a message that it had read already.
    MessageKept {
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
