//! What an agent offers. The protocol only tells that about a conversation, so asking opens
//! one that is deleted right after.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use skipper_protocol::{AgentCommand, AgentOptions, ChatSettings, Model, Timestamp};

use crate::acp_driver::{EFFORT, INITIALIZE, MODEL, OPEN, USUAL_EFFORT, call, set_option};
use crate::store::now;

const DELETE: &str = "delete";
/// Which efforts a model has is only known once it is picked. More than these would take
/// too long.
const MAX_ASKED: usize = 100;
/// The same on a slow machine, well before Skipper stops waiting for the list.
const MAX_ASKING_MS: Timestamp = 12_000;

fn text(value: &Value) -> Option<String> {
    let text = value.as_str()?.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

fn list(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

fn option<'a>(answer: &'a Value, category: &str) -> &'a Value {
    let mut options = list(&answer["configOptions"]);
    let found = options.find(|option| option["category"] == category);
    found.unwrap_or(&Value::Null)
}

/// The names of the settings for the model and the effort, and what they are now.
fn current(answer: &Value, category: &str) -> Option<(String, String)> {
    let option = option(answer, category);
    Some((text(&option["id"])?, text(&option["currentValue"])?))
}

const MODEL_CATEGORY: &str = "model";
const EFFORT_CATEGORY: &str = "thought_level";

/// The choices of a setting. They can come in groups.
fn choices(option: &Value) -> Vec<&Value> {
    list(&option["options"])
        .flat_map(|choice| match choice["options"].as_array() {
            Some(group) => group.iter().collect(),
            None => vec![choice],
        })
        .collect()
}

pub fn commands(update: &Value) -> Vec<AgentCommand> {
    let commands = list(&update["availableCommands"]).filter_map(|command| {
        Some(AgentCommand {
            name: text(&command["name"])?,
            description: text(&command["description"]).unwrap_or_default(),
            argument_hint: text(&command["input"]["hint"]),
        })
    });
    commands.collect()
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Heard {
    can_delete: bool,
    /// What to ask next.
    next: Option<Step>,
    session: String,
    model_option: String,
    models: Vec<Model>,
    /// How many models were asked about.
    asked: usize,
    /// When it began to ask about them.
    began: Timestamp,
    commands: Vec<AgentCommand>,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
enum Step {
    Open,
    PickModel,
    Delete,
}

impl Heard {
    pub fn change<T>(saved: &mut Value, change: impl FnOnce(&mut Self) -> T) -> T {
        let mut heard = Self::deserialize(&*saved).unwrap_or_default();
        let result = change(&mut heard);
        *saved = json!(heard);
        result
    }

    pub fn next_question(&mut self, folder: &str) -> Option<String> {
        Some(match self.next.take()? {
            Step::Open => {
                let params = json!({ "cwd": folder, "mcpServers": [] });
                call(OPEN, "session/new", &params)
            }
            Step::PickModel => {
                let model = &self.models.get(self.asked)?.id;
                set_option(MODEL, &self.session, &self.model_option, model)
            }
            Step::Delete => {
                let params = json!({ "sessionId": self.session });
                call(DELETE, "session/delete", &params)
            }
        })
    }

    pub fn read(&mut self, message: &Value) -> Option<AgentOptions> {
        let update = &message["params"]["update"];
        if update["sessionUpdate"] == "available_commands_update" {
            self.commands = commands(update);
            return None;
        }
        let answer = &message["result"];
        match message["id"].as_str()? {
            INITIALIZE => {
                let abilities = &answer["agentCapabilities"]["sessionCapabilities"];
                self.can_delete = abilities["delete"].is_object();
                self.next = Some(Step::Open);
            }
            OPEN => {
                self.session = text(&answer["sessionId"])?;
                let models = option(answer, MODEL_CATEGORY);
                let current = &models["currentValue"];
                self.model_option = text(&models["id"]).unwrap_or_default();
                let models = choices(models).into_iter().filter_map(|model| {
                    let id = text(&model["value"])?;
                    Some(Model {
                        name: text(&model["name"]).unwrap_or_else(|| id.clone()),
                        description: text(&model["description"]),
                        effort_levels: Vec::new(),
                        default_effort: None,
                        is_default: *current == id.as_str(),
                        supports_fast: false,
                        id,
                    })
                });
                self.models = models.collect();
                if !self.can_delete {
                    // The user would find one more conversation in their list for each change.
                    return Some(self.options());
                }
                self.began = now();
                let asks = !self.models.is_empty();
                self.next = Some(if asks { Step::PickModel } else { Step::Delete });
            }
            MODEL => {
                let efforts = choices(option(answer, EFFORT_CATEGORY)).into_iter();
                let efforts = efforts.filter_map(|effort| text(&effort["value"]));
                if let Some(model) = self.models.get_mut(self.asked) {
                    model.effort_levels = efforts.filter(|level| level != USUAL_EFFORT).collect();
                }
                self.asked += 1;
                let is_done = self.asked >= self.models.len().min(MAX_ASKED)
                    || now() > self.began + MAX_ASKING_MS;
                self.next = Some(if is_done {
                    Step::Delete
                } else {
                    Step::PickModel
                });
            }
            DELETE => return Some(self.options()),
            _ => {}
        }
        None
    }

    fn options(&mut self) -> AgentOptions {
        AgentOptions {
            models: std::mem::take(&mut self.models),
            commands: std::mem::take(&mut self.commands),
        }
    }
}

/// The settings of a conversation, as the agent names them.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    model: Option<String>,
    /// What a new conversation begins with, to go back to.
    usual_model: Option<String>,
    effort: Option<String>,
}

impl Settings {
    /// For a conversation that began with this model.
    pub fn resumed(usual_model: Option<String>) -> Self {
        Self {
            usual_model,
            ..Self::default()
        }
    }

    pub fn usual_model(&self) -> Option<&str> {
        self.usual_model.as_deref()
    }

    /// What a continued conversation still uses, although the chat no longer wants it. The
    /// user can change their mind while no agent runs.
    pub fn left_over(&self, answer: &Value, wanted: &ChatSettings) -> ChatSettings {
        let now = |category| current(answer, category).map(|(_, value)| value);
        let model = now(MODEL_CATEGORY).filter(|model| Some(model) != self.usual_model.as_ref());
        let effort = now(EFFORT_CATEGORY).filter(|effort| effort != USUAL_EFFORT);
        ChatSettings {
            model: model.filter(|_| wanted.model.is_none()),
            effort: effort.filter(|_| wanted.effort.is_none()),
            ..ChatSettings::default()
        }
    }

    pub fn hear(&mut self, answer: &Value, is_new: bool) {
        if let Some((id, current)) = current(answer, MODEL_CATEGORY) {
            self.model = Some(id);
            if is_new {
                self.usual_model = Some(current);
            }
        }
        // Missing while the model has none.
        if let Some((id, _)) = current(answer, EFFORT_CATEGORY) {
            self.effort = Some(id);
        }
    }

    /// The input that changes from `old` to `new`.
    pub fn change(&self, session: &str, old: &ChatSettings, new: &ChatSettings) -> String {
        let mut input = String::new();
        let changes_model = old.model != new.model;
        let model = new.model.as_ref().or(self.usual_model.as_ref());
        if let (true, Some(option), Some(model)) = (changes_model, &self.model, model) {
            input += &set_option(MODEL, session, option, model);
        }
        // Another model begins with its own effort.
        if old.effort != new.effort || (changes_model && new.effort.is_some()) {
            let option = self.effort.as_deref().unwrap_or(EFFORT);
            let effort = new.effort.as_deref().unwrap_or(USUAL_EFFORT);
            input += &set_option(EFFORT, session, option, effort);
        }
        input
    }
}
