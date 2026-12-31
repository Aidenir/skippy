//! Reads what Claude Code writes in its scripted mode, one JSON message per line.

use std::collections::BTreeMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use skipper_protocol::{
    AgentText, BackgroundShell, ContextUsage, ItemContent, ItemId, Notice, NoticeLevel, Permission,
    PermissionKind, PermissionOption, ProposedPlan, Question, QuestionOption, Questions,
    RequestContent, Subagent, ToolCall, ToolStatus, TurnEndReason, TurnStart, WorkStatus,
};

use crate::asks_first::{
    Verdict, check_command, check_file, check_tool, folder_after, missing_folder,
};
use crate::claude_driver::{ALLOW, DENY, SETTING, TAKE_BACK, allow, is_recovery, refuse};
use crate::claude_tools as tools;
use crate::driver::AgentEvent;
use crate::planning;

/// How much of a background shell's output is kept, counted from its end.
const MAX_SHELL_OUTPUT: u64 = 64 * 1024;

/// What has to be remembered between lines.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    /// Nothing may change until the user has approved a plan.
    is_planning: bool,
    folder: String,
    /// Where Claude's shell is, if a command has moved it since the turn began.
    shell_folder: Option<String>,
    /// Where the commands that still run would leave it.
    moves: BTreeMap<String, String>,
    conversation: String,
    in_turn: bool,
    /// Messages Claude has picked up for a turn that has not begun yet.
    picked_up: Vec<String>,
    /// The answer from the model that is coming in, and its open text.
    answer: String,
    text: Option<OpenText>,
    model: String,
    used_tokens: u64,
    /// Tool calls without a result, by Claude's id for the call.
    tools: BTreeMap<String, OpenTool>,
    /// Titles of running subagents, by the id of the call that started them.
    subagents: BTreeMap<String, String>,
    /// The call that started each subagent, by the subagent's own id.
    callers: BTreeMap<String, String>,
    /// Commands of background shells, by task id. `None` once a shell has ended.
    shells: BTreeMap<String, Option<String>>,
    pub requests: BTreeMap<String, Asked>,
    paid_extra: bool,
}

#[derive(Serialize, Deserialize)]
struct OpenText {
    key: String,
    length: usize,
}

#[derive(Serialize, Deserialize)]
struct OpenTool {
    parent: Option<String>,
    call: ToolCall,
}

/// What an answer has to repeat.
#[derive(Default, Clone, Serialize, Deserialize)]
pub struct Asked {
    pub input: Value,
    /// Given back when the user allows something for the rest of the chat.
    tool_call: String,
}

/// Whether what Claude asks for changes nothing. It does not ask about its own plan.
fn leaves_things_alone(tool: &str, input: &Value) -> bool {
    if let Some(command) = input["command"].as_str() {
        return planning::only_looks(command);
    }
    if tool.starts_with("mcp__") {
        return planning::tool_only_looks(tool);
    }
    !["Write", "Edit", "MultiEdit", "NotebookEdit"].contains(&tool)
}

impl State {
    pub fn load(value: &Value) -> Self {
        Self::deserialize(value).unwrap_or_default()
    }
}

pub fn read(saved: &mut Value, line: &str) -> Vec<AgentEvent> {
    let mut events = Vec::new();
    let Ok(message) = serde_json::from_str::<Value>(line) else {
        if !line.trim().is_empty() {
            let text = format!("Claude Code said something Skipper cannot read: {line}");
            events.push(notice(NoticeLevel::Warning, text));
        }
        return events;
    };
    let mut state = State::load(saved);
    state.message(&message, &mut events);
    *saved = json!(state);
    events
}

fn text_of(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

fn notice(level: NoticeLevel, text: impl Into<String>) -> AgentEvent {
    AgentEvent::Item {
        key: format!("notice-{}", uuid::Uuid::new_v4()),
        parent: None,
        content: ItemContent::Notice(Notice {
            level,
            text: text.into(),
        }),
    }
}

impl State {
    fn message(&mut self, message: &Value, events: &mut Vec<AgentEvent>) {
        let parent = message["parent_tool_use_id"].as_str();
        match message["type"].as_str().unwrap_or_default() {
            "system" => {
                if let Some(mode) = message["permissionMode"].as_str() {
                    self.is_planning = mode == "plan";
                }
                self.system(message, events);
            }
            "command_lifecycle" => {
                let id = text_of(&message["command_uuid"]);
                match message["state"].as_str() {
                    Some("started") if !self.in_turn => self.picked_up.push(id),
                    Some("cancelled") => {
                        events.push(AgentEvent::MessageReturned { id: ItemId(id) });
                    }
                    Some("started" | "completed") => {
                        events.push(AgentEvent::MessageTaken { id: ItemId(id) });
                    }
                    _ => {}
                }
            }
            "stream_event" if parent.is_none() => {
                self.conversation(message, events);
                self.stream(&message["event"], events);
            }
            "assistant" => {
                self.conversation(message, events);
                self.assistant(message, parent, events);
            }
            "user" => self.user(message, events),
            "control_request" => self.asked(message, events),
            "control_response" => {
                let id = text_of(&message["response"]["request_id"]);
                if id.starts_with(SETTING) && message["response"]["subtype"] == "error" {
                    let error = text_of(&message["response"]["error"]);
                    events.push(notice(
                        NoticeLevel::Warning,
                        format!("Claude Code did not take over a setting: {error}"),
                    ));
                }
                if let Some(taken_back) = id.strip_prefix(TAKE_BACK)
                    && message["response"]["response"]["cancelled"] != true
                {
                    let id = ItemId(taken_back.to_owned());
                    events.push(AgentEvent::MessageKept { id });
                }
                if let Some(asked) = self.requests.remove(&id) {
                    self.set_status(&asked.tool_call, ToolStatus::Running, events);
                }
            }
            "control_cancel_request" => {
                let key = text_of(&message["request_id"]);
                if self.requests.remove(&key).is_some() {
                    events.push(AgentEvent::Withdrawn { key });
                }
            }
            "rate_limit_event" => {
                let paid = message["rate_limit_info"]["isUsingOverage"] == true;
                if paid && !self.paid_extra {
                    events.push(notice(
                        NoticeLevel::Warning,
                        "Your plan's limit is reached. Claude is now using paid extra usage.",
                    ));
                }
                self.paid_extra = paid;
            }
            "result" => self.result(message, events),
            _ => {}
        }
    }

    fn system(&mut self, message: &Value, events: &mut Vec<AgentEvent>) {
        match message["subtype"].as_str().unwrap_or_default() {
            // Comes at the start of every turn.
            "init" => {
                self.folder = text_of(&message["cwd"]);
                self.shell_folder = None;
                self.moves.clear();
                self.begin_turn(events);
            }
            "compact_boundary" => events.push(notice(
                NoticeLevel::Info,
                "Claude summarised the conversation to make room.",
            )),
            "task_started" => {
                let task = text_of(&message["task_id"]);
                let call = text_of(&message["tool_use_id"]);
                if message["task_type"] == "local_agent" {
                    self.callers.insert(task, call);
                } else if message["is_backgrounded"] == true {
                    let description = text_of(&message["description"]);
                    self.start_shell(task, &call, description, events);
                }
            }
            "task_notification" => self.task_ended(message, events),
            _ => {}
        }
    }

    /// Called once the model answers, because until then there may be nothing saved
    /// that can be continued.
    fn conversation(&mut self, message: &Value, events: &mut Vec<AgentEvent>) {
        let id = text_of(&message["session_id"]);
        if !id.is_empty() && id != self.conversation {
            self.conversation.clone_from(&id);
            events.push(AgentEvent::Conversation { resume_id: id });
        }
    }

    fn begin_turn(&mut self, events: &mut Vec<AgentEvent>) {
        let messages = std::mem::take(&mut self.picked_up);
        if !self.in_turn {
            self.in_turn = true;
            let by = match messages.first() {
                Some(id) if is_recovery(id) => TurnStart::Recovery,
                Some(_) => TurnStart::Message,
                None => TurnStart::Agent,
            };
            events.push(AgentEvent::TurnStarted { by });
        }
        let taken = messages
            .into_iter()
            .map(|id| AgentEvent::MessageTaken { id: ItemId(id) });
        events.extend(taken);
    }

    /// Text of the main agent, as it is written.
    fn stream(&mut self, event: &Value, events: &mut Vec<AgentEvent>) {
        match event["type"].as_str().unwrap_or_default() {
            "message_start" => {
                self.begin_turn(events);
                self.close_text(events);
                self.answer = text_of(&event["message"]["id"]);
                self.model = text_of(&event["message"]["model"]);
                self.used_tokens = tokens(&event["message"]["usage"]);
            }
            "content_block_delta" => {
                let delta = &event["delta"];
                let (thought, text) = match delta["type"].as_str() {
                    Some("text_delta") => (false, &delta["text"]),
                    Some("thinking_delta") => (true, &delta["thinking"]),
                    _ => return,
                };
                let text = text_of(text);
                if text.is_empty() {
                    return;
                }
                let key = format!("{}/{}", self.answer, event["index"]);
                match &mut self.text {
                    Some(open) if open.key == key => open.length += text.len(),
                    _ => {
                        self.close_text(events);
                        self.text = Some(OpenText {
                            key: key.clone(),
                            length: text.len(),
                        });
                    }
                }
                events.push(AgentEvent::Text {
                    key,
                    parent: None,
                    thought,
                    text,
                });
            }
            "content_block_stop" => self.close_text(events),
            "message_delta" => {
                self.used_tokens += event["usage"]["output_tokens"].as_u64().unwrap_or(0);
            }
            _ => {}
        }
    }

    fn close_text(&mut self, events: &mut Vec<AgentEvent>) {
        if let Some(open) = self.text.take() {
            events.push(AgentEvent::TextDone { key: open.key });
        }
    }

    /// A finished part of an answer. For the main agent its text usually came before.
    fn assistant(&mut self, message: &Value, parent: Option<&str>, events: &mut Vec<AgentEvent>) {
        if parent.is_none() {
            self.begin_turn(events);
        }
        let answer = text_of(&message["message"]["id"]);
        let blocks = message["message"]["content"].as_array();
        for (index, block) in blocks.into_iter().flatten().enumerate() {
            let (thought, text) = match block["type"].as_str().unwrap_or_default() {
                "text" => (false, text_of(&block["text"])),
                "thinking" => (true, text_of(&block["thinking"])),
                "redacted_thinking" => continue,
                "tool_use" => {
                    self.start_tool(block, parent, events);
                    continue;
                }
                kind => {
                    events.push(AgentEvent::Item {
                        key: format!("{}/{index}", text_of(&message["uuid"])),
                        parent: parent.map(str::to_owned),
                        content: ItemContent::Other(skipper_protocol::OtherContent {
                            kind: kind.to_owned(),
                            json: block.to_string(),
                        }),
                    });
                    continue;
                }
            };
            if text.is_empty() {
                continue;
            }
            let mut key = format!("{}/{index}", text_of(&message["uuid"]));
            if parent.is_none()
                && let Some(open) = &self.text
                && open.key.starts_with(&format!("{answer}/"))
            {
                if open.length == text.len() {
                    continue;
                }
                // The stream had gaps.
                key = open.key.clone();
                self.text = None;
            }
            let content = AgentText {
                text,
                attachments: Vec::new(),
                complete: true,
            };
            events.push(AgentEvent::Item {
                key,
                parent: parent.map(str::to_owned),
                content: if thought {
                    ItemContent::Thought(content)
                } else {
                    ItemContent::AgentMessage(content)
                },
            });
        }
    }

    fn start_tool(&mut self, block: &Value, parent: Option<&str>, events: &mut Vec<AgentEvent>) {
        let key = text_of(&block["id"]);
        let name = text_of(&block["name"]);
        let parent = parent.map(str::to_owned);
        if tools::is_subagent(&name) {
            let title = text_of(&block["input"]["description"]);
            self.subagents.insert(key.clone(), title.clone());
            events.push(AgentEvent::Item {
                key,
                parent,
                content: ItemContent::Subagent(Subagent {
                    title,
                    status: WorkStatus::Running,
                }),
            });
            return;
        }
        let call = tools::start(&name, &block["input"], &self.folder);
        events.push(AgentEvent::Item {
            key: key.clone(),
            parent: parent.clone(),
            content: ItemContent::ToolCall(call.clone()),
        });
        self.tools.insert(key, OpenTool { parent, call });
    }

    fn set_status(&mut self, call: &str, status: ToolStatus, events: &mut Vec<AgentEvent>) {
        if let Some(tool) = self.tools.get_mut(call) {
            tool.call.status = status;
            events.push(AgentEvent::Item {
                key: call.to_owned(),
                parent: tool.parent.clone(),
                content: ItemContent::ToolCall(tool.call.clone()),
            });
        }
    }

    /// Repeats a message Skipper sent, or gives the results of tools.
    fn user(&mut self, message: &Value, events: &mut Vec<AgentEvent>) {
        if message["isReplay"] == true {
            // Not a message, but what became of a changed setting.
            if message["local_command_run"].is_object() {
                return;
            }
            events.push(AgentEvent::MessageTaken {
                id: ItemId(text_of(&message["uuid"])),
            });
            return;
        }
        let details = &message["tool_use_result"];
        let blocks = message["message"]["content"].as_array();
        for result in blocks.into_iter().flatten() {
            if result["type"] != "tool_result" {
                continue;
            }
            let key = text_of(&result["tool_use_id"]);
            if let Some(folder) = self.moves.remove(&key) {
                // Claude's shell stays there, but not after a command that failed, and not
                // outside the folders that Claude works in.
                let is_reset = result.to_string().contains("Shell cwd was reset to");
                if is_reset {
                    self.shell_folder = None;
                } else if result["is_error"] != true {
                    self.shell_folder = Some(folder);
                }
            }
            if result["is_error"] == true {
                self.end_subagent(&key, WorkStatus::Failed, events);
            } else if details["status"] == "completed" {
                self.end_subagent(&key, WorkStatus::Succeeded, events);
            }
            if let Some(task) = details["backgroundTaskId"].as_str() {
                self.start_shell(task.to_owned(), &key, String::new(), events);
            }
            if let Some(mut tool) = self.tools.remove(&key) {
                tools::finish(&mut tool.call, result, details);
                events.push(AgentEvent::Item {
                    key,
                    parent: tool.parent,
                    content: ItemContent::ToolCall(tool.call),
                });
            }
        }
    }

    fn end_subagent(&mut self, key: &str, status: WorkStatus, events: &mut Vec<AgentEvent>) {
        if let Some(title) = self.subagents.remove(key) {
            events.push(AgentEvent::Item {
                key: key.to_owned(),
                parent: None,
                content: ItemContent::Subagent(Subagent { title, status }),
            });
        }
    }

    fn start_shell(
        &mut self,
        task: String,
        call: &str,
        description: String,
        events: &mut Vec<AgentEvent>,
    ) {
        if self.shells.contains_key(&task) {
            return;
        }
        let tool = self.tools.get(call);
        let input = tool.and_then(|tool| tool.call.input_json.as_deref());
        let input: Option<Value> = input.and_then(|input| serde_json::from_str(input).ok());
        let command = input.and_then(|input| input["command"].as_str().map(str::to_owned));
        let command = command.unwrap_or(description);
        events.push(AgentEvent::Item {
            key: format!("shell-{task}"),
            parent: tool.and_then(|tool| tool.parent.clone()),
            content: ItemContent::Shell(BackgroundShell {
                command: command.clone(),
                status: WorkStatus::Running,
                output: String::new(),
                exit_code: None,
            }),
        });
        self.shells.insert(task, Some(command));
    }

    fn task_ended(&mut self, message: &Value, events: &mut Vec<AgentEvent>) {
        let task = text_of(&message["task_id"]);
        let status = match message["status"].as_str() {
            Some("completed") => WorkStatus::Succeeded,
            Some("failed") => WorkStatus::Failed,
            _ => WorkStatus::Stopped,
        };
        if let Some(call) = self.callers.get(&task).cloned() {
            self.end_subagent(&call, status, events);
        }
        if let Some(command) = self.shells.get_mut(&task).and_then(Option::take) {
            let summary = text_of(&message["summary"]);
            events.push(AgentEvent::Item {
                key: format!("shell-{task}"),
                parent: None,
                content: ItemContent::Shell(BackgroundShell {
                    command,
                    status,
                    output: end_of_file(&text_of(&message["output_file"])),
                    exit_code: exit_code(&summary),
                }),
            });
        }
    }

    fn asked(&mut self, message: &Value, events: &mut Vec<AgentEvent>) {
        let request = &message["request"];
        if request["subtype"] != "can_use_tool" {
            let text = "Claude Code asked for something Skipper does not know yet, and may be \
                        waiting for it. Interrupt it if it does not go on.";
            events.push(notice(NoticeLevel::Warning, text));
            return;
        }
        let key = text_of(&message["request_id"]);
        let tool = text_of(&request["tool_name"]);
        let input = request["input"].clone();
        let tool_call = text_of(&request["tool_use_id"]);
        // Claude asks about more than the user wants to be asked about.
        let mut verdict = self.check(&tool, &input, &tool_call, request["agent_id"].is_string());
        if self.is_planning && verdict == Verdict::Go && !leaves_things_alone(&tool, &input) {
            verdict = Verdict::Refuse(planning::NOT_YET);
        }
        let answer = match verdict {
            Verdict::Ask(acts) => match self.is_lost(&input, request["agent_id"].is_string()) {
                // Nothing would happen, so the user should not have to look at it.
                Some(reason) => Ok(refuse(&key, &reason)),
                None => Err(acts),
            },
            Verdict::Go => Ok(allow(&key, &input)),
            Verdict::Refuse(reason) => Ok(refuse(&key, reason)),
        };
        let acts = match answer {
            Ok(input) => {
                events.push(AgentEvent::Send { input });
                return;
            }
            Err(acts) => acts,
        };
        let content = if tool == "AskUserQuestion" {
            RequestContent::Questions(questions(&input))
        } else if tool == "ExitPlanMode" {
            RequestContent::Plan(ProposedPlan {
                text: text_of(&input["plan"]),
            })
        } else {
            RequestContent::Permission(Permission {
                title: tools::title(&tool, &input, &self.folder),
                options: options(),
            })
        };
        self.set_status(&tool_call, ToolStatus::Pending, events);
        let subagent = request["agent_id"].as_str();
        events.push(AgentEvent::Asked {
            key: key.clone(),
            parent: subagent.and_then(|id| self.callers.get(id).cloned()),
            tool_call: Some(tool_call.clone()),
            content,
            acts,
        });
        self.requests.insert(key, Asked { input, tool_call });
    }

    /// What to tell an agent whose command begins with going to a folder that is not there.
    fn is_lost(&self, input: &Value, is_subagent: bool) -> Option<String> {
        let folder = self.shell_folder(is_subagent);
        let missing = missing_folder(input["command"].as_str()?, folder)?;
        let folder = folder.to_string_lossy();
        // Then Skipper does not know where the shell is.
        if folder.starts_with("/dev/null") {
            return None;
        }
        Some(format!(
            "Nothing was run, because there is no folder `{missing}` here. You are in {folder} \
             already. Try again from there, or with a full path."
        ))
    }

    fn shell_folder(&self, is_subagent: bool) -> &Path {
        // A subagent's shell always begins in the chat's folder.
        let moved = self.shell_folder.as_deref().filter(|_| !is_subagent);
        Path::new(moved.unwrap_or(&self.folder))
    }

    fn check(&mut self, tool: &str, input: &Value, call: &str, is_subagent: bool) -> Verdict {
        if ["AskUserQuestion", "ExitPlanMode"].contains(&tool) {
            return Verdict::Ask(Vec::new());
        }
        let start = Path::new(&self.folder);
        if let Some(command) = input["command"].as_str() {
            let folder = self.shell_folder(is_subagent);
            let verdict = check_command(command, folder);
            let stays = is_subagent || input["run_in_background"] == true;
            if !stays && command.contains("cd") {
                let after = folder_after(command, folder);
                let after = after.to_string_lossy().into_owned();
                self.moves.insert(call.to_owned(), after);
            }
            verdict
        } else if tool.starts_with("mcp__") {
            check_tool(tool, input, start)
        } else {
            let path = ["file_path", "notebook_path", "path"]
                .iter()
                .find_map(|name| input[name].as_str());
            path.map_or(Verdict::Go, |path| check_file(path, start))
        }
    }

    fn result(&mut self, message: &Value, events: &mut Vec<AgentEvent>) {
        if message["startup_failure_reason"] == "resume_target_not_found" {
            events.push(AgentEvent::ConversationLost);
            events.push(notice(
                NoticeLevel::Warning,
                "Claude Code no longer has the earlier conversation, so Claude does not remember it.",
            ));
            return;
        }
        let failed = message["is_error"] == true;
        if !self.in_turn {
            if !failed {
                return;
            }
            self.begin_turn(events);
        }
        self.close_text(events);
        if let Some(size) = message["modelUsage"][&self.model]["contextWindow"].as_u64() {
            events.push(AgentEvent::Context {
                usage: ContextUsage {
                    used_tokens: self.used_tokens,
                    size_tokens: size,
                    cost: None,
                },
            });
        }
        let (reason, text) = ending(message, failed);
        self.in_turn = false;
        events.push(AgentEvent::TurnEnded {
            reason,
            message: text,
        });
    }
}

fn ending(message: &Value, failed: bool) -> (TurnEndReason, Option<String>) {
    let stopped = text_of(&message["terminal_reason"]).starts_with("aborted");
    if stopped {
        return (TurnEndReason::Interrupted, None);
    }
    if message["subtype"] == "error_max_turns" {
        return (TurnEndReason::MaxRequests, None);
    }
    if failed {
        let errors = message["errors"].as_array().into_iter().flatten();
        let text = match message["result"].as_str() {
            Some(text) => text.to_owned(),
            None => errors.map(text_of).collect::<Vec<_>>().join("\n"),
        };
        return (TurnEndReason::Failed, Some(text));
    }
    let reason = match message["stop_reason"].as_str() {
        Some("max_tokens") => TurnEndReason::MaxTokens,
        Some("refusal") => TurnEndReason::Refused,
        _ => TurnEndReason::Finished,
    };
    (reason, None)
}

/// Everything the model was given for its latest answer.
fn tokens(usage: &Value) -> u64 {
    [
        "input_tokens",
        "cache_read_input_tokens",
        "cache_creation_input_tokens",
    ]
    .iter()
    .filter_map(|name| usage[name].as_u64())
    .sum()
}

fn options() -> Vec<PermissionOption> {
    let option = |id: &str, label: &str, kind| PermissionOption {
        lasting: None,
        id: id.into(),
        label: label.into(),
        kind,
    };
    vec![
        option(ALLOW, "Allow", PermissionKind::AllowOnce),
        option(DENY, "Deny", PermissionKind::RejectOnce),
    ]
}

fn questions(input: &Value) -> Questions {
    let list = |value: &Value| value.as_array().cloned().unwrap_or_default();
    let questions = list(&input["questions"]).into_iter().enumerate();
    Questions {
        questions: questions
            .map(|(index, question)| Question {
                id: index.to_string(),
                text: text_of(&question["question"]),
                options: list(&question["options"])
                    .into_iter()
                    .enumerate()
                    .map(|(index, option)| QuestionOption {
                        id: index.to_string(),
                        label: text_of(&option["label"]),
                        description: option["description"].as_str().map(str::to_owned),
                    })
                    .collect(),
                allows_several: question["multiSelect"] == true,
                allows_text: true,
            })
            .collect(),
    }
}

/// Claude Code only gives the exit code in a sentence.
fn exit_code(summary: &str) -> Option<i32> {
    let (_, rest) = summary.rsplit_once("exit code ")?;
    let end = rest
        .find(|letter: char| !letter.is_ascii_digit())
        .unwrap_or(rest.len());
    rest[..end].parse().ok()
}

fn end_of_file(path: &str) -> String {
    let read = || -> std::io::Result<Vec<u8>> {
        if !std::fs::metadata(path)?.is_file() {
            return Ok(Vec::new());
        }
        let mut file = std::fs::File::open(path)?;
        let length = file.metadata()?.len();
        file.seek(SeekFrom::Start(length.saturating_sub(MAX_SHELL_OUTPUT)))?;
        let mut bytes = Vec::new();
        file.take(MAX_SHELL_OUTPUT).read_to_end(&mut bytes)?;
        Ok(bytes)
    };
    String::from_utf8_lossy(&read().unwrap_or_default()).into_owned()
}
