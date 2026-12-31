//! Describes tool calls from the Agent Client Protocol in Skipper's words.

use serde_json::Value;
use skipper_protocol::{
    Block, DiffBlock, FileLocation, ImageBlock, OtherContent, TextBlock, ToolCall, ToolKind,
    ToolStatus,
};

use crate::acp_driver::Action;
use crate::asks_first::script_tools;
use crate::claude_tools::on_one_line;

pub fn text_of(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

pub fn list(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

fn kind(value: &Value) -> Option<ToolKind> {
    Some(match value.as_str()? {
        "read" => ToolKind::Read,
        "edit" | "delete" | "move" => ToolKind::Edit,
        "search" => ToolKind::Search,
        "execute" => ToolKind::Execute,
        "fetch" => ToolKind::Fetch,
        "switch_mode" => ToolKind::SwitchMode,
        _ => ToolKind::Other,
    })
}

/// An update only names what changed.
pub fn update(call: &mut ToolCall, news: &Value) {
    if let Some(name) = news["name"].as_str() {
        call.name = Some(name.to_owned());
    }
    if let Some(kind) = kind(&news["kind"]) {
        call.kind = kind;
    }
    call.status = match text_of(&news["status"]) {
        // The agent means that it has not begun. Here it means that the user is asked.
        "pending" | "in_progress" => ToolStatus::Running,
        "completed" => ToolStatus::Succeeded,
        "failed" => ToolStatus::Failed,
        _ => call.status,
    };
    if news["rawInput"].is_object() {
        call.input_json = Some(news["rawInput"].to_string());
    }
    if news["content"].is_array() {
        call.content = list(&news["content"]).map(block).collect();
        // A change says it all.
        if call
            .content
            .iter()
            .any(|block| matches!(block, Block::Diff(_)))
            && call.status != ToolStatus::Failed
        {
            call.content.retain(|block| matches!(block, Block::Diff(_)));
        }
    }
    if news["locations"]
        .as_array()
        .is_some_and(|all| !all.is_empty())
    {
        let locations = list(&news["locations"]).map(|location| FileLocation {
            path: text_of(&location["path"]).to_owned(),
            line: location["line"]
                .as_u64()
                .and_then(|line| u32::try_from(line).ok()),
        });
        call.locations = locations.collect();
    }
}

/// The files that a call is about, also those that it only shows as a change.
pub fn files(call: &ToolCall) -> impl Iterator<Item = &str> {
    let changed = call.content.iter().filter_map(|block| match block {
        Block::Diff(diff) => Some(diff.path.as_str()),
        _ => None,
    });
    let named = call.locations.iter().map(|location| location.path.as_str());
    named.chain(changed)
}

/// What a call does, in one line. Nothing is cut off, because the user decides from this
/// line whether to allow it.
pub fn title(action: &Action, agents_title: &str, call: &ToolCall, folder: &str) -> String {
    let title = match action {
        Action::Run {
            command,
            folder: at,
        } if at != folder && !at.is_empty() => {
            format!("{} (in {})", on_one_line(command), on_one_line(at))
        }
        Action::Run { command, .. } => command.clone(),
        Action::Script(code) => match called(code).as_slice() {
            [] => format!("Run a script: {code}"),
            tools => tools.join(", "),
        },
        Action::Question => "Ask you a question".to_owned(),
        Action::Other(title) => title.clone(),
        Action::Subagent | Action::Unknown => match (agents_title, &call.name) {
            ("", Some(name)) => name.clone(),
            (title, _) => title.to_owned(),
        },
    };
    on_one_line(&title)
}

/// The same, with everything that a yes would allow.
pub fn question(action: &Action, title: &str, call: &ToolCall) -> String {
    let input = call.input_json.as_deref().unwrap_or_default();
    match action {
        Action::Script(code) => on_one_line(&format!("Run a script: {code}")),
        Action::Unknown => on_one_line(&format!("{title} {input}")),
        _ => title.to_owned(),
    }
}

/// The tools that a script names.
fn called(code: &str) -> Vec<String> {
    let mut found = Vec::new();
    for (server, tool) in script_tools(code) {
        let name = format!("{tool} ({server})");
        if !found.contains(&name) {
            found.push(name);
        }
    }
    found
}

pub fn block(value: &Value) -> Block {
    match text_of(&value["type"]) {
        "content" => block(&value["content"]),
        "text" => Block::Text(TextBlock {
            text: text_of(&value["text"]).into(),
        }),
        "image" => Block::Image(ImageBlock {
            mime_type: text_of(&value["mimeType"]).into(),
            data: text_of(&value["data"]).into(),
        }),
        "diff" => Block::Diff(DiffBlock {
            path: text_of(&value["path"]).into(),
            old_text: value["oldText"].as_str().map(str::to_owned),
            new_text: text_of(&value["newText"]).into(),
        }),
        kind => Block::Other(OtherContent {
            kind: kind.into(),
            json: value.to_string(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::called;

    #[test]
    fn a_script_is_named_after_the_tools_it_calls() {
        let code = "const a = await tools.skipper.list_tasks({});\n\
                    return [a, await tools.github.get_me(), tools.skipper.list_tasks()]";
        assert_eq!(called(code), ["list_tasks (skipper)", "get_me (github)"]);
        assert!(called("return Object.keys(tools)").is_empty());
        assert!(called("tools.x").is_empty());
    }
}
