//! What the user has said that Skipper need not ask about first.
//!
//! Only the user's own words count. An agent can point to them, but the server checks
//! that the user wrote them, in that chat, and has not taken them back since. Then
//! `permission_check.rs` looks at whether they mean that.

use anyhow::Result;
use rusqlite::params;
use skipper_protocol::{
    AnswerPlace, AskedFirst, Change, ChatId, CommandOutcome, FailureReason, Item, ItemContent,
    ItemId, LastingChoice, PullRequest, RemoveStandingAnswer, SetStandingAnswer, StandingAnswer,
    StandingAnswerId, StandingAnswerNote, StandingAnswerRemoved, UsersWords,
};

use crate::chats::failed;
use crate::permission_check::{Claim, text_of};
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

pub(crate) fn in_words(action: AskedFirst) -> &'static str {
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

    /// Whether the user has said for this chat, or for anything around it, that they want to be
    /// asked before this.
    pub(crate) fn wants_to_be_asked(&self, action: AskedFirst, chat: &ChatId) -> Result<bool> {
        for place in self.with_wider(&AnswerPlace::Chat(chat.clone()))? {
            let answer = self.answer_at(action, &place)?;
            if answer.is_some_and(|answer| !answer.allowed) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Whether the user has allowed merging this pull request without being asked. This does
    /// not say whether it is ready.
    pub fn may_merge(&self, pull: &PullRequest) -> Result<bool> {
        let Some(task) = &pull.task_id else {
            let place = AnswerPlace::Project(pull.project_id.clone());
            return self.is_allowed_at(AskedFirst::Merge, &place);
        };
        let mut chats = self.task_chats(task)?;
        chats.retain(|chat| !chat.archived);
        if chats.is_empty() {
            return self.is_allowed_at(AskedFirst::Merge, &AnswerPlace::Task(task.clone()));
        }
        // Whoever wants to be asked in one of them has to be.
        for chat in chats {
            if !self.is_allowed(AskedFirst::Merge, &chat.id)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    pub fn is_allowed_at(&self, action: AskedFirst, place: &AnswerPlace) -> Result<bool> {
        for place in self.with_wider(place)? {
            if let Some(answer) = self.answer_at(action, &place)? {
                return Ok(answer.allowed);
            }
        }
        Ok(false)
    }

    /// Whether the user said no here, and not just nothing.
    pub(crate) fn is_refused_at(&self, action: AskedFirst, place: &AnswerPlace) -> Result<bool> {
        for place in self.with_wider(place)? {
            if let Some(answer) = self.answer_at(action, &place)? {
                return Ok(!answer.allowed);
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

    pub(crate) fn place_exists(&self, place: &AnswerPlace) -> Result<bool> {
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
            // Asking is what happens anyway, unless a wider answer allows it. Only repositories
            // in a project's start folder come without a question, so that no is kept.
            if choice.action != AskedFirst::WiderScope
                && !self.is_allowed_at(choice.action, &choice.place)?
            {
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

    /// Whether the user has taken this back after they wrote the message.
    pub(crate) fn is_taken_back_since(&self, action: AskedFirst, item: &Item) -> Result<bool> {
        self.exists(
            "SELECT 1 FROM taken_back WHERE action = ?1 AND at >= ?2",
            params![to_json(&action)?, item.created_at as i64],
        )
    }

    /// What an agent says that the user wrote. It has to be the latest thing they wrote in
    /// this chat, in whole sentences.
    pub(crate) fn claim(
        &self,
        chat: &ChatId,
        choice: LastingChoice,
        quote: &str,
    ) -> Result<Result<Claim, String>> {
        let latest = self.latest_from_user(chat)?;
        let Some(item) = latest.filter(|item| is_quoted(quote, text_of(item))) else {
            return Ok(Err(
                "That is not in the user's latest message in this chat. Quote it word for word, \
                 in whole sentences. Nothing else can allow this, whoever it is from."
                    .into(),
            ));
        };
        if self.is_taken_back_since(choice.action, &item)? {
            return Ok(Err(
                "That is too old to count. The user has taken it back since, or wrote it before \
                 Skipper asked about such things. Ask them if they want it."
                    .into(),
            ));
        }
        Ok(Ok(Claim {
            chat: chat.clone(),
            choice,
            text: text_of(&item).to_owned(),
            item: item.id,
        }))
    }

    /// The user wants to be asked again.
    pub(crate) fn ask_again_for_agent(&self, claim: Claim) -> Result<String> {
        let words = UsersWords {
            chat_id: claim.chat.clone(),
            item_id: claim.item,
            text: claim.text,
        };
        let answer = self.answer_lastingly(&claim.choice, false, Some(words))?;
        self.note_answer(&claim.chat, &answer)?;
        let what = in_words(claim.choice.action);
        Ok(format!(
            "Skipper asks before {what} again. The user sees this in the chat."
        ))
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

/// Whether the quote is one or more whole sentences of the message, one after the other.
fn is_quoted(quote: &str, message: &str) -> bool {
    let quote = sentences(quote);
    let message = sentences(message);
    !quote.is_empty() && message.windows(quote.len()).any(|part| part == quote)
}

/// Without differences that an agent makes while it copies.
fn sentences(text: &str) -> Vec<String> {
    text.split(['.', '!', '?', '\n', ';'])
        .map(plain)
        .filter(|sentence| !sentence.is_empty())
        .collect()
}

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
    use super::is_quoted;

    #[test]
    fn quotes_match_in_spite_of_small_differences() {
        let message = "Looks good. You can “merge”  everything! Thanks";
        for quote in [
            "you can merge everything",
            "You can \"merge\" everything! Thanks",
            message,
        ] {
            assert!(is_quoted(quote, message), "{quote}");
        }
    }

    #[test]
    fn a_part_of_a_sentence_is_no_quote() {
        let message = "Do not merge yet, ask me. Have a look at the ticket";
        for quote in [
            "merge yet",
            "ask me",
            "the ticket",
            "",
            "...",
            "Do not merge yet",
        ] {
            assert!(!is_quoted(quote, message), "{quote}");
        }
    }
}
