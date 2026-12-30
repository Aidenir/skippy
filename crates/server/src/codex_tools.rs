//! Describes what Codex does in Skipper's words.

use serde_json::{Value, json};
use skipper_protocol::{
    Block, DiffBlock, FileLocation, ImageBlock, OtherContent, TextBlock, ToolCall, ToolKind,
    ToolStatus,
};

use crate::claude_tools::{on_one_line, short_path};

/// How much of a command's output is kept, counted from its end.
const MAX_OUTPUT: usize = 64 * 1024;

const SHELL_FOLDERS: &[&str] = &["/bin", "/usr/bin", "/usr/local/bin", "/opt/homebrew/bin"];

fn text_of(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

fn list(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

/// The command as the agent wrote it. Codex reports the shell around it as well, such as
/// `/bin/zsh -lc 'ls -l'`. Anything that does not look exactly like that stays as it is.
pub fn command(reported: &str) -> String {
    let unwrapped = || {
        let (shell, rest) = reported.split_once(' ')?;
        let (folder, name) = shell.rsplit_once('/')?;
        let (flag, script) = rest.split_once(' ')?;
        // An agent can name another program as the shell, which has to be seen.
        let is_shell = SHELL_FOLDERS.contains(&folder)
            && matches!(name, "bash" | "zsh" | "sh")
            && matches!(flag, "-lc" | "-c");
        is_shell.then(|| unquote(script)).flatten()
    };
    unwrapped().unwrap_or_else(|| reported.to_owned())
}

/// The value of a single quoted word, or nothing if there is more than one word or
/// anything that a shell would replace.
fn unquote(word: &str) -> Option<String> {
    let mut value = String::with_capacity(word.len());
    let mut letters = word.chars();
    while let Some(letter) = letters.next() {
        match letter {
            '\'' => loop {
                match letters.next()? {
                    '\'' => break,
                    letter => value.push(letter),
                }
            },
            '"' => loop {
                match letters.next()? {
                    '"' => break,
                    '\\' => match letters.next()? {
                        letter @ ('"' | '\\' | '$' | '`') => value.push(letter),
                        letter => value.extend(['\\', letter]),
                    },
                    '$' | '`' => return None,
                    letter => value.push(letter),
                }
            },
            '\\' => value.push(letters.next()?),
            _ if letter.is_alphanumeric() || "_-./:=@%+,".contains(letter) => value.push(letter),
            _ => return None,
        }
    }
    Some(value)
}

/// The end of a long output.
pub fn shorten(output: &mut String) {
    if output.len() > MAX_OUTPUT {
        let mut start = output.len() - MAX_OUTPUT;
        while !output.is_char_boundary(start) {
            start += 1;
        }
        output.drain(..start);
    }
}

fn text_block(text: &str) -> Block {
    Block::Text(TextBlock { text: text.into() })
}

fn status(item: &Value) -> ToolStatus {
    match text_of(&item["status"]) {
        "inProgress" => ToolStatus::Running,
        "completed" => ToolStatus::Succeeded,
        "" => ToolStatus::Running,
        _ => ToolStatus::Failed,
    }
}

/// The tool call that an item describes, if it is one. The same item comes again with its
/// result.
pub fn tool_call(item: &Value, folder: &str) -> Option<ToolCall> {
    let mut call = ToolCall {
        name: None,
        title: String::new(),
        kind: ToolKind::Other,
        status: status(item),
        content: Vec::new(),
        locations: Vec::new(),
        input_json: None,
        output_json: None,
    };
    match text_of(&item["type"]) {
        "commandExecution" => run(&mut call, item, folder),
        "fileChange" => change_files(&mut call, item, folder),
        "mcpToolCall" => {
            let (server, tool) = (text_of(&item["server"]), text_of(&item["tool"]));
            call.name = Some(format!("{server}/{tool}"));
            call.title = on_one_line(&format!("{tool} ({server})"));
            call.input_json = Some(item["arguments"].to_string());
            call.content = list(&item["result"]["content"]).map(block).collect();
            if let Some(error) = item["error"]["message"].as_str() {
                call.content.push(text_block(error));
            }
        }
        "webSearch" => {
            let action = &item["action"];
            let url = text_of(&action["url"]);
            call.name = Some("webSearch".into());
            call.title = on_one_line(&match text_of(&action["type"]) {
                "openPage" => format!("Open {url}"),
                "findInPage" => format!("Search {url} for {}", text_of(&action["pattern"])),
                _ => format!("Search the web for {}", text_of(&item["query"])),
            });
            call.kind = ToolKind::Fetch;
        }
        "imageView" => {
            let path = text_of(&item["path"]);
            call.name = Some("imageView".into());
            call.title = on_one_line(&format!("Look at {}", short_path(path, folder)));
            call.kind = ToolKind::Read;
            call.locations = vec![location(path)];
        }
        _ => return None,
    }
    Some(call)
}

fn location(path: &str) -> FileLocation {
    FileLocation {
        path: path.to_owned(),
        line: None,
    }
}

fn run(call: &mut ToolCall, item: &Value, folder: &str) {
    let command = command(text_of(&item["command"]));
    let cwd = text_of(&item["cwd"]);
    call.name = Some("command".into());
    call.title = on_one_line(&command);
    if !cwd.is_empty() && cwd != folder {
        call.title = format!("{} (in {})", call.title, on_one_line(cwd));
    }
    call.input_json = Some(json!({ "command": command, "cwd": cwd }).to_string());
    let actions: Vec<&Value> = list(&item["commandActions"]).collect();
    let all = |kinds: &[&str]| {
        !actions.is_empty()
            && actions
                .iter()
                .all(|action| kinds.contains(&text_of(&action["type"])))
    };
    call.kind = if all(&["read"]) {
        ToolKind::Read
    } else if all(&["read", "search", "listFiles"]) {
        ToolKind::Search
    } else {
        ToolKind::Execute
    };
    if call.kind == ToolKind::Read {
        let paths = actions.iter().map(|action| text_of(&action["path"]));
        call.locations = paths.map(location).collect();
    }
    let mut output = text_of(&item["aggregatedOutput"]).to_owned();
    shorten(&mut output);
    if !output.is_empty() {
        call.content.push(text_block(&output));
    }
    if let Some(code) = item["exitCode"].as_i64() {
        call.output_json = Some(json!({ "exitCode": code }).to_string());
    }
}

fn change_files(call: &mut ToolCall, item: &Value, folder: &str) {
    let mut titles = Vec::new();
    for change in list(&item["changes"]) {
        let path = text_of(&change["path"]);
        let diff = text_of(&change["diff"]);
        let shown = short_path(path, folder);
        let whole = |old: Option<&str>, new: &str| {
            Block::Diff(DiffBlock {
                path: path.to_owned(),
                old_text: old.map(str::to_owned),
                new_text: new.to_owned(),
            })
        };
        call.locations.push(location(path));
        call.kind = ToolKind::Edit;
        match text_of(&change["kind"]["type"]) {
            "add" => {
                titles.push(format!("Write {shown}"));
                call.content.push(whole(None, diff));
            }
            "delete" => {
                titles.push(format!("Delete {shown}"));
                call.content.push(whole(Some(diff), ""));
            }
            _ => {
                titles.push(match change["kind"]["move_path"].as_str() {
                    Some(to) => format!("Edit {shown} and move it to {}", short_path(to, folder)),
                    None => format!("Edit {shown}"),
                });
                let parts = parts(diff).into_iter();
                call.content
                    .extend(parts.map(|(old, new)| whole(Some(&old), &new)));
            }
        }
    }
    call.name = Some("fileChange".into());
    call.title = on_one_line(&titles.join(", "));
}

/// The text before and after each part of a unified diff.
fn parts(diff: &str) -> Vec<(String, String)> {
    let mut parts: Vec<(String, String)> = Vec::new();
    for line in diff.split_inclusive('\n') {
        if line.starts_with("@@") {
            parts.push(Default::default());
            continue;
        }
        let (Some((old, new)), Some(rest)) = (parts.last_mut(), line.get(1..)) else {
            continue;
        };
        match line.as_bytes().first() {
            Some(b' ') => {
                old.push_str(rest);
                new.push_str(rest);
            }
            Some(b'-') => old.push_str(rest),
            Some(b'+') => new.push_str(rest),
            _ => {}
        }
    }
    parts
}

fn block(value: &Value) -> Block {
    match text_of(&value["type"]) {
        "text" => text_block(text_of(&value["text"])),
        "image" => Block::Image(ImageBlock {
            mime_type: text_of(&value["mimeType"]).into(),
            data: text_of(&value["data"]).into(),
        }),
        kind => Block::Other(OtherContent {
            kind: kind.into(),
            json: value.to_string(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::{command, parts};

    #[test]
    fn the_shell_around_a_command_is_left_out() {
        assert_eq!(command("/bin/zsh -lc 'ls -l | wc'"), "ls -l | wc");
        assert_eq!(command("/bin/bash -lc ls"), "ls");
        assert_eq!(
            command(r#"/bin/bash -lc 'echo '"'"'a  b'"'"' "$HOME"'"#),
            r#"echo 'a  b' "$HOME""#
        );
        assert_eq!(command(r#"/usr/bin/bash -c "echo 'a' \$b""#), "echo 'a' $b");
    }

    #[test]
    fn anything_else_is_shown_as_it_is() {
        for odd in [
            "ls -l",
            "/bin/bash -lc 'ls' extra",
            "/bin/bash -lc \"echo $HOME\"",
            "/bin/bash -lc 'open",
            "/bin/bash -x 'ls'",
            "/tmp/bash -lc 'ls'",
            "bash -lc 'ls'",
            "/bin/bash -lc a;b",
        ] {
            assert_eq!(command(odd), odd);
        }
    }

    #[test]
    fn each_part_of_a_diff_has_a_before_and_after() {
        let diff = "@@ -1,2 +1,2 @@\n same\n-old\n+new\n@@ -9 +9,2 @@\n end\n+é\n\\ No newline at end of file\n\nMoved to: b";
        let expected = [("same\nold\n", "same\nnew\n"), ("end\n", "end\né\n")];
        let expected = expected.map(|(old, new)| (old.to_owned(), new.to_owned()));
        assert_eq!(parts(diff), expected);
    }
}
