//! Reads what Pi writes in its RPC mode, one JSON message per line.

use std::collections::BTreeMap;
use std::path::Path;

use semver::Version;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use skipper_protocol::{
    ChatSettings, ContextUsage, ItemContent, ItemId, Notice, NoticeLevel, Permission,
    PermissionKind, PermissionOption, ProposedPlan, Question, QuestionOption, Questions,
    RequestContent, ToolCall, ToolStatus, TurnEndReason, TurnStart,
};

use crate::acp_tools::{list, text_of};
use crate::asks_first::{Verdict, check_command, check_file, check_tool};
use crate::claude_tools::on_one_line;
use crate::driver::{AgentEvent, Phase, Start};
use crate::pi_driver::{
    ALLOWED, ANSWERED, APPROVED, CONTEXT, EFFORT, GO_ON, HELLO, INTERRUPTED, MODEL, OLDEST_VERSION,
    OPEN, PERMISSION, PROMPT, RECOVER, RECOVERY, YES, command, respond, say,
};
use crate::pi_options::{Choice, Settings};
use crate::pi_tools as tools;
use crate::plan_in_words::{PlanReader, RULES};
use crate::planning;

/// What has to be remembered between lines.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    folder: String,
    session: String,
    is_new: bool,
    /// Skipper's extension is there. Without it, Pi would ask nobody.
    greeted: bool,
    open: bool,
    broken: bool,
    /// What the chat wants, until Pi was told.
    wanted: ChatSettings,
    settings: Settings,
    /// What to continue with once the conversation is open.
    recovery: Option<String>,
    turn: Option<Turn>,
    /// Messages that Pi has, but that its model has not got to.
    waiting: Vec<String>,
    /// Those that the model got to, but has not said anything after.
    unanswered: Vec<String>,
    text: Option<OpenText>,
    /// Tool calls without a result.
    tools: BTreeMap<String, ToolCall>,
    requests: BTreeMap<String, Asked>,
    next_text: u64,
    /// Nothing may change until the user has approved a plan.
    is_planning: bool,
    plan: PlanReader,
    /// The request with the plan that the turn waits for.
    open_plan: Option<String>,
}

#[derive(Default, Serialize, Deserialize)]
struct Turn {
    /// Pi has yet to repeat the message that it began with.
    expects_message: bool,
    /// Why the model stopped, if that was the last thing it did.
    failure: Option<String>,
    told_trouble: bool,
}

#[derive(Serialize, Deserialize)]
struct OpenText {
    key: String,
    thought: bool,
}

#[derive(Default, Serialize, Deserialize)]
struct Asked {
    tool: Option<String>,
    is_yes_or_no: bool,
}

/// The conversation, and what it uses unless the user picks something else, from what the chat
/// remembers.
pub fn remembered(resume: &str) -> (&str, Choice) {
    let mut parts = resume.split(' ');
    let session = parts.next().unwrap_or_default();
    let mut part = || parts.next().map(str::to_owned);
    let (model, effort) = (part(), part());
    (session, Choice { model, effort })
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

/// Pi's own help is about its terminal.
fn error_text(error: &str) -> String {
    match error.split_once("\n\nUse /login") {
        Some((error, _)) => format!(
            "{error}\n\nTo sign in, run `pi` in a terminal and type `/login`, and then send your \
             message again."
        ),
        None => error.to_owned(),
    }
}

fn only_looks(tool: &str, input: &Value) -> bool {
    match tool {
        "bash" => planning::only_looks(text_of(&input["command"])),
        // What it calls is asked about too.
        "read" | "grep" | "find" | "ls" | "codemode" => true,
        "edit" | "write" | "powershell" => false,
        _ => planning::tool_only_looks(tool),
    }
}

impl State {
    pub fn new(start: &Start) -> Self {
        let (session, usual) = remembered(start.resume.as_deref().unwrap_or_default());
        Self {
            folder: start.folder.clone(),
            session: session.to_owned(),
            settings: Settings::resumed(usual),
            is_new: start.resume.is_none(),
            wanted: start.settings.clone(),
            is_planning: start.settings.plan_first,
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
            (false, true) if !self.settings.are_changing() && self.open_plan.is_none() => {
                Phase::Ready
            }
            (false, _) => Phase::Starting,
        }
    }

    /// The input to send now, if there is any.
    pub fn configure(&mut self, wanted: &ChatSettings) -> Option<String> {
        self.wanted = wanted.clone();
        self.is_planning = wanted.plan_first;
        // What it uses is only known then.
        self.open.then(|| self.settings.change(wanted)).flatten()
    }

    pub fn requests(&self) -> impl Iterator<Item = &str> {
        self.requests.keys().map(String::as_str)
    }

    pub fn is_yes_or_no(&self, request: &str) -> bool {
        let asked = self.requests.get(request);
        asked.is_some_and(|asked| asked.is_yes_or_no)
    }

    fn resume_id(&self) -> String {
        let usual = self.settings.usual();
        let parts = [&usual.model, &usual.effort].into_iter().flatten();
        parts.fold(self.session.clone(), |id, part| format!("{id} {part}"))
    }
}

pub fn read(saved: &mut Value, line: &str) -> Vec<AgentEvent> {
    let mut events = Vec::new();
    let Ok(message) = serde_json::from_str::<Value>(line) else {
        if !line.trim().is_empty() {
            let text = format!("Pi said something Skipper cannot read: {line}");
            events.push(notice(NoticeLevel::Warning, text));
        }
        return events;
    };
    let mut state = State::load(saved);
    if !state.broken {
        let mut reader = Reader {
            state: &mut state,
            events: &mut events,
        };
        reader.message(&message);
        *saved = state.save();
    }
    events
}

/// One message on its way into the state.
struct Reader<'a> {
    state: &'a mut State,
    events: &'a mut Vec<AgentEvent>,
}

impl Reader<'_> {
    fn message(&mut self, message: &Value) {
        let error = text_of(&message["errorMessage"]);
        match text_of(&message["type"]) {
            "response" => self.response(message),
            "extension_ui_request" => self.asked(message),
            "extension_error" => {
                let error = text_of(&message["error"]);
                let text = format!("One of Pi's extensions failed: {error}");
                self.notice(NoticeLevel::Warning, text);
            }
            "agent_start" => {
                if self.state.turn.is_none() {
                    self.begin_turn(TurnStart::Agent);
                }
            }
            "agent_settled" => self.settled(message["aborted"] == true),
            "message_start" if message["message"]["role"] == "user" => self.message_read(),
            "message_update" => {
                self.answers();
                self.text(&message["assistantMessageEvent"]);
            }
            "message_end" if message["message"]["role"] == "assistant" => {
                self.message_ended(&message["message"]);
            }
            "turn_end" => self.send(command(CONTEXT, "get_session_stats", json!({}))),
            "tool_execution_start" => {
                self.close_text();
                let id = text_of(&message["toolCallId"]);
                self.tool(id, text_of(&message["toolName"]), &message["args"]);
                self.show_tool(id);
            }
            "tool_execution_end" => {
                let id = text_of(&message["toolCallId"]);
                if let Some(call) = self.state.tools.get_mut(id) {
                    tools::finish(call, message);
                    self.show_tool(id);
                    self.state.tools.remove(id);
                }
            }
            "compaction_end" if message["result"].is_object() => {
                let text = "Pi summarised the conversation to make room.";
                self.notice(NoticeLevel::Info, text);
            }
            "compaction_end" if !error.is_empty() => {
                let text = format!("Pi could not summarise the conversation: {error}");
                self.notice(NoticeLevel::Warning, text);
            }
            "auto_retry_start" => {
                if let Some(turn) = &mut self.state.turn
                    && !std::mem::replace(&mut turn.told_trouble, true)
                {
                    let text =
                        format!("Pi has trouble reaching its model and tries again. {error}");
                    self.notice(NoticeLevel::Warning, text);
                }
            }
            _ => {}
        }
    }

    fn notice(&mut self, level: NoticeLevel, text: impl Into<String>) {
        self.events.push(notice(level, text));
    }

    fn send(&mut self, input: String) {
        self.events.push(AgentEvent::Send { input });
    }

    /// Without this, the chat would wait for a turn that never comes.
    fn give_up(&mut self, text: impl Into<String>) {
        self.state.broken = true;
        self.notice(NoticeLevel::Error, text);
    }

    // Responses

    fn response(&mut self, message: &Value) {
        let failed = message["success"] != true;
        let error = error_text(text_of(&message["error"]));
        let data = &message["data"];
        match text_of(&message["id"]) {
            OPEN if failed => self.give_up(format!("Pi could not start working: {error}")),
            OPEN => self.opened(data),
            id @ (MODEL | EFFORT) => {
                if failed {
                    let text = format!("Pi could not change its {id}: {error}");
                    self.notice(NoticeLevel::Warning, text);
                }
                if let Some(next) = self.state.settings.changed(id, failed) {
                    self.send(next);
                }
                self.recover();
            }
            CONTEXT => {
                let usage = &data["contextUsage"];
                let number = |name: &str| usage[name].as_u64();
                // The first is missing right after a summary.
                if let (Some(used_tokens), Some(size_tokens)) =
                    (number("tokens"), number("contextWindow"))
                {
                    self.events.push(AgentEvent::Context {
                        usage: ContextUsage {
                            used_tokens,
                            size_tokens,
                            // Pi also counts what a plan pays for.
                            cost: None,
                        },
                    });
                }
            }
            INTERRUPTED => {
                self.state.requests.clear();
                // Pi has nothing to stop then.
                if self.state.open_plan.take().is_some() && self.state.turn.is_some() {
                    self.end_turn(TurnEndReason::Interrupted, None);
                }
            }
            RECOVER | GO_ON => {
                self.said(None, failed.then_some(error), text_of(&data["disposition"]))
            }
            id => {
                if let Some(message) = id.strip_prefix(PROMPT) {
                    let disposition = text_of(&data["disposition"]);
                    self.said(Some(message), failed.then_some(error), disposition);
                } else if let Some(text) = id.strip_prefix(RECOVERY) {
                    self.state.recovery = Some(text.to_owned());
                    self.recover();
                } else if let Some(key) = id.strip_prefix(ALLOWED) {
                    self.answered(key, true);
                } else if let Some(key) = id.strip_prefix(APPROVED) {
                    self.state.is_planning = false;
                    self.answered(key, true);
                } else if let Some(key) = id.strip_prefix(ANSWERED) {
                    self.answered(key, false);
                }
            }
        }
    }

    fn opened(&mut self, state: &Value) {
        if !self.state.greeted {
            self.give_up(format!(
                "Skipper's extension did not start in Pi, so Pi would not ask before anything it \
                 does. Skipper needs Pi {OLDEST_VERSION} or later. Run `pi update` in a terminal, \
                 and then send your message again."
            ));
            return;
        }
        // Pi begins a new one with the same name if the earlier one is gone.
        if !self.state.is_new && state["messageCount"] == 0 {
            self.state.broken = true;
            self.events.push(AgentEvent::ConversationLost);
            let text = "Pi no longer has the earlier conversation, so it does not remember it.";
            self.notice(NoticeLevel::Warning, text);
            return;
        }
        self.state.open = true;
        self.state.session = text_of(&state["sessionId"]).to_owned();
        self.state.settings.hear(state);
        let wanted = self.state.wanted.clone();
        if let Some(input) = self.state.configure(&wanted) {
            self.send(input);
        }
        self.recover();
    }

    fn recover(&mut self) {
        if self.state.phase() == Phase::Ready
            && let Some(text) = self.state.recovery.take()
        {
            let text = match self.state.is_planning {
                true => format!("{RULES}\n\n{text}"),
                false => text,
            };
            self.send(say(RECOVER, &text, &[]));
        }
    }

    /// What became of a message. It has no name if Skipper wrote it.
    fn said(&mut self, message: Option<&str>, error: Option<String>, disposition: &str) {
        if disposition == "queued" {
            self.state.waiting.extend(message.map(str::to_owned));
            return;
        }
        let began = self.state.turn.is_none();
        if began {
            self.begin_turn(match message {
                Some(_) => TurnStart::Message,
                None => TurnStart::Recovery,
            });
        }
        if let Some(id) = message {
            let id = ItemId(id.to_owned());
            self.events.push(AgentEvent::MessageTaken { id });
        }
        if let Some(error) = error {
            if began {
                self.end_turn(TurnEndReason::Failed, Some(error));
            } else {
                self.notice(NoticeLevel::Error, error);
            }
        } else if disposition == "handled" {
            // It was a command that needed no model.
            if began {
                self.end_turn(TurnEndReason::Finished, None);
            }
        } else {
            if let Some(turn) = &mut self.state.turn {
                turn.expects_message = true;
            }
            self.events.push(AgentEvent::Conversation {
                resume_id: self.state.resume_id(),
            });
        }
    }

    // Turns

    fn begin_turn(&mut self, by: TurnStart) {
        self.state.turn = Some(Turn::default());
        self.state.plan = PlanReader::default();
        self.events.push(AgentEvent::TurnStarted { by });
    }

    fn end_turn(&mut self, reason: TurnEndReason, message: Option<String>) {
        self.close_text();
        // The user should still see what there is of it.
        if let Some(text) = self.state.plan.take_plan() {
            self.state.next_text += 1;
            let key = format!("text-{}", self.state.next_text);
            self.events.push(AgentEvent::Text {
                key: key.clone(),
                parent: None,
                thought: false,
                text,
            });
            self.events.push(AgentEvent::TextDone { key });
        }
        if reason != TurnEndReason::Interrupted {
            self.answers();
        }
        for key in std::mem::take(&mut self.state.requests).into_keys() {
            self.events.push(AgentEvent::Withdrawn { key });
        }
        self.state.tools.clear();
        self.state.turn = None;
        self.events.push(AgentEvent::TurnEnded { reason, message });
        // An interrupt drops them, or ends the turn right after Pi has read them.
        let unanswered = std::mem::take(&mut self.state.unanswered);
        let waiting = std::mem::take(&mut self.state.waiting);
        let lost = unanswered.into_iter().chain(waiting);
        let lost = lost.map(|id| AgentEvent::MessageLost { id: ItemId(id) });
        self.events.extend(lost);
    }

    fn settled(&mut self, was_interrupted: bool) {
        let Some(turn) = &mut self.state.turn else {
            return;
        };
        match turn.failure.take() {
            _ if was_interrupted => self.end_turn(TurnEndReason::Interrupted, None),
            Some(error) => self.end_turn(TurnEndReason::Failed, Some(error)),
            None if self.state.is_planning && self.propose_plan() => {}
            None => self.end_turn(TurnEndReason::Finished, None),
        }
    }

    /// Lets the turn wait for the user if the answer had a plan in it.
    fn propose_plan(&mut self) -> bool {
        self.close_text();
        self.answers();
        let Some(text) = self.state.plan.take_plan() else {
            return false;
        };
        self.state.next_text += 1;
        let key = format!("plan-request-{}", self.state.next_text);
        self.state.open_plan = Some(key.clone());
        let content = RequestContent::Plan(ProposedPlan { text });
        self.ask(&key, Asked::default(), content, Vec::new());
        true
    }

    /// The model gets to a message.
    fn message_read(&mut self) {
        self.close_text();
        if let Some(turn) = &mut self.state.turn
            && std::mem::take(&mut turn.expects_message)
        {
            return;
        }
        if !self.state.waiting.is_empty() {
            let message = self.state.waiting.remove(0);
            self.state.unanswered.push(message);
        }
    }

    fn answers(&mut self) {
        let answered = std::mem::take(&mut self.state.unanswered).into_iter();
        let taken = answered.map(|id| AgentEvent::MessageTaken { id: ItemId(id) });
        self.events.extend(taken);
    }

    fn message_ended(&mut self, message: &Value) {
        self.close_text();
        let reason = text_of(&message["stopReason"]);
        if let Some(turn) = &mut self.state.turn {
            let error = message["errorMessage"].as_str();
            let error = error.unwrap_or("The model failed without a reason.");
            turn.failure = (reason == "error").then(|| error_text(error));
        }
        if reason == "length" {
            let text = "Pi stopped, because the answer became too long.";
            self.notice(NoticeLevel::Warning, text);
        }
    }

    fn text(&mut self, event: &Value) {
        let kind = text_of(&event["type"]);
        let thought = kind.starts_with("thinking");
        match kind {
            "text_start" | "thinking_start" | "text_end" | "thinking_end" => self.close_text(),
            "text_delta" | "thinking_delta" => {
                let mut text = text_of(&event["delta"]).to_owned();
                if !thought && self.state.is_planning {
                    text = self.state.plan.read(&text);
                }
                if text.is_empty() {
                    return;
                }
                let is_other = |open: &OpenText| open.thought != thought;
                if self.state.text.as_ref().is_none_or(is_other) {
                    self.close_text();
                    self.state.next_text += 1;
                    let key = format!("text-{}", self.state.next_text);
                    self.state.text = Some(OpenText { key, thought });
                }
                if let Some(open) = &self.state.text {
                    self.events.push(AgentEvent::Text {
                        key: open.key.clone(),
                        parent: None,
                        thought,
                        text,
                    });
                }
            }
            _ => {}
        }
    }

    fn close_text(&mut self) {
        if let Some(open) = self.state.text.take() {
            if !open.thought {
                let text = self.state.plan.finish();
                if !text.is_empty() {
                    self.events.push(AgentEvent::Text {
                        key: open.key.clone(),
                        parent: None,
                        thought: false,
                        text,
                    });
                }
            }
            self.events.push(AgentEvent::TextDone { key: open.key });
        }
    }

    // Tools

    fn tool(&mut self, id: &str, name: &str, input: &Value) {
        let call = tools::start(name, input, &self.state.folder);
        self.state.tools.insert(id.to_owned(), call);
    }

    fn show_tool(&mut self, id: &str) {
        if let Some(call) = self.state.tools.get(id) {
            self.events.push(AgentEvent::Item {
                key: id.to_owned(),
                parent: None,
                content: ItemContent::ToolCall(call.clone()),
            });
        }
    }

    // Requests

    fn asked(&mut self, message: &Value) {
        let key = text_of(&message["id"]);
        let text = |name: &str| text_of(&message[name]);
        let option = |id: &str, label: &str| QuestionOption {
            id: id.to_owned(),
            label: label.to_owned(),
            description: None,
        };
        let (text, options) = match text("method") {
            "notify" => {
                self.told(text("message"), text("notifyType"));
                return;
            }
            "input" if text("title") == PERMISSION => {
                let about = serde_json::from_str(text("placeholder")).unwrap_or_default();
                self.permission(key, &about);
                return;
            }
            "select" => {
                let options = list(&message["options"]).map(text_of);
                let options = options.map(|label| option(label, label));
                (text("title").to_owned(), options.collect())
            }
            "confirm" => {
                let text = format!("{}\n\n{}", text("title"), text("message"));
                let options = vec![option(YES, "Yes"), option("no", "No")];
                (text.trim().to_owned(), options)
            }
            "input" | "editor" => {
                let hint = [text("placeholder"), text("prefill")].concat();
                let text = format!("{}\n\n{hint}", text("title"));
                (text.trim().to_owned(), Vec::new())
            }
            // Only for a terminal.
            _ => return,
        };
        let question = Question {
            id: "answer".into(),
            text,
            allows_several: false,
            allows_text: options.is_empty(),
            options,
        };
        let content = RequestContent::Questions(Questions {
            questions: vec![question],
        });
        let asked = Asked {
            tool: None,
            is_yes_or_no: message["method"] == "confirm",
        };
        self.ask(key, asked, content, Vec::new());
    }

    /// What an extension tells the user.
    fn told(&mut self, text: &str, kind: &str) {
        if let Some(version) = text.strip_prefix(HELLO) {
            self.state.greeted = true;
            let is_old = |version: Version| version < OLDEST_VERSION;
            if version.parse().is_ok_and(is_old) {
                self.give_up(format!(
                    "Skipper needs Pi {OLDEST_VERSION} or later, and this is {version}. Run `pi \
                     update` in a terminal, and then send your message again."
                ));
            }
            return;
        }
        let level = match kind {
            "error" => NoticeLevel::Error,
            "warning" => NoticeLevel::Warning,
            _ => NoticeLevel::Info,
        };
        self.notice(level, text);
    }

    /// Skipper is asked about everything, which is more than the user wants to be asked about.
    fn permission(&mut self, key: &str, about: &Value) {
        let (id, name) = (text_of(&about["id"]), text_of(&about["tool"]));
        // Another extension may have changed it since the call began.
        self.tool(id, name, &about["input"]);
        let title = self.state.tools[id].title.clone();
        let verdict = match self.check(name, about) {
            Verdict::Go if self.state.is_planning && !only_looks(name, &about["input"]) => {
                Verdict::Refuse(planning::NOT_YET)
            }
            verdict => verdict,
        };
        let acts = match verdict {
            Verdict::Go => {
                self.send(respond(key, json!({ "value": YES })));
                return;
            }
            Verdict::Refuse(why) => {
                let reason = format!("Skipper did not run this: {title}\n{why}");
                self.send(respond(key, json!({ "value": reason })));
                return;
            }
            Verdict::Ask(acts) => acts,
        };
        let is_command = matches!(name, "bash" | "powershell");
        let title = match is_command {
            true => title,
            // With everything that a yes would allow.
            false => on_one_line(&format!("{title} {}", about["input"])),
        };
        let option = |id: &str, label: &str, kind| PermissionOption {
            id: id.into(),
            label: label.into(),
            kind,
            lasting: None,
        };
        let content = RequestContent::Permission(Permission {
            title,
            options: vec![
                option("allow", "Allow", PermissionKind::AllowOnce),
                option("deny", "Deny", PermissionKind::RejectOnce),
            ],
        });
        let asked = Asked {
            tool: Some(id.to_owned()),
            is_yes_or_no: false,
        };
        self.ask(key, asked, content, acts);
    }

    fn check(&self, tool: &str, about: &Value) -> Verdict {
        let folder = Path::new(&self.state.folder);
        let input = &about["input"];
        let mut files = list(&about["files"]).map(text_of);
        if files.any(|file| check_file(file, folder) != Verdict::Go) {
            return Verdict::Refuse("These files belong to Skipper.");
        }
        match tool {
            "bash" | "powershell" => check_command(text_of(&input["command"]), folder),
            // It can only call other tools, and each of them is asked about.
            "codemode" => Verdict::Go,
            _ => check_tool(tool, input, folder),
        }
    }

    fn ask(
        &mut self,
        key: &str,
        asked: Asked,
        content: RequestContent,
        acts: Vec<crate::asks_first::Act>,
    ) {
        if let Some(id) = &asked.tool
            && let Some(call) = self.state.tools.get_mut(id)
        {
            call.status = ToolStatus::Pending;
            self.show_tool(id);
        }
        self.events.push(AgentEvent::Asked {
            key: key.to_owned(),
            parent: None,
            tool_call: asked.tool.clone(),
            content,
            acts,
        });
        self.state.requests.insert(key.to_owned(), asked);
    }

    fn answered(&mut self, key: &str, is_yes: bool) {
        self.state.open_plan.take_if(|plan| *plan == key);
        let asked = self.state.requests.remove(key);
        if is_yes
            && let Some(id) = asked.and_then(|asked| asked.tool)
            && let Some(call) = self.state.tools.get_mut(&id)
        {
            call.status = ToolStatus::Running;
            self.show_tool(&id);
        }
    }
}
