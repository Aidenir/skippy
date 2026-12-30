//! The driver for Claude Code. It runs the `claude` that the user installed and signed
//! in to, unchanged, and never sees or handles that login.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result};
use serde_json::{Value, json};
use skipper_protocol::{
    Access, Agent, AgentAbilities, AgentId, Answer, ItemId, PermissionKind, QuestionAnswer,
    RequestContent,
};

use crate::claude_output::{State, read};
use crate::driver::{AgentEvent, Driver, Launch, ProjectStart, Start};

/// The version this driver was written for and is tested with.
pub const TESTED_VERSION: &str = "2.1.358";

pub(crate) const ALLOW: &str = "allow";
pub(crate) const ALLOW_IN_CHAT: &str = "allow-in-chat";
pub(crate) const DENY: &str = "deny";

/// Marks the message that Skipper itself sends after Claude was cut off.
const RECOVERY_MARK: &str = "5c1bbe50-";
const RECOVERY_TEXT: &str = "You were interrupted because your process ended. Commands that were \
    running have stopped. Check what was finished, and continue where you left off.";

pub(crate) fn is_recovery(message: &str) -> bool {
    message.starts_with(RECOVERY_MARK)
}

pub struct ClaudeDriver {
    /// Where `claude` is, if it should not be searched for.
    pub program: Option<PathBuf>,
}

impl ClaudeDriver {
    /// Searched for at every start, so that installing Claude Code needs no restart.
    fn program(&self) -> PathBuf {
        if let Some(program) = &self.program {
            return absolute(program);
        }
        let path = std::env::var_os("PATH").unwrap_or_default();
        // A server that a service manager started has a short PATH.
        let home = std::env::home_dir().unwrap_or_default();
        let usual = [
            home.join(".local/bin"),
            "/opt/homebrew/bin".into(),
            "/usr/local/bin".into(),
        ];
        std::env::split_paths(&path)
            .chain(usual)
            .map(|folder| folder.join("claude"))
            .find(|program| program.is_file())
            .map(|program| absolute(&program))
            .unwrap_or_else(|| "claude".into())
    }

    /// The version of the installed Claude Code.
    pub async fn version(&self) -> Result<String> {
        let output = tokio::process::Command::new(self.program())
            .arg("--version")
            .kill_on_drop(true)
            .output();
        let output = tokio::time::timeout(Duration::from_secs(20), output)
            .await
            .context("it did not answer")??;
        let text = String::from_utf8_lossy(&output.stdout);
        let version = text.split_whitespace().next();
        Ok(version.context("it did not give its version")?.to_owned())
    }
}

/// Claude starts in the chat's folder, where a relative path would mean something else.
/// Links stay as they are, because an update of Claude Code changes where they lead.
fn absolute(path: &Path) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.to_owned())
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

fn project_arguments(project: &ProjectStart) -> Vec<String> {
    let plain = |rules: &[&str]| rules.iter().map(|rule| (*rule).to_owned()).collect();
    let mut allowed: Vec<String> = plain(ALLOWED);
    allowed.extend(git_rules(ALLOWED_GIT));
    let mut denied: Vec<String> = plain(DENIED);
    denied.extend(git_rules(DENIED_GIT));
    // Two slashes mean the root of the machine. One would mean the chat's folder.
    allowed.extend(
        project
            .readable
            .iter()
            .map(|folder| format!("Read(/{folder}/**)")),
    );
    vec![
        format!("--append-system-prompt={}", project.instructions),
        format!("--mcp-config={}", project.tools.file),
        format!("--allowedTools={}", allowed.join(",")),
        format!("--disallowedTools={}", denied.join(",")),
    ]
}

fn line(input: &Value) -> String {
    format!("{input}\n")
}

fn user_message(id: &str, text: &str) -> String {
    line(&json!({
        "type": "user",
        "uuid": id,
        "message": { "role": "user", "content": text },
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
                attachments: false,
                edit_waiting: false,
                plan_first: false,
                access: vec![Access::Folder],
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
            // Freely in the chat's folder, asking outside it.
            "--permission-mode=acceptEdits",
            "--permission-prompt-tool=stdio",
        ]
        .map(str::to_owned)
        .into();
        if let Some(resume) = &start.resume {
            arguments.push(format!("--resume={resume}"));
        }
        if let Some(project) = &start.project {
            arguments.extend(project_arguments(project));
        }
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

    fn message(&self, id: &ItemId, text: &str) -> String {
        user_message(&id.0, text)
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
            _ => deny(None),
        };
        line(&json!({
            "type": "control_response",
            "response": { "subtype": "success", "request_id": key, "response": response },
        }))
    }

    fn interrupt(&self) -> String {
        line(&json!({
            "type": "control_request",
            "request_id": uuid::Uuid::new_v4().to_string(),
            "request": { "subtype": "interrupt" },
        }))
    }

    fn recover(&self) -> Option<String> {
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
