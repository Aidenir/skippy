//! Reads what `codex app-server` writes, one JSON message per line.
//!
//! One process serves the chat's own thread and a thread for each subagent.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use skipper_protocol::{
    AgentText, BackgroundShell, ContextUsage, ItemContent, ItemId, Notice, NoticeLevel,
    OtherContent, Permission, PermissionKind, PermissionOption, Plan, PlanEntry, PlanPriority,
    PlanStatus, Question, QuestionOption, Questions, RequestContent, Subagent, ToolCall,
    ToolStatus, TurnEndReason, TurnStart, WorkStatus,
};

use crate::asks_first::{Verdict, check_command, check_file, check_tool, opens_shell};
use crate::claude_tools::on_one_line;
use crate::codex_driver::{
    ACCESS, COMMAND, FILES, INITIALIZE, MESSAGE, MODELS, OPEN, QUESTIONS, RECOVER, SETTINGS,
    SKILLS, TOOL_SERVER, allow, deny, refuse,
};
use crate::codex_gaps;
use crate::codex_options::Offers;
use crate::codex_tools as tools;
use crate::driver::{AgentEvent, Phase};

/// What has to be remembered between lines.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    folder: String,
    /// The chat's own thread. Known from the start if it continues an earlier one.
    pub thread: String,
    open: bool,
    broken: bool,
    /// Codex has saved the conversation, so it can be continued later.
    saved: bool,
    /// The running turn of the chat's own thread, and the one before it.
    turn: Option<String>,
    ended_turn: String,
    /// The running turn began, but nothing has told why yet.
    is_unexplained: bool,
    /// The turns that Skipper asked for, and why.
    recovery_turn: String,
    message_turn: String,
    /// Messages that Codex accepted for a turn but has not taken in, with that turn.
    accepted: BTreeMap<String, String>,
    /// Messages that Codex could not take during this turn.
    refused: Vec<String>,
    /// The text that is coming in, by thread.
    texts: BTreeMap<String, OpenText>,
    /// Tool calls without a result, by Codex's id for the item.
    tools: BTreeMap<String, OpenTool>,
    /// Commands that outlived their turn.
    shells: BTreeMap<String, Shell>,
    subagents: BTreeMap<String, OpenSubagent>,
    pub requests: BTreeMap<String, Asked>,
    used_tokens: u64,
    context_size: Option<u64>,
    /// Codex repeats its warnings.
    told: BTreeSet<String>,
    told_trouble: bool,
    paid_extra: bool,
    is_new: bool,
    /// The questions about what Codex offers that it has not answered.
    unanswered: BTreeSet<String>,
    pub offers: Offers,
}

#[derive(Serialize, Deserialize)]
struct OpenText {
    key: String,
    length: usize,
}

#[derive(Serialize, Deserialize)]
struct OpenTool {
    thread: String,
    call: ToolCall,
    /// Only for commands.
    command: Option<String>,
    output: String,
}

#[derive(Serialize, Deserialize)]
struct Shell {
    thread: String,
    command: String,
}

#[derive(Serialize, Deserialize)]
struct OpenSubagent {
    title: String,
    /// The thread that started it.
    starter: String,
    turn: Option<String>,
}

/// What an answer needs to know.
#[derive(Default, Clone, Serialize, Deserialize)]
pub struct Asked {
    pub method: String,
    item: Option<String>,
}

pub fn read(saved: &mut Value, line: &str) -> Vec<AgentEvent> {
    let mut events = Vec::new();
    let Ok(message) = serde_json::from_str::<Value>(line) else {
        if !line.trim().is_empty() {
            let text = format!("Codex said something Skipper cannot read: {line}");
            events.push(notice(NoticeLevel::Warning, text));
        }
        return events;
    };
    let mut state = State::load(saved);
    if !state.broken {
        state.explain_turn(&message, &mut events);
        state.message(&message, &mut events);
        *saved = state.save();
    }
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

fn agent_key(thread: &str) -> String {
    format!("agent-{thread}")
}

/// An error in words, with the details that Codex gives beside it.
fn error_text(error: &Value) -> String {
    let message = text_of(&error["message"]);
    match error["additionalDetails"].as_str() {
        Some(details) if !details.is_empty() => format!("{message}\n\n{details}"),
        _ => message,
    }
}

impl State {
    pub fn new(folder: &str, resume: Option<&str>) -> Self {
        Self {
            folder: folder.to_owned(),
            thread: resume.unwrap_or_default().to_owned(),
            is_new: resume.is_none(),
            unanswered: [SETTINGS, MODELS, SKILLS].map(str::to_owned).into(),
            ..Self::default()
        }
    }

    pub fn load(value: &Value) -> Self {
        Self::deserialize(value).unwrap_or_default()
    }

    pub fn save(&self) -> Value {
        json!(self)
    }

    pub fn phase(&self) -> Phase {
        match (self.broken, self.open) {
            (true, _) => Phase::Broken,
            (false, true) if self.unanswered.is_empty() => Phase::Ready,
            (false, _) => Phase::Starting,
        }
    }

    /// The threads that are working, with their turns.
    pub fn running_turns(&self) -> Vec<(String, String)> {
        let subagents = self.subagents.iter();
        let subagents =
            subagents.filter_map(|(thread, agent)| Some((thread, agent.turn.as_ref()?)));
        let own = self.turn.as_ref().map(|turn| (&self.thread, turn));
        own.into_iter()
            .chain(subagents)
            .map(|(thread, turn)| (thread.clone(), turn.clone()))
            .collect()
    }

    fn message(&mut self, message: &Value, events: &mut Vec<AgentEvent>) {
        let params = &message["params"];
        match (message["method"].as_str(), &message["id"]) {
            (None, Value::String(id)) => self.response(id, message, events),
            (None, _) => {}
            (Some(method), Value::Null) => self.notification(method, params, events),
            (Some(method), id) => self.asked(method, &id.to_string(), params, events),
        }
    }

    // Responses

    fn response(&mut self, id: &str, message: &Value, events: &mut Vec<AgentEvent>) {
        let failed = !message["error"].is_null();
        let turn = text_of(&message["result"]["turn"]["id"]);
        self.unanswered.remove(id);
        match id {
            INITIALIZE if failed => self.give_up(&message["error"], events),
            OPEN if failed => {
                let lost = text_of(&message["error"]["message"]).contains("no rollout found");
                if !self.thread.is_empty() && lost {
                    self.broken = true;
                    events.push(AgentEvent::ConversationLost);
                    events.push(notice(
                        NoticeLevel::Warning,
                        "Codex no longer has the earlier conversation, so it does not remember it.",
                    ));
                } else {
                    self.give_up(&message["error"], events);
                }
            }
            OPEN => {
                self.open = true;
                if self.is_new {
                    self.offers.began_with(&message["result"]);
                }
                self.thread = text_of(&message["result"]["thread"]["id"]);
                if let Some(folder) = message["result"]["cwd"].as_str() {
                    self.folder = folder.to_owned();
                }
            }
            MODELS => self.offers.hear_models(&message["result"]),
            SKILLS => self.offers.hear_skills(&message["result"]),
            SETTINGS => {
                self.offers.hear_settings(&message["result"]["config"]);
                // Once per chat is enough for what follows.
                if !self.is_new {
                    return;
                }
                let folder = Path::new(&self.folder);
                let mut gaps = codex_gaps::rules(folder);
                gaps.extend(codex_gaps::tools(&message["result"]["config"], folder));
                if !gaps.is_empty() {
                    let text = format!(
                        "Your own Codex settings allow things that Skipper would ask you about \
                         first, such as merging. Codex can do these without a question: {}.",
                        gaps.join(", ")
                    );
                    events.push(notice(NoticeLevel::Warning, text));
                }
            }
            RECOVER if failed => self.give_up(&message["error"], events),
            RECOVER => self.recovery_turn = turn,
            _ => {
                let Some(id) = id.strip_prefix(MESSAGE).map(str::to_owned) else {
                    return;
                };
                if !failed {
                    if !turn.is_empty() && turn == self.ended_turn {
                        events.push(AgentEvent::MessageLost { id: ItemId(id) });
                    } else {
                        self.message_turn.clone_from(&turn);
                        self.accepted.insert(id, turn);
                    }
                } else if self.turn.is_some() {
                    // Some turns take no messages, such as one that makes room.
                    self.refused.push(id);
                } else {
                    self.give_up(&message["error"], events);
                }
            }
        }
    }

    /// Without this, the chat would wait for a turn that never comes.
    fn give_up(&mut self, error: &Value, events: &mut Vec<AgentEvent>) {
        self.broken = true;
        let text = format!("Codex could not start working: {}", error_text(error));
        events.push(notice(NoticeLevel::Error, text));
    }

    // Notifications

    fn notification(&mut self, method: &str, params: &Value, events: &mut Vec<AgentEvent>) {
        let thread = text_of(&params["threadId"]);
        let key = text_of(&params["itemId"]);
        match method {
            "turn/started" => self.turn_started(&thread, text_of(&params["turn"]["id"]), events),
            "turn/completed" => self.turn_completed(&thread, &params["turn"], events),
            "item/started" => self.item(&thread, &params["item"], false, events),
            "item/completed" => self.item(&thread, &params["item"], true, events),
            "item/agentMessage/delta" | "item/plan/delta" => {
                self.text(&thread, key, false, text_of(&params["delta"]), events);
            }
            "item/reasoning/summaryTextDelta" | "item/reasoning/textDelta" => {
                self.text(&thread, key, true, text_of(&params["delta"]), events);
            }
            "item/reasoning/summaryPartAdded" if params["summaryIndex"] != 0 => {
                self.text(&thread, key, true, "\n\n".to_owned(), events);
            }
            "item/commandExecution/outputDelta" => {
                let text = text_of(&params["delta"]);
                if let Some(tool) = self.tools.get_mut(&key) {
                    tool.output.push_str(&text);
                    tools::shorten(&mut tool.output);
                } else if self.shells.contains_key(&key) {
                    let key = format!("shell-{key}");
                    events.push(AgentEvent::ShellOutput { key, text });
                }
            }
            "turn/plan/updated" => {
                let entries = params["plan"].as_array().into_iter().flatten();
                events.push(AgentEvent::Item {
                    key: format!("plan-{}", text_of(&params["turnId"])),
                    parent: self.parent(&thread),
                    content: ItemContent::Plan(Plan {
                        entries: entries.map(plan_entry).collect(),
                    }),
                });
            }
            "serverRequest/resolved" => self.resolved(params["requestId"].to_string(), events),
            "thread/tokenUsage/updated" if thread == self.thread => {
                let usage = &params["tokenUsage"];
                self.used_tokens = usage["last"]["totalTokens"].as_u64().unwrap_or(0);
                self.context_size = usage["modelContextWindow"].as_u64();
            }
            "account/rateLimits/updated" => self.limits(&params["rateLimits"], events),
            "error" if params["willRetry"] == true && !self.told_trouble => {
                self.told_trouble = true;
                let error = error_text(&params["error"]);
                let text = format!("Codex has trouble reaching its model and tries again. {error}");
                events.push(notice(NoticeLevel::Warning, text));
            }
            "warning" | "guardianWarning" => self.warn(text_of(&params["message"]), events),
            "configWarning" => {
                let mut text = text_of(&params["summary"]);
                if let Some(details) = params["details"].as_str() {
                    text = format!("{text}\n\n{details}");
                }
                self.warn(text, events);
            }
            _ => {}
        }
    }

    fn warn(&mut self, text: String, events: &mut Vec<AgentEvent>) {
        if !text.is_empty() && self.told.insert(text.clone()) {
            events.push(notice(NoticeLevel::Warning, text));
        }
    }

    fn limits(&mut self, limits: &Value, events: &mut Vec<AgentEvent>) {
        let reached = ["primary", "secondary"]
            .iter()
            .any(|window| limits[window]["usedPercent"].as_f64() >= Some(100.0));
        let credits = &limits["credits"];
        let paid = reached && (credits["hasCredits"] == true || credits["unlimited"] == true);
        if paid && !self.paid_extra {
            events.push(notice(
                NoticeLevel::Warning,
                "Your plan's limit is reached. Codex may now be using paid credits.",
            ));
        }
        self.paid_extra = paid;
    }

    /// The item of the subagent that works in this thread.
    fn parent(&self, thread: &str) -> Option<String> {
        (thread != self.thread).then(|| agent_key(thread))
    }

    // Turns

    /// Codex can begin a turn before it answers the request for it. Then that answer or the
    /// turn's first item tells why it began. Codex begins some turns by itself.
    fn explain_turn(&mut self, message: &Value, events: &mut Vec<AgentEvent>) {
        if !self.is_unexplained {
            return;
        }
        let params = &message["params"];
        let item = &params["item"];
        let by = match (message["id"].as_str(), message["method"].as_str()) {
            (Some(id), None) => {
                let turn = message["result"]["turn"]["id"].as_str();
                if turn.is_none() || turn != self.turn.as_deref() {
                    return;
                }
                match id {
                    RECOVER => TurnStart::Recovery,
                    _ => TurnStart::Message,
                }
            }
            (_, Some(method))
                if method == "error"
                    || method.starts_with("item/")
                    || method.starts_with("turn/") =>
            {
                if params["threadId"] != self.thread.as_str() {
                    return;
                }
                match item["clientId"].as_str() {
                    Some(RECOVER) => TurnStart::Recovery,
                    Some(_) => TurnStart::Message,
                    None => TurnStart::Agent,
                }
            }
            _ => return,
        };
        self.is_unexplained = false;
        events.push(AgentEvent::TurnStarted { by });
    }

    fn turn_started(&mut self, thread: &str, turn: String, events: &mut Vec<AgentEvent>) {
        if thread != self.thread {
            self.meet_subagent(thread, None, "", events);
            if let Some(agent) = self.subagents.get_mut(thread) {
                agent.turn = Some(turn);
            }
            self.show_subagent(thread, WorkStatus::Running, events);
            return;
        }
        let by = if turn == self.recovery_turn {
            Some(TurnStart::Recovery)
        } else if turn == self.message_turn {
            Some(TurnStart::Message)
        } else {
            None
        };
        self.turn = Some(turn);
        self.told_trouble = false;
        self.is_unexplained = by.is_none();
        events.extend(by.map(|by| AgentEvent::TurnStarted { by }));
    }

    fn turn_completed(&mut self, thread: &str, turn: &Value, events: &mut Vec<AgentEvent>) {
        self.close_text(thread, events);
        self.leave_commands(thread, events);
        let status = text_of(&turn["status"]);
        if thread != self.thread {
            if let Some(agent) = self.subagents.get_mut(thread) {
                agent.turn = None;
            }
            let status = match status.as_str() {
                "completed" => WorkStatus::Succeeded,
                "failed" => WorkStatus::Failed,
                _ => WorkStatus::Stopped,
            };
            self.show_subagent(thread, status, events);
            return;
        }
        if let Some(size_tokens) = self.context_size {
            events.push(AgentEvent::Context {
                usage: ContextUsage {
                    used_tokens: self.used_tokens,
                    size_tokens,
                    cost: None,
                },
            });
        }
        self.turn = None;
        self.ended_turn = text_of(&turn["id"]);
        let (reason, message) = match status.as_str() {
            "completed" => (TurnEndReason::Finished, None),
            "interrupted" => (TurnEndReason::Interrupted, None),
            _ => (TurnEndReason::Failed, Some(error_text(&turn["error"]))),
        };
        events.push(AgentEvent::TurnEnded { reason, message });
        // An interrupted turn drops what it had not taken in yet.
        let accepted = std::mem::take(&mut self.accepted);
        let (lost, accepted): (BTreeMap<_, _>, _) = accepted
            .into_iter()
            .partition(|(_, turn)| *turn == self.ended_turn);
        self.accepted = accepted;
        let lost = lost.into_keys().chain(std::mem::take(&mut self.refused));
        events.extend(lost.map(|id| AgentEvent::MessageLost { id: ItemId(id) }));
    }

    /// Commands go on when their turn ends, also when it was interrupted.
    fn leave_commands(&mut self, thread: &str, events: &mut Vec<AgentEvent>) {
        let running: Vec<String> = self
            .tools
            .iter()
            .filter(|(_, tool)| tool.thread == thread && tool.command.is_some())
            .filter(|(_, tool)| tool.call.status == ToolStatus::Running)
            .map(|(key, _)| key.clone())
            .collect();
        for key in running {
            let Some(mut tool) = self.tools.remove(&key) else {
                continue;
            };
            let command = tool.command.unwrap_or_default();
            tool.call.status = ToolStatus::Succeeded;
            events.push(AgentEvent::Item {
                key: key.clone(),
                parent: self.parent(thread),
                content: ItemContent::ToolCall(tool.call),
            });
            events.push(AgentEvent::Item {
                key: format!("shell-{key}"),
                parent: self.parent(thread),
                content: ItemContent::Shell(BackgroundShell {
                    command: command.clone(),
                    status: WorkStatus::Running,
                    output: tool.output,
                    exit_code: None,
                }),
            });
            let thread = thread.to_owned();
            self.shells.insert(key, Shell { thread, command });
        }
        self.tools.retain(|_, tool| tool.thread != thread);
    }

    // Subagents

    /// Codex tells about a new subagent in two ways, depending on the model.
    fn meet_subagent(
        &mut self,
        thread: &str,
        title: Option<String>,
        starter: &str,
        events: &mut Vec<AgentEvent>,
    ) {
        if thread.is_empty() || thread == self.thread {
            return;
        }
        let known = self.subagents.get_mut(thread);
        match (known, title) {
            (Some(agent), Some(title)) if agent.title != title => agent.title = title,
            (Some(_), _) => return,
            (None, title) => {
                let agent = OpenSubagent {
                    title: title.unwrap_or_else(|| "Subagent".into()),
                    starter: starter.to_owned(),
                    turn: None,
                };
                self.subagents.insert(thread.to_owned(), agent);
            }
        }
        self.show_subagent(thread, WorkStatus::Running, events);
    }

    fn show_subagent(&self, thread: &str, status: WorkStatus, events: &mut Vec<AgentEvent>) {
        if let Some(agent) = self.subagents.get(thread) {
            let starter = Some(&agent.starter).filter(|starter| !starter.is_empty());
            events.push(AgentEvent::Item {
                key: agent_key(thread),
                parent: starter.and_then(|starter| self.parent(starter)),
                content: ItemContent::Subagent(Subagent {
                    title: agent.title.clone(),
                    status,
                }),
            });
        }
    }

    // Texts

    fn text(
        &mut self,
        thread: &str,
        key: String,
        thought: bool,
        text: String,
        events: &mut Vec<AgentEvent>,
    ) {
        if text.is_empty() {
            return;
        }
        match self.texts.get_mut(thread) {
            Some(open) if open.key == key => open.length += text.len(),
            _ => {
                self.close_text(thread, events);
                let open = OpenText {
                    key: key.clone(),
                    length: text.len(),
                };
                self.texts.insert(thread.to_owned(), open);
            }
        }
        events.push(AgentEvent::Text {
            key,
            parent: self.parent(thread),
            thought,
            text,
        });
    }

    fn close_text(&mut self, thread: &str, events: &mut Vec<AgentEvent>) {
        if let Some(open) = self.texts.remove(thread) {
            events.push(AgentEvent::TextDone { key: open.key });
        }
    }

    /// The whole text. Usually all of it came before.
    fn whole_text(
        &mut self,
        thread: &str,
        key: String,
        thought: bool,
        text: String,
        events: &mut Vec<AgentEvent>,
    ) {
        let open = self.texts.get(thread).filter(|open| open.key == key);
        if text.is_empty() || open.is_some_and(|open| open.length == text.len()) {
            self.close_text(thread, events);
            return;
        }
        self.texts.remove(thread);
        let text = AgentText {
            text,
            attachments: Vec::new(),
            complete: true,
        };
        events.push(AgentEvent::Item {
            key,
            parent: self.parent(thread),
            content: if thought {
                ItemContent::Thought(text)
            } else {
                ItemContent::AgentMessage(text)
            },
        });
    }

    // Items

    fn item(&mut self, thread: &str, item: &Value, done: bool, events: &mut Vec<AgentEvent>) {
        let key = text_of(&item["id"]);
        match item["type"].as_str().unwrap_or_default() {
            "userMessage" if thread == self.thread => {
                // A message during an answer cuts that answer short.
                self.close_text(thread, events);
                if !self.saved {
                    self.saved = true;
                    let resume_id = thread.to_owned();
                    events.push(AgentEvent::Conversation { resume_id });
                }
                if let Some(id) = item["clientId"].as_str().filter(|id| *id != RECOVER) {
                    self.accepted.remove(id);
                    events.push(AgentEvent::MessageTaken {
                        id: ItemId(id.to_owned()),
                    });
                }
            }
            "agentMessage" | "plan" if done => {
                self.whole_text(thread, key, false, text_of(&item["text"]), events);
            }
            "reasoning" if done => {
                let parts = |name: &str| {
                    let parts = item[name].as_array().into_iter().flatten();
                    parts.map(text_of).collect::<Vec<_>>()
                };
                let summary = parts("summary").join("\n\n");
                let text = if summary.is_empty() {
                    parts("content").concat()
                } else {
                    summary
                };
                self.whole_text(thread, key, true, text, events);
            }
            "collabAgentToolCall" if item["tool"] == "spawnAgent" => {
                let title = first_line(&text_of(&item["prompt"]));
                for agent in item["receiverThreadIds"].as_array().into_iter().flatten() {
                    self.meet_subagent(&text_of(agent), Some(title.clone()), thread, events);
                }
            }
            "subAgentActivity" if item["kind"] == "started" => {
                let path = text_of(&item["agentPath"]);
                let title = path.rsplit('/').next().map(str::to_owned);
                self.meet_subagent(&text_of(&item["agentThreadId"]), title, thread, events);
            }
            "contextCompaction" if done && thread == self.thread => events.push(notice(
                NoticeLevel::Info,
                "Codex summarised the conversation to make room.",
            )),
            "userMessage"
            | "agentMessage"
            | "plan"
            | "reasoning"
            | "collabAgentToolCall"
            | "subAgentActivity"
            | "contextCompaction"
            | "hookPrompt"
            | "sleep"
            | "functionCallOutput" => {}
            kind => match tools::tool_call(item, &self.folder) {
                Some(call) => self.tool(thread, key, item, call, done, events),
                None if done => events.push(AgentEvent::Item {
                    key,
                    parent: self.parent(thread),
                    content: ItemContent::Other(OtherContent {
                        kind: kind.to_owned(),
                        json: item.to_string(),
                    }),
                }),
                None => {}
            },
        }
    }

    fn tool(
        &mut self,
        thread: &str,
        key: String,
        item: &Value,
        mut call: ToolCall,
        done: bool,
        events: &mut Vec<AgentEvent>,
    ) {
        let command = item["command"].as_str().map(tools::command);
        if done && let Some(shell) = self.shells.remove(&key) {
            let exit_code = item["exitCode"].as_i64();
            let mut output = text_of(&item["aggregatedOutput"]);
            tools::shorten(&mut output);
            events.push(AgentEvent::Item {
                key: format!("shell-{key}"),
                parent: self.parent(&shell.thread),
                content: ItemContent::Shell(BackgroundShell {
                    command: shell.command,
                    status: match (call.status, exit_code) {
                        (ToolStatus::Succeeded, _) => WorkStatus::Succeeded,
                        (_, Some(0..)) => WorkStatus::Failed,
                        _ => WorkStatus::Stopped,
                    },
                    output,
                    exit_code: exit_code.and_then(|code| i32::try_from(code).ok()),
                }),
            });
            return;
        }
        if done {
            // Not every kind of item says how it ended.
            if call.status == ToolStatus::Running {
                call.status = ToolStatus::Succeeded;
            }
            self.tools.remove(&key);
        } else {
            let tool = OpenTool {
                thread: thread.to_owned(),
                call: call.clone(),
                command,
                output: String::new(),
            };
            self.tools.insert(key.clone(), tool);
        }
        events.push(AgentEvent::Item {
            key,
            parent: self.parent(thread),
            content: ItemContent::ToolCall(call),
        });
    }

    fn set_status(&mut self, key: &str, status: ToolStatus, events: &mut Vec<AgentEvent>) {
        let Some(tool) = self.tools.get_mut(key) else {
            return;
        };
        tool.call.status = status;
        let (thread, call) = (tool.thread.clone(), tool.call.clone());
        events.push(AgentEvent::Item {
            key: key.to_owned(),
            parent: self.parent(&thread),
            content: ItemContent::ToolCall(call),
        });
    }

    // Requests

    fn asked(&mut self, method: &str, key: &str, params: &Value, events: &mut Vec<AgentEvent>) {
        let thread = text_of(&params["threadId"]);
        let mut item = params["itemId"].as_str().map(str::to_owned);
        // Codex asks about everything, which is more than the user wants to be asked about.
        let answer = match self.check(method, params) {
            Verdict::Ask(acts) => Err(acts),
            Verdict::Go => Ok(allow(key, method, &params["permissions"])),
            Verdict::Refuse(_) => Ok(deny(key, method)),
        };
        let acts = match answer {
            Ok(input) => {
                events.push(AgentEvent::Send { input });
                return;
            }
            Err(acts) => acts,
        };
        let content = match method {
            COMMAND => RequestContent::Permission(permission(command_title(params, &self.folder))),
            QUESTIONS if !asks_for_secret(params) => {
                RequestContent::Questions(questions(&params["questions"]))
            }
            TOOL_SERVER if is_plain_question(params) => {
                item = self.waiting_tool(&thread, params);
                RequestContent::Permission(permission(tool_server_title(params)))
            }
            _ => {
                let input = refuse(key);
                events.push(AgentEvent::Send { input });
                let text = format!(
                    "Codex asked for something that Skipper cannot show yet, so it was refused \
                     ({method})."
                );
                events.push(notice(NoticeLevel::Warning, text));
                return;
            }
        };
        if let Some(item) = &item {
            self.set_status(item, ToolStatus::Pending, events);
        }
        events.push(AgentEvent::Asked {
            key: key.to_owned(),
            parent: self.parent(&thread),
            tool_call: item.clone(),
            content,
            acts,
        });
        let asked = Asked {
            method: method.to_owned(),
            item,
        };
        self.requests.insert(key.to_owned(), asked);
    }

    fn check(&self, method: &str, params: &Value) -> Verdict {
        match method {
            COMMAND if params["command"].is_string() => {
                let folder = params["cwd"].as_str().unwrap_or(&self.folder);
                let command = tools::command(&text_of(&params["command"]));
                if opens_shell(&command) {
                    // Codex does not ask about what it types into a running command.
                    return Verdict::Refuse("Run each command by itself.");
                }
                check_command(&command, Path::new(folder))
            }
            FILES => {
                let item = params["itemId"]
                    .as_str()
                    .and_then(|item| self.tools.get(item));
                let mut files = item.iter().flat_map(|tool| &tool.call.locations);
                if files.any(|file| check_file(&file.path, Path::new(&self.folder)) != Verdict::Go)
                {
                    return Verdict::Refuse("These files belong to Skipper.");
                }
                Verdict::Go
            }
            COMMAND | ACCESS => Verdict::Go,
            TOOL_SERVER if is_plain_question(params) => {
                // Without a call, it is the tool server itself that wants to know something.
                let about = &params["_meta"];
                let Some(tool) = about["tool_name"].as_str() else {
                    return Verdict::Ask(Vec::new());
                };
                check_tool(tool, &about["tool_params"], Path::new(&self.folder))
            }
            _ => Verdict::Ask(Vec::new()),
        }
    }

    /// The call that a tool server's question is about, which the question does not say.
    fn waiting_tool(&self, thread: &str, params: &Value) -> Option<String> {
        let name = format!(
            "{}/{}",
            text_of(&params["serverName"]),
            text_of(&params["_meta"]["tool_name"])
        );
        let mut tools = self.tools.iter();
        let found = tools.find(|(_, tool)| {
            tool.thread == thread
                && tool.call.status == ToolStatus::Running
                && tool.call.name.as_ref() == Some(&name)
        });
        found.map(|(key, _)| key.clone())
    }

    fn resolved(&mut self, key: String, events: &mut Vec<AgentEvent>) {
        if let Some(asked) = self.requests.remove(&key) {
            if let Some(item) = &asked.item {
                self.set_status(item, ToolStatus::Running, events);
            }
            // Has no effect on a request that the user answered.
            events.push(AgentEvent::Withdrawn { key });
        }
    }
}

fn first_line(text: &str) -> String {
    const MAX: usize = 80;
    let line = text.trim().lines().next().unwrap_or_default();
    match line.char_indices().nth(MAX) {
        Some((end, _)) => format!("{}…", on_one_line(&line[..end])),
        None => on_one_line(line),
    }
}

fn plan_entry(step: &Value) -> PlanEntry {
    PlanEntry {
        text: text_of(&step["step"]),
        priority: PlanPriority::Medium,
        status: match step["status"].as_str() {
            Some("completed") => PlanStatus::Completed,
            Some("inProgress") => PlanStatus::InProgress,
            _ => PlanStatus::Pending,
        },
    }
}

/// Says everything that the user would allow.
fn command_title(params: &Value, folder: &str) -> String {
    if let Some(host) = params["networkApprovalContext"]["host"].as_str() {
        let protocol = text_of(&params["networkApprovalContext"]["protocol"]);
        return on_one_line(&format!("Connect to {host} ({protocol})"));
    }
    let mut title = on_one_line(&tools::command(&text_of(&params["command"])));
    if params["kind"] == "writeStdin" {
        title = format!("Type into a running command: {title}");
    }
    let cwd = text_of(&params["cwd"]);
    if !cwd.is_empty() && cwd != folder {
        title = format!("{title} (in {})", on_one_line(&cwd));
    }
    if !params["additionalPermissions"].is_null() {
        let access = on_one_line(&params["additionalPermissions"].to_string());
        title = format!("{title} (with more access: {access})");
    }
    title
}

fn permission(title: String) -> Permission {
    let option = |id: &str, label: &str, kind| PermissionOption {
        lasting: None,
        id: id.into(),
        label: label.into(),
        kind,
    };
    let options = vec![
        option("allow", "Allow", PermissionKind::AllowOnce),
        option("deny", "Deny", PermissionKind::RejectOnce),
    ];
    Permission { title, options }
}

/// A tool server can also send a form or a link. Those are not shown yet.
fn is_plain_question(params: &Value) -> bool {
    let fields = params["requestedSchema"]["properties"].as_object();
    params["mode"] == "form" && fields.is_none_or(serde_json::Map::is_empty)
}

fn tool_server_title(params: &Value) -> String {
    let server = text_of(&params["serverName"]);
    let title = match params["_meta"]["tool_name"].as_str() {
        Some(tool) => format!("{tool} ({server}) {}", params["_meta"]["tool_params"]),
        None => format!("{server} asks: {}", text_of(&params["message"])),
    };
    on_one_line(&title)
}

/// An answer is saved in the chat, which is no place for a password.
fn asks_for_secret(params: &Value) -> bool {
    let mut questions = params["questions"].as_array().into_iter().flatten();
    questions.any(|question| question["isSecret"] == true)
}

fn questions(asked: &Value) -> Questions {
    let list = |value: &Value| value.as_array().cloned().unwrap_or_default();
    let question = |question: &Value| {
        let options = list(&question["options"]).into_iter().enumerate();
        let options: Vec<QuestionOption> = options
            .map(|(index, option)| QuestionOption {
                id: index.to_string(),
                label: text_of(&option["label"]),
                description: option["description"].as_str().map(str::to_owned),
            })
            .collect();
        Question {
            id: text_of(&question["id"]),
            text: text_of(&question["question"]),
            allows_several: false,
            allows_text: question["isOther"] == true || options.is_empty(),
            options,
        }
    };
    Questions {
        questions: list(asked).iter().map(question).collect(),
    }
}
