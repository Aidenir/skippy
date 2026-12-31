//! Runs Pi, which has a protocol of its own: `pi --mode rpc` takes one JSON command per line
//! and writes one JSON event per line. It is the `pi` that the user installed and signed in
//! to, unchanged, and this never sees or handles that login.
//!
//! Pi does not ask before it does something. An extension that Skipper loads into it does
//! that, in `pi_extension.js`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::Result;
use semver::Version;
use serde_json::{Value, json};
use skipper_protocol::{
    Agent, AgentAbilities, AgentId, AgentOptions, Answer, ChatSettings, Permission, PermissionKind,
    RequestContent,
};

use crate::driver::{AgentEvent, AskOptions, Beginning, Driver, Launch, Message, Phase, Start};
use crate::identity::write_private;
use crate::pi_options::Heard;
use crate::pi_output::{State, read, remembered};
use crate::plan_in_words::{RULES, reply};
use crate::programs::{find_program, path_with, version_output};

/// The version this was written for and is tested with.
pub const TESTED_VERSION: &str = "1.12.0";

/// Earlier ones do not say whether a turn was interrupted.
pub(crate) const OLDEST_VERSION: Version = Version::new(1, 1, 0);

// Pi repeats these in its responses, which is how they are recognised.
pub(crate) const OPEN: &str = "open";
pub(crate) const MODEL: &str = "model";
pub(crate) const EFFORT: &str = "effort";
pub(crate) const CONTEXT: &str = "context";
pub(crate) const PROMPT: &str = "prompt-";
/// A message that Skipper writes itself.
pub(crate) const RECOVER: &str = "recover";
pub(crate) const GO_ON: &str = "go-on";
pub(crate) const RECOVERY: &str = "recovery:";
pub(crate) const ALLOWED: &str = "allowed:";
pub(crate) const ANSWERED: &str = "answered:";
/// An answer that approves a plan.
pub(crate) const APPROVED: &str = "approved:";
pub(crate) const INTERRUPTED: &str = "interrupted";

/// How `pi_extension.js` marks what it says and asks.
pub(crate) const HELLO: &str = "skipper-hello ";
pub(crate) const PERMISSION: &str = "skipper-permission";
pub(crate) const YES: &str = "yes";

#[derive(Debug, Clone)]
pub struct PiDriver {
    /// Where `pi` is, if it should not be searched for.
    pub program: Option<PathBuf>,
    extension: PathBuf,
}

pub(crate) fn command(id: &str, kind: &str, mut fields: Value) -> String {
    fields["id"] = id.into();
    fields["type"] = kind.into();
    format!("{fields}\n")
}

/// Pi hands back the id of this, which tells what it has read. It changes nothing.
fn mark(id: &str) -> String {
    command(id, "get_available_thinking_levels", json!({}))
}

/// Gives Pi a message, also while it works.
pub(crate) fn say(id: &str, text: &str, images: &[Value]) -> String {
    let message = json!({ "message": text, "images": images, "streamingBehavior": "steer" });
    command(id, "prompt", message)
}

/// The answer to a question of an extension.
pub(crate) fn respond(key: &str, answer: Value) -> String {
    command(key, "extension_ui_response", answer)
}

fn cancel(key: &str) -> String {
    respond(key, json!({ "cancelled": true }))
}

/// Some options also count from now on.
fn is_yes(permission: &Permission, option: &str) -> bool {
    use PermissionKind::{AllowAlways, AllowOnce};
    let mut options = permission.options.iter();
    let option = options.find(|known| known.id == option);
    option.is_some_and(|option| matches!(option.kind, AllowOnce | AllowAlways))
}

impl PiDriver {
    /// Puts Skipper's extension in `folder`, where agents cannot change it.
    pub fn new(program: Option<PathBuf>, folder: &Path) -> Result<Self> {
        let extension = folder.join("pi-extension.js");
        write_private(&extension, include_str!("pi_extension.js"))?;
        Ok(Self { program, extension })
    }

    fn program(&self) -> PathBuf {
        find_program("pi", self.program.as_deref())
    }

    /// The version of the installed Pi.
    pub async fn version(&self) -> Result<String> {
        let output = version_output(&self.program()).await?;
        let version = output.split_whitespace().last();
        let version = version.ok_or_else(|| anyhow::anyhow!("it did not give its version"))?;
        Ok(version.trim_start_matches('v').to_owned())
    }
}

impl Driver for PiDriver {
    fn agent(&self) -> Agent {
        Agent {
            id: AgentId("pi".into()),
            name: "Pi".into(),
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
        let program = self.program();
        let mut environment = BTreeMap::from([
            ("PATH".to_owned(), path_with(&program)),
            ("PI_SKIP_VERSION_CHECK".to_owned(), "1".to_owned()),
        ]);
        let mut arguments = vec!["--mode".to_owned(), "rpc".to_owned()];
        let mut add = |name: &str, value: &str| arguments.extend([name.into(), value.into()]);
        add("--extension", &self.extension.to_string_lossy());
        if let Some(project) = &start.project {
            let instructions = project.instructions_file();
            // Beside Pi's own.
            add("--append-system-prompt", &instructions.to_string_lossy());
            environment.insert("SKIPPER_TOOLS".to_owned(), project.tools.file.clone());
        }
        if let Some(resume) = &start.resume {
            add("--session-id", remembered(resume).0);
        }
        if start.project.is_none() && start.resume.is_none() {
            // It is only asked something.
            arguments.push("--no-session".to_owned());
        }
        Launch {
            program: program.to_string_lossy().into_owned(),
            arguments,
            environment,
            // With a key, a model could be billed per use instead of on the user's plan.
            without: ["ANTHROPIC_API_KEY", "OPENAI_API_KEY"]
                .map(str::to_owned)
                .into(),
            folder: start.folder.clone(),
        }
    }

    fn begin(&self, start: &Start) -> Beginning {
        Beginning {
            state: State::new(start).save(),
            input: Some(command(OPEN, "get_state", json!({}))),
        }
    }

    fn phase(&self, state: &Value) -> Phase {
        State::load(state).phase()
    }

    fn read(&self, state: &mut Value, line: &str) -> Vec<AgentEvent> {
        read(state, line)
    }

    fn message(&self, _state: &Value, message: &Message) -> String {
        let images = message.pictures().filter_map(|file| {
            use base64::Engine;
            let data = std::fs::read(&file.path).ok()?;
            Some(json!({
                "type": "image",
                "mimeType": file.attachment.mime_type,
                "data": base64::engine::general_purpose::STANDARD.encode(data),
            }))
        });
        let images: Vec<Value> = images.collect();
        let id = format!("{PROMPT}{}", message.id.0);
        let mut text = message.text_with_files();
        // A command has to come first.
        if message.settings.plan_first && !message.text.starts_with('/') {
            text = format!("{RULES}\n\n{text}");
        }
        say(&id, &text, &images)
    }

    fn configure(&self, saved: &mut Value, _old: &ChatSettings, new: &ChatSettings) -> String {
        let mut state = State::load(saved);
        let input = state.configure(new);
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
        let (told, input) = match (content, answer) {
            (RequestContent::Permission(permission), Answer::Permission(answer))
                if is_yes(permission, &answer.option_id) =>
            {
                (ALLOWED, respond(key, json!({ "value": YES })))
            }
            (RequestContent::Permission(permission), Answer::Permission(answer)) => {
                let mut reason = format!("The user said no to this: {}", permission.title);
                if let Some(note) = &answer.note {
                    reason.push_str(&format!("\nThe reason: {note}"));
                }
                reason.push_str(
                    "\nDo not try to do the same in another way. Go on with the rest without it, \
                     or say what you need.",
                );
                (ANSWERED, respond(key, json!({ "value": reason })))
            }
            (RequestContent::Questions(_), Answer::Questions(answer)) => {
                let given = answer.answers.first();
                let option = given.and_then(|given| given.option_ids.first());
                let text = given.and_then(|given| given.text.as_ref());
                let input = match (State::load(state).is_yes_or_no(key), option.or(text)) {
                    (_, None) => cancel(key),
                    (true, Some(answer)) => respond(key, json!({ "confirmed": answer == YES })),
                    (false, Some(answer)) => respond(key, json!({ "value": answer })),
                };
                (ANSWERED, input)
            }
            (RequestContent::Plan(_), Answer::Plan(answer)) => {
                let told = if answer.approved { APPROVED } else { ANSWERED };
                (told, say(GO_ON, &reply(answer), &[]))
            }
            _ => (ANSWERED, cancel(key)),
        };
        mark(&format!("{told}{key}")) + &input
    }

    fn interrupt(&self, state: &Value) -> String {
        // Pi would otherwise go on with the messages that it has not read.
        let clear = command(INTERRUPTED, "clear_queue", json!({}));
        let abort = command("abort", "abort", json!({}));
        let open: String = State::load(state).requests().map(cancel).collect();
        clear + &abort + &open
    }

    /// Pi may still be opening the conversation, so this waits for that.
    fn recover(&self, _state: &Value, text: &str, _settings: &ChatSettings) -> Option<String> {
        Some(mark(&format!("{RECOVERY}{text}")))
    }

    fn ask_options(&self) -> Option<AskOptions> {
        Some(AskOptions {
            launch: self.launch(&Start::default()),
            input: Heard::questions(),
        })
    }

    fn read_options(&self, heard: &mut Value, line: &str) -> Option<AgentOptions> {
        Heard::read(heard, &serde_json::from_str(line).ok()?)
    }
}
