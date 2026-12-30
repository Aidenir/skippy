//! Gives a chat to another agent. The one before it keeps its conversation, and only hears
//! what it missed if it comes back.

use anyhow::{Context, Result};
use rusqlite::{OptionalExtension, params};
use skipper_protocol::{
    AgentId, AgentSwitch, Chat, ChatId, ChatSettings, CommandOutcome, FailureReason, Item,
    ItemContent, ItemId, SwitchAgent,
};

use crate::agent_events::Session;
use crate::chats::{Affected, failed};
use crate::driver::Drivers;
use crate::paths::DataDir;
use crate::store::{Tx, new_id, to_json};

impl Tx<'_> {
    pub(crate) fn switch_agent(
        &self,
        command: &SwitchAgent,
        drivers: &Drivers,
        dir: &DataDir,
    ) -> Result<(CommandOutcome, Affected)> {
        let fail = |reason, message| Ok((failed(reason, message), Vec::new()));
        let Some(mut chat) = self.chat(&command.chat_id)? else {
            return fail(FailureReason::NotFound, "That chat does not exist.");
        };
        if drivers.find(&command.agent_id).is_none() {
            return fail(
                FailureReason::NotFound,
                "This server does not have that agent.",
            );
        }
        let done = Ok((CommandOutcome::Done, vec![chat.id.clone()]));
        let is_back = chat.agent_id == command.agent_id;
        let next = (!is_back).then(|| command.agent_id.clone());
        let is_new = chat.next_agent_id != next;
        if is_new {
            chat.next_agent_id = next;
            self.put_chat(&chat)?;
        }
        if is_back {
            return done;
        }
        let Some(session) = self.live_session(&chat.id)? else {
            let was_cut_off = self.exists(
                "SELECT 1 FROM chats WHERE id = ?1 AND recover",
                [&chat.id.0],
            )?;
            self.switch_now(chat, was_cut_off, drivers, dir)?;
            return done;
        };
        let Some(driver) = drivers.find(&session.agent_id) else {
            return done;
        };
        if is_new {
            // The next agent answers the messages that this one has not read.
            for id in self.held_by(&session)? {
                let input = driver.take_back(&session.driver_state, &self.given_as(&id)?);
                if let Some(input) = input {
                    self.add_input(&session.id, &input)?;
                    self.run("UPDATE items SET recalled = 1 WHERE id = ?1", [&id.0])?;
                }
            }
        }
        if command.interrupt
            && driver.agent().abilities.interrupt
            && self.running_turn(&chat.id)?.is_some()
        {
            self.add_input(&session.id, &driver.interrupt(&session.driver_state))?;
        }
        done
    }

    /// The messages that the agent was given and has not read. Those that the user wants to
    /// change were asked for already.
    fn held_by(&self, session: &Session) -> Result<Vec<ItemId>> {
        let items: Vec<Item> = self.many(
            "SELECT value FROM items WHERE session_id = ?1 AND waiting AND wish IS NULL AND NOT recalled
             ORDER BY position",
            [&session.id],
        )?;
        Ok(items.into_iter().map(|item| item.id).collect())
    }

    pub(crate) fn is_switching(&self, chat: &ChatId) -> Result<bool> {
        let chat = self.chat(chat)?;
        Ok(chat.is_some_and(|chat| chat.next_agent_id.is_some()))
    }

    pub(crate) fn is_recalled(&self, id: &ItemId) -> Result<bool> {
        self.exists("SELECT 1 FROM items WHERE id = ?1 AND recalled", [&id.0])
    }

    /// Whether the agent's process can end now, because another one takes over.
    pub(crate) fn can_switch(&self, chat: &ChatId) -> Result<bool> {
        Ok(self.is_switching(chat)? && self.running_turn(chat)?.is_none())
    }

    /// Keeps a message that the agent gave back for whoever gets it next.
    pub(crate) fn release_message(&self, id: &ItemId) -> Result<()> {
        // An agent can take an id that it has seen before for a copy.
        self.run(
            "UPDATE items SET session_id = NULL, given_as = ?2, recalled = 0, tells_brief = 0,
                 tells_allowed = NULL WHERE id = ?1 AND waiting",
            [&id.0, &uuid::Uuid::new_v4().to_string()],
        )?;
        Ok(())
    }

    /// Makes the switch. The old agent has no process any more. `was_cut_off` tells that it
    /// was working, so that the new one goes on with that right away.
    pub(crate) fn switch_now(
        &self,
        mut chat: Chat,
        was_cut_off: bool,
        drivers: &Drivers,
        dir: &DataDir,
    ) -> Result<()> {
        let Some(to) = chat.next_agent_id.take() else {
            return Ok(());
        };
        let from = std::mem::replace(&mut chat.agent_id, to.clone());
        let earlier = self.conversation(&chat.id, &to)?;
        let known = earlier.as_ref().map_or(0, |earlier| earlier.known);
        let brief = self.brief(&chat.id, &chat.folder, dir, &from, known)?;
        let item = Item {
            id: ItemId(new_id()),
            chat_id: chat.id.clone(),
            turn_id: None,
            parent_id: None,
            position: self.next_position(&chat.id)?,
            created_at: self.now,
            content: ItemContent::AgentSwitch(AgentSwitch {
                from: from.clone(),
                to: to.clone(),
                brief: brief.clone().unwrap_or_default(),
            }),
        };
        self.run(
            "INSERT INTO conversations (chat_id, agent_id, resume_id, settings, known)
             SELECT id, ?2, resume_id, ?3, ?4 FROM chats WHERE id = ?1
             ON CONFLICT (chat_id, agent_id) DO UPDATE SET resume_id = excluded.resume_id,
                 settings = excluded.settings, known = excluded.known",
            params![
                chat.id.0,
                from.0,
                to_json(&chat.settings)?,
                // It may not have heard yet what happened before it.
                self.heard_until(&chat.id, &from, item.position)? as i64
            ],
        )?;
        self.put_item(&item)?;

        let can_plan = |agent| {
            let driver = drivers.find(agent);
            driver.is_some_and(|driver| driver.agent().abilities.plan_first)
        };
        let plans_first = chat.settings.plan_first;
        let (resume, settings) = match earlier {
            Some(earlier) => (earlier.resume, earlier.settings),
            None => (None, self.default_settings(&to)?),
        };
        chat.settings = settings;
        // Whether to plan first is about the chat, unless one of the two cannot do that.
        if can_plan(&from) || !can_plan(&to) {
            chat.settings.plan_first = plans_first && can_plan(&to);
        }
        chat.context = None;
        chat.updated_at = self.now;
        self.run(
            "UPDATE chats SET resume_id = ?2, brief = ?3, told_allowed = '', failed = 0,
                 losses = 0, recover = ?4 WHERE id = ?1",
            params![chat.id.0, resume, brief, was_cut_off],
        )?;
        let id = chat.id.clone();
        self.put_chat(&chat)?;
        self.refresh_status(&id)
    }

    /// Up to where an agent that leaves knows the chat.
    fn heard_until(&self, chat: &ChatId, agent: &AgentId, now: u64) -> Result<u64> {
        let is_told = !self.exists(
            "SELECT 1 FROM chats WHERE id = ?1 AND brief IS NOT NULL",
            [&chat.0],
        )?;
        let earlier = self.conversation(chat, agent)?;
        Ok(if is_told {
            now
        } else {
            earlier.map_or(0, |earlier| earlier.known)
        })
    }

    fn conversation(&self, chat: &ChatId, agent: &AgentId) -> Result<Option<Conversation>> {
        let row: Option<(Option<String>, String, i64)> = self
            .sql
            .query_row(
                "SELECT resume_id, settings, known FROM conversations
                 WHERE chat_id = ?1 AND agent_id = ?2",
                [&chat.0, &agent.0],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?;
        row.map(|(resume, settings, known)| {
            Ok(Conversation {
                // Without its own conversation, it knows nothing.
                known: if resume.is_some() { known as u64 } else { 0 },
                resume,
                settings: serde_json::from_str(&settings).context("the settings are broken")?,
            })
        })
        .transpose()
    }

    // The brief

    /// What a message has to say first, if the agent has not been told yet.
    pub(crate) fn brief_for(&self, session: &str, item: &Item) -> Result<Option<String>> {
        let is_under_way = self.exists(
            "SELECT 1 FROM items WHERE session_id = ?1 AND waiting AND tells_brief",
            [session],
        )? || self.is_briefed(session)?;
        if is_under_way {
            return Ok(None);
        }
        let brief = self.pending_brief(&item.chat_id)?;
        self.run(
            "UPDATE items SET tells_brief = ?2 WHERE id = ?1",
            params![item.id.0, brief.is_some()],
        )?;
        Ok(brief)
    }

    fn pending_brief(&self, chat: &ChatId) -> Result<Option<String>> {
        Ok(self
            .sql
            .query_row("SELECT brief FROM chats WHERE id = ?1", [&chat.0], |row| {
                row.get(0)
            })?)
    }

    fn is_briefed(&self, session: &str) -> Result<bool> {
        self.exists(
            "SELECT 1 FROM sessions WHERE id = ?1 AND briefed",
            [session],
        )
    }

    /// The brief for an agent that goes on with work that was cut off. Only the first time.
    pub(crate) fn brief_to_go_on(&self, session: &Session) -> Result<Option<String>> {
        let is_waiting = self.exists(
            "SELECT 1 FROM chats WHERE id = ?1 AND recover",
            [&session.chat_id.0],
        )?;
        if !is_waiting || self.is_briefed(&session.id)? {
            return Ok(None);
        }
        self.pending_brief(&session.chat_id)
    }

    pub(crate) fn briefed(&self, session: &Session) -> Result<()> {
        self.run(
            "UPDATE sessions SET briefed = 1 WHERE id = ?1",
            [&session.id],
        )?;
        Ok(())
    }

    pub(crate) fn has_pending_brief(&self, chat: &ChatId) -> Result<bool> {
        Ok(self.pending_brief(chat)?.is_some())
    }

    /// The agent read this message, and the brief if that was with it.
    pub(crate) fn brief_arrived(&self, item: &ItemId) -> Result<()> {
        self.run(
            "UPDATE chats SET brief = NULL WHERE id =
                 (SELECT chat_id FROM items WHERE id = ?1 AND tells_brief)",
            [&item.0],
        )?;
        self.run("UPDATE items SET tells_brief = 0 WHERE id = ?1", [&item.0])?;
        Ok(())
    }

    /// The agent began to go on with what it was told.
    pub(crate) fn turn_with_brief(&self, session: &Session) -> Result<()> {
        if self.is_briefed(&session.id)? {
            self.run(
                "UPDATE chats SET brief = NULL WHERE id = ?1",
                [&session.chat_id.0],
            )?;
        }
        Ok(())
    }

    /// An agent that lost its conversation needs the whole account, if others worked here.
    pub(crate) fn brief_again(&self, chat: &ChatId, dir: &DataDir) -> Result<()> {
        let Some(chat) = self.chat(chat)? else {
            return Ok(());
        };
        let other: Option<String> = self
            .sql
            .query_row(
                "SELECT agent_id FROM conversations WHERE chat_id = ?1 AND agent_id <> ?2
                 ORDER BY known DESC LIMIT 1",
                [&chat.id.0, &chat.agent_id.0],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(from) = other {
            let brief = self.brief(&chat.id, &chat.folder, dir, &AgentId(from), 0)?;
            self.run(
                "UPDATE chats SET brief = ?2 WHERE id = ?1",
                params![chat.id.0, brief],
            )?;
        }
        Ok(())
    }
}

struct Conversation {
    resume: Option<String>,
    settings: ChatSettings,
    known: u64,
}
