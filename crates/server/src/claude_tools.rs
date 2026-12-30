//! Describes Claude Code's tools in Skipper's words.

use serde_json::Value;
use skipper_protocol::{
    Block, DiffBlock, FileLocation, ImageBlock, OtherContent, TextBlock, ToolCall, ToolKind,
    ToolStatus,
};

pub fn is_subagent(tool: &str) -> bool {
    // It was called Task in earlier versions.
    matches!(tool, "Agent" | "Task")
}

/// What a tool call does, in one line. Nothing is cut off, because the user decides
/// from this line whether to allow it.
pub fn title(tool: &str, input: &Value, folder: &str) -> String {
    let text = |name: &str| input[name].as_str().unwrap_or_default();
    let path = |name: &str| short_path(text(name), folder);
    let title = match tool {
        "Bash" => text("command").to_owned(),
        "Read" => format!("Read {}", path("file_path")),
        "Edit" | "MultiEdit" => format!("Edit {}", path("file_path")),
        "Write" => format!("Write {}", path("file_path")),
        "NotebookEdit" => format!("Edit {}", path("notebook_path")),
        "Glob" => format!("Find files like {}", text("pattern")),
        "Grep" => format!("Search for {}", text("pattern")),
        "WebFetch" => format!("Open {}", text("url")),
        "WebSearch" => format!("Search the web for {}", text("query")),
        "Skill" => format!("Use the skill {}", text("skill")),
        "Agent" | "Task" => format!("Start a subagent: {}", text("description")),
        "AskUserQuestion" => "Ask you a question".to_owned(),
        "ExitPlanMode" => "Carry out this plan".to_owned(),
        _ => match tool
            .strip_prefix("mcp__")
            .and_then(|name| name.split_once("__"))
        {
            Some((server, name)) => format!("{name} ({server})"),
            None => tool.to_owned(),
        },
    };
    on_one_line(&title)
}

/// Shows line breaks, and everything else that could make a command look like a
/// different one. The text is not changed in any other way.
pub fn on_one_line(text: &str) -> String {
    let mut line = String::with_capacity(text.len());
    for letter in text.trim().chars() {
        match letter {
            '\n' => line.push_str(" ↵ "),
            // Invisible characters, and those that change the direction of the text.
            '\u{ad}'
            | '\u{61c}'
            | '\u{200b}'..='\u{200f}'
            | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}'
            | '\u{feff}' => line.extend(letter.escape_unicode()),
            _ if letter.is_control() => line.extend(letter.escape_debug()),
            _ => line.push(letter),
        }
    }
    line
}

pub fn short_path<'a>(path: &'a str, folder: &str) -> &'a str {
    path.strip_prefix(folder)
        .and_then(|rest| rest.strip_prefix('/'))
        .filter(|rest| !folder.is_empty() && !rest.is_empty())
        .unwrap_or(path)
}

pub fn start(tool: &str, input: &Value, folder: &str) -> ToolCall {
    let text = |name: &str| input[name].as_str();
    let mut content = Vec::new();
    let mut diff = |old: Option<&str>, new: &str| {
        content.push(Block::Diff(DiffBlock {
            path: text("file_path").unwrap_or_default().to_owned(),
            old_text: old.map(str::to_owned),
            new_text: new.to_owned(),
        }));
    };
    let kind = match tool {
        "Read" => ToolKind::Read,
        "Edit" => {
            diff(
                Some(text("old_string").unwrap_or_default()),
                text("new_string").unwrap_or_default(),
            );
            ToolKind::Edit
        }
        "Write" => {
            diff(None, text("content").unwrap_or_default());
            ToolKind::Edit
        }
        "MultiEdit" | "NotebookEdit" => ToolKind::Edit,
        "Glob" | "Grep" | "ToolSearch" => ToolKind::Search,
        "Bash" => ToolKind::Execute,
        "WebFetch" | "WebSearch" => ToolKind::Fetch,
        "EnterPlanMode" | "ExitPlanMode" => ToolKind::SwitchMode,
        _ => ToolKind::Other,
    };
    if tool == "ExitPlanMode"
        && let Some(plan) = text("plan")
    {
        content.push(Block::Text(TextBlock { text: plan.into() }));
    }
    let location = text("file_path").or(text("notebook_path"));
    ToolCall {
        name: Some(tool.to_owned()),
        title: title(tool, input, folder),
        kind,
        status: ToolStatus::Running,
        content,
        locations: location
            .map(|path| FileLocation {
                path: path.to_owned(),
                line: input["offset"]
                    .as_u64()
                    .and_then(|line| u32::try_from(line).ok()),
            })
            .into_iter()
            .collect(),
        input_json: Some(input.to_string()),
        output_json: None,
    }
}

/// Adds the result. `details` is what Claude Code knows beside what the model got.
pub fn finish(call: &mut ToolCall, result: &Value, details: &Value) {
    let failed = result["is_error"] == true;
    call.status = if failed {
        ToolStatus::Failed
    } else {
        ToolStatus::Succeeded
    };
    if !failed && let [Block::Diff(diff)] = call.content.as_mut_slice() {
        // The change says it all, except what a whole new text replaced.
        if diff.old_text.is_none() {
            diff.old_text = details["originalFile"].as_str().map(str::to_owned);
        }
        return;
    }
    match &result["content"] {
        Value::String(text) => call
            .content
            .push(Block::Text(TextBlock { text: text.clone() })),
        Value::Array(blocks) => call.content.extend(blocks.iter().map(block)),
        _ => {}
    }
}

pub fn block(value: &Value) -> Block {
    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    match value["type"].as_str() {
        Some("text") => Block::Text(TextBlock {
            text: text(&value["text"]),
        }),
        Some("image") if value["source"]["type"] == "base64" => Block::Image(ImageBlock {
            mime_type: text(&value["source"]["media_type"]),
            data: text(&value["source"]["data"]),
        }),
        kind => Block::Other(OtherContent {
            kind: kind.unwrap_or("unknown").to_owned(),
            json: value.to_string(),
        }),
    }
}
