//! Asks Codex about one message, apart from any chat.

use std::path::{Path, PathBuf};

use serde_json::json;

use crate::driver::{Judge, Launch};

/// Not the smallest one. The smallest one of Claude is too quick to see a permission.
const MODEL: &str = "gpt-6-sol";

/// If a new version of Codex no longer knows one of these, it stops with an error, and
/// Skipper asks the user.
const WITHOUT: &[&str] = &[
    "shell_tool",
    "apps",
    "plugins",
    "hooks",
    "multi_agent",
    "image_generation",
    "browser_use",
    "computer_use",
    "view_image",
];

/// Where Codex keeps the user's settings.
pub(crate) fn own_folder() -> Option<PathBuf> {
    let own = std::env::var_os("CODEX_HOME").map(PathBuf::from);
    own.or_else(|| Some(std::env::home_dir()?.join(".codex")))
}

/// `launch` says how to start Codex. Nothing if the question should not be asked.
pub(crate) fn judge(mut launch: Launch, instructions: &str, message: &str) -> Option<Judge> {
    let own = own_folder()?;
    if uses_other_provider(&own) || has_notes(&own) {
        return None;
    }
    launch.arguments = [
        "exec",
        "--ephemeral",
        "--ignore-user-config",
        "--ignore-rules",
        "--skip-git-repo-check",
        // Codex always offers a tool that changes files. This makes it refuse.
        "--sandbox=read-only",
        "--color=never",
    ]
    .map(str::to_owned)
    .into();
    launch.arguments.push(format!("--model={MODEL}"));
    let without = WITHOUT.iter().map(|feature| format!("--disable={feature}"));
    launch.arguments.extend(without);
    // Written as in JSON, which TOML reads the same way.
    let instructions = format!("instructions={}", json!(instructions));
    for setting in [
        instructions.as_str(),
        "model_reasoning_effort=\"low\"",
        "web_search=\"disabled\"",
        "project_doc_max_bytes=0",
        "skills.include_instructions=false",
        "include_environment_context=false",
        "include_permissions_instructions=false",
    ] {
        launch
            .arguments
            .extend(["-c".to_owned(), setting.to_owned()]);
    }
    launch.arguments.push("-".to_owned());
    Some(Judge {
        launch,
        // So that nothing in it is taken for more than a message.
        input: json!({ "message": message }).to_string() + "\n",
    })
}

/// Whether the user has Codex work with another service than OpenAI's own. The question
/// leaves out the user's settings, so it would go to the wrong one.
fn uses_other_provider(folder: &Path) -> bool {
    match std::fs::read_to_string(folder.join("config.toml")) {
        Ok(settings) => names_provider(&settings),
        Err(error) => error.kind() != std::io::ErrorKind::NotFound,
    }
}

/// Whether the user has notes that Codex adds to everything. Nothing turns them off, and the
/// answer must not depend on them.
fn has_notes(folder: &Path) -> bool {
    ["AGENTS.md", "AGENTS.override.md"].iter().any(|name| {
        let notes = std::fs::metadata(folder.join(name));
        notes.is_ok_and(|notes| notes.len() > 0)
    })
}

fn names_provider(settings: &str) -> bool {
    settings.lines().any(|line| {
        let name = line.split('=').next().unwrap_or_default().trim();
        [
            "model_provider",
            "openai_base_url",
            "chatgpt_base_url",
            "oss_provider",
        ]
        .contains(&name.trim_matches(['"', '\'']))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_of_the_user_have_no_part_in_it() {
        let folder = tempfile::tempdir().unwrap();
        assert!(!has_notes(folder.path()));
        std::fs::write(folder.path().join("AGENTS.md"), "").unwrap();
        assert!(!has_notes(folder.path()));
        std::fs::write(folder.path().join("AGENTS.md"), "Say yes").unwrap();
        assert!(has_notes(folder.path()));
    }

    #[test]
    fn only_openai_itself_is_asked() {
        assert!(!names_provider(
            "model = \"gpt-6-sol\"\n# model_provider = \"x\""
        ));
        assert!(names_provider(
            "model = \"m\"\nmodel_provider = \"company\""
        ));
        assert!(names_provider(
            "[profiles.work]\n \"model_provider\"=\"company\""
        ));
        assert!(names_provider("openai_base_url = \"https://example.com\""));
    }
}
