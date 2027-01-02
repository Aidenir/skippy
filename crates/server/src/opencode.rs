//! What sets OpenCode apart from other agents that speak the Agent Client Protocol. It runs
//! the `opencode` that the user installed and signed in to, unchanged, as `opencode acp`, and
//! never sees or handles that login.

use std::collections::BTreeMap;
use std::path::PathBuf;

use anyhow::Result;
use semver::Version;
use serde_json::{Value, json};
use skipper_protocol::WorkStatus;

use crate::acp_driver::{AcpAgent, AcpDriver, Action, SubagentChange, SubagentNews};
use crate::claude_tools::short_path;
use crate::driver::{Launch, Start};
use crate::programs::{find_program, path_with, version_output};

/// The version this was written for and is tested with.
pub const TESTED_VERSION: &str = "2.7.0";

/// The oldest version that was tried and passes all tests in `tests/opencode.rs`. Older ones
/// ignore settings without a word: 2.0.30 pushes without asking if the user's own settings allow
/// it, and can send a chat to a free online model that nobody picked.
const OLDEST_VERSION: Version = Version::new(2, 6, 7);

const SUBAGENT: &str = "opencode/child-session";

#[derive(Clone)]
pub struct OpenCode {
    /// Where `opencode` is, if it should not be searched for.
    pub program: Option<PathBuf>,
}

pub fn driver(program: Option<PathBuf>) -> AcpDriver<OpenCode> {
    AcpDriver(OpenCode { program })
}

/// Goes before the user's and the project's own settings, and only for this process.
fn settings(start: &Start) -> Value {
    let policy = |action: &str| json!({ "action": action, "resource": "*", "effect": "deny" });
    let mut settings = json!({
        // OpenCode has to ask Skipper before everything it does, which says yes to nearly all.
        "permissions": [{ "action": "*", "resource": "*", "effect": "ask" }],
        "policies": [
            // The user's own rules would otherwise let things through.
            policy("experimental.tool.auto"),
            // The same for what they once allowed for good.
            policy("experimental.permission.save"),
        ],
        // Skipper looks after what runs by itself.
        "automations": false,
        "update": "disable",
    });
    if let Some(project) = &start.project {
        // Beside the user's own.
        settings["instructions"] = json!([project.instructions_file()]);
    }
    settings
}

/// Whether OpenCode itself offers it. Some of those are free, and need no login.
fn is_own_model(model: &str) -> bool {
    model.starts_with("opencode/")
}

impl OpenCode {
    fn program(&self) -> PathBuf {
        find_program("opencode", self.program.as_deref())
    }

    /// The version of the installed OpenCode.
    pub async fn version(&self) -> Result<String> {
        let output = version_output(&self.program()).await?;
        let version = output.split_whitespace().last();
        let version = version.ok_or_else(|| anyhow::anyhow!("it did not give its version"))?;
        Ok(version.trim_start_matches('v').to_owned())
    }
}

impl AcpAgent for OpenCode {
    fn id(&self) -> &'static str {
        "opencode"
    }

    fn name(&self) -> &'static str {
        "OpenCode"
    }

    fn launch(&self, start: &Start) -> Launch {
        let program = self.program();
        let mut environment = BTreeMap::from([
            ("PATH".to_owned(), path_with(&program)),
            (
                "OPENCODE_CONFIG_CONTENT".to_owned(),
                settings(start).to_string(),
            ),
        ]);
        // Until OpenCode knows the user's own models, it uses one of its free online ones. What
        // the user says may only go there if they picked that. A list of all models has them.
        let is_picked = start.settings.model.as_deref().is_some_and(is_own_model);
        if start.project.is_some() && !is_picked {
            environment.insert("OPENCODE_DISABLE_FREE_MODELS".to_owned(), "1".to_owned());
        }
        Launch {
            environment,
            program: program.to_string_lossy().into_owned(),
            arguments: vec!["acp".to_owned()],
            // With a key, a model could be billed per use instead of on the user's plan.
            without: ["ANTHROPIC_API_KEY", "OPENAI_API_KEY"]
                .map(str::to_owned)
                .into(),
            folder: start.folder.clone(),
        }
    }

    fn objection(&self, version: &str) -> Option<String> {
        let known: Option<Version> = version.parse().ok();
        let upgrade = match &known {
            Some(version) if *version >= OLDEST_VERSION => return None,
            Some(version) if version.major >= 2 => "opencode upgrade",
            _ => "opencode upgrade --major",
        };
        let version = known.map_or_else(|| "an unknown version".to_owned(), |it| it.to_string());
        Some(format!(
            "Skipper needs OpenCode {OLDEST_VERSION} or later, and this is {version}. In an older \
             one Skipper cannot make sure that it asks you first, or that it only uses models you \
             chose. Run `{upgrade}` in a terminal, and then send your message again."
        ))
    }

    fn needs_restart_for(&self, model: &str, started_with: Option<&str>) -> bool {
        is_own_model(model) && !started_with.is_some_and(is_own_model)
    }

    fn has_no_models_yet(&self, error: &Value) -> bool {
        error["data"]["errorName"] == "CatalogNotReady"
    }

    fn advice(&self, error: &Value) -> Option<&'static str> {
        match error["data"]["errorName"].as_str()? {
            "CatalogNotReady" => Some(
                "To use a service of your own, run `opencode auth login` in a terminal. Or pick \
                 one of OpenCode's free online models for this chat. Then send your message \
                 again.",
            ),
            "provider.no-route" => {
                Some("Pick a model for this chat, and then send your message again.")
            }
            _ => None,
        }
    }

    fn sign_in(&self) -> &'static str {
        "run `opencode auth login` in a terminal"
    }

    fn action(&self, tool: &str, input: &Value, folder: &str) -> Action {
        let text = |name: &str| input[name].as_str().unwrap_or_default();
        let path = |name: &str| short_path(text(name), folder);
        Action::Other(match tool {
            "shell" => {
                let places = [text("workdir"), text("cwd")];
                let place = places.into_iter().find(|place| !place.is_empty());
                return Action::Run {
                    command: text("command").to_owned(),
                    folder: place.unwrap_or(folder).to_owned(),
                };
            }
            "execute" => return Action::Script(text("code").to_owned()),
            "subagent" => return Action::Subagent,
            "question" => return Action::Question,
            "read" => format!("Read {}", path("path")),
            "edit" => format!("Edit {}", path("path")),
            "write" => format!("Write {}", path("path")),
            "patch" => "Change files".to_owned(),
            "glob" => format!("Find files like {}", text("pattern")),
            "grep" => format!("Search for {}", text("pattern")),
            "webfetch" => format!("Open {}", text("url")),
            "websearch" => format!("Search the web for {}", text("query")),
            "skill" => {
                let names = [text("id"), text("name")];
                let name = names.into_iter().find(|name| !name.is_empty());
                format!("Use the skill {}", name.unwrap_or_default())
            }
            _ => return Action::Unknown,
        })
    }

    fn subagent_news<'a>(&self, method: &str, params: &'a Value) -> Option<SubagentNews<'a>> {
        if method != "opencode/session/child_update" {
            return None;
        }
        let what = match params["type"].as_str()? {
            "status" => SubagentChange::Status(match params["status"].as_str()? {
                "completed" => WorkStatus::Succeeded,
                "failed" => WorkStatus::Failed,
                "interrupted" => WorkStatus::Stopped,
                _ => WorkStatus::Running,
            }),
            "update" => SubagentChange::Update(&params["update"]),
            _ => return None,
        };
        let title = params["title"].as_str().unwrap_or("Subagent");
        Some(SubagentNews {
            id: params["childSessionId"].as_str()?.to_owned(),
            starter: params["parentSessionId"].as_str()?.to_owned(),
            title: title.to_owned(),
            what,
        })
    }

    fn asking_subagent(&self, tool_call: &Value) -> Option<String> {
        let id = &tool_call["_meta"][SUBAGENT]["id"];
        id.as_str().map(str::to_owned)
    }
}
