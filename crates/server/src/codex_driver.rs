//! The driver for Codex. It runs the `codex` that the user installed and signed in to,
//! unchanged, as `codex app-server`, and never sees or handles that login.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use skipper_protocol::{
    Agent, AgentAbilities, AgentId, AgentOptions, Answer, ChatSettings, PermissionKind, PlanLimit,
    PlanLimitKind, Question, QuestionAnswer, RequestContent,
};

use crate::codex_options::Heard;
use crate::codex_output::{State, read};
use crate::driver::{
    AgentEvent, AskOptions, Beginning, Driver, Judge, Launch, Message, Phase, Start,
};
use crate::plan_limits::{LimitsAnswer, LimitsQuestion, is_used_up};
use crate::programs::{find_program, path_with, version_output};

/// The version this driver was written for and is tested with.
pub const TESTED_VERSION: &str = "0.172.0";

// Codex repeats these in its responses, which is how they are recognised.
pub(crate) const INITIALIZE: &str = "initialize";
pub(crate) const SETTINGS: &str = "settings";
pub(crate) const OPEN: &str = "open";
const LIMITS: &str = "limits";
pub(crate) const MODELS: &str = "models";
pub(crate) const SKILLS: &str = "skills";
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

/// What Codex wants to hear before anything else.
fn greeting() -> String {
    let initialize = json!({
        "clientInfo": {
            "name": "skipper",
            "title": "Skipper",
            "version": env!("CARGO_PKG_VERSION"),
        },
        "capabilities": { "experimentalApi": true },
    });
    call(INITIALIZE, "initialize", &initialize) + &line(&json!({ "method": "initialized" }))
}

fn ask_offers(folders: &Value) -> String {
    call(MODELS, "model/list", &json!({ "limit": 100 })) + &call(SKILLS, "skills/list", folders)
}

fn words(text: &str) -> Value {
    json!({ "type": "text", "text": text, "text_elements": [] })
}

/// Starts a turn, or joins the one that is running.
fn say(
    id: &str,
    thread: &str,
    message: &str,
    input: Vec<Value>,
    settings: Map<String, Value>,
) -> String {
    let mut params = settings;
    params.insert("threadId".into(), thread.into());
    params.insert("clientUserMessageId".into(), message.into());
    params.insert("input".into(), input.into());
    call(id, "turn/start", &Value::Object(params))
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
                attachments: true,
                edit_waiting: false,
                plan_first: false,
            },
            version: None,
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
        // Codex has to ask Skipper before everything it does, which says yes to nearly all.
        // The user is named as reviewer, because newer versions of Codex would otherwise
        // let a model decide.
        let mut open = json!({
            "cwd": start.folder,
            "sandbox": "danger-full-access",
            "approvalPolicy": "untrusted",
            "approvalsReviewer": "user",
        });
        if let Some(project) = &start.project {
            // Beside the user's own settings, and only for this process.
            open["developerInstructions"] = project.instructions.as_str().into();
            open["config"] = json!({ "mcp_servers.skipper": {
                "command": project.tools.program,
                "args": project.tools.arguments,
                "env": project.tools.environment,
            }});
        }
        let method = match &start.resume {
            Some(thread) => {
                open["threadId"] = thread.as_str().into();
                open["excludeTurns"] = true.into();
                "thread/resume"
            }
            None => "thread/start",
        };
        let mut input = greeting() + &call(OPEN, method, &open);
        // For the usual model, and what these settings let through.
        input += &call(SETTINGS, "config/read", &json!({ "cwd": start.folder }));
        input += &ask_offers(&json!({ "cwds": [start.folder] }));
        Beginning {
            state: State::new(&start.folder, start.resume.as_deref()).save(),
            input: Some(input),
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
        let state = State::load(state);
        let text = message.text_with_files();
        let mut input = match state.offers.skill(&text) {
            // Codex marks a skill in a text with a dollar sign.
            Some((name, path, rest)) => vec![
                words(&format!("${name}{rest}")),
                json!({ "type": "skill", "name": name, "path": path }),
            ],
            None => vec![words(&text)],
        };
        let pictures = message.pictures();
        input.extend(pictures.map(|file| json!({ "type": "localImage", "path": file.path })));
        let settings = state.offers.turn(message.settings);
        let call = format!("{MESSAGE}{}", id.0);
        say(&call, &state.thread, &id.0, input, settings)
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
                let is_yes = option.is_some_and(|option| {
                    use PermissionKind::{AllowAlways, AllowOnce};
                    matches!(option.kind, AllowOnce | AllowAlways)
                });
                decision(&asked.method, is_yes)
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
            _ => decision(&asked.method, false),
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

    fn recover(&self, state: &Value, text: &str, settings: &ChatSettings) -> Option<String> {
        let state = State::load(state);
        Some(say(
            RECOVER,
            &state.thread,
            RECOVER,
            vec![words(text)],
            state.offers.turn(settings),
        ))
    }

    fn ask_options(&self) -> Option<AskOptions> {
        Some(AskOptions {
            launch: self.launch(&Start::default()),
            input: greeting() + &ask_offers(&json!({})),
        })
    }

    fn read_options(&self, heard: &mut Value, line: &str) -> Option<AgentOptions> {
        let mut parts = Heard::deserialize(&*heard).unwrap_or_default();
        let message: Value = serde_json::from_str(line).ok()?;
        match message["id"].as_str()? {
            MODELS => parts.models = Some(message["result"].clone()),
            SKILLS => parts.skills = Some(message["result"].clone()),
            _ => return None,
        }
        *heard = json!(parts);
        parts.options()
    }

    fn command_takes_notes(&self, _text: &str) -> bool {
        // A skill comes with the whole message, and nothing else is a command here.
        true
    }

    fn judge(&self, instructions: &str, message: &str) -> Option<Judge> {
        let launch = self.launch(&Start::default());
        crate::codex_judge::judge(launch, instructions, message)
    }

    fn limits_question(&self, folder: &Path) -> Option<LimitsQuestion> {
        Some(LimitsQuestion {
            launch: self.launch(&Start {
                folder: folder.to_string_lossy().into_owned(),
                ..Start::default()
            }),
            input: greeting() + &call(LIMITS, "account/rateLimits/read", &json!({})),
        })
    }

    fn read_limits(&self, line: &str) -> Option<Option<LimitsAnswer>> {
        let message: Value = serde_json::from_str(line).ok()?;
        (message["id"] == LIMITS).then(|| limits(&message["result"]))
    }
}

/// Lets Codex do what it asked for.
pub(crate) fn allow(key: &str, method: &str, access: &Value) -> String {
    let result = match method {
        ACCESS => json!({ "permissions": access, "scope": "turn" }),
        _ => decision(method, true),
    };
    respond(key, &result)
}

pub(crate) fn deny(key: &str, method: &str) -> String {
    respond(key, &decision(method, false))
}

/// A decision, in the form that the request asks for.
fn decision(method: &str, is_yes: bool) -> Value {
    match method {
        TOOL_SERVER if is_yes => json!({ "action": "accept", "content": {}, "_meta": null }),
        TOOL_SERVER => json!({ "action": "decline", "content": null, "_meta": null }),
        ACCESS => json!({ "permissions": {}, "scope": "turn" }),
        _ if is_yes => json!({ "decision": "accept" }),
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

fn limits(answer: &Value) -> Option<LimitsAnswer> {
    let main = &answer["rateLimits"];
    main.as_object()?;
    let mut limits = windows(main, None);
    let is_used_up = limits.iter().any(is_used_up);
    // Some models have limits of their own.
    let others = answer["rateLimitsByLimitId"].as_object();
    for (id, other) in others.into_iter().flatten() {
        if main["limitId"] != id.as_str() {
            let name = other["limitName"].as_str().unwrap_or(id);
            limits.extend(windows(other, Some(name)));
        }
    }
    let credits = &main["credits"];
    let has_credits = credits["hasCredits"] == true || credits["unlimited"] == true;
    Some(LimitsAnswer {
        limits,
        uses_paid_extra: is_used_up && has_credits,
    })
}

/// Which windows there are depends on the plan. Only their length tells them apart.
fn windows(limits: &Value, scope: Option<&str>) -> Vec<PlanLimit> {
    let windows = [&limits["primary"], &limits["secondary"]].into_iter();
    windows
        .filter_map(|window| {
            let minutes = window["windowDurationMins"].as_u64();
            let minutes = minutes.and_then(|minutes| u32::try_from(minutes).ok());
            Some(PlanLimit {
                kind: match minutes {
                    Some(300) => PlanLimitKind::Session,
                    Some(10_080) => PlanLimitKind::Weekly,
                    _ => PlanLimitKind::Other,
                },
                scope: scope.map(str::to_owned),
                used_percent: window["usedPercent"].as_f64()?,
                resets_at: window["resetsAt"].as_u64().map(|seconds| seconds * 1000),
                period_minutes: minutes,
            })
        })
        .collect()
}
