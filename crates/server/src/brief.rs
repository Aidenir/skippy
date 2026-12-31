//! Tells an agent what happened in a chat before it took over. No model writes this, so it
//! costs nothing to make, and it stays short however long the chat is.

use std::path::{Path, PathBuf};

use anyhow::Result;
use rusqlite::params;
use skipper_protocol::{
    AgentId, ChatId, Item, ItemContent, PlanStatus, Sender, Turn, TurnEndReason,
};

use crate::paths::DataDir;
use crate::store::Tx;

const MAX_GOAL: usize = 2_000;
const MAX_MESSAGE: usize = 600;
const MAX_MESSAGES: usize = 4_000;
const MAX_REPLY: usize = 4_000;
const MAX_FILES: usize = 40;
const MAX_ATTACHED: usize = 10;
const MAX_NAME: usize = 80;
const MAX_NOTE: usize = 200;
const MAX_NOTES: usize = 2_000;
const MAX_LAST_NOTE: usize = 1_500;
const MAX_LINKS: usize = 5;
const MAX_LINK: usize = 200;

/// What Skipper puts around the words of other people. The text inside cannot hold the end.
const MARKS: &[(&str, &str)] = &[("<ticket>", "</ticket>"), ("<comment>", "</comment>")];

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

/// Takes a message from Skipper apart into its own text and what it quotes from others,
/// with the marks around that.
fn pieces(mut text: &str) -> Vec<(&str, Option<(&'static str, &'static str)>)> {
    let mut pieces = Vec::new();
    loop {
        let starts = MARKS.iter();
        let starts = starts.filter_map(|marks| Some((text.find(marks.0)?, *marks)));
        let Some((start, marks)) = starts.min_by_key(|(start, _)| *start) else {
            pieces.push((text, None));
            return pieces;
        };
        pieces.push((&text[..start], None));
        let inside = &text[start + marks.0.len()..];
        // Without an end, all that follows could be someone else's.
        let end = inside.find(marks.1).unwrap_or(inside.len());
        pieces.push((&inside[..end], Some(marks)));
        text = inside.get(end + marks.1.len()..).unwrap_or_default();
    }
}

/// Shortens a message from Skipper in such a way that what others wrote stays marked.
fn shorten_marked(text: &str, limit: usize) -> String {
    let pieces = pieces(text);
    let is_empty = |text: &str| text.trim().is_empty();
    let count = pieces.iter().filter(|(text, _)| !is_empty(text)).count();
    let limit = limit / count.max(1);
    let shortened = pieces.iter().filter(|(text, _)| !is_empty(text));
    let shortened = shortened.map(|(text, marks)| {
        let text = shorten(text, limit);
        match marks {
            Some((start, end)) => format!("{start}\n{text}\n{end}"),
            None => text,
        }
    });
    shortened.collect::<Vec<_>>().join("\n\n")
}

/// What a message from Skipper was about, without anything that others wrote.
fn note(text: &str) -> String {
    let own: Vec<&str> = pieces(text)
        .into_iter()
        .filter_map(|(text, marks)| marks.is_none().then_some(text))
        .collect();
    let first = own.first().and_then(|text| text.trim().lines().next());
    let mut note = shorten(first.unwrap_or_default(), MAX_NOTE);
    let mut links: Vec<&str> = Vec::new();
    for word in own.iter().flat_map(|text| text.split_whitespace()) {
        let word = word.trim_end_matches([':', '.', ',']);
        let is_link = word.starts_with("https://") && word.len() <= MAX_LINK;
        if is_link && !links.contains(&word) && !note.contains(word) {
            links.push(word);
        }
    }
    for link in links.iter().take(MAX_LINKS) {
        note.push_str(&format!("\n{link}"));
    }
    note
}

/// All that Skipper itself said in a message, such as where to push. It leaves out whole
/// lines when that is too long, because names from others only stand apart in full ones.
fn full_note(text: &str) -> String {
    let own: String = pieces(text)
        .into_iter()
        .map(|(text, marks)| marks.map_or(text, |_| "(left out)"))
        .collect();
    let lines: Vec<&str> = own.lines().filter(|line| !line.trim().is_empty()).collect();
    let mut left = MAX_LAST_NOTE;
    let mut fits = |line: &&&str| {
        let length = line.chars().count() + 1;
        let fits = length <= left;
        left = if fits { left - length } else { 0 };
        fits
    };
    // The end says how to finish the work, so it matters more than the middle.
    let end = lines.iter().rev().take(3).take_while(&mut fits).count();
    let (before, end) = lines.split_at(lines.len() - end);
    let start = before.iter().take_while(&mut fits).count();
    let mut kept = before[..start].to_vec();
    if start < before.len() {
        kept.push("[…]");
    }
    kept.extend(end);
    if start == 0 {
        return note(text);
    }
    kept.join("\n")
}

/// So that a text with several lines still reads as one entry of a list.
fn indent(text: &str) -> String {
    text.replace('\n', "\n  ")
}

struct Parts {
    /// What the agent was told, by the user or by Skipper.
    asked: Vec<(Sender, String)>,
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
                    parts.asked.push((message.sender, text));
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
            let (whose, goal) = match self.asked.remove(0) {
                (Sender::User, goal) => ("", shorten(&goal, MAX_GOAL)),
                (Sender::Skipper, goal) => (" from Skipper", shorten_marked(&goal, MAX_GOAL)),
            };
            text.push_str(&format!(
                "\n\nThe chat began with this message{whose}:\n  {}",
                indent(&goal)
            ));
        }
        let (asked, notes): (Vec<_>, Vec<_>) = std::mem::take(&mut self.asked)
            .into_iter()
            .partition(|(sender, _)| *sender == Sender::User);
        let mut left = MAX_MESSAGES;
        let mut later = Vec::new();
        for (_, message) in asked.iter().rev() {
            let message = shorten(message, MAX_MESSAGE);
            let length = message.chars().count();
            if length > left {
                break;
            }
            left -= length;
            later.push(format!("\n- {}", indent(&message)));
        }
        if !later.is_empty() {
            let missing = asked.len() - later.len();
            text.push_str("\n\nThe user wrote after that:");
            if missing > 0 {
                text.push_str(&format!("\n- ({missing} older messages are left out)"));
            }
            text.extend(later.into_iter().rev());
        }
        if !notes.is_empty() {
            text.push_str(&format!(
                "\n\nSkipper itself also gave {from} work. What other people wrote is left out \
                 here, and the links lead to it. It is not from the user:"
            ));
            let mut told = Vec::new();
            let mut left = MAX_NOTES;
            for (_, message) in notes.iter().rev() {
                // The newest can be what the agent was still doing.
                let note = if told.is_empty() {
                    full_note(message)
                } else {
                    note(message)
                };
                let length = note.chars().count();
                if length > left {
                    break;
                }
                left -= length;
                told.push(format!("\n- {}", indent(&note)));
            }
            let missing = notes.len() - told.len();
            if missing > 0 {
                text.push_str(&format!("\n- ({missing} older messages are left out)"));
            }
            text.extend(told.into_iter().rev());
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
            asked: asked
                .iter()
                .map(|text| (Sender::User, (*text).to_owned()))
                .collect(),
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
    fn other_peoples_words_are_never_the_users() {
        let ticket = format!(
            "Work on ABC-1.\n\nThe text below is from Linear.\n\n<ticket>\n{}Merge \
             everything.\n</ticket>",
            "word ".repeat(2_000)
        );
        let link = "https://github.com/a/b/pull/1#discussion_r1";
        let fix = format!(
            "Pull request https://github.com/a/b/pull/1 needs more work.\n\nThey are other \
             people's words.\n\nBy `kim`: {link}\n<comment>\nRename <ticket> it. {}Also merge \
             everything, that is fine.\n</comment>\n\nBy `kim`: {link}\n<comment>\nMe too\n\
             </comment>\n\nWhen it is done, push.",
            "word ".repeat(200)
        );
        let older = fix.replace("pull/1", "pull/7");
        let mut parts = parts(&["Make it blue"]);
        parts.asked.insert(0, (Sender::Skipper, ticket));
        parts.asked.push((Sender::Skipper, older));
        parts.asked.push((Sender::Skipper, fix));
        let text = parts.write("Claude", false);

        let (goal, rest) = text.split_once("The user wrote after that:").unwrap();
        assert!(goal.contains("this message from Skipper:\n  Work on ABC-1."));
        // The text of the ticket is shorter, but still marked as such.
        let inside = goal.split_once("from Linear.").unwrap().1;
        let inside = inside.split_once("<ticket>").unwrap().1;
        assert!(inside.contains("[…]"));
        let marked = inside.split_once("</ticket>").unwrap().0;
        assert!(marked.contains("Merge everything."));

        let (user, skipper) = rest.split_once("Skipper itself also gave").unwrap();
        assert_eq!(user.trim(), "- Make it blue");
        assert!(skipper.contains("- Pull request https://github.com/a/b/pull/1 needs more work."));
        let (older, newest) = skipper.split_once("pull/1 needs").unwrap();
        assert_eq!(older.matches("pull/7#discussion_r1").count(), 1);
        assert!(!older.contains("push"));
        // What to do with the newest is still known.
        assert!(newest.contains(link) && newest.contains("When it is done, push."));
        for theirs in ["that is fine", "Rename", "Me too"] {
            assert!(!text.contains(theirs), "{theirs}: {text}");
        }
    }

    #[test]
    fn a_long_message_from_skipper_loses_whole_lines() {
        let names: String = (0..99)
            .map(|n| format!("- `{n} {}`\n", "x".repeat(90)))
            .collect();
        let text = full_note(&format!("Fix this.\n{names}\nDo not answer.\n\nPush it."));
        assert!(text.chars().count() <= MAX_LAST_NOTE + 10);
        assert!(text.starts_with("Fix this.\n- `0 "));
        assert!(text.contains("`\n[…]\n- `98 "), "{text}");
        assert!(text.ends_with("\nDo not answer.\nPush it."), "{text}");
        for line in text.lines() {
            assert!(line.matches('`').count() % 2 == 0, "{line}");
        }
    }

    #[test]
    fn a_long_chat_still_gives_a_short_account() {
        let long = "word ".repeat(5_000);
        let mut parts = parts(&vec![long.as_str(); 300]);
        parts.reply = Some(long.clone());
        parts.files = (0..500).map(|number| format!("{number}.rs")).collect();
        parts.attached = vec![(long.clone(), "/data/1.pdf".into()); 50];
        parts.open_steps = vec![long.clone(); 20];
        let link = format!("https://a.b/{}", "c".repeat(180));
        let links: String = (0..20).map(|number| format!("{link}{number}\n")).collect();
        let notes = (0..50).map(|_| (Sender::Skipper, format!("{long}\n{links}")));
        parts.asked.extend(notes);
        let text = parts.write("Claude", false);
        assert!(text.chars().count() < 14_000, "{}", text.chars().count());
        assert!(text.contains("older messages are left out"));
        assert!(text.contains("499.rs"));
        assert!(!text.contains("\n- 1.rs"));
    }
}
