//! What the user's own Codex settings let through without asking Skipper. Skipper cannot
//! change that, so it says so.

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::asks_first::{Verdict, check_command, check_tool};

/// A rule for any of these beginnings also covers something that waits for the user.
const WAITING: &[&[&str]] = &[
    &["gh", "pr", "merge"],
    &["gh", "api"],
    &["git", "push"],
    &["curl"],
    &["sh", "-c"],
    &["bash", "-c"],
    &["bash", "-lc"],
    &["zsh", "-c"],
    &["zsh", "-lc"],
];

/// The rules that let such a command through, with their files. "Always allow" in Codex saves
/// them.
pub fn rules(folder: &Path) -> Vec<String> {
    let own = std::env::var_os("CODEX_HOME").map(PathBuf::from);
    let own = own.or_else(|| Some(std::env::home_dir()?.join(".codex")));
    let mut found = Vec::new();
    for place in own.into_iter().chain([folder.join(".codex")]) {
        let files = std::fs::read_dir(place.join("rules"));
        let files = files.into_iter().flatten().flatten();
        let mut files: Vec<PathBuf> = files.map(|file| file.path()).collect();
        files.sort();
        for file in files {
            if file.extension().is_none_or(|kind| kind != "rules") {
                continue;
            }
            let text = std::fs::read_to_string(&file).unwrap_or_default();
            for pattern in allowed(&text) {
                if lets_through(&pattern, folder) {
                    found.push(format!("{} (in {})", shown(&pattern), file.display()));
                }
            }
        }
    }
    found
}

/// The tools of connected servers that Codex uses without asking, from its own settings.
pub fn tools(settings: &Value, folder: &Path) -> Vec<String> {
    let mut found = Vec::new();
    let servers = settings["mcp_servers"].as_object();
    for (name, server) in servers.into_iter().flatten() {
        // The settings do not say which tools the server has.
        let is_github = server.to_string().to_lowercase().contains("github")
            || name.to_lowercase().contains("github");
        if is_github && server["default_tools_approval_mode"] == "approve" {
            found.push(format!("all tools of {name} (in Codex's config.toml)"));
        }
        for (tool, settings) in server["tools"].as_object().into_iter().flatten() {
            let waits = check_tool(tool, &Value::Null, folder) != Verdict::Go;
            if waits && settings["approval_mode"] == "approve" {
                found.push(format!("{tool} of {name} (in Codex's config.toml)"));
            }
        }
    }
    found
}

/// A word of a pattern, with its alternatives.
type Pattern = Vec<Vec<String>>;

fn shown(pattern: &Pattern) -> String {
    let words: Vec<String> = pattern.iter().map(|word| word.join("|")).collect();
    format!("`{}`", words.join(" "))
}

fn lets_through(pattern: &Pattern, folder: &Path) -> bool {
    let is_part = |waiting: &&[&str]| {
        let mut both = pattern.iter().zip(waiting.iter());
        pattern.len() <= waiting.len()
            && both.all(|(word, waiting)| word.iter().any(|word| word == waiting))
    };
    if WAITING.iter().any(is_part) {
        return true;
    }
    // A longer one covers a part of them, which may be harmless.
    let mut commands = vec![String::new()];
    for word in pattern.iter().filter(|word| !word.is_empty()) {
        let longer = |command: &String| {
            let quoted = |word: &String| format!("{command} '{}'", word.replace('\'', "'\\''"));
            word.iter().map(quoted).collect::<Vec<_>>()
        };
        commands = commands.iter().flat_map(longer).take(100).collect();
    }
    commands
        .iter()
        .any(|command| matches!(check_command(command, folder), Verdict::Ask(_)))
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Text(String),
    Name(String),
    Sign(char),
}

/// The patterns that the rules in this file allow. Codex's rules are calls such as
/// `prefix_rule(pattern=["gh", ["pr", "issue"]], decision="allow")`.
fn allowed(rules: &str) -> Vec<Pattern> {
    let tokens = tokens(rules);
    let is_rule = |token: &Token| *token == Token::Name("prefix_rule".into());
    let mut found = Vec::new();
    for rule in tokens.split(is_rule).skip(1) {
        let value = |name: &str| {
            let name = [Token::Name(name.into()), Token::Sign('=')];
            let at = rule.windows(2).position(|pair| pair == name)?;
            rule.get(at + 2..)
        };
        // Without a decision, a rule allows.
        if value("decision")
            .is_some_and(|value| value.first() != Some(&Token::Text("allow".into())))
        {
            continue;
        }
        let mut pattern = Pattern::new();
        let mut depth = 0;
        for token in value("pattern").unwrap_or_default() {
            match token {
                Token::Sign('[') => {
                    depth += 1;
                    if depth == 2 {
                        pattern.push(Vec::new());
                    }
                }
                Token::Sign(']') => depth -= 1,
                Token::Text(text) if depth == 1 => pattern.push(vec![text.clone()]),
                Token::Text(text) => pattern.last_mut().into_iter().for_each(|word| {
                    word.push(text.clone());
                }),
                _ => {}
            }
            if depth == 0 {
                break;
            }
        }
        if !pattern.is_empty() {
            found.push(pattern);
        }
    }
    found
}

fn tokens(text: &str) -> Vec<Token> {
    let mut found = Vec::new();
    let mut rest = text.chars().peekable();
    while let Some(next) = rest.next() {
        match next {
            '#' => while rest.next_if(|next| *next != '\n').is_some() {},
            '"' | '\'' => {
                let mut text = String::new();
                while let Some(inside) = rest.next().filter(|inside| *inside != next) {
                    text.extend(if inside == '\\' {
                        rest.next()
                    } else {
                        Some(inside)
                    });
                }
                found.push(Token::Text(text));
            }
            _ if next.is_alphanumeric() || next == '_' => {
                let mut name = String::from(next);
                while let Some(more) = rest.next_if(|next| next.is_alphanumeric() || *next == '_') {
                    name.push(more);
                }
                found.push(Token::Name(name));
            }
            _ if next.is_whitespace() => {}
            _ => found.push(Token::Sign(next)),
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use serde_json::json;

    use super::{allowed, lets_through, shown, tools};

    #[test]
    fn rules_that_let_something_through_are_found() {
        let rules = r#"
            # prefix_rule(pattern=["curl"], decision="allow")
            prefix_rule(pattern=["gh", "pr", "merge"], decision="allow")
            prefix_rule(
                pattern = ["gh", ["pr", "issue"]],
                justification = "I said so",
            )
            prefix_rule(pattern=["git", "push", "origin", "main"], decision="allow")
            prefix_rule(pattern=["bash", "-lc", "gh pr merge 7"], decision="allow")
            prefix_rule(pattern=["git", "push", "origin", "mine"], decision="allow")
            prefix_rule(pattern=["gh", "pr", "view"], decision="allow")
            prefix_rule(pattern=["cargo", "test"], decision="allow")
            prefix_rule(pattern=["git", "push"], decision="prompt")
            prefix_rule(pattern=["gh"], decision="forbidden")
        "#;
        let folder = tempfile::tempdir().unwrap();
        for arguments in [
            vec!["init", "-q"],
            vec!["remote", "add", "origin", "https://github.com/a/b.git"],
        ] {
            let mut git = std::process::Command::new("git");
            let status = git.arg("-C").arg(folder.path()).args(arguments).status();
            assert!(status.unwrap().success());
        }
        let found: Vec<String> = allowed(rules)
            .iter()
            .filter(|pattern| lets_through(pattern, folder.path()))
            .map(shown)
            .collect();
        let expected = [
            "`gh pr merge`",
            "`gh pr|issue`",
            "`git push origin main`",
            "`bash -lc gh pr merge 7`",
        ];
        assert_eq!(found, expected);
        assert!(allowed("prefix_rule(pattern=[\"gh").len() < 2);
    }

    #[test]
    fn tools_that_never_ask_are_found() {
        let settings = json!({ "mcp_servers": {
            "github": { "command": "x", "default_tools_approval_mode": "approve" },
            "notes": { "command": "x", "default_tools_approval_mode": "approve" },
            "code": { "url": "https://example.com", "tools": {
                "merge_pull_request": { "approval_mode": "approve" },
                "add_comment": { "approval_mode": "approve" },
                "update_ruleset": { "approval_mode": "prompt" },
            }},
        }});
        let expected = [
            "merge_pull_request of code (in Codex's config.toml)",
            "all tools of github (in Codex's config.toml)",
        ];
        assert_eq!(tools(&settings, Path::new("/work")), expected);
        assert!(tools(&json!(null), Path::new("/work")).is_empty());
    }
}
