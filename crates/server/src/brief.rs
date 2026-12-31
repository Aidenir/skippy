//! Tells an agent what happened in a chat before it took over. No model writes this, so it
//! costs nothing to make, and it stays short however long the chat is.

use std::path::{Path, PathBuf};

use anyhow::Result;
use rusqlite::params;
use skipper_protocol::{AgentId, ChatId, Item, ItemContent, PlanStatus, Turn, TurnEndReason};

use crate::paths::DataDir;
use crate::store::Tx;

const MAX_GOAL: usize = 2_000;
const MAX_MESSAGE: usize = 600;
const MAX_MESSAGES: usize = 4_000;
const MAX_REPLY: usize = 4_000;
const MAX_FILES: usize = 40;
const MAX_ATTACHED: usize = 10;
const MAX_NAME: usize = 80;

/// What the user calls an agent.
fn name(agent: &AgentId) -> String {
    let mut letters = agent.0.chars();
    let first = letters.next().map(|letter| letter.to_ascii_uppercase());
    first.into_iter().chain(letters).collect()
}

/// Leaves out the middle of a long text.
pub(crate) fn shorten(text: &str, limit: usize) -> String {
    let text = text.trim();
    let length = text.chars().count();
    if length <= limit {
        return text.to_owned();
    }
    let start: String = text.chars().take(limit / 2).collect();
    let end: String = text.chars().skip(length - limit / 2).collect();
    format!("{start} […] {end}")
}

/// So that a text with several lines still reads as one entry of a list.
fn indent(text: &str) -> String {
    text.replace('\n', "\n  ")
}

struct Parts {
    asked: Vec<String>,
    reply: Option<String>,
    /// What the user sent, with the places where it can be read.
    attached: Vec<(String, PathBuf)>,
    files: Vec<String>,
    open_steps: Vec<String>,
    was_cut_off: bool,
}

impl Parts {
    fn new(items: Vec<Item>, folder: &str, dir: &DataDir, was_cut_off: bool) -> Self {
        let mut parts = Self {
            asked: Vec::new(),
            reply: None,
            attached: Vec::new(),
            files: Vec::new(),
            open_steps: Vec::new(),
            was_cut_off,
        };
        for item in items {
            match item.content {
                ItemContent::UserMessage(message) => {
                    let mut text = message.text;
                    let files = message.attachments.iter();
                    let files = files.map(|file| (file.name.clone(), dir.attachment(file)));
                    parts.attached.extend(files);
                    if text.trim().is_empty() {
                        text = "(only files)".into();
                    }
                    parts.asked.push(text);
                }
                ItemContent::AgentMessage(text) => parts.reply = Some(text.text),
                ItemContent::Plan(plan) => {
                    let open = plan.entries.into_iter();
                    let open = open.filter(|step| step.status != PlanStatus::Completed);
                    parts.open_steps = open.map(|step| step.text).collect();
                }
                ItemContent::ToolCall(call) => {
                    for place in call.locations {
                        let path = Path::new(&place.path);
                        let path = path.strip_prefix(folder).unwrap_or(path);
                        let path = path.to_string_lossy().into_owned();
                        parts.files.retain(|known| *known != path);
                        parts.files.push(path);
                    }
                }
                _ => {}
            }
        }
        parts
    }

    fn write(mut self, from: &str, is_back: bool) -> String {
        let mut text = if is_back {
            format!(
                "(From Skipper: you worked in this chat before. Then {from} took over, and now \
                 you continue. This is what you missed."
            )
        } else {
            format!(
                "(From Skipper: until now, {from} worked in this chat, and now you continue. \
                 This is a short account of it."
            )
        };
        text.push_str(
            " The files are as they were left, and commands that ran in the background have \
             stopped. Look things up in the files where you need more.",
        );
        if !is_back && !self.asked.is_empty() {
            let goal = shorten(&self.asked.remove(0), MAX_GOAL);
            text.push_str(&format!(
                "\n\nThe chat began with this message:\n  {}",
                indent(&goal)
            ));
        }
        let mut left = MAX_MESSAGES;
        let mut later = Vec::new();
        for message in self.asked.iter().rev() {
            let message = shorten(message, MAX_MESSAGE);
            let length = message.chars().count();
            if length > left {
                break;
            }
            left -= length;
            later.push(format!("\n- {}", indent(&message)));
        }
        if !later.is_empty() {
            let missing = self.asked.len() - later.len();
            text.push_str("\n\nThe user wrote after that:");
            if missing > 0 {
                text.push_str(&format!("\n- ({missing} older messages are left out)"));
            }
            text.extend(later.into_iter().rev());
        }
        if !self.attached.is_empty() {
            text.push_str("\n\nThe user attached these files:");
            let more = self.attached.len().saturating_sub(MAX_ATTACHED);
            for (name, path) in &self.attached[more..] {
                let name = shorten(name, MAX_NAME);
                text.push_str(&format!("\n- {name}: {}", path.display()));
            }
            if more > 0 {
                text.push_str(&format!("\n- and {more} others before them"));
            }
        }
        if !self.files.is_empty() {
            let more = self.files.len().saturating_sub(MAX_FILES);
            let files = self.files[more..].join("\n- ");
            text.push_str(&format!("\n\n{from} changed these files:\n- {files}"));
            if more > 0 {
                text.push_str(&format!("\n- and {more} others before them"));
            }
        }
        if !self.open_steps.is_empty() {
            let steps = shorten(&self.open_steps.join("\n- "), MAX_MESSAGE);
            text.push_str(&format!(
                "\n\nThese steps of its plan were open:\n- {steps}"
            ));
        }
        if let Some(reply) = self.reply {
            let reply = indent(&shorten(&reply, MAX_REPLY));
            text.push_str(&format!("\n\nThe last thing {from} wrote:\n  {reply}"));
        }
        if self.was_cut_off {
            text.push_str(&format!("\n\n{from} was stopped before it was done."));
        }
        text.push(')');
        text
    }
}

impl Tx<'_> {
    /// What happened after the item at `known`. Nothing if there is nothing to tell.
    pub(crate) fn brief(
        &self,
        chat: &ChatId,
        folder: &str,
        dir: &DataDir,
        from: &AgentId,
        known: u64,
    ) -> Result<Option<String>> {
        // Tool calls can hold long outputs, so only those that changed files are read.
        let items: Vec<Item> = self.many(
            "SELECT value FROM items
             WHERE chat_id = ?1 AND position > ?2 AND NOT waiting
                 AND value ->> 'parentId' IS NULL
                 AND (value ->> '$.content.type' IN ('userMessage', 'agentMessage', 'plan')
                     OR (value ->> '$.content.type' = 'toolCall'
                         AND value ->> '$.content.data.kind' = 'edit'
                         AND value ->> '$.content.data.status' = 'succeeded'))
             ORDER BY position",
            params![chat.0, known as i64],
        )?;
        if items.is_empty() {
            return Ok(None);
        }
        let last: Option<Turn> = self.one(
            "SELECT value FROM turns WHERE chat_id = ?1
             ORDER BY value ->> 'startedAt' DESC, id DESC LIMIT 1",
            [&chat.0],
        )?;
        let end = last.and_then(|turn| turn.end);
        let was_cut_off = end.is_some_and(|end| end.reason != TurnEndReason::Finished);
        let parts = Parts::new(items, folder, dir, was_cut_off);
        Ok(Some(parts.write(&name(from), known > 0)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parts(asked: &[&str]) -> Parts {
        Parts {
            asked: asked.iter().map(|text| (*text).to_owned()).collect(),
            reply: Some("I added it.".into()),
            attached: vec![("plan.pdf".into(), "/data/1.pdf".into())],
            files: vec!["src/form.rs".into()],
            open_steps: vec!["Test it".into()],
            was_cut_off: false,
        }
    }

    #[test]
    fn a_new_agent_hears_the_goal_and_what_followed() {
        let text = parts(&["Build a form", "Make it blue"]).write("Claude", false);
        for part in [
            "until now, Claude worked",
            "began with this message:\n  Build a form",
            "after that:\n- Make it blue",
            "attached these files:\n- plan.pdf: /data/1.pdf",
            "changed these files:\n- src/form.rs",
            "were open:\n- Test it",
            "Claude wrote:\n  I added it.",
        ] {
            assert!(text.contains(part), "{part}: {text}");
        }
    }

    #[test]
    fn one_that_comes_back_only_hears_what_it_missed() {
        let text = parts(&["Make it blue"]).write("Codex", true);
        assert!(text.contains("you worked in this chat before"));
        assert!(text.contains("after that:\n- Make it blue"));
        assert!(!text.contains("began with"));
    }

    #[test]
    fn a_long_chat_still_gives_a_short_account() {
        let long = "word ".repeat(5_000);
        let mut parts = parts(&vec![long.as_str(); 300]);
        parts.reply = Some(long.clone());
        parts.files = (0..500).map(|number| format!("{number}.rs")).collect();
        parts.attached = vec![(long.clone(), "/data/1.pdf".into()); 50];
        parts.open_steps = vec![long; 20];
        let text = parts.write("Claude", false);
        assert!(text.chars().count() < 14_000, "{}", text.chars().count());
        assert!(text.contains("older messages are left out"));
        assert!(text.contains("499.rs"));
        assert!(!text.contains("\n- 1.rs"));
    }
}
