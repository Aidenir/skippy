//! The driver for Claude Code. It runs the `claude` that the user installed and signed
//! in to, unchanged, and never sees or handles that login.

use std::collections::BTreeMap;
use std::path::PathBuf;

use anyhow::{Context, Result};
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use serde_json::{Value, json};
use skipper_protocol::{
    Agent, AgentAbilities, AgentId, AgentOptions, Answer, ChatSettings, ItemId, PermissionKind,
    QuestionAnswer, RequestContent,
};

use crate::claude_output::{State, read};
use crate::driver::{
    AgentEvent, AskOptions, Beginning, Driver, Launch, Message, ProjectStart, RECOVERY_TEXT, Start,
};
use crate::programs::{find_program, version_output};

/// The version this driver was written for and is tested with.
pub const TESTED_VERSION: &str = "2.1.358";

pub(crate) const ALLOW: &str = "allow";
pub(crate) const ALLOW_IN_CHAT: &str = "allow-in-chat";
pub(crate) const DENY: &str = "deny";
/// How the ids of changes to the settings begin.
pub(crate) const SETTING: &str = "setting-";
/// How the ids of requests for a message begin. The message's id follows.
pub(crate) const TAKE_BACK: &str = "take-back-";
pub(crate) const OPTIONS: &str = "options";

/// Marks the message that Skipper itself sends after Claude was cut off.
const RECOVERY_MARK: &str = "5c1bbe50-";

pub(crate) fn is_recovery(message: &str) -> bool {
    message.starts_with(RECOVERY_MARK)
}

#[derive(Clone)]
pub struct ClaudeDriver {
    /// Where `claude` is, if it should not be searched for.
    pub program: Option<PathBuf>,
}

impl ClaudeDriver {
    fn program(&self) -> PathBuf {
        find_program("claude", self.program.as_deref())
    }

    /// The version of the installed Claude Code.
    pub async fn version(&self) -> Result<String> {
        let output = version_output(&self.program()).await?;
        let version = output.split_whitespace().next();
        Ok(version.context("it did not give its version")?.to_owned())
    }
}

/// What an agent in a project may do without asking, besides editing files in its folder.
const ALLOWED_GIT: &[&str] = &[
    "status",
    "diff",
    "log",
    "show",
    "add",
    "commit",
    "fetch",
    "push -u origin",
    "push origin",
];
const ALLOWED: &[&str] = &[
    "mcp__skipper",
    "Bash(gh pr create *)",
    "Bash(gh pr view *)",
    "Bash(gh pr checks *)",
];

/// Merging is for the user. This stops an agent that forgets that, not one that tries.
const DENIED_GIT: &[&str] = &[
    "push --force",
    "push -f",
    "push origin main",
    "push origin master",
    "push -u origin main",
    "push -u origin master",
];
const DENIED: &[&str] = &["Bash(gh pr merge *)"];

/// The same with and without a folder. A last ` *` also stands for nothing at all.
fn git_rules(commands: &[&str]) -> impl Iterator<Item = String> {
    commands.iter().flat_map(|command| {
        [
            format!("Bash(git {command} *)"),
            format!("Bash(git -C * {command} *)"),
        ]
    })
}

fn plain(rules: &[&str]) -> Vec<String> {
    rules.iter().map(|rule| (*rule).to_owned()).collect()
}

fn allowed_in(project: &ProjectStart) -> Vec<String> {
    if project.is_quick {
        return vec!["mcp__skipper".to_owned()];
    }
    let mut allowed = plain(ALLOWED);
    allowed.extend(git_rules(ALLOWED_GIT));
    allowed.extend(
        project
            .readable
            .iter()
            .map(|folder| format!("Read(/{folder}/**)")),
    );
    allowed
}

fn project_arguments(project: &ProjectStart) -> Vec<String> {
    let mut denied = Vec::new();
    if !project.is_quick {
        denied.extend(plain(DENIED));
        denied.extend(git_rules(DENIED_GIT));
    }
    let mut arguments = vec![
        format!("--append-system-prompt={}", project.instructions),
        format!("--mcp-config={}", project.tools.file),
    ];
    if !denied.is_empty() {
        arguments.push(format!("--disallowedTools={}", denied.join(",")));
    }
    arguments
}

fn line(input: &Value) -> String {
    format!("{input}\n")
}

fn control(id: &str, request: &Value) -> String {
    line(&json!({ "type": "control_request", "request_id": id, "request": request }))
}

/// How freely Claude works when it does not plan: in the chat's folder without asking.
const USUAL_MODE: &str = "acceptEdits";

fn mode(settings: &ChatSettings) -> &'static str {
    if settings.plan_first {
        "plan"
    } else {
        USUAL_MODE
    }
}

/// Tells Claude what differs. All of it works while Claude is running.
fn settings_input(old: &ChatSettings, new: &ChatSettings, with_mode: bool) -> String {
    let mut input = String::new();
    let mut set = |name: &str, request: &Value| {
        let id = format!("{SETTING}{name}-{}", uuid::Uuid::new_v4());
        input.push_str(&control(&id, request));
    };
    if new.model != old.model {
        let request = json!({ "subtype": "set_model", "model": new.model });
        set("model", &request);
    }
    if new.effort != old.effort {
        let settings = json!({ "effortLevel": new.effort });
        let request = json!({ "subtype": "apply_flag_settings", "settings": settings });
        set("effort", &request);
    }
    if with_mode && new.plan_first != old.plan_first {
        let request = json!({ "subtype": "set_permission_mode", "mode": mode(new) });
        set("mode", &request);
    }
    input
}

/// Claude sees these pictures right away. It has to open other files itself.
const PICTURES: [&str; 4] = ["image/png", "image/jpeg", "image/gif", "image/webp"];
/// Larger ones do not fit in a request to the model.
const MAX_PICTURE_BYTES: u64 = 3_750_000;

fn with_files(message: &Message) -> Value {
    let mut content = Vec::new();
    let mut list = String::new();
    for file in &message.files {
        let attachment = &file.attachment;
        let is_picture = PICTURES.contains(&attachment.mime_type.as_str())
            && attachment.size_bytes <= MAX_PICTURE_BYTES;
        if is_picture && let Ok(bytes) = std::fs::read(&file.path) {
            content.push(json!({ "type": "image", "source": {
                "type": "base64",
                "media_type": attachment.mime_type,
                "data": BASE64_STANDARD.encode(bytes),
            }}));
        }
        // Also for pictures, because Claude may want to copy one.
        list.push_str(&format!("\n- {}: {}", attachment.name, file.path.display()));
    }
    let text = format!("{}\n\nThe user attached these files:{list}", message.text);
    content.push(json!({ "type": "text", "text": text.trim_start() }));
    content.into()
}

fn user_message(id: &str, text: &str) -> String {
    user_content(id, &text.into())
}

fn user_content(id: &str, content: &Value) -> String {
    line(&json!({
        "type": "user",
        "uuid": id,
        "message": { "role": "user", "content": content },
        "parent_tool_use_id": null,
    }))
}

impl Driver for ClaudeDriver {
    fn agent(&self) -> Agent {
        Agent {
            id: AgentId("claude".into()),
            name: "Claude".into(),
            abilities: AgentAbilities {
                interrupt: true,
                // A message only joins the turn if Claude uses another tool in it.
                steer: false,
                resume: true,
                attachments: true,
                edit_waiting: true,
                plan_first: true,
            },
        }
    }

    fn launch(&self, start: &Start) -> Launch {
        let mut arguments: Vec<String> = [
            "--print",
            "--input-format=stream-json",
            "--output-format=stream-json",
            "--verbose",
            "--include-partial-messages",
            "--forward-subagent-text",
            "--replay-user-messages",
            "--permission-prompt-tool=stdio",
        ]
        .map(str::to_owned)
        .into();
        arguments.push(format!("--permission-mode={}", mode(&start.settings)));
        if let Some(resume) = &start.resume {
            arguments.push(format!("--resume={resume}"));
        }
        // Two slashes mean the root of the machine. One would mean the chat's folder.
        let mut allowed = vec![format!("Read(/{}/**)", start.attachments)];
        if let Some(project) = &start.project {
            allowed.extend(allowed_in(project));
            arguments.extend(project_arguments(project));
        }
        arguments.push(format!("--allowedTools={}", allowed.join(",")));
        Launch {
            program: self.program().to_string_lossy().into_owned(),
            arguments,
            // Skipper tells Claude to continue itself, so that a turn always starts.
            environment: BTreeMap::from([(
                "CLAUDE_CODE_RESUME_INTERRUPTED_TURN".to_owned(),
                "0".to_owned(),
            )]),
            // With a key, Claude would be billed per use instead of on the user's plan.
            // The last one is set when the server was started from within Claude Code.
            without: ["ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN", "CLAUDECODE"]
                .map(str::to_owned)
                .into(),
            folder: start.folder.clone(),
        }
    }

    fn read(&self, state: &mut Value, line: &str) -> Vec<AgentEvent> {
        read(state, line)
    }

    /// The model and effort go in first, because Claude forgets how to go back to its own
    /// default when they are given as arguments.
    fn begin(&self, start: &Start) -> Beginning {
        let changed = settings_input(&ChatSettings::default(), &start.settings, false);
        Beginning {
            state: Value::Null,
            input: (!changed.is_empty()).then_some(changed),
        }
    }

    fn message(&self, _state: &Value, message: &Message) -> String {
        if message.files.is_empty() {
            return user_message(&message.id.0, message.text);
        }
        user_content(&message.id.0, &with_files(message))
    }

    fn configure(&self, _state: &Value, old: &ChatSettings, new: &ChatSettings) -> String {
        settings_input(old, new, true)
    }

    fn take_back(&self, _state: &Value, id: &ItemId) -> Option<String> {
        let request = json!({ "subtype": "cancel_async_message", "message_uuid": id.0 });
        Some(control(&format!("{TAKE_BACK}{}", id.0), &request))
    }

    fn ask_options(&self) -> Option<AskOptions> {
        let mut launch = self.launch(&Start::default());
        // Nothing is said, so there is nothing to keep.
        launch.arguments.push("--no-session-persistence".to_owned());
        Some(AskOptions {
            launch,
            input: control(OPTIONS, &json!({ "subtype": "initialize" })),
        })
    }

    fn read_options(&self, line: &str) -> Option<AgentOptions> {
        crate::claude_options::read(line)
    }

    fn answer(
        &self,
        state: &Value,
        key: &str,
        content: &RequestContent,
        answer: &Answer,
    ) -> String {
        let state = State::load(state);
        let asked = state.requests.get(key).cloned().unwrap_or_default();
        let response = match (content, answer) {
            (RequestContent::Permission(permission), Answer::Permission(answer)) => {
                let option = permission
                    .options
                    .iter()
                    .find(|option| option.id == answer.option_id);
                match option.map(|option| option.kind) {
                    Some(PermissionKind::AllowOnce) => {
                        json!({ "behavior": "allow", "updatedInput": asked.input })
                    }
                    Some(PermissionKind::AllowAlways) => json!({
                        "behavior": "allow",
                        "updatedInput": asked.input,
                        "updatedPermissions": asked.rules,
                    }),
                    _ => deny(answer.note.as_deref()),
                }
            }
            (RequestContent::Questions(questions), Answer::Questions(answer)) => {
                let mut answers = serde_json::Map::new();
                for question in &questions.questions {
                    let given = answer
                        .answers
                        .iter()
                        .find(|answer| answer.question_id == question.id);
                    if let Some(given) = given {
                        let text = in_words(question, given);
                        answers.insert(question.text.clone(), text.into());
                    }
                }
                let mut input = asked.input;
                input["answers"] = answers.into();
                json!({ "behavior": "allow", "updatedInput": input })
            }
            (RequestContent::Plan(_), Answer::Plan(answer)) if answer.approved => json!({
                "behavior": "allow",
                "updatedInput": asked.input,
                "updatedPermissions": [
                    { "type": "setMode", "mode": USUAL_MODE, "destination": "session" },
                ],
            }),
            (RequestContent::Plan(_), Answer::Plan(answer)) => match answer.note.as_deref() {
                Some(note) if !note.trim().is_empty() => json!({
                    "behavior": "deny",
                    "message": format!("The user wants to change the plan: {note}"),
                }),
                _ => json!({
                    "behavior": "deny",
                    "message": "The user did not agree to this plan. Ask what to change.",
                }),
            },
            _ => deny(None),
        };
        line(&json!({
            "type": "control_response",
            "response": { "subtype": "success", "request_id": key, "response": response },
        }))
    }

    fn interrupt(&self, _state: &Value) -> String {
        line(&json!({
            "type": "control_request",
            "request_id": uuid::Uuid::new_v4().to_string(),
            "request": { "subtype": "interrupt" },
        }))
    }

    fn recover(&self, _state: &Value) -> Option<String> {
        let id = uuid::Uuid::new_v4().to_string();
        let id = format!("{RECOVERY_MARK}{}", &id[RECOVERY_MARK.len()..]);
        Some(user_message(&id, RECOVERY_TEXT))
    }
}

fn deny(note: Option<&str>) -> Value {
    let message = match note {
        Some(note) if !note.trim().is_empty() => format!("The user said no: {note}"),
        _ => "The user said no.".to_owned(),
    };
    json!({ "behavior": "deny", "message": message })
}

fn in_words(question: &skipper_protocol::Question, answer: &QuestionAnswer) -> String {
    let picked = question
        .options
        .iter()
        .filter(|option| answer.option_ids.contains(&option.id))
        .map(|option| option.label.as_str());
    let text = answer.text.as_deref().filter(|text| !text.is_empty());
    picked.chain(text).collect::<Vec<_>>().join(", ")
}
