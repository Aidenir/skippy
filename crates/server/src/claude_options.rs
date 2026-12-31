//! Reads which models and commands Claude Code offers.

use serde_json::Value;
use skipper_protocol::{AgentCommand, AgentOptions, Model};

use crate::claude_driver::OPTIONS;

/// These only make sense in Claude Code's own window.
const HIDDEN: &[&str] = &["clear"];

fn text(value: &Value) -> Option<String> {
    let text = value.as_str()?.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

pub fn read(line: &str) -> Option<AgentOptions> {
    let message: Value = serde_json::from_str(line).ok()?;
    let response = &message["response"];
    if message["type"] != "control_response" || response["request_id"] != OPTIONS {
        return None;
    }
    let offered = &response["response"];
    let list = |name: &str| offered[name].as_array().into_iter().flatten();
    let models = list("models").filter_map(|model| {
        let levels = model["supportedEffortLevels"].as_array();
        let id = text(&model["value"])?;
        Some(Model {
            name: text(&model["displayName"]).unwrap_or_else(|| id.clone()),
            description: text(&model["description"]),
            effort_levels: levels.into_iter().flatten().filter_map(text).collect(),
            default_effort: None,
            is_default: id == "default",
            supports_fast: model["supportsFastMode"] == true,
            id,
        })
    });
    let commands = list("commands").filter_map(|command| {
        let name = text(&command["name"]).filter(|name| !HIDDEN.contains(&name.as_str()))?;
        Some(AgentCommand {
            name,
            description: text(&command["description"]).unwrap_or_default(),
            argument_hint: text(&command["argumentHint"]),
        })
    });
    Some(AgentOptions {
        models: models.collect(),
        commands: commands.collect(),
    })
}
