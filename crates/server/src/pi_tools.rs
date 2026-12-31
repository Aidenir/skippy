//! Describes Pi's tools in Skipper's words.

use serde_json::Value;
use skipper_protocol::{Block, DiffBlock, FileLocation, ToolCall, ToolKind, ToolStatus};

use crate::acp_tools::{block, list, text_of};
use crate::claude_tools::{on_one_line, short_path, title as other_title};

/// What a tool call does, in one line. Nothing is cut off, because the user decides from this
/// line whether to allow it.
fn title(tool: &str, input: &Value, folder: &str) -> String {
    let text = |name: &str| text_of(&input[name]);
    let path = || short_path(text("path"), folder);
    on_one_line(&match tool {
        "bash" | "powershell" => text("command").to_owned(),
        "read" => format!("Read {}", path()),
        "edit" => format!("Edit {}", path()),
        "write" => format!("Write {}", path()),
        "grep" => format!("Search for {}", text("pattern")),
        "find" => format!("Find files like {}", text("pattern")),
        "ls" if path().is_empty() => "List the files here".to_owned(),
        "ls" => format!("List the files in {}", path()),
        "codemode" => format!("Run a script: {}", text("code")),
        _ => return other_title(tool, input, folder),
    })
}

fn kind(tool: &str) -> ToolKind {
    match tool {
        "bash" | "powershell" | "codemode" => ToolKind::Execute,
        "read" | "ls" => ToolKind::Read,
        "edit" | "write" => ToolKind::Edit,
        "grep" | "find" => ToolKind::Search,
        _ => ToolKind::Other,
    }
}

/// What the call changes in a file.
fn changes(tool: &str, input: &Value) -> Vec<Block> {
    let path = text_of(&input["path"]);
    let change = |old: Option<&str>, new: &str| {
        Block::Diff(DiffBlock {
            path: path.to_owned(),
            old_text: old.map(str::to_owned),
            new_text: new.to_owned(),
        })
    };
    match tool {
        "write" => vec![change(None, text_of(&input["content"]))],
        "edit" => list(&input["edits"])
            .map(|edit| change(Some(text_of(&edit["oldText"])), text_of(&edit["newText"])))
            .collect(),
        _ => Vec::new(),
    }
}

pub fn start(tool: &str, input: &Value, folder: &str) -> ToolCall {
    let location = input["path"].as_str().map(|path| FileLocation {
        path: path.to_owned(),
        line: input["offset"]
            .as_u64()
            .and_then(|line| u32::try_from(line).ok()),
    });
    ToolCall {
        name: Some(tool.to_owned()),
        title: title(tool, input, folder),
        kind: kind(tool),
        status: ToolStatus::Running,
        content: changes(tool, input),
        locations: location.into_iter().collect(),
        input_json: Some(input.to_string()),
        output_json: None,
    }
}

/// Adds the result.
pub fn finish(call: &mut ToolCall, event: &Value) {
    let failed = event["isError"] == true;
    call.status = match failed {
        true => ToolStatus::Failed,
        false => ToolStatus::Succeeded,
    };
    // A change says it all.
    if failed || call.content.is_empty() {
        let result = list(&event["result"]["content"]);
        call.content.extend(result.map(block));
    }
}
