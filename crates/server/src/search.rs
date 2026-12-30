//! Finds projects, tasks, chats, tickets and pull requests by title, and messages by text.

use anyhow::Result;
use rusqlite::params;
use skipper_protocol::{
    Chat, ChatId, ItemId, MessageTarget, QueryOutcome, SearchQuery, SearchResult, SearchResults,
    SearchTarget, SearchText,
};

use crate::store::Tx;

const MAX_RESULTS: u32 = 50;
/// SQLite puts these around what matches. Nobody types them.
const START: char = '\u{2}';
const END: char = '\u{3}';

impl Tx<'_> {
    /// Titles come first, because there are few of them and they are more likely meant.
    pub fn search(&self, query: &SearchQuery) -> Result<QueryOutcome> {
        let words = words(&query.text);
        let limit = query.limit.clamp(1, MAX_RESULTS) as usize;
        let mut results = Vec::new();
        if !words.is_empty() {
            let messages = self.search_messages(&words, limit)?;
            results = self.search_titles(&words)?;
            // Many titles leave room for messages.
            results.truncate(limit - messages.len().min(limit / 2));
            results.extend(messages);
            results.truncate(limit);
        }
        Ok(QueryOutcome::SearchResults(SearchResults { results }))
    }

    /// Newest first.
    fn search_titles(&self, words: &[String]) -> Result<Vec<SearchResult>> {
        let mut found = Vec::new();
        let mut look = |title: &str, updated_at, target| {
            if let Some(title) = marked(title, words) {
                found.push(SearchResult {
                    target,
                    title,
                    excerpt: None,
                    updated_at,
                });
            }
        };
        let projects = self.projects()?;
        for project in &projects {
            let target = SearchTarget::Project(project.id.clone());
            look(&project.title, project.updated_at, target);
        }
        for task in self.tasks()? {
            look(&task.title, task.updated_at, SearchTarget::Task(task.id));
        }
        let chats: Vec<Chat> = self.many("SELECT value FROM chats", [])?;
        for chat in chats {
            // A project's own chat has the project's title.
            if !projects.iter().any(|project| project.chat_id == chat.id) {
                look(&chat.title, chat.updated_at, SearchTarget::Chat(chat.id));
            }
        }
        for ticket in self.tickets()? {
            let title = format!("{} {}", ticket.key, ticket.title);
            look(&title, ticket.updated_at, SearchTarget::Ticket(ticket.id));
        }
        for pull in self.pull_requests()? {
            if let Some(details) = &pull.details {
                let title = format!("#{} {}", pull.number, details.title);
                let target = SearchTarget::PullRequest(pull.id);
                look(&title, pull.updated_at, target);
            }
        }
        found.sort_by_key(|result| std::cmp::Reverse(result.updated_at));
        Ok(found)
    }

    fn search_messages(&self, words: &[String], limit: usize) -> Result<Vec<SearchResult>> {
        // Every word has to be there, and may go on.
        let all: Vec<String> = words
            .iter()
            .map(|word| format!("\"{}\"*", word.replace('"', "\"\"")))
            .collect();
        let mut statement = self.sql.prepare_cached(
            "SELECT items.id, items.chat_id, items.position, items.value ->> '$.createdAt',
                    chats.value ->> '$.title',
                    snippet(message_index, 0, ?3, ?4, '…', 24)
             FROM message_index
             JOIN message_texts ON message_texts.id = message_index.rowid
             JOIN items ON items.id = message_texts.item_id
             JOIN chats ON chats.id = items.chat_id
             WHERE message_index MATCH ?1
             ORDER BY rank LIMIT ?2",
        )?;
        let rows = statement.query_map(
            params![
                all.join(" "),
                limit as i64,
                START.to_string(),
                END.to_string()
            ],
            |row| {
                let title: String = row.get(4)?;
                let excerpt: String = row.get(5)?;
                Ok(SearchResult {
                    target: SearchTarget::Message(MessageTarget {
                        item_id: ItemId(row.get(0)?),
                        chat_id: ChatId(row.get(1)?),
                        position: row.get::<_, i64>(2)? as u64,
                    }),
                    title: vec![piece(&title, false)],
                    excerpt: Some(pieces(&excerpt)),
                    updated_at: row.get::<_, i64>(3)? as u64,
                })
            },
        )?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

/// Words without a letter or digit are left out, because nothing would match them.
fn words(text: &str) -> Vec<String> {
    text.split_whitespace()
        .filter(|word| word.chars().any(char::is_alphanumeric))
        .map(str::to_owned)
        .collect()
}

fn piece(text: &str, matches: bool) -> SearchText {
    SearchText {
        text: text.to_owned(),
        matches,
    }
}

/// The title in pieces, or nothing if one of the words is not in it.
fn marked(title: &str, words: &[String]) -> Option<Vec<SearchText>> {
    // One lowercase character for each one of the title, so that places stay the same.
    let lower = |text: &str| -> Vec<char> {
        text.chars()
            .map(|c| c.to_lowercase().next().unwrap_or(c))
            .collect()
    };
    let title: Vec<char> = title.chars().collect();
    let text = lower(&title.iter().collect::<String>());
    let mut matches = vec![false; text.len()];
    for word in words {
        let word = lower(word);
        let at = text.windows(word.len()).position(|part| part == word)?;
        for matched in matches.iter_mut().skip(at).take(word.len()) {
            *matched = true;
        }
    }
    let mut pieces: Vec<SearchText> = Vec::new();
    for (character, matches) in title.into_iter().zip(matches) {
        match pieces.last_mut() {
            Some(last) if last.matches == matches => last.text.push(character),
            _ => pieces.push(piece(&character.to_string(), matches)),
        }
    }
    Some(pieces)
}

/// An excerpt from SQLite, on one line.
fn pieces(excerpt: &str) -> Vec<SearchText> {
    let mut pieces = Vec::new();
    let mut matches = false;
    for part in excerpt.split_inclusive([START, END]) {
        let ends_with = part.chars().next_back();
        let text = part
            .trim_end_matches([START, END])
            .replace(['\n', '\r'], " ");
        if !text.is_empty() {
            pieces.push(piece(&text, matches));
        }
        matches = ends_with == Some(START);
    }
    pieces
}

#[cfg(test)]
mod tests {
    use super::*;

    fn show(pieces: &[SearchText]) -> String {
        let show = |piece: &SearchText| match piece.matches {
            true => format!("[{}]", piece.text),
            false => piece.text.clone(),
        };
        pieces.iter().map(show).collect()
    }

    #[test]
    fn a_title_is_found_by_all_of_its_words() {
        let find = |title: &str, text: &str| marked(title, &words(text)).map(|it| show(&it));
        assert_eq!(
            find("Fix the login page", "PAGE log").as_deref(),
            Some("Fix the [log]in [page]")
        );
        assert_eq!(
            find("Ändra İstanbul", "änd").as_deref(),
            Some("[Änd]ra İstanbul")
        );
        assert_eq!(find("Fix the login page", "login test"), None);
        assert_eq!(find("Hi", "a longer word than that"), None);
        assert!(words(" - ?! ").is_empty());
    }

    #[test]
    fn an_excerpt_is_one_line_in_pieces() {
        let pieces = pieces("…so the\n\u{2}login\u{3} \u{2}page\u{3}");
        assert_eq!(show(&pieces), "…so the [login] [page]");
    }
}
