//! Runs any agent that speaks the Agent Client Protocol: one JSON message per line, over the
//! input and output of a process. What sets one of those agents apart is in its `AcpAgent`.
//!
//! The protocol: https://agentclientprotocol.com

use std::time::Duration;

use serde_json::{Value, json};
use skipper_protocol::{
    Agent, AgentAbilities, AgentId, AgentOptions, Answer, ChatSettings, PermissionKind, Question,
    QuestionAnswer, RequestContent,
};

use crate::acp_options::Heard;
use crate::acp_output::{State, read, remembered};
use crate::driver::{AgentEvent, AskOptions, Beginning, Driver, Launch, Message, Phase, Start};
use crate::plan_in_words::{RULES, reply};

// Agents repeat these in their responses, which is how they are recognised.
pub(crate) const INITIALIZE: &str = "initialize";
pub(crate) const OPEN: &str = "open";
pub(crate) const MODEL: &str = "model";
pub(crate) const EFFORT: &str = "effort";
pub(crate) const PROMPT: &str = "prompt-";
pub(crate) const JOIN: &str = "join-";
/// Prompts that Skipper writes itself.
pub(crate) const RECOVER: &str = "recover";
pub(crate) const GO_ON: &str = "go-on";
/// No agent has this method, so each says so right away. That tells when it has read
/// everything before it, and hands back what its id says.
const MARK: &str = "_skipper/mark";
pub(crate) const BEGAN: &str = "began:";
pub(crate) const RECOVERY: &str = "recovery:";
pub(crate) const DENIED: &str = "denied:";
pub(crate) const ALLOWED: &str = "allowed:";
pub(crate) const ANSWERED: &str = "answered:";
/// An answer that approves a plan.
pub(crate) const APPROVED: &str = "approved:";
pub(crate) const INTERRUPTED: &str = "interrupted:";

/// The chat should use the usual model again, but which one that is was not heard.
pub(crate) const NO_USUAL_MODEL: &str = "no-usual-model";

/// The effort that a model has if nobody picks one.
pub(crate) const USUAL_EFFORT: &str = "default";

/// What Skipper has to know about one agent beside the protocol.
pub trait AcpAgent: Send + Sync {
    fn id(&self) -> &'static str;

    fn name(&self) -> &'static str;

    /// How to start it. It has to be told here to ask before everything it does.
    fn launch(&self, start: &Start) -> Launch;

    /// Why this version cannot be used, and what the user can do about it.
    fn objection(&self, _version: &str) -> Option<String> {
        None
    }

    /// Whether it has to be started again before it can use this model. `started_with` is the
    /// one that the user had picked when it was started.
    fn needs_restart_for(&self, _model: &str, _started_with: Option<&str>) -> bool {
        false
    }

    /// Whether it could not open a conversation because it does not know its models yet, or
    /// has none.
    fn has_no_models_yet(&self, _error: &Value) -> bool {
        false
    }

    /// What the user can do about an error, if it does not say so.
    fn advice(&self, _error: &Value) -> Option<&'static str> {
        None
    }

    /// How the user signs in to a model, as the end of a sentence.
    fn sign_in(&self) -> &'static str;

    /// What a call of one of its own tools does. `folder` is the chat's.
    fn action(&self, tool: &str, input: &Value, folder: &str) -> Action;

    /// Reads a message that is not part of the protocol, about one of its subagents.
    fn subagent_news<'a>(&self, _method: &str, _params: &'a Value) -> Option<SubagentNews<'a>> {
        None
    }

    /// The subagent that a request comes from.
    fn asking_subagent(&self, _tool_call: &Value) -> Option<String> {
        None
    }
}

/// What a tool call does, as far as Skipper has to know.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Run {
        command: String,
        folder: String,
    },
    /// A script that calls the tools of tool servers.
    Script(String),
    /// Starts a subagent, which is shown by itself.
    Subagent,
    /// Asks the user something, which is a request of its own.
    Question,
    /// Something in one line.
    Other(String),
    /// A tool that is not the agent's own.
    Unknown,
}

#[derive(Debug)]
pub struct SubagentNews<'a> {
    pub id: String,
    /// The conversation that started it.
    pub starter: String,
    pub title: String,
    pub what: SubagentChange<'a>,
}

#[derive(Debug)]
pub enum SubagentChange<'a> {
    Status(skipper_protocol::WorkStatus),
    /// The same as in a `session/update`.
    Update(&'a Value),
}

#[derive(Clone)]
pub struct AcpDriver<A>(pub A);

fn line(input: &Value) -> String {
    let mut input = input.clone();
    input["jsonrpc"] = "2.0".into();
    format!("{input}\n")
}

pub(crate) fn call(id: &str, method: &str, params: &Value) -> String {
    line(&json!({ "id": id, "method": method, "params": params }))
}

pub(crate) fn mark(id: &str) -> String {
    call(id, MARK, &json!({}))
}

/// What an agent wants to hear before anything else.
fn greeting() -> String {
    let initialize = json!({
        "protocolVersion": 1,
        "clientInfo": {
            "name": "skipper",
            "title": "Skipper",
            "version": env!("CARGO_PKG_VERSION"),
        },
        "clientCapabilities": {
            "fs": { "readTextFile": false, "writeTextFile": false },
            "terminal": false,
            "elicitation": { "form": {} },
            "session": { "compaction": {} },
            "_meta": { "opencode/child-session-updates": true },
        },
    });
    call(INITIALIZE, "initialize", &initialize)
}

pub(crate) fn words(text: &str) -> Value {
    json!({ "type": "text", "text": text })
}

/// Starts a turn. `key` names it.
pub(crate) fn say(key: &str, session: &str, prompt: &[Value]) -> String {
    let params = json!({ "sessionId": session, "prompt": prompt });
    call(key, "session/prompt", &params) + &mark(&format!("{BEGAN}{key}"))
}

pub(crate) fn set_option(id: &str, session: &str, option: &str, value: &str) -> String {
    let params = json!({ "sessionId": session, "configId": option, "value": value });
    call(id, "session/set_config_option", &params)
}

/// The answer to a request. `key` is the id of the request, as JSON text.
fn respond(key: &str, result: &Value) -> String {
    let id: Value = serde_json::from_str(key).unwrap_or_default();
    line(&json!({ "id": id, "result": result }))
}

/// Tells the agent that nobody will answer, so that it does not wait.
pub(crate) fn refuse(key: &str) -> String {
    let id: Value = serde_json::from_str(key).unwrap_or_default();
    let error = json!({ "code": -32601, "message": "Skipper does not support this request" });
    line(&json!({ "id": id, "error": error }))
}

pub(crate) fn pick(key: &str, option: &str) -> String {
    let outcome = json!({ "outcome": "selected", "optionId": option });
    respond(key, &json!({ "outcome": outcome }))
}

/// Says no. The protocol has no place for a reason, so the agent gets that afterwards if the
/// no has ended its turn.
pub(crate) fn deny(key: &str, option: &str, reason: &str) -> String {
    mark(&format!("{DENIED}{reason}")) + &pick(key, option)
}

/// Pictures go along if the agent takes them.
fn prompt(state: &State, message: &Message) -> Vec<Value> {
    let mut prompt = vec![words(&message.text_with_files())];
    // A command has to come first.
    if message.settings.plan_first && !message.text.starts_with('/') {
        prompt.insert(0, words(RULES));
    }
    if state.takes_pictures {
        prompt.extend(message.pictures().filter_map(|file| {
            use base64::Engine;
            let data = std::fs::read(&file.path).ok()?;
            Some(json!({
                "type": "image",
                "mimeType": file.attachment.mime_type,
                "data": base64::engine::general_purpose::STANDARD.encode(data),
            }))
        }));
    }
    prompt
}

impl<A: AcpAgent> Driver for AcpDriver<A> {
    fn agent(&self) -> Agent {
        Agent {
            id: AgentId(self.0.id().into()),
            name: self.0.name().into(),
            abilities: AgentAbilities {
                interrupt: true,
                steer: true,
                resume: true,
                attachments: true,
                edit_waiting: false,
                plan_first: true,
            },
            version: None,
        }
    }

    fn launch(&self, start: &Start) -> Launch {
        self.0.launch(start)
    }

    fn begin(&self, start: &Start) -> Beginning {
        let mut servers = Vec::new();
        if let Some(project) = &start.project {
            let environment = project.tools.environment.iter();
            let environment: Vec<Value> = environment
                .map(|(name, value)| json!({ "name": name, "value": value }))
                .collect();
            servers.push(json!({
                "name": "skipper",
                "command": project.tools.program,
                "args": project.tools.arguments,
                "env": environment,
            }));
        }
        let mut open = json!({ "cwd": start.folder, "mcpServers": servers });
        let method = match &start.resume {
            Some(session) => {
                open["sessionId"] = remembered(session).0.into();
                "session/resume"
            }
            None => "session/new",
        };
        let open = call(OPEN, method, &open);
        Beginning {
            state: State::new(start, &open).save(),
            input: Some(greeting() + &open),
        }
    }

    fn phase(&self, state: &Value) -> Phase {
        State::load(state).phase()
    }

    fn read(&self, state: &mut Value, line: &str) -> Vec<AgentEvent> {
        read(&self.0, state, line)
    }

    fn settles_after(&self, state: &Value) -> Option<Duration> {
        State::load(state).settles_after()
    }

    fn settle(&self, saved: &mut Value) -> Vec<AgentEvent> {
        let mut state = State::load(saved);
        let events = state.settle();
        *saved = state.save();
        events
    }

    fn message(&self, state: &Value, message: &Message) -> String {
        let state = State::load(state);
        let prompt = prompt(&state, message);
        let id = &message.id.0;
        if state.can_join() {
            let params = json!({ "sessionId": state.session, "prompt": prompt });
            call(&format!("{JOIN}{id}"), "_session/steering", &params)
        } else {
            say(&format!("{PROMPT}{id}"), &state.session, &prompt)
        }
    }

    fn configure(&self, saved: &mut Value, old: &ChatSettings, new: &ChatSettings) -> String {
        let mut state = State::load(saved);
        let input = state.configure(old, new);
        *saved = state.save();
        input.unwrap_or_default()
    }

    fn answer(
        &self,
        state: &Value,
        key: &str,
        content: &RequestContent,
        answer: &Answer,
    ) -> String {
        let mut told = ANSWERED;
        let input = match (content, answer) {
            (RequestContent::Permission(permission), Answer::Permission(answer)) => {
                let mut options = permission.options.iter();
                let option = options.find(|option| option.id == answer.option_id);
                let is_yes = option.is_some_and(|option| {
                    use PermissionKind::{AllowAlways, AllowOnce};
                    matches!(option.kind, AllowOnce | AllowAlways)
                });
                let asked = State::load(state).requests.remove(key).unwrap_or_default();
                if is_yes {
                    told = ALLOWED;
                    pick(key, &asked.yes)
                } else {
                    let mut reason = format!("The user said no to this: {}", permission.title);
                    if let Some(note) = &answer.note {
                        reason.push_str(&format!("\nThe reason: {note}"));
                    }
                    deny(key, &asked.no, &reason)
                }
            }
            (RequestContent::Questions(questions), Answer::Questions(answer)) => {
                let mut content = serde_json::Map::new();
                for question in &questions.questions {
                    let mut answers = answer.answers.iter();
                    if let Some(given) = answers.find(|given| given.question_id == question.id) {
                        fill_in(&mut content, question, given);
                    }
                }
                respond(key, &json!({ "action": "accept", "content": content }))
            }
            (RequestContent::Plan(_), Answer::Plan(answer)) => {
                if answer.approved {
                    told = APPROVED;
                }
                let session = State::load(state).session;
                say(GO_ON, &session, &[words(&reply(answer))])
            }
            _ => refuse(key),
        };
        mark(&format!("{told}{key}")) + &input
    }

    fn interrupt(&self, state: &Value) -> String {
        let state = State::load(state);
        let cancel = json!({ "sessionId": state.session });
        // The protocol wants every open request to be answered like this.
        let open = state.requests.keys();
        let cancelled = json!({ "outcome": { "outcome": "cancelled" } });
        let open: String = open.map(|key| respond(key, &cancelled)).collect();
        mark(INTERRUPTED) + &line(&json!({ "method": "session/cancel", "params": cancel })) + &open
    }

    /// The agent may still be opening the conversation, so this waits for that.
    fn recover(&self, _state: &Value, text: &str, _settings: &ChatSettings) -> Option<String> {
        Some(mark(&format!("{RECOVERY}{text}")))
    }

    fn ask_options(&self) -> Option<AskOptions> {
        Some(AskOptions {
            launch: self.0.launch(&Start::default()),
            input: greeting(),
        })
    }

    fn ask_more(&self, heard: &mut Value, folder: &str) -> Option<String> {
        Heard::change(heard, |heard| heard.next_question(folder))
    }

    fn read_options(&self, heard: &mut Value, line: &str) -> Option<AgentOptions> {
        let message = serde_json::from_str(line).ok()?;
        Heard::change(heard, |heard| heard.read(&message))
    }
}

/// How a form is filled in: the options that were picked, and the user's own words in the
/// field beside them.
fn fill_in(
    content: &mut serde_json::Map<String, Value>,
    question: &Question,
    given: &QuestionAnswer,
) {
    let id = &question.id;
    if question.allows_several {
        content.insert(id.clone(), json!(given.option_ids));
    } else if let Some(option) = given.option_ids.first() {
        content.insert(id.clone(), json!(option));
    }
    if let Some(text) = given.text.as_ref().filter(|text| !text.is_empty()) {
        let field = match question.options.is_empty() {
            true => id.clone(),
            false => format!("{id}{OWN_WORDS}"),
        };
        content.insert(field, json!(text));
    }
}

/// The end of the name of the field for the user's own words.
pub(crate) const OWN_WORDS: &str = "_custom";
