//! Reads what an agent writes in the Agent Client Protocol, one JSON message per line.
//!
//! The protocol only knows turns that a prompt starts. Agents also work without one, for
//! example when a command in the background ends. Such a turn begins with what the agent
//! says and ends once it has been quiet for a while.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::Path;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use skipper_protocol::{
    ChatSettings, ContextUsage, Cost, ItemContent, ItemId, Notice, NoticeLevel, OtherContent,
    Permission, PermissionKind, PermissionOption, Plan, PlanEntry, PlanPriority, PlanStatus,
    ProposedPlan, Question, QuestionOption, Questions, RequestContent, Subagent, ToolCall,
    ToolKind, ToolStatus, TurnEndReason, TurnStart, WorkStatus,
};

use crate::acp_driver::{
    ALLOWED, ANSWERED, APPROVED, AcpAgent, Action, BEGAN, DENIED, EFFORT, GO_ON, INITIALIZE,
    INTERRUPTED, JOIN, MODEL, NO_USUAL_MODEL, OPEN, OWN_WORDS, PROMPT, RECOVER, RECOVERY,
    SubagentChange, deny, pick, refuse, say, words,
};
use crate::acp_options::{CHANGED, Settings};
use crate::acp_tools::{self as tools, list, text_of};
use crate::asks_first::{Verdict, check_command, check_file, check_script, check_tool};
use crate::driver::{AgentEvent, Phase, Start};
use crate::plan_in_words::{PlanReader, RULES};
use crate::planning;

/// How long an agent that works by itself is quiet after its last words.
const QUIET: Duration = Duration::from_secs(3);
/// The same while its model may be thinking. An end that comes too soon does no harm, because
/// whatever follows begins a new turn.
const QUIET_BEFORE_WORDS: Duration = Duration::from_secs(60);

/// How often to ask an agent that does not know its models yet to open the conversation.
const TRIES_TO_OPEN: u8 = 5;

/// What has to be remembered between lines.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    folder: String,
    /// The chat's own conversation. Known from the start if it continues an earlier one.
    pub session: String,
    is_new: bool,
    /// What the chat remembers of it. Empty before the first turn.
    remembered: String,
    open: bool,
    broken: bool,
    /// The agent has to be started again once its turn is over.
    is_outdated: bool,
    /// The input that opens the conversation, until it is open.
    opening: String,
    tries_to_open: u8,
    can_join: bool,
    pub takes_pictures: bool,
    /// What the chat starts with, until the agent was told.
    wanted: ChatSettings,
    settings: Settings,
    /// Changes of the settings that the agent has not confirmed. The first was sent. It works
    /// on what it gets at the same time, so the others and any message wait for it.
    changes: VecDeque<String>,
    /// What to continue with once the conversation is open.
    recovery: Option<String>,
    turn: Option<Turn>,
    /// Prompts that ended before the agent said that they began.
    ended: BTreeSet<String>,
    /// Messages that joined the turn, but that the model has not got to.
    joined: Vec<String>,
    /// The text that is coming in, by subagent. The chat's own has no name.
    texts: BTreeMap<String, OpenText>,
    /// Tool calls without a result.
    tools: BTreeMap<String, OpenTool>,
    subagents: BTreeMap<String, OpenSubagent>,
    pub requests: BTreeMap<String, Asked>,
    /// Why something was denied, if the agent has not been told.
    denied: Option<String>,
    /// Nothing may change until the user has approved a plan.
    is_planning: bool,
    plan: PlanReader,
    /// The request with the plan that the turn waits for.
    open_plan: Option<String>,
    told_trouble: bool,
    next_text: u64,
}

#[derive(Serialize, Deserialize)]
struct Turn {
    /// The prompt that it answers. Without one, the agent works by itself.
    prompt: Option<String>,
    interrupted: bool,
    /// Whether anything came of it so far.
    is_used: bool,
    /// The last thing was text.
    is_talking: bool,
}

#[derive(Serialize, Deserialize)]
struct OpenText {
    key: String,
    thought: bool,
}

#[derive(Serialize, Deserialize)]
struct OpenTool {
    /// The subagent that makes the call.
    subagent: String,
    /// The agent's own title.
    title: String,
    input: Value,
    call: ToolCall,
    /// What the user or Skipper said. Some calls ask more than once.
    allowed: Option<bool>,
}

#[derive(Serialize, Deserialize)]
struct OpenSubagent {
    title: String,
    starter: String,
    /// The user interrupted the chat, so it gets no more permissions.
    stopped: bool,
}

/// What an answer needs to know.
#[derive(Default, Clone, Serialize, Deserialize)]
pub struct Asked {
    pub yes: String,
    pub no: String,
    tool: Option<String>,
}

pub fn read(agent: &dyn AcpAgent, saved: &mut Value, line: &str) -> Vec<AgentEvent> {
    let mut events = Vec::new();
    let Ok(message) = serde_json::from_str::<Value>(line) else {
        if !line.trim().is_empty() {
            let text = format!(
                "{} said something Skipper cannot read: {line}",
                agent.name()
            );
            events.push(notice(NoticeLevel::Warning, text));
        }
        return events;
    };
    let mut state = State::load(saved);
    if !state.broken {
        let mut reader = Reader {
            agent,
            state: &mut state,
            events: &mut events,
        };
        reader.message(&message);
        // The usual model can become known or unknown at any time.
        let is_remembered = !reader.state.remembered.is_empty();
        if is_remembered && reader.state.open && reader.state.remembered != reader.state.resume_id()
        {
            reader.remember();
        }
        *saved = state.save();
    }
    events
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

fn agent_key(subagent: &str) -> String {
    format!("agent-{subagent}")
}

fn parent(subagent: &str) -> Option<String> {
    (!subagent.is_empty()).then(|| agent_key(subagent))
}

/// Goes between the conversation and its usual model, in what a chat remembers. Only a chat
/// with a model that the user picked has it.
const USUAL_MARK: &str = " usual:";

/// The conversation, and the model to go back to if the user picked another one.
pub fn remembered(resume: &str) -> (&str, Option<Option<&str>>) {
    match resume.split_once(USUAL_MARK) {
        Some((session, model)) => (session, Some(Some(model).filter(|model| !model.is_empty()))),
        // Skipper 0.1.3 added a model to each, which could be a wrong one.
        None => (resume.split(' ').next().unwrap_or_default(), None),
    }
}

impl State {
    pub fn new(start: &Start, opening: &str) -> Self {
        let resume = start.resume.as_deref().unwrap_or_default();
        let (session, usual) = remembered(resume);
        // What Skipper 0.1.3 remembered does not tell whether the model was picked before.
        let is_unclear = resume != session && start.settings.model.is_some();
        let usual = usual.or(is_unclear.then_some(None));
        Self {
            folder: start.folder.clone(),
            session: session.to_owned(),
            settings: usual.map_or_else(Settings::default, |model| {
                Settings::picked(model.map(str::to_owned))
            }),
            is_new: start.resume.is_none(),
            remembered: resume.to_owned(),
            opening: opening.to_owned(),
            wanted: start.settings.clone(),
            is_planning: start.settings.plan_first,
            ..Self::default()
        }
    }

    fn resume_id(&self) -> String {
        if !self.settings.is_picked() {
            return self.session.clone();
        }
        let usual = self.settings.usual_model().unwrap_or_default();
        format!("{}{USUAL_MARK}{usual}", self.session)
    }

    pub fn load(value: &Value) -> Self {
        Self::deserialize(value).unwrap_or_default()
    }

    pub fn save(&self) -> Value {
        json!(self)
    }

    pub fn phase(&self) -> Phase {
        let is_busy = self.turn.is_some() && !self.can_join || self.open_plan.is_some();
        if self.is_outdated && self.turn.is_some() {
            return Phase::Starting;
        }
        match (self.broken || self.is_outdated, self.open) {
            (true, _) => Phase::Broken,
            (false, true) if self.changes.is_empty() && !is_busy => Phase::Ready,
            (false, _) => Phase::Starting,
        }
    }

    /// Whether a message can become part of what the agent is doing.
    pub fn can_join(&self) -> bool {
        let turn = self.turn.as_ref();
        self.can_join && turn.is_some_and(|turn| turn.prompt.is_some())
    }

    /// The input to send now, if there is any.
    pub fn configure(&mut self, old: &ChatSettings, new: &ChatSettings) -> Option<String> {
        self.is_planning = new.plan_first;
        let was_waiting = !self.changes.is_empty();
        let input = self.settings.change(&self.session, old, new);
        self.changes
            .extend(input.lines().map(|line| format!("{line}\n")));
        self.changes.front().filter(|_| !was_waiting).cloned()
    }

    pub fn settles_after(&self) -> Option<Duration> {
        let turn = self.turn.as_ref().filter(|turn| turn.prompt.is_none())?;
        let is_busy = |tool: &OpenTool| tool.subagent.is_empty();
        if self.tools.values().any(is_busy) || !self.requests.is_empty() {
            return None;
        }
        Some(if turn.is_talking {
            QUIET
        } else {
            QUIET_BEFORE_WORDS
        })
    }

    pub fn settle(&mut self) -> Vec<AgentEvent> {
        let mut events = Vec::new();
        if self.settles_after().is_some() && !self.propose_plan(&mut events) {
            self.end_turn(TurnEndReason::Finished, None, &mut events);
        }
        events
    }

    fn begin_turn(&mut self, prompt: Option<String>, by: TurnStart, events: &mut Vec<AgentEvent>) {
        self.turn = Some(Turn {
            prompt,
            interrupted: false,
            is_used: false,
            is_talking: false,
        });
        self.denied = None;
        self.plan = PlanReader::default();
        self.told_trouble = false;
        events.push(AgentEvent::TurnStarted { by });
    }

    fn end_turn(
        &mut self,
        reason: TurnEndReason,
        message: Option<String>,
        events: &mut Vec<AgentEvent>,
    ) {
        self.close_text("", events);
        // The user should still see what there is of it.
        if let Some(text) = self.plan.take_plan() {
            self.next_text += 1;
            let key = format!("text-{}", self.next_text);
            events.push(AgentEvent::Text {
                key: key.clone(),
                parent: None,
                thought: false,
                text,
            });
            events.push(AgentEvent::TextDone { key });
        }
        let is_finished = reason == TurnEndReason::Finished;
        // After a normal end, the model has seen everything. Otherwise it may not have.
        let joined = std::mem::take(&mut self.joined).into_iter().map(ItemId);
        if is_finished {
            events.extend(joined.map(|id| AgentEvent::MessageTaken { id }));
            events.push(AgentEvent::TurnEnded { reason, message });
        } else {
            events.push(AgentEvent::TurnEnded { reason, message });
            events.extend(joined.map(|id| AgentEvent::MessageLost { id }));
        }
        self.tools.retain(|_, tool| !tool.subagent.is_empty());
        self.turn = None;
        self.denied = None;
    }

    /// Lets the turn wait for the user if the answer had a plan in it.
    fn propose_plan(&mut self, events: &mut Vec<AgentEvent>) -> bool {
        self.close_text("", events);
        let plan = self.plan.take_plan().filter(|_| self.is_planning);
        let (Some(text), Some(turn)) = (plan, &mut self.turn) else {
            return false;
        };
        // It goes on with this once the user has answered.
        turn.prompt = Some(GO_ON.to_owned());
        let joined = std::mem::take(&mut self.joined).into_iter().map(ItemId);
        events.extend(joined.map(|id| AgentEvent::MessageTaken { id }));
        self.next_text += 1;
        let key = format!("plan-request-{}", self.next_text);
        self.open_plan = Some(key.clone());
        self.requests.insert(key.clone(), Asked::default());
        events.push(AgentEvent::Asked {
            key,
            parent: None,
            tool_call: None,
            content: RequestContent::Plan(ProposedPlan { text }),
            acts: Vec::new(),
        });
        true
    }

    fn close_text(&mut self, subagent: &str, events: &mut Vec<AgentEvent>) {
        if let Some(open) = self.texts.remove(subagent) {
            if subagent.is_empty() && !open.thought {
                let text = self.plan.finish();
                if !text.is_empty() {
                    events.push(AgentEvent::Text {
                        key: open.key.clone(),
                        parent: None,
                        thought: false,
                        text,
                    });
                }
            }
            events.push(AgentEvent::TextDone { key: open.key });
        }
    }
}

/// One message on its way into the state.
struct Reader<'a> {
    agent: &'a dyn AcpAgent,
    state: &'a mut State,
    events: &'a mut Vec<AgentEvent>,
}

impl Reader<'_> {
    fn message(&mut self, message: &Value) {
        let params = &message["params"];
        match (message["method"].as_str(), &message["id"]) {
            (None, Value::String(id)) => self.response(id, message),
            (None, _) => {}
            (Some("session/update"), Value::Null) => {
                if params["sessionId"] == self.state.session.as_str() {
                    self.update("", &params["update"]);
                }
            }
            (Some(method), Value::Null) => self.subagent_news(method, params),
            (Some(method), id) => self.asked(method, &id.to_string(), params),
        }
    }

    fn notice(&mut self, level: NoticeLevel, text: impl Into<String>) {
        self.events.push(notice(level, text));
    }

    fn send(&mut self, input: String) {
        self.events.push(AgentEvent::Send { input });
    }

    // Responses

    fn response(&mut self, id: &str, message: &Value) {
        let error = &message["error"];
        let failed = !error.is_null();
        let answer = &message["result"];
        match id {
            INITIALIZE if failed => self.give_up(error),
            INITIALIZE => self.greeted(answer),
            OPEN if failed => self.not_opened(error),
            OPEN => self.opened(answer),
            MODEL | EFFORT | NO_USUAL_MODEL => {
                let change = self.state.changes.pop_front().unwrap_or_default();
                if id == MODEL && failed && self.needs_restart_for(&change) {
                    self.state.is_outdated = true;
                    self.state.changes.clear();
                    let text = format!(
                        "{} has to be started again to use this model.",
                        self.agent.name()
                    );
                    self.notice(NoticeLevel::Info, text);
                    return;
                }
                if id == NO_USUAL_MODEL {
                    let text = format!(
                        "{} keeps the model it has here, because Skipper does not know which \
                         one is the usual one. Pick a model to change that.",
                        self.agent.name()
                    );
                    self.notice(NoticeLevel::Warning, text);
                } else if failed {
                    let text = format!(
                        "{} could not change its {id}: {}",
                        self.agent.name(),
                        self.error_text(error)
                    );
                    self.notice(NoticeLevel::Warning, text);
                } else {
                    self.state.settings.hear(answer, false);
                }
                if let Some(next) = self.state.changes.front().cloned() {
                    self.send(next);
                }
                self.recover();
            }
            RECOVER | GO_ON => self.prompt_ended(id, message),
            INTERRUPTED => self.interrupted(),
            _ => {
                if let Some(prompt) = id.strip_prefix(BEGAN) {
                    self.prompt_began(prompt);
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
                } else if let Some(reason) = id.strip_prefix(DENIED) {
                    if self.state.turn.is_some() {
                        self.state.denied = Some(reason.to_owned());
                    }
                } else if let Some(message) = id.strip_prefix(JOIN) {
                    self.joined(message, answer);
                } else if id.starts_with(PROMPT) {
                    self.prompt_ended(id, message);
                }
            }
        }
    }

    fn error_text(&self, error: &Value) -> String {
        const SIGNED_OUT: i64 = -32000;
        let text = text_of(&error["message"]);
        if error["code"] == SIGNED_OUT {
            return format!(
                "{text}\n\nTo sign in, {}, and then send your message again.",
                self.agent.sign_in()
            );
        }
        let text = text.trim_start_matches("Internal error: ");
        match self.agent.advice(error) {
            Some(advice) => format!("{text}\n\n{advice}"),
            None => text.to_owned(),
        }
    }

    fn needs_restart_for(&self, change: &str) -> bool {
        let change: Value = serde_json::from_str(change).unwrap_or_default();
        let started_with = self.state.wanted.model.as_deref();
        let model = text_of(&change["params"]["value"]);
        self.agent.needs_restart_for(model, started_with)
    }

    /// Without this, the chat would wait for a turn that never comes.
    fn give_up(&mut self, error: &Value) {
        self.state.broken = true;
        let name = self.agent.name();
        let text = format!("{name} could not start working: {}", self.error_text(error));
        self.notice(NoticeLevel::Error, text);
    }

    fn greeted(&mut self, answer: &Value) {
        let version = text_of(&answer["agentInfo"]["version"]);
        let objection = match answer["protocolVersion"].as_u64() {
            Some(1) => self.agent.objection(version),
            _ => Some("This version speaks another protocol than Skipper.".to_owned()),
        };
        if let Some(text) = objection {
            self.state.broken = true;
            self.notice(NoticeLevel::Error, text);
            return;
        }
        let pictures = &answer["agentCapabilities"]["promptCapabilities"]["image"];
        self.state.takes_pictures = *pictures == true;
        self.state.can_join = answer["_meta"]["steering"]["supported"] == true;
    }

    fn not_opened(&mut self, error: &Value) {
        if self.agent.has_no_models_yet(error) && self.state.tries_to_open < TRIES_TO_OPEN {
            self.state.tries_to_open += 1;
            self.send(self.state.opening.clone());
            return;
        }
        let is_lost = text_of(&error["message"]).contains("not found");
        if self.state.is_new || !is_lost {
            self.give_up(error);
            return;
        }
        self.state.broken = true;
        self.events.push(AgentEvent::ConversationLost);
        let text = format!(
            "{} no longer has the earlier conversation, so it does not remember it.",
            self.agent.name()
        );
        self.notice(NoticeLevel::Warning, text);
    }

    fn opened(&mut self, answer: &Value) {
        self.state.open = true;
        self.state.opening.clear();
        if let Some(session) = answer["sessionId"].as_str() {
            self.state.session = session.to_owned();
        }
        // One that was picked earlier says nothing about the usual one.
        let is_usual = !self.state.settings.is_picked();
        self.state.settings.hear(answer, is_usual);
        let old = match self.state.is_new {
            true => ChatSettings::default(),
            false => self.state.settings.left_over(answer, &self.state.wanted),
        };
        let wanted = self.state.wanted.clone();
        if let Some(input) = self.state.configure(&old, &wanted) {
            self.send(input);
        }
        self.recover();
    }

    fn recover(&mut self) {
        if !self.state.open || !self.state.changes.is_empty() {
            return;
        }
        if let Some(text) = self.state.recovery.take() {
            let mut prompt = vec![words(&text)];
            if self.state.is_planning {
                prompt.insert(0, words(RULES));
            }
            let input = say(RECOVER, &self.state.session, &prompt);
            self.send(input);
        }
    }

    // Turns

    fn prompt_began(&mut self, prompt: &str) {
        let is_running = |turn: &Turn| turn.prompt.is_some();
        // It can also be one that the agent refused, because it was busy.
        if self.state.ended.remove(prompt) || self.state.turn.as_ref().is_some_and(is_running) {
            return;
        }
        self.start_turn(prompt);
    }

    /// Tells what continues this conversation later.
    fn remember(&mut self) {
        let resume_id = self.state.resume_id();
        self.state.remembered.clone_from(&resume_id);
        self.events.push(AgentEvent::Conversation { resume_id });
    }

    fn start_turn(&mut self, prompt: &str) {
        self.state.close_text("", self.events);
        let by = match prompt {
            RECOVER => TurnStart::Recovery,
            _ => TurnStart::Message,
        };
        self.state
            .begin_turn(Some(prompt.to_owned()), by, self.events);
        self.remember();
        if let Some(id) = prompt.strip_prefix(PROMPT) {
            let id = ItemId(id.to_owned());
            self.events.push(AgentEvent::MessageTaken { id });
        }
    }

    fn prompt_ended(&mut self, prompt: &str, message: &Value) {
        let error = &message["error"];
        let is_current = |turn: &Turn| turn.prompt.as_deref() == Some(prompt) || prompt == GO_ON;
        let is_running = self.state.turn.as_ref().is_some_and(is_current);
        if !is_running {
            self.state.ended.insert(prompt.to_owned());
            let is_busy = text_of(&error["message"]).contains("already has an active");
            if is_busy {
                if let Some(id) = prompt.strip_prefix(PROMPT) {
                    let id = ItemId(id.to_owned());
                    self.events.push(AgentEvent::MessageLost { id });
                }
                return;
            }
            self.start_turn(prompt);
        }
        let Some(turn) = &mut self.state.turn else {
            return;
        };
        let was_interrupted = turn.interrupted;
        if !error.is_null() {
            let text = self.error_text(error);
            self.state
                .end_turn(TurnEndReason::Failed, Some(text), self.events);
            return;
        }
        let reason = text_of(&message["result"]["stopReason"]);
        if reason == "cancelled" {
            // A no to one thing ends the whole turn. The user only meant that thing.
            if let Some(why) = self.state.denied.take().filter(|_| !was_interrupted) {
                let text = format!(
                    "{why}\n\nDo not try to do the same in another way. Go on with the rest \
                     without it, or say what you need."
                );
                let input = say(GO_ON, &self.state.session, &[words(&text)]);
                self.send(input);
                return;
            }
            self.state
                .end_turn(TurnEndReason::Interrupted, None, self.events);
            return;
        }
        if !turn.is_used {
            // Some commands only start here, and then go on like work of the agent's own.
            turn.prompt = None;
            turn.is_talking = true;
            return;
        }
        let why = match reason {
            "max_tokens" => Some("the answer became too long"),
            "max_turn_requests" => Some("it took more steps than allowed"),
            "refusal" => Some("the model refused to go on"),
            _ => None,
        };
        if let Some(why) = why {
            let text = format!("{} stopped, because {why}.", self.agent.name());
            self.notice(NoticeLevel::Warning, text);
        }
        if self.state.propose_plan(self.events) {
            return;
        }
        self.state
            .end_turn(TurnEndReason::Finished, None, self.events);
    }

    fn joined(&mut self, message: &str, answer: &Value) {
        if answer["outcome"] == "injected" && self.state.turn.is_some() {
            self.state.joined.push(message.to_owned());
        } else {
            // The turn had just ended, or not quite begun.
            let id = ItemId(message.to_owned());
            self.events.push(AgentEvent::MessageLost { id });
        }
    }

    fn interrupted(&mut self) {
        for subagent in self.state.subagents.values_mut() {
            subagent.stopped = true;
        }
        self.state.requests.clear();
        let had_plan = self.state.open_plan.take().is_some();
        match &mut self.state.turn {
            // The agent has nothing to stop.
            Some(_) if had_plan => {
                self.state
                    .end_turn(TurnEndReason::Interrupted, None, self.events);
            }
            Some(turn) if turn.prompt.is_some() => turn.interrupted = true,
            Some(_) => self
                .state
                .end_turn(TurnEndReason::Interrupted, None, self.events),
            None => {}
        }
    }

    /// The agent does something in the chat itself.
    fn works(&mut self, is_talking: bool) {
        if self.state.turn.is_none() {
            self.state.begin_turn(None, TurnStart::Agent, self.events);
        }
        if let Some(turn) = &mut self.state.turn {
            turn.is_used = true;
            turn.is_talking = is_talking;
        }
    }

    /// The model goes on after what it was told.
    fn goes_on(&mut self) {
        let joined = std::mem::take(&mut self.state.joined).into_iter();
        let taken = joined.map(|id| AgentEvent::MessageTaken { id: ItemId(id) });
        self.events.extend(taken);
    }

    // What happens during a turn. `subagent` is empty for the chat itself.

    fn update(&mut self, subagent: &str, update: &Value) {
        let is_own = subagent.is_empty();
        match text_of(&update["sessionUpdate"]) {
            "agent_message_chunk" => self.text(subagent, false, update),
            "agent_thought_chunk" => self.text(subagent, true, update),
            "tool_call" => {
                if is_own {
                    self.works(false);
                    self.state.close_text("", self.events);
                    self.goes_on();
                } else {
                    self.state.close_text(subagent, self.events);
                }
                self.tool(subagent, update);
            }
            "tool_call_update" => {
                if is_own && let Some(turn) = &mut self.state.turn {
                    turn.is_talking = false;
                }
                self.tool(subagent, update);
            }
            "plan" => {
                if is_own {
                    self.works(false);
                }
                let entries = list(&update["entries"]).map(plan_entry).collect();
                self.events.push(AgentEvent::Item {
                    key: format!("plan-{subagent}"),
                    parent: parent(subagent),
                    content: ItemContent::Plan(Plan { entries }),
                });
            }
            CHANGED if is_own => self.state.settings.hear_change(update),
            "usage_update" if is_own => {
                let number = |name: &str| update[name].as_u64();
                if let (Some(used_tokens), Some(size_tokens)) = (number("used"), number("size")) {
                    let cost = &update["cost"];
                    let amount = cost["amount"].as_f64().filter(|amount| *amount > 0.0);
                    let cost = amount.map(|amount| Cost {
                        amount,
                        currency: text_of(&cost["currency"]).to_owned(),
                    });
                    self.events.push(AgentEvent::Context {
                        usage: ContextUsage {
                            used_tokens,
                            size_tokens,
                            cost,
                        },
                    });
                }
            }
            "compaction_update" if is_own => {
                self.works(false);
                let name = self.agent.name();
                match text_of(&update["status"]) {
                    "completed" => self.notice(
                        NoticeLevel::Info,
                        format!("{name} summarised the conversation to make room."),
                    ),
                    "failed" => {
                        let error = text_of(&update["error"]);
                        self.notice(
                            NoticeLevel::Warning,
                            format!("{name} could not summarise the conversation: {error}"),
                        );
                    }
                    _ => {}
                }
            }
            "session_info_update" if is_own => {
                let error = text_of(&update["_meta"]["opencode/retry"]["error"]["message"]);
                if !error.is_empty() && !self.state.told_trouble {
                    self.state.told_trouble = true;
                    let name = self.agent.name();
                    let text =
                        format!("{name} has trouble reaching its model and tries again. {error}");
                    self.notice(NoticeLevel::Warning, text);
                }
            }
            _ => {}
        }
    }

    fn text(&mut self, subagent: &str, thought: bool, update: &Value) {
        let content = &update["content"];
        let mut text = text_of(&content["text"]).to_owned();
        let is_own = subagent.is_empty();
        if content["type"] != "text" {
            self.events.push(AgentEvent::Item {
                key: format!("other-{}", uuid::Uuid::new_v4()),
                parent: parent(subagent),
                content: ItemContent::Other(OtherContent {
                    kind: text_of(&content["type"]).to_owned(),
                    json: content.to_string(),
                }),
            });
            return;
        }
        if text.is_empty() {
            return;
        }
        if is_own {
            self.works(!thought);
        }
        if is_own && !thought && self.state.is_planning {
            text = self.state.plan.read(&text);
            if text.is_empty() {
                return;
            }
        }
        let open = self.state.texts.get(subagent);
        let open = open.filter(|open| open.thought == thought);
        let key = match (update["messageId"].as_str(), open) {
            (Some(id), _) => id.to_owned(),
            (None, Some(open)) => open.key.clone(),
            (None, None) => {
                self.state.next_text += 1;
                format!("text-{}", self.state.next_text)
            }
        };
        if open.is_none_or(|open| open.key != key) {
            self.state.close_text(subagent, self.events);
            if is_own {
                self.goes_on();
            }
            let open = OpenText {
                key: key.clone(),
                thought,
            };
            self.state.texts.insert(subagent.to_owned(), open);
        }
        self.events.push(AgentEvent::Text {
            key,
            parent: parent(subagent),
            thought,
            text,
        });
    }

    // Tools

    fn action(&self, tool: &OpenTool) -> Action {
        let name = tool.call.name.as_deref().unwrap_or_default();
        self.agent.action(name, &tool.input, &self.state.folder)
    }

    /// Takes in what is new about a call, which is all of it for the first time.
    fn learn(&mut self, subagent: &str, key: &str, news: &Value) {
        let mut tool = self.state.tools.remove(key).unwrap_or_else(|| OpenTool {
            subagent: subagent.to_owned(),
            title: String::new(),
            input: Value::Null,
            call: ToolCall {
                name: None,
                title: String::new(),
                kind: ToolKind::Other,
                status: ToolStatus::Running,
                content: Vec::new(),
                locations: Vec::new(),
                input_json: None,
                output_json: None,
            },
            allowed: None,
        });
        if let Some(title) = news["title"].as_str() {
            tool.title = title.to_owned();
        }
        if news["rawInput"].is_object() {
            tool.input = news["rawInput"].clone();
        }
        tools::update(&mut tool.call, news);
        let action = self.action(&tool);
        tool.call.title = tools::title(&action, &tool.title, &tool.call, &self.state.folder);
        self.state.tools.insert(key.to_owned(), tool);
    }

    fn tool(&mut self, subagent: &str, news: &Value) {
        let key = text_of(&news["toolCallId"]).to_owned();
        let is_asked = |asked: &Asked| asked.tool.as_ref() == Some(&key);
        let is_waiting = self.state.requests.values().any(is_asked);
        self.learn(subagent, &key, news);
        // The agent tells about a call while it still thinks about what to put in it.
        let is_empty = news["sessionUpdate"] == "tool_call" && news["status"] == "pending";
        if is_empty {
            return;
        }
        if is_waiting && let Some(tool) = self.state.tools.get_mut(&key) {
            tool.call.status = match tool.call.status {
                ToolStatus::Running => ToolStatus::Pending,
                other => other,
            };
        }
        self.show_tool(&key);
    }

    fn show_tool(&mut self, key: &str) {
        let Some(tool) = self.state.tools.get(key) else {
            return;
        };
        let is_done = matches!(tool.call.status, ToolStatus::Succeeded | ToolStatus::Failed);
        // The subagent itself is shown instead, if it came to be.
        let is_hidden =
            self.action(tool) == Action::Subagent && tool.call.status != ToolStatus::Failed;
        if !is_hidden {
            self.events.push(AgentEvent::Item {
                key: key.to_owned(),
                parent: parent(&tool.subagent),
                content: ItemContent::ToolCall(tool.call.clone()),
            });
        }
        if is_done {
            self.state.tools.remove(key);
        }
    }

    // Subagents

    fn subagent_news(&mut self, method: &str, params: &Value) {
        let Some(news) = self.agent.subagent_news(method, params) else {
            return;
        };
        let known = self.state.subagents.get_mut(&news.id);
        let is_new = known.is_none();
        let starter = match news.starter == self.state.session {
            true => String::new(),
            false => news.starter,
        };
        let subagent = OpenSubagent {
            title: news.title,
            starter,
            stopped: false,
        };
        match known {
            Some(known) => known.title = subagent.title,
            None => {
                self.state.subagents.insert(news.id.clone(), subagent);
            }
        }
        match news.what {
            SubagentChange::Status(status) => {
                if status != WorkStatus::Running {
                    self.state.close_text(&news.id, self.events);
                    self.state.tools.retain(|_, tool| tool.subagent != news.id);
                }
                self.show_subagent(&news.id, status);
            }
            SubagentChange::Update(update) => {
                if is_new {
                    self.show_subagent(&news.id, WorkStatus::Running);
                }
                self.update(&news.id, update);
            }
        }
    }

    fn show_subagent(&mut self, id: &str, status: WorkStatus) {
        if let Some(subagent) = self.state.subagents.get(id) {
            self.events.push(AgentEvent::Item {
                key: agent_key(id),
                parent: parent(&subagent.starter),
                content: ItemContent::Subagent(Subagent {
                    title: subagent.title.clone(),
                    status,
                }),
            });
        }
    }

    // Requests

    fn asked(&mut self, method: &str, key: &str, params: &Value) {
        match method {
            "session/request_permission" => self.permission(key, params),
            "elicitation/create" if is_form(params) => {
                let content = RequestContent::Questions(questions(params));
                let tool = params["toolCallId"].as_str().map(str::to_owned);
                let subagent = tool.as_ref().and_then(|tool| self.state.tools.get(tool));
                let subagent = subagent.map(|tool| tool.subagent.clone());
                let asked = Asked {
                    tool,
                    ..Asked::default()
                };
                let subagent = subagent.unwrap_or_default();
                self.ask(key, &subagent, asked, content, Vec::new());
            }
            _ => {
                self.send(refuse(key));
                let text = format!(
                    "{} asked for something that Skipper cannot show yet, so it was refused \
                     ({method}).",
                    self.agent.name()
                );
                self.notice(NoticeLevel::Warning, text);
            }
        }
    }

    /// The agent asks about everything, which is more than the user wants to be asked about.
    fn permission(&mut self, key: &str, params: &Value) {
        let about = &params["toolCall"];
        let subagent = self.agent.asking_subagent(about).unwrap_or_default();
        let tool_key = text_of(&about["toolCallId"]).to_owned();
        self.learn(&subagent, &tool_key, about);
        let option = |kinds: [&str; 2]| {
            let find = |kind: &str| {
                let mut options = list(&params["options"]);
                options.find(|option| option["kind"] == kind)
            };
            let option = kinds.into_iter().find_map(find);
            option.map(|option| text_of(&option["optionId"]).to_owned())
        };
        // Never one that lasts, if there is another.
        let yes = option(["allow_once", "allow_always"]).unwrap_or_default();
        let no = option(["reject_once", "reject_always"]).unwrap_or_default();

        let is_stopped = |subagent: &OpenSubagent| subagent.stopped;
        if self.state.subagents.get(&subagent).is_some_and(is_stopped) {
            self.send(pick(key, &no));
            return;
        }
        let Some(tool) = self.state.tools.get(&tool_key) else {
            return;
        };
        let verdict = match tool.allowed {
            Some(true) => Verdict::Go,
            Some(false) => Verdict::Refuse("The answer was no already."),
            None => match self.check(tool) {
                Verdict::Go if self.state.is_planning && !self.only_looks(tool) => {
                    Verdict::Refuse(planning::NOT_YET)
                }
                verdict => verdict,
            },
        };
        let acts = match verdict {
            Verdict::Go => {
                if let Some(tool) = self.state.tools.get_mut(&tool_key) {
                    tool.allowed = Some(true);
                }
                self.send(pick(key, &yes));
                return;
            }
            Verdict::Refuse(why) => {
                let reason = format!("Skipper did not run this: {}\n{why}", tool.call.title);
                self.send(deny(key, &no, &reason));
                return;
            }
            Verdict::Ask(acts) => acts,
        };
        let action = self.action(tool);
        let title = tools::question(&action, &tool.call.title, &tool.call);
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
            yes,
            no,
            tool: Some(tool_key),
        };
        self.ask(key, &subagent, asked, content, acts);
    }

    fn ask(
        &mut self,
        key: &str,
        subagent: &str,
        asked: Asked,
        content: RequestContent,
        acts: Vec<crate::asks_first::Act>,
    ) {
        if let Some(tool) = &asked.tool
            && let Some(open) = self.state.tools.get_mut(tool)
        {
            open.call.status = ToolStatus::Pending;
            self.show_tool(tool);
        }
        self.events.push(AgentEvent::Asked {
            key: key.to_owned(),
            parent: parent(subagent),
            tool_call: asked.tool.clone(),
            content,
            acts,
        });
        self.state.requests.insert(key.to_owned(), asked);
    }

    fn answered(&mut self, key: &str, is_yes: bool) {
        self.state.open_plan.take_if(|plan| *plan == key);
        let asked = self.state.requests.remove(key);
        let Some(key) = asked.and_then(|asked| asked.tool) else {
            return;
        };
        if let Some(tool) = self.state.tools.get_mut(&key) {
            tool.allowed = Some(is_yes);
            tool.call.status = ToolStatus::Running;
            self.show_tool(&key);
        }
    }

    fn only_looks(&self, tool: &OpenTool) -> bool {
        match self.action(tool) {
            Action::Run { command, .. } => planning::only_looks(&command),
            Action::Script(code) => planning::script_only_looks(&code),
            // What a subagent does is asked about too.
            Action::Subagent | Action::Question => true,
            Action::Other(_) => tool.call.kind != ToolKind::Edit,
            Action::Unknown => {
                let name = tool.call.name.as_deref().unwrap_or(&tool.title);
                // The name of the server comes first.
                name.split_once('_')
                    .is_some_and(|(_, name)| planning::tool_only_looks(name))
            }
        }
    }

    fn check(&self, tool: &OpenTool) -> Verdict {
        let folder = Path::new(&self.state.folder);
        let mut files = tools::files(&tool.call);
        match self.action(tool) {
            Action::Run {
                command,
                folder: at,
            } => check_command(&command, &folder.join(at)),
            Action::Script(code) => check_script(&code),
            _ if files.any(|file| check_file(file, folder) != Verdict::Go) => {
                Verdict::Refuse("These files belong to Skipper.")
            }
            Action::Unknown => {
                // The name of the server comes first, and nothing says where it ends.
                let name = tool.call.name.as_deref().unwrap_or(&tool.title);
                let shorter = name.match_indices('_').map(|(at, _)| &name[at + 1..]);
                let mut verdicts = std::iter::once(name)
                    .chain(shorter)
                    .map(|name| check_tool(name, &tool.input, folder));
                let waits = verdicts.find(|verdict| *verdict != Verdict::Go);
                waits.unwrap_or(Verdict::Go)
            }
            Action::Subagent | Action::Question | Action::Other(_) => Verdict::Go,
        }
    }
}

fn plan_entry(entry: &Value) -> PlanEntry {
    PlanEntry {
        text: text_of(&entry["content"]).to_owned(),
        priority: match text_of(&entry["priority"]) {
            "high" => PlanPriority::High,
            "low" => PlanPriority::Low,
            _ => PlanPriority::Medium,
        },
        status: match text_of(&entry["status"]) {
            "completed" => PlanStatus::Completed,
            "in_progress" => PlanStatus::InProgress,
            _ => PlanStatus::Pending,
        },
    }
}

/// Whether every field is one that Skipper can ask for.
fn is_form(params: &Value) -> bool {
    let fields = params["requestedSchema"]["properties"].as_object();
    params["mode"] == "form"
        && fields.is_some_and(|fields| {
            !fields.is_empty()
                && fields
                    .values()
                    .all(|field| field["type"] == "string" || field["type"] == "array")
        })
}

fn questions(params: &Value) -> Questions {
    let fields = params["requestedSchema"]["properties"].as_object();
    let fields: Vec<(&String, &Value)> = fields.into_iter().flatten().collect();
    let has = |name: &str| fields.iter().any(|(id, _)| *id == name);
    let is_own_words = |id: &str| id.strip_suffix(OWN_WORDS).is_some_and(has);
    let question = |(id, field): &(&String, &Value)| {
        let several = field["type"] == "array";
        let choices = match several {
            true => &field["items"],
            false => *field,
        };
        let choices = [&choices["oneOf"], &choices["anyOf"]];
        let options: Vec<QuestionOption> = choices
            .into_iter()
            .flat_map(list)
            .map(|option| QuestionOption {
                id: text_of(&option["const"]).to_owned(),
                label: text_of(&option["title"]).to_owned(),
                description: option["description"].as_str().map(str::to_owned),
            })
            .collect();
        let texts = [&field["description"], &field["title"], &params["message"]];
        let texts = texts.into_iter().map(text_of);
        Question {
            id: (*id).clone(),
            text: texts
                .into_iter()
                .find(|text| !text.is_empty())
                .unwrap_or_default()
                .to_owned(),
            allows_several: several,
            allows_text: options.is_empty() || has(&format!("{id}{OWN_WORDS}")),
            options,
        }
    };
    let asked = fields.iter().filter(|(id, _)| !is_own_words(id));
    Questions {
        questions: asked.map(question).collect(),
    }
}
