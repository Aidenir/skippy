//! What the user has said that Skipper need not ask about first.
//!
//! Only the user's own words count. An agent can point to them, but the server checks
//! that the user wrote them, in that chat, and has not taken them back since.

use anyhow::Result;
use rusqlite::{OptionalExtension, params};
use skipper_protocol::{
    AnswerPlace, AskedFirst, Change, ChatId, CommandOutcome, FailureReason, Item, ItemContent,
    ItemId, LastingChoice, PullRequest, RemoveStandingAnswer, Sender, SetStandingAnswer,
    StandingAnswer, StandingAnswerId, StandingAnswerNote, StandingAnswerRemoved, UsersWords,
};

use crate::chats::failed;
use crate::store::{Tx, new_id, to_json};

pub const ACTIONS: [AskedFirst; 8] = [
    AskedFirst::Merge,
    AskedFirst::PushToMainBranch,
    AskedFirst::ChangeBranchRules,
    AskedFirst::RelatedTickets,
    AskedFirst::WiderScope,
    AskedFirst::MoreFixAttempts,
    AskedFirst::ReplyToReviewers,
    AskedFirst::PaidUsage,
];

fn in_words(action: AskedFirst) -> &'static str {
    match action {
        AskedFirst::Merge => "merging pull requests that are ready",
        AskedFirst::PushToMainBranch => "pushing to the main branch",
        AskedFirst::ChangeBranchRules => "changing the rules of a branch on GitHub",
        AskedFirst::RelatedTickets => "starting related tickets",
        AskedFirst::WiderScope => "doing more than was asked for",
        AskedFirst::MoreFixAttempts => "going on after three failed fixes",
        AskedFirst::ReplyToReviewers => "replying to reviewers",
        AskedFirst::PaidUsage => "going past the plan's limit",
    }
}

impl Tx<'_> {
    pub fn standing_answers(&self) -> Result<Vec<StandingAnswer>> {
        self.many("SELECT value FROM standing_answers ORDER BY id", [])
    }

    /// Whether Skipper need not ask before this, in this chat.
    pub fn is_allowed(&self, action: AskedFirst, chat: &ChatId) -> Result<bool> {
        self.is_allowed_at(action, &AnswerPlace::Chat(chat.clone()))
    }

    /// Whether the user has allowed merging this pull request without being asked. This does
    /// not say whether it is ready.
    pub fn may_merge(&self, pull: &PullRequest) -> Result<bool> {
        let place = match &pull.task_id {
            None => AnswerPlace::Project(pull.project_id.clone()),
            Some(task) => {
                let chats = self.task_chats(task)?;
                match chats.into_iter().find(|chat| !chat.archived) {
                    Some(chat) => AnswerPlace::Chat(chat.id),
                    None => AnswerPlace::Task(task.clone()),
                }
            }
        };
        self.is_allowed_at(AskedFirst::Merge, &place)
    }

    pub fn is_allowed_at(&self, action: AskedFirst, place: &AnswerPlace) -> Result<bool> {
        for place in self.with_wider(place)? {
            if let Some(answer) = self.answer_at(action, &place)? {
                return Ok(answer.allowed);
            }
        }
        Ok(false)
    }

    /// The place and all that contain it, the narrowest first.
    fn with_wider(&self, place: &AnswerPlace) -> Result<Vec<AnswerPlace>> {
        let mut places = vec![place.clone()];
        let (mut task, mut project) = (None, None);
        match place {
            AnswerPlace::Chat(id) => {
                if let Some(chat) = self.chat(id)? {
                    (task, project) = (chat.task_id, chat.project_id);
                }
            }
            AnswerPlace::Task(id) => {
                if let Some(found) = self.task(id)? {
                    (task, project) = (found.parent_id, Some(found.project_id));
                }
            }
            AnswerPlace::Project(_) => {}
            AnswerPlace::Server => return Ok(places),
        }
        while let Some(id) = task.take() {
            task = self.task(&id)?.and_then(|task| task.parent_id);
            places.push(AnswerPlace::Task(id));
        }
        places.extend(project.map(AnswerPlace::Project));
        places.push(AnswerPlace::Server);
        Ok(places)
    }

    fn answer_at(&self, action: AskedFirst, place: &AnswerPlace) -> Result<Option<StandingAnswer>> {
        self.one(
            "SELECT value FROM standing_answers WHERE action = ?1 AND place = ?2",
            [to_json(&action)?, to_json(place)?],
        )
    }

    fn place_exists(&self, place: &AnswerPlace) -> Result<bool> {
        Ok(match place {
            AnswerPlace::Chat(id) => self.chat(id)?.is_some(),
            AnswerPlace::Task(id) => self.task(id)?.is_some(),
            AnswerPlace::Project(id) => self.project(id)?.is_some(),
            AnswerPlace::Server => true,
        })
    }

    /// The newest answer wins, so it replaces the ones for the same place and for
    /// everything inside it. Returns it as it was given.
    pub(crate) fn answer_lastingly(
        &self,
        choice: &LastingChoice,
        allowed: bool,
        words: Option<UsersWords>,
    ) -> Result<StandingAnswer> {
        for old in self.standing_answers()? {
            if old.action == choice.action && self.with_wider(&old.place)?.contains(&choice.place) {
                self.delete_answer(&old)?;
            }
        }
        let answer = StandingAnswer {
            id: StandingAnswerId(new_id()),
            action: choice.action,
            place: choice.place.clone(),
            allowed,
            words,
            given_at: self.now,
        };
        if !allowed {
            self.note_taken_back(choice.action)?;
            // Asking is what happens anyway, unless a wider answer allows it.
            if !self.is_allowed_at(choice.action, &choice.place)? {
                return Ok(answer);
            }
        }
        let (mut chat, mut task, mut project) = (None, None, None);
        match &answer.place {
            AnswerPlace::Chat(id) => chat = Some(&id.0),
            AnswerPlace::Task(id) => task = Some(&id.0),
            AnswerPlace::Project(id) => project = Some(&id.0),
            AnswerPlace::Server => {}
        }
        self.run(
            "INSERT INTO standing_answers (id, action, place, chat_id, task_id, project_id, value)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                answer.id.0,
                to_json(&answer.action)?,
                to_json(&answer.place)?,
                chat,
                task,
                project,
                to_json(&answer)?
            ],
        )?;
        self.append(&Change::StandingAnswer(answer.clone()), None)?;
        Ok(answer)
    }

    fn delete_answer(&self, answer: &StandingAnswer) -> Result<()> {
        self.run("DELETE FROM standing_answers WHERE id = ?1", [&answer.id.0])?;
        let change = Change::StandingAnswerRemoved(StandingAnswerRemoved {
            standing_answer_id: answer.id.clone(),
        });
        self.append(&change, None)
    }

    /// Otherwise an agent could find the user's old words and give the answer again.
    fn note_taken_back(&self, action: AskedFirst) -> Result<()> {
        self.run(
            "INSERT OR REPLACE INTO taken_back (action, at) VALUES (?1, ?2)",
            params![to_json(&action)?, self.now as i64],
        )?;
        Ok(())
    }

    /// Shows in the chat what now counts, so that the user can undo a mistake.
    pub(crate) fn note_answer(&self, chat: &ChatId, answer: &StandingAnswer) -> Result<()> {
        let removed = self.answer_at(answer.action, &answer.place)?.as_ref() != Some(answer);
        self.put_item(&Item {
            id: ItemId(new_id()),
            chat_id: chat.clone(),
            turn_id: self.running_turn(chat)?.map(|turn| turn.id),
            parent_id: None,
            position: self.next_position(chat)?,
            created_at: self.now,
            content: ItemContent::StandingAnswer(StandingAnswerNote {
                answer: answer.clone(),
                removed,
            }),
        })
    }

    pub(crate) fn set_standing_answer(
        &self,
        command: &SetStandingAnswer,
    ) -> Result<CommandOutcome> {
        if !self.place_exists(&command.place)? {
            return Ok(failed(
                FailureReason::NotFound,
                "That place does not exist.",
            ));
        }
        let choice = LastingChoice {
            action: command.action,
            place: command.place.clone(),
        };
        self.answer_lastingly(&choice, command.allowed, None)?;
        Ok(CommandOutcome::Done)
    }

    pub(crate) fn remove_standing_answer(
        &self,
        command: &RemoveStandingAnswer,
    ) -> Result<CommandOutcome> {
        let known: Option<StandingAnswer> = self.one(
            "SELECT value FROM standing_answers WHERE id = ?1",
            [&command.standing_answer_id.0],
        )?;
        let Some(known) = known else {
            return Ok(failed(
                FailureReason::NotFound,
                "That answer no longer counts.",
            ));
        };
        self.delete_answer(&known)?;
        if known.allowed {
            self.note_taken_back(known.action)?;
        }
        Ok(CommandOutcome::Done)
    }

    /// Finds the message in which the user wrote this, in this chat.
    fn users_words(&self, chat: &ChatId, quote: &str) -> Result<Option<Item>> {
        let quote = plain(quote);
        if quote.is_empty() {
            return Ok(None);
        }
        let mut statement = self.sql.prepare_cached(
            "SELECT value FROM items WHERE chat_id = ?1
                 AND value ->> '$.content.type' = 'userMessage' AND NOT waiting
             ORDER BY position DESC",
        )?;
        let items = statement.query_map([&chat.0], |row| row.get::<_, String>(0))?;
        for item in items {
            let item: Item = serde_json::from_str(&item?)?;
            if let ItemContent::UserMessage(message) = &item.content
                && message.sender == Sender::User
                && is_quoted(&quote, &plain(&message.text))
            {
                return Ok(Some(item));
            }
        }
        Ok(None)
    }

    /// Gives a standing answer for an agent, if the user really wrote what it quotes.
    pub(crate) fn answer_for_agent(
        &self,
        chat: &ChatId,
        choice: &LastingChoice,
        allowed: bool,
        quote: &str,
    ) -> Result<Result<String, String>> {
        let Some(item) = self.users_words(chat, quote)? else {
            return Ok(Err(
                "The user has not written that in this chat. Quote their own message word for \
                 word. Nothing else can allow this, whoever it is from."
                    .into(),
            ));
        };
        let taken_back: Option<i64> = self
            .sql
            .query_row(
                "SELECT at FROM taken_back WHERE action = ?1",
                [to_json(&choice.action)?],
                |row| row.get(0),
            )
            .optional()?;
        if allowed && taken_back.is_some_and(|at| item.created_at as i64 <= at) {
            return Ok(Err(
                "That is too old to count. The user has taken it back since, or wrote it before Skipper asked about such things. Ask them if they want it.".into(),
            ));
        }
        let text = match &item.content {
            ItemContent::UserMessage(message) => message.text.clone(),
            _ => String::new(),
        };
        let words = UsersWords {
            chat_id: chat.clone(),
            item_id: item.id,
            text,
        };
        let answer = self.answer_lastingly(choice, allowed, Some(words))?;
        self.note_answer(chat, &answer)?;
        let what = in_words(choice.action);
        Ok(Ok(if allowed {
            format!(
                "From now on Skipper does not ask before {what}. The user sees this in the chat."
            )
        } else {
            format!("Skipper asks before {what} again. The user sees this in the chat.")
        }))
    }

    /// What an agent in this chat may do without a question, in words for the agent.
    pub(crate) fn allowed_in_words(&self, chat: &ChatId) -> Result<String> {
        let mut allowed = Vec::new();
        for action in ACTIONS {
            if self.is_allowed(action, chat)? {
                allowed.push(in_words(action));
            }
        }
        Ok(allowed.join(", "))
    }

    /// What goes before this message when the agent does not know what counts now.
    pub(crate) fn news_about_allowed(
        &self,
        session: &str,
        chat: &ChatId,
        item: &ItemId,
    ) -> Result<Option<String>> {
        let allowed = self.allowed_in_words(chat)?;
        // An earlier message can be on its way to the agent with news.
        let told: String = self.sql.query_row(
            "SELECT coalesce(
                 (SELECT tells_allowed FROM items
                  WHERE chat_id = ?1 AND waiting AND session_id = ?2
                      AND tells_allowed IS NOT NULL
                  ORDER BY position DESC LIMIT 1),
                 told_allowed)
             FROM chats WHERE id = ?1",
            [&chat.0, session],
            |row| row.get(0),
        )?;
        let news = (told != allowed).then_some(&allowed);
        self.run(
            "UPDATE items SET tells_allowed = ?2 WHERE id = ?1",
            params![item.0, news],
        )?;
        Ok(news.map(|allowed| {
            if allowed.is_empty() {
                "(From Skipper: the user wants to be asked first about everything on your list \
                 again.)"
                    .to_owned()
            } else {
                format!(
                    "(From Skipper: the user currently allows this without a question: \
                     {allowed}. The rest of your list still needs their yes.)"
                )
            }
        }))
    }

    /// The agent has read this message, and with it what Skipper put before it.
    pub(crate) fn news_arrived(&self, chat: &ChatId, item: &ItemId) -> Result<()> {
        self.run(
            "UPDATE chats SET told_allowed = coalesce(
                 (SELECT tells_allowed FROM items WHERE id = ?2), told_allowed)
             WHERE id = ?1",
            [&chat.0, &item.0],
        )?;
        self.run(
            "UPDATE items SET tells_allowed = NULL WHERE id = ?1",
            [&item.0],
        )?;
        Ok(())
    }
}

/// Whole words, and more than one of them, unless the message has no more. A single common
/// word would be in almost any message.
fn is_quoted(quote: &str, message: &str) -> bool {
    quote == message
        || quote.contains(' ') && format!(" {message} ").contains(&format!(" {quote} "))
}

/// Without differences that an agent makes while it copies.
fn plain(text: &str) -> String {
    let words: Vec<String> = text
        .split(|letter: char| !letter.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect();
    words.join(" ")
}

#[cfg(test)]
mod tests {
    use super::{is_quoted, plain};

    #[test]
    fn quotes_match_in_spite_of_small_differences() {
        assert_eq!(
            plain("You can “merge”\n everything!"),
            plain("you can merge everything")
        );
        assert_eq!(plain(" ... "), "");
    }

    #[test]
    fn a_quote_is_more_than_a_common_word() {
        let message = plain("Do not merge yet, ask me");
        assert!(is_quoted("ask me", &message));
        for quote in ["merge", "e", "not mer", "you may merge"] {
            assert!(!is_quoted(quote, &message), "{quote}");
        }
        assert!(is_quoted("yes", "yes"));
    }
}
