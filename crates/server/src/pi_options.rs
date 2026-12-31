//! What Pi offers, and how a conversation gets the model and effort that the user picked.

use std::collections::VecDeque;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use skipper_protocol::{AgentCommand, AgentOptions, ChatSettings, Model};

use crate::acp_tools::{list, text_of};
use crate::pi_driver::{EFFORT, MODEL, command};

/// All that Pi knows, of which a model has some.
const LEVELS: [&str; 7] = ["off", "minimal", "low", "medium", "high", "xhigh", "max"];

/// Pi names models by their service too, because the same one can come from several.
fn model_id(model: &Value) -> Option<String> {
    let (provider, id) = (model["provider"].as_str()?, model["id"].as_str()?);
    // This stands for none at all.
    (provider != "unknown").then(|| format!("{provider}/{id}"))
}

/// The same as Pi's own `getSupportedThinkingLevels`.
fn levels(model: &Value) -> Vec<String> {
    if model["reasoning"] != true {
        return Vec::new();
    }
    let has = |level: &&str| match model["thinkingLevelMap"].get(level) {
        Some(level) => !level.is_null(),
        None => !matches!(*level, "xhigh" | "max"),
    };
    LEVELS.into_iter().filter(has).map(str::to_owned).collect()
}

/// The answers so far to what Skipper asked, which come in any order.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Heard {
    state: Option<Value>,
    models: Option<Value>,
    commands: Option<Value>,
}

impl Heard {
    pub fn questions() -> String {
        ["get_state", "get_available_models", "get_commands"]
            .map(|kind| command(kind, kind, json!({})))
            .concat()
    }

    pub fn read(saved: &mut Value, message: &Value) -> Option<AgentOptions> {
        if message["type"] != "response" {
            return None;
        }
        let mut heard = Self::deserialize(&*saved).unwrap_or_default();
        let answer = Some(message["data"].clone());
        match text_of(&message["id"]) {
            "get_state" => heard.state = answer,
            "get_available_models" => heard.models = answer,
            "get_commands" => heard.commands = answer,
            _ => return None,
        }
        *saved = json!(heard);
        Some(options(&heard.state?, &heard.models?, &heard.commands?))
    }
}

fn options(state: &Value, models: &Value, commands: &Value) -> AgentOptions {
    let current = model_id(&state["model"]);
    let models = list(&models["models"]).filter_map(|model| {
        let id = model_id(model)?;
        let is_default = current.as_ref() == Some(&id);
        let effort = state["thinkingLevel"].as_str().filter(|_| is_default);
        let effort_levels = levels(model);
        Some(Model {
            name: model["name"].as_str().unwrap_or(&id).to_owned(),
            description: model["provider"].as_str().map(str::to_owned),
            default_effort: effort
                .map(str::to_owned)
                .filter(|effort| effort_levels.contains(effort)),
            effort_levels,
            is_default,
            supports_fast: false,
            id,
        })
    });
    // Pi's own open a panel in its terminal.
    let is_own = |command: &&Value| command["sourceInfo"]["source"] == "builtin";
    let commands = list(&commands["commands"]).filter(|command| !is_own(command));
    let commands = commands.filter_map(|command| {
        Some(AgentCommand {
            name: command["name"].as_str()?.to_owned(),
            description: text_of(&command["description"]).to_owned(),
            argument_hint: None,
        })
    });
    AgentOptions {
        models: models.collect(),
        commands: commands.collect(),
    }
}

/// The model and effort of a conversation.
#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Choice {
    pub model: Option<String>,
    pub effort: Option<String>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// What it began with, to go back to.
    usual: Choice,
    /// What it uses once Pi has worked through `changes`.
    now: Choice,
    /// What Pi has not confirmed. The first was sent. Pi works on what it gets at the same
    /// time, so the others and any message wait for it.
    changes: VecDeque<String>,
}

impl Settings {
    pub fn resumed(usual: Choice) -> Self {
        Self {
            usual,
            ..Self::default()
        }
    }

    pub fn usual(&self) -> &Choice {
        &self.usual
    }

    pub fn are_changing(&self) -> bool {
        !self.changes.is_empty()
    }

    /// Takes in what the conversation uses when it is opened.
    pub fn hear(&mut self, state: &Value) {
        self.now = Choice {
            model: model_id(&state["model"]),
            effort: state["thinkingLevel"].as_str().map(str::to_owned),
        };
        if self.usual.model.is_none() {
            self.usual = self.now.clone();
        }
    }

    /// The input to send now, if there is any.
    pub fn change(&mut self, wanted: &ChatSettings) -> Option<String> {
        let was_changing = self.are_changing();
        let model = wanted.model.as_ref().or(self.usual.model.as_ref());
        let effort = wanted.effort.as_ref().or(self.usual.effort.as_ref());
        let changes_model = model.is_some() && model != self.now.model.as_ref();
        if changes_model && let Some((provider, id)) = model.and_then(|id| id.split_once('/')) {
            let choice = json!({ "provider": provider, "modelId": id });
            self.changes.push_back(command(MODEL, "set_model", choice));
            self.now.model = model.cloned();
        }
        // Another model may not have the same efforts.
        if let Some(effort) = effort
            && (changes_model || self.now.effort.as_ref() != Some(effort))
        {
            let level = json!({ "level": effort });
            let change = command(EFFORT, "set_thinking_level", level);
            self.changes.push_back(change);
            self.now.effort = Some(effort.clone());
        }
        self.changes.front().filter(|_| !was_changing).cloned()
    }

    /// Takes in the answer to the first change. Returns the next one.
    pub fn changed(&mut self, id: &str, failed: bool) -> Option<String> {
        if failed {
            // It is tried again with the next change.
            match id {
                MODEL => self.now.model = None,
                _ => self.now.effort = None,
            }
        }
        self.changes.pop_front();
        self.changes.front().cloned()
    }
}
