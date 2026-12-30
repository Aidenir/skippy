//! The driver for Codex. It runs the `codex` that the user installed and signed in to,
//! unchanged, as `codex app-server`, and never sees or handles that login.

use std::collections::BTreeMap;
use std::path::PathBuf;

use anyhow::{Context, Result};
use serde_json::{Value, json};
use skipper_protocol::{
    Agent, AgentAbilities, AgentId, Answer, PermissionKind, Question, QuestionAnswer,
    RequestContent,
};

use crate::codex_output::{Asked, State, read};
use crate::driver::{AgentEvent, Beginning, Driver, Launch, Message, Phase, RECOVERY_TEXT, Start};
use crate::programs::{find_program, path_with, version_output};

/// The version this driver was written for and is tested with.
pub const TESTED_VERSION: &str = "0.172.0";

// Codex repeats these in its responses, which is how they are recognised.
pub(crate) const INITIALIZE: &str = "initialize";
pub(crate) const OPEN: &str = "open";
pub(crate) const RECOVER: &str = "recover";
pub(crate) const MESSAGE: &str = "message-";

pub(crate) const COMMAND: &str = "item/commandExecution/requestApproval";
pub(crate) const FILES: &str = "item/fileChange/requestApproval";
pub(crate) const ACCESS: &str = "item/permissions/requestApproval";
pub(crate) const QUESTIONS: &str = "item/tool/requestUserInput";
pub(crate) const TOOL_SERVER: &str = "mcpServer/elicitation/request";

#[derive(Clone)]
pub struct CodexDriver {
    /// Where `codex` is, if it should not be searched for.
    pub program: Option<PathBuf>,
}

impl CodexDriver {
    fn program(&self) -> PathBuf {
        find_program("codex", self.program.as_deref())
    }

    /// The version of the installed Codex.
    pub async fn version(&self) -> Result<String> {
        let output = version_output(&self.program()).await?;
        let version = output.split_whitespace().last();
        Ok(version.context("it did not give its version")?.to_owned())
    }
}

fn line(input: &Value) -> String {
    format!("{input}\n")
}

fn call(id: &str, method: &str, params: &Value) -> String {
    line(&json!({ "id": id, "method": method, "params": params }))
}

/// Starts a turn, or joins the one that is running.
fn say(id: &str, thread: &str, message: &str, text: &str) -> String {
    let params = json!({
        "threadId": thread,
        "clientUserMessageId": message,
        "input": [{ "type": "text", "text": text, "text_elements": [] }],
    });
    call(id, "turn/start", &params)
}

/// The answer to a request. `key` is the id of the request, as JSON text.
fn respond(key: &str, result: &Value) -> String {
    let id: Value = serde_json::from_str(key).unwrap_or_default();
    line(&json!({ "id": id, "result": result }))
}

/// Tells Codex that nobody will answer, so that it does not wait.
pub(crate) fn refuse(key: &str) -> String {
    let id: Value = serde_json::from_str(key).unwrap_or_default();
    let error = json!({ "code": -32601, "message": "Skipper does not support this request" });
    line(&json!({ "id": id, "error": error }))
}

impl Driver for CodexDriver {
    fn agent(&self) -> Agent {
        Agent {
            id: AgentId("codex".into()),
            name: "Codex".into(),
            abilities: AgentAbilities {
                interrupt: true,
                steer: true,
                resume: true,
                attachments: false,
                edit_waiting: false,
                plan_first: false,
            },
        }
    }

    fn launch(&self, start: &Start) -> Launch {
        let program = self.program();
        Launch {
            environment: BTreeMap::from([("PATH".to_owned(), path_with(&program))]),
            program: program.to_string_lossy().into_owned(),
            arguments: vec!["app-server".to_owned()],
            // With a key, Codex could be billed per use instead of on the user's plan.
            without: ["OPENAI_API_KEY", "CODEX_API_KEY"]
                .map(str::to_owned)
                .into(),
            folder: start.folder.clone(),
        }
    }

    fn begin(&self, start: &Start) -> Beginning {
        let initialize = json!({
            "clientInfo": {
                "name": "skipper",
                "title": "Skipper",
                "version": env!("CARGO_PKG_VERSION"),
            },
            "capabilities": { "experimentalApi": true },
        });
        // Freely in the chat's folder, asking outside it. Codex's own sandbox makes sure
        // of that. The user is named as reviewer, because newer versions of Codex would
        // otherwise let a model decide.
        let mut open = json!({
            "cwd": start.folder,
            "sandbox": "workspace-write",
            "approvalPolicy": "on-request",
            "approvalsReviewer": "user",
            // The user's own settings can open the sandbox further.
            "config": {
                "sandbox_workspace_write.network_access": false,
                "sandbox_workspace_write.writable_roots": [],
            },
        });
        let method = match &start.resume {
            Some(thread) => {
                open["threadId"] = thread.as_str().into();
                open["excludeTurns"] = true.into();
                "thread/resume"
            }
            None => "thread/start",
        };
        let input = [
            call(INITIALIZE, "initialize", &initialize),
            line(&json!({ "method": "initialized" })),
            call(OPEN, method, &open),
        ];
        Beginning {
            state: State::new(&start.folder, start.resume.as_deref()).save(),
            input: Some(input.concat()),
        }
    }

    fn phase(&self, state: &Value) -> Phase {
        State::load(state).phase()
    }

    fn read(&self, state: &mut Value, line: &str) -> Vec<AgentEvent> {
        read(state, line)
    }

    fn message(&self, state: &Value, message: &Message) -> String {
        let id = message.id;
        let thread = State::load(state).thread;
        say(&format!("{MESSAGE}{}", id.0), &thread, &id.0, message.text)
    }

    fn answer(
        &self,
        state: &Value,
        key: &str,
        content: &RequestContent,
        answer: &Answer,
    ) -> String {
        let asked = State::load(state).requests.remove(key).unwrap_or_default();
        let result = match (content, answer) {
            (RequestContent::Permission(permission), Answer::Permission(answer)) => {
                let option = permission
                    .options
                    .iter()
                    .find(|option| option.id == answer.option_id);
                decision(&asked, option.map(|option| option.kind))
            }
            (RequestContent::Questions(questions), Answer::Questions(answer)) => {
                let mut answers = serde_json::Map::new();
                for question in &questions.questions {
                    let given = answer
                        .answers
                        .iter()
                        .find(|answer| answer.question_id == question.id);
                    let words = given.map(|given| in_words(question, given));
                    let words = json!({ "answers": words.unwrap_or_default() });
                    answers.insert(question.id.clone(), words);
                }
                json!({ "answers": answers })
            }
            _ => decision(&asked, None),
        };
        respond(key, &result)
    }

    /// Subagents would go on by themselves, so they are interrupted too.
    fn interrupt(&self, state: &Value) -> String {
        let turns = State::load(state).running_turns();
        turns
            .iter()
            .map(|(thread, turn)| {
                let params = json!({ "threadId": thread, "turnId": turn });
                call(&format!("interrupt-{turn}"), "turn/interrupt", &params)
            })
            .collect()
    }

    fn recover(&self, state: &Value) -> Option<String> {
        let thread = State::load(state).thread;
        Some(say(RECOVER, &thread, RECOVER, RECOVERY_TEXT))
    }
}

/// What the user decided, in the form that the request asks for.
fn decision(asked: &Asked, kind: Option<PermissionKind>) -> Value {
    let once = kind == Some(PermissionKind::AllowOnce);
    let always = kind == Some(PermissionKind::AllowAlways);
    match asked.method.as_str() {
        TOOL_SERVER if always => {
            json!({ "action": "accept", "content": {}, "_meta": { "persist": "session" } })
        }
        TOOL_SERVER if once => json!({ "action": "accept", "content": {}, "_meta": null }),
        TOOL_SERVER => json!({ "action": "decline", "content": null, "_meta": null }),
        ACCESS if once || always => json!({
            "permissions": asked.access,
            "scope": if always { "session" } else { "turn" },
        }),
        ACCESS => json!({ "permissions": {}, "scope": "turn" }),
        // Codex could also save a rule in the user's settings, which Skipper never asks for.
        _ if always => json!({ "decision": "acceptForSession" }),
        _ if once => json!({ "decision": "accept" }),
        _ => json!({ "decision": "decline" }),
    }
}

fn in_words(question: &Question, answer: &QuestionAnswer) -> Vec<String> {
    let picked = question
        .options
        .iter()
        .filter(|option| answer.option_ids.contains(&option.id))
        .map(|option| option.label.clone());
    let text = answer.text.clone().filter(|text| !text.is_empty());
    picked.chain(text).collect()
}
