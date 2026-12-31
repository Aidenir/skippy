//! Turns what agents do into chats, and keeps track of their processes.

use std::path::Path;

use anyhow::{Context, Result};
use rusqlite::{OptionalExtension, params};
use serde_json::Value;
use skipper_protocol::{
    AgentId, AgentText, Chat, ChatId, ChatSettings, ChatStatus, Delivery, Item, ItemContent,
    ItemId, Notice, NoticeLevel, Request, RequestId, RequestState, ToolStatus, Turn, TurnEnd,
    TurnEndReason, TurnId, TurnStart, WorkStatus,
};

use crate::driver::{
    AgentEvent, Beginning, Driver, Drivers, GO_ON_TEXT, Message, Phase, RECOVERY_TEXT, SentFile,
    Start,
};
use crate::paths::DataDir;
use crate::store::{Tx, new_id, to_json};

/// One run of an agent process.
#[derive(Debug, Clone)]
pub struct Session {
    pub id: String,
    pub chat_id: ChatId,
    pub agent_id: AgentId,
    /// How much of the agent's output is already in the database.
    pub offset: u64,
    pub driver_state: Value,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Input {
    pub seq: u64,
    pub data: String,
}

impl Tx<'_> {
    // Sessions

    pub fn live_session(&self, chat: &ChatId) -> Result<Option<Session>> {
        self.session("chat_id = ?1 AND live", &chat.0)
    }

    fn session(&self, condition: &str, value: &str) -> Result<Option<Session>> {
        let row = self
            .sql
            .prepare_cached(&format!(
                "SELECT id, chat_id, agent_id, read_offset, driver_state
                 FROM sessions WHERE {condition}"
            ))?
            .query_row([value], |row| {
                Ok((
                    row.get(0)?,
                    ChatId(row.get(1)?),
                    AgentId(row.get(2)?),
                    row.get::<_, i64>(3)? as u64,
                    row.get::<_, String>(4)?,
                ))
            })
            .optional()?;
        row.map(|(id, chat_id, agent_id, offset, state)| {
            Ok(Session {
                id,
                chat_id,
                agent_id,
                offset,
                driver_state: serde_json::from_str(&state)?,
            })
        })
        .transpose()
    }

    /// Chats whose agent has to be found again, or started, after the server starts.
    pub fn chats_with_work(&self) -> Result<Vec<ChatId>> {
        let mut statement = self.sql.prepare(
            "SELECT id FROM chats WHERE EXISTS
                 (SELECT 1 FROM sessions WHERE chat_id = chats.id AND live)
             OR (NOT failed AND (recover OR EXISTS
                 (SELECT 1 FROM items WHERE chat_id = chats.id AND waiting)))",
        )?;
        let rows = statement.query_map([], |row| Ok(ChatId(row.get(0)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn needs_agent(&self, chat: &ChatId) -> Result<bool> {
        self.exists(
            "SELECT 1 FROM chats WHERE id = ?1 AND NOT failed AND (recover OR EXISTS
                 (SELECT 1 FROM items WHERE chat_id = chats.id AND waiting))",
            [&chat.0],
        )
    }

    /// Whether the chat has something to do, but its agent may not start until the user
    /// has decided on a repository.
    pub fn is_held_back(&self, chat: &ChatId) -> Result<bool> {
        let project = self.chat(chat)?.and_then(|chat| chat.project_id);
        Ok(match project {
            Some(project) => {
                self.live_session(chat)?.is_none()
                    && self.needs_agent(chat)?
                    && self.waits_for_trust(&project)?
            }
            None => false,
        })
    }

    /// An archived chat that has nothing left to do does not need its process.
    pub fn is_done_with_agent(&self, chat: &ChatId) -> Result<bool> {
        let chat = self.chat(chat)?.context("the chat is missing")?;
        Ok(chat.archived && chat.status == ChatStatus::Idle)
    }

    /// Registers a new process. Returns it with what to start it for.
    pub fn create_session(
        &self,
        chat: &Chat,
        driver: &dyn Driver,
        program: &Path,
        dir: &DataDir,
        about_folder: &str,
    ) -> Result<(Session, Start)> {
        let (resume_id, recover): (Option<String>, bool) = self.sql.query_row(
            "SELECT resume_id, recover FROM chats WHERE id = ?1",
            [&chat.id.0],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        if resume_id.is_none() {
            // A new conversation knows nothing of what was said before.
            self.run(
                "UPDATE chats SET told_allowed = '' WHERE id = ?1",
                [&chat.id.0],
            )?;
        }
        let mut session = Session {
            // Short, because it is part of a socket's path.
            id: new_id().split_off(20),
            chat_id: chat.id.clone(),
            agent_id: driver.agent().id,
            offset: 0,
            driver_state: Value::Null,
        };
        self.run(
            "INSERT INTO sessions (id, chat_id, agent_id, live) VALUES (?1, ?2, ?3, 1)",
            params![session.id, chat.id.0, session.agent_id.0],
        )?;
        let start = Start {
            folder: chat.folder.clone(),
            resume: resume_id,
            project: Some(self.project_start(chat, &session.id, program, dir, about_folder)?),
            settings: chat.settings.clone(),
            attachments: dir.attachments().to_string_lossy().into_owned(),
        };
        let Beginning { state, input } = driver.begin(&start);
        session.driver_state = state;
        self.run(
            "UPDATE sessions SET driver_state = ?2, settings = ?3 WHERE id = ?1",
            [
                &session.id,
                &session.driver_state.to_string(),
                &to_json(&chat.settings)?,
            ],
        )?;
        if let Some(input) = input {
            self.add_input(&session.id, &input)?;
        }
        // The chat stays marked until a turn starts, so that a start that fails is noticed.
        // One that took over is told what to go on with as soon as it can listen.
        if recover
            && !self.has_pending_brief(&chat.id)?
            && let Some(input) =
                driver.recover(&session.driver_state, RECOVERY_TEXT, &chat.settings)
        {
            self.add_input(&session.id, &input)?;
        }
        Ok((session, start))
    }

    // Input

    pub fn add_input(&self, session: &str, data: &str) -> Result<()> {
        self.run(
            "INSERT INTO inputs (session_id, data) VALUES (?1, ?2)",
            [session, data],
        )?;
        Ok(())
    }

    /// Queues the messages that this process has not been given yet.
    pub fn hand_over_messages(
        &self,
        session: &mut Session,
        driver: &dyn Driver,
        dir: &DataDir,
    ) -> Result<()> {
        if driver.phase(&session.driver_state) != Phase::Ready
            || self.is_switching(&session.chat_id)?
        {
            return Ok(());
        }
        let waiting: Vec<Item> = self.many(
            "SELECT value FROM items
             WHERE chat_id = ?1 AND waiting AND session_id IS NOT ?2 ORDER BY position",
            [&session.chat_id.0, &session.id],
        )?;
        let chat = self
            .chat(&session.chat_id)?
            .context("the chat is missing")?;
        if waiting.is_empty() {
            if let Some(brief) = self.brief_to_go_on(session)? {
                let text = format!("{brief}\n\n{GO_ON_TEXT}");
                if !self.configure(session, driver, &chat.settings)? {
                    return Ok(());
                }
                if let Some(input) = driver.recover(&session.driver_state, &text, &chat.settings) {
                    self.add_input(&session.id, &input)?;
                    self.briefed(session)?;
                }
            }
            return Ok(());
        }
        if !self.configure(session, driver, &chat.settings)? {
            return Ok(());
        }
        for item in waiting {
            if let ItemContent::UserMessage(message) = &item.content {
                let files = message.attachments.iter().map(|attachment| SentFile {
                    attachment: attachment.clone(),
                    path: dir.attachment(attachment),
                });
                let is_command = message.text.starts_with('/');
                let mut parts = Vec::new();
                if !is_command || driver.command_takes_notes(&message.text) {
                    parts.extend(self.brief_for(&session.id, &item)?);
                    parts.extend(self.news_about_allowed(
                        &session.id,
                        &session.chat_id,
                        &item.id,
                    )?);
                }
                // A command only works when it comes first.
                let place = if is_command { 0 } else { parts.len() };
                parts.insert(place, message.text.clone());
                let text = parts.join("\n\n");
                let message = Message {
                    id: &self.given_as(&item.id)?,
                    text: &text,
                    files: files.collect(),
                    settings: &chat.settings,
                };
                let input = driver.message(&session.driver_state, &message);
                self.add_input(&session.id, &input)?;
            }
            self.run(
                "UPDATE items SET session_id = ?2 WHERE id = ?1",
                [&item.id.0, &session.id],
            )?;
        }
        Ok(())
    }

    /// Tells the running agent about settings that changed since it was last told. Returns
    /// whether it can get messages now.
    fn configure(
        &self,
        session: &mut Session,
        driver: &dyn Driver,
        settings: &ChatSettings,
    ) -> Result<bool> {
        let told: ChatSettings = self
            .one("SELECT settings FROM sessions WHERE id = ?1", [&session.id])?
            .context("the session is missing")?;
        if told == *settings {
            return Ok(true);
        }
        let input = driver.configure(&mut session.driver_state, &told, settings);
        if !input.is_empty() {
            self.add_input(&session.id, &input)?;
            self.run(
                "UPDATE sessions SET driver_state = ?2 WHERE id = ?1",
                [&session.id, &session.driver_state.to_string()],
            )?;
        }
        self.told(session, settings)?;
        Ok(driver.phase(&session.driver_state) == Phase::Ready)
    }

    pub(crate) fn told_plan_approved(&self, session: &Session) -> Result<()> {
        self.run(
            "UPDATE sessions SET settings = json_set(settings, '$.planFirst', json('false'))
             WHERE id = ?1",
            [&session.id],
        )?;
        Ok(())
    }

    /// Remembers which settings the agent works with now.
    fn told(&self, session: &Session, settings: &ChatSettings) -> Result<()> {
        self.run(
            "UPDATE sessions SET settings = ?2 WHERE id = ?1",
            [&session.id, &to_json(settings)?],
        )?;
        Ok(())
    }

    pub fn inputs_after(&self, session: &str, seq: u64) -> Result<Vec<Input>> {
        let mut statement = self.sql.prepare_cached(
            "SELECT seq, data FROM inputs WHERE session_id = ?1 AND seq > ?2 ORDER BY seq",
        )?;
        let rows = statement.query_map(params![session, seq as i64], |row| {
            Ok(Input {
                seq: row.get::<_, i64>(0)? as u64,
                data: row.get(1)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn input_arrived(&self, session: &str, seq: u64) -> Result<()> {
        self.run(
            "DELETE FROM inputs WHERE session_id = ?1 AND seq <= ?2",
            params![session, seq as i64],
        )?;
        Ok(())
    }

    // Output

    /// Saves what the agent did, together with how far its output was read, so that
    /// nothing is lost or handled twice when the server is killed.
    pub fn apply(&self, session: &Session, events: Vec<AgentEvent>, dir: &DataDir) -> Result<()> {
        for event in merge_text(events) {
            self.apply_one(session, event, dir)?;
        }
        self.run(
            "UPDATE sessions SET read_offset = ?2, driver_state = ?3 WHERE id = ?1",
            params![
                session.id,
                session.offset as i64,
                session.driver_state.to_string()
            ],
        )?;
        self.refresh_status(&session.chat_id)
    }

    fn apply_one(&self, session: &Session, mut event: AgentEvent, dir: &DataDir) -> Result<()> {
        if let AgentEvent::MessageTaken { id }
        | AgentEvent::MessageReturned { id }
        | AgentEvent::MessageKept { id }
        | AgentEvent::MessageLost { id } = &mut event
        {
            match self.message_given_as(id)? {
                Some(known) => *id = known,
                None => return Ok(()),
            }
        }
        match event {
            AgentEvent::Conversation { resume_id } => {
                self.run(
                    "UPDATE chats SET resume_id = ?2 WHERE id = ?1",
                    [&session.chat_id.0, &resume_id],
                )?;
                Ok(())
            }
            AgentEvent::ConversationLost => {
                // A start without it is a different one, so waiting messages get their own
                // chance. A turn that was cut off still stops, because an agent that does
                // not remember it cannot continue it.
                self.run(
                    "UPDATE chats SET resume_id = NULL, losses = 0 WHERE id = ?1",
                    [&session.chat_id.0],
                )?;
                self.brief_again(&session.chat_id, dir)
            }
            AgentEvent::TurnStarted { by } => self.start_turn(session, by),
            AgentEvent::TurnEnded { reason, message } => {
                self.run(
                    "UPDATE chats SET losses = 0 WHERE id = ?1",
                    [&session.chat_id.0],
                )?;
                self.end_turn(&session.chat_id, reason, message)
            }
            AgentEvent::MessageTaken { id } => self.take_message(session, &id),
            AgentEvent::MessageReturned { id } => {
                if self.message_returned(&id)? {
                    Ok(())
                } else if self.is_recalled(&id)? || self.is_switching(&session.chat_id)? {
                    self.release_message(&id)
                } else {
                    self.take_message(session, &id)
                }
            }
            AgentEvent::MessageKept { id } => self.message_kept(&id),
            AgentEvent::MessageLost { id } => {
                // Given again it would be read, although the user no longer wants that.
                if self.message_returned(&id)? {
                    return Ok(());
                }
                self.run(
                    "UPDATE items SET session_id = NULL WHERE id = ?1 AND session_id = ?2 AND waiting",
                    [&id.0, &session.id],
                )?;
                Ok(())
            }
            AgentEvent::Send { input } => self.add_input(&session.id, &input),
            AgentEvent::Text {
                key,
                parent,
                thought,
                text,
            } => self.add_text(session, &key, parent.as_deref(), thought, &text),
            AgentEvent::TextDone { key } => self.edit_item(session, &key, |content| {
                if let ItemContent::AgentMessage(text) | ItemContent::Thought(text) = content {
                    text.complete = true;
                }
            }),
            AgentEvent::ShellOutput { key, text } => {
                let Some(mut item) = self.item_by_key(session, &key)? else {
                    return Ok(());
                };
                if let ItemContent::Shell(shell) = &mut item.content {
                    shell.output.push_str(&text);
                    self.put_appended(&item, &text)?;
                }
                Ok(())
            }
            AgentEvent::Item {
                key,
                parent,
                content,
            } => self.set_item(session, &key, parent.as_deref(), content),
            AgentEvent::Asked {
                key,
                parent,
                tool_call,
                content,
                // `let_through` has looked at these.
                acts: _,
            } => {
                let turn = self.running_turn(&session.chat_id)?;
                let request = Request {
                    id: RequestId(new_id()),
                    chat_id: session.chat_id.clone(),
                    turn_id: turn.map(|turn| turn.id),
                    subagent_id: self.id_by_key(session, parent.as_deref())?,
                    tool_call_id: self.id_by_key(session, tool_call.as_deref())?,
                    created_at: self.now,
                    content,
                    state: RequestState::Open,
                };
                self.put_request(&request)?;
                self.run(
                    "UPDATE requests SET session_id = ?2, agent_key = ?3 WHERE id = ?1",
                    [&request.id.0, &session.id, &key],
                )?;
                Ok(())
            }
            AgentEvent::Withdrawn { key } => self.withdraw(
                "open AND session_id = ?1 AND agent_key = ?2",
                &[&session.id, &key],
            ),
            AgentEvent::Context { usage } => {
                if let Some(mut chat) = self.chat(&session.chat_id)? {
                    chat.context = Some(usage);
                    self.put_chat(&chat)?;
                }
                Ok(())
            }
        }
    }

    fn start_turn(&self, session: &Session, by: TurnStart) -> Result<()> {
        // Only one turn can run, so an end that never came is implied here.
        self.end_turn(&session.chat_id, TurnEndReason::Finished, None)?;
        self.turn_with_brief(session)?;
        self.run(
            "UPDATE chats SET recover = 0 WHERE id = ?1",
            [&session.chat_id.0],
        )?;
        self.put_turn(&Turn {
            id: TurnId(new_id()),
            chat_id: session.chat_id.clone(),
            agent_id: session.agent_id.clone(),
            started_by: by,
            started_at: self.now,
            end: None,
        })
    }

    fn end_turn(
        &self,
        chat: &ChatId,
        reason: TurnEndReason,
        message: Option<String>,
    ) -> Result<()> {
        let Some(mut turn) = self.running_turn(chat)? else {
            return Ok(());
        };
        // A subagent can go on after a normal end, and still needs its answer.
        let condition = if reason == TurnEndReason::Finished {
            "open AND chat_id = ?1 AND value ->> 'turnId' = ?2 AND value ->> 'subagentId' IS NULL"
        } else {
            "open AND chat_id = ?1 AND value ->> 'turnId' = ?2"
        };
        self.withdraw(condition, &[&chat.0, &turn.id.0])?;
        let unfinished: Vec<Item> = self.many(
            "SELECT value FROM items WHERE chat_id = ?1 AND unfinished
                 AND value ->> 'turnId' = ?2 ORDER BY position",
            [&chat.0, &turn.id.0],
        )?;
        for mut item in unfinished {
            let ends_with_turn = match &item.content {
                // Shells are meant to go on without the turn.
                ItemContent::Shell(_) => false,
                // After a normal end, tools and subagents can go on in the background.
                // The agent then says itself when they end.
                ItemContent::AgentMessage(_) | ItemContent::Thought(_)
                    if item.parent_id.is_none() =>
                {
                    true
                }
                _ => reason != TurnEndReason::Finished,
            };
            if ends_with_turn {
                stop(&mut item.content);
                self.put_agent_item(&item)?;
            }
        }
        turn.end = Some(TurnEnd {
            reason,
            at: self.now,
            message,
        });
        self.put_turn(&turn)
    }

    fn take_message(&self, session: &Session, id: &ItemId) -> Result<()> {
        let Some(mut item) = self.item(id)? else {
            return Ok(());
        };
        let ItemContent::UserMessage(message) = &mut item.content else {
            return Ok(());
        };
        if item.chat_id != session.chat_id || message.delivery == Delivery::Delivered {
            return Ok(());
        }
        message.delivery = Delivery::Delivered;
        let next = self.next_position(&item.chat_id)?;
        if item.position + 1 != next {
            item.position = next;
        }
        item.turn_id = self.running_turn(&item.chat_id)?.map(|turn| turn.id);
        self.put_item(&item)?;
        self.run("UPDATE items SET waiting = 0 WHERE id = ?1", [&id.0])?;
        self.message_kept(id)?;
        self.brief_arrived(id)?;
        self.news_arrived(&item.chat_id, id)
    }

    fn id_by_key(&self, session: &Session, key: Option<&str>) -> Result<Option<ItemId>> {
        let Some(key) = key else { return Ok(None) };
        Ok(self
            .sql
            .prepare_cached("SELECT id FROM items WHERE session_id = ?1 AND agent_key = ?2")?
            .query_row([&session.id, key], |row| Ok(ItemId(row.get(0)?)))
            .optional()?)
    }

    fn item_by_key(&self, session: &Session, key: &str) -> Result<Option<Item>> {
        self.one(
            "SELECT value FROM items WHERE session_id = ?1 AND agent_key = ?2",
            [&session.id, key],
        )
    }

    /// Saves an item from the agent, and remembers whether it can still change.
    fn put_agent_item(&self, item: &Item) -> Result<()> {
        self.put_item(item)?;
        self.run(
            "UPDATE items SET unfinished = ?2 WHERE id = ?1",
            params![item.id.0, is_unfinished(&item.content)],
        )?;
        Ok(())
    }

    fn set_item(
        &self,
        session: &Session,
        key: &str,
        parent: Option<&str>,
        content: ItemContent,
    ) -> Result<()> {
        if let Some(mut item) = self.item_by_key(session, key)? {
            item.content = content;
            return self.put_agent_item(&item);
        }
        let turn = self.running_turn(&session.chat_id)?;
        let item = Item {
            id: ItemId(new_id()),
            chat_id: session.chat_id.clone(),
            turn_id: turn.map(|turn| turn.id),
            parent_id: self.id_by_key(session, parent)?,
            position: self.next_position(&session.chat_id)?,
            created_at: self.now,
            content,
        };
        self.put_agent_item(&item)?;
        self.run(
            "UPDATE items SET session_id = ?2, agent_key = ?3 WHERE id = ?1",
            [&item.id.0, &session.id, key],
        )?;
        Ok(())
    }

    fn edit_item(
        &self,
        session: &Session,
        key: &str,
        edit: impl FnOnce(&mut ItemContent),
    ) -> Result<()> {
        if let Some(mut item) = self.item_by_key(session, key)? {
            edit(&mut item.content);
            self.put_agent_item(&item)?;
        }
        Ok(())
    }

    fn add_text(
        &self,
        session: &Session,
        key: &str,
        parent: Option<&str>,
        thought: bool,
        text: &str,
    ) -> Result<()> {
        if let Some(mut item) = self.item_by_key(session, key)? {
            if let ItemContent::AgentMessage(old) | ItemContent::Thought(old) = &mut item.content {
                old.text.push_str(text);
                self.put_appended(&item, text)?;
            }
            return Ok(());
        }
        let content = AgentText {
            text: text.to_owned(),
            attachments: Vec::new(),
            complete: false,
        };
        let content = if thought {
            ItemContent::Thought(content)
        } else {
            ItemContent::AgentMessage(content)
        };
        self.set_item(session, key, parent, content)
    }

    // Requests

    fn withdraw(&self, condition: &str, values: &[&String]) -> Result<()> {
        let requests: Vec<Request> = self.many(
            &format!("SELECT value FROM requests WHERE {condition}"),
            rusqlite::params_from_iter(values),
        )?;
        for mut request in requests {
            request.state = RequestState::Withdrawn;
            self.put_request(&request)?;
        }
        Ok(())
    }

    /// The process that asked, and its own name for the request.
    pub fn request_source(&self, id: &RequestId) -> Result<(Session, String)> {
        let (session, key): (String, String) = self.sql.query_row(
            "SELECT session_id, agent_key FROM requests WHERE id = ?1",
            [&id.0],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        let session = self
            .session("id = ?1", &session)?
            .context("the session is missing")?;
        Ok((session, key))
    }

    // Status

    pub fn chat_status(&self, chat: &ChatId) -> Result<ChatStatus> {
        let id = [&chat.0];
        Ok(
            if self.exists("SELECT 1 FROM requests WHERE chat_id = ?1 AND open", id)?
                || self.is_held_back(chat)?
            {
                ChatStatus::NeedsYou
            } else if self.exists("SELECT 1 FROM chats WHERE id = ?1 AND failed", id)? {
                ChatStatus::Failed
            } else if self.running_turn(chat)?.is_some() || self.needs_agent(chat)? {
                ChatStatus::Working
            } else {
                ChatStatus::Idle
            },
        )
    }

    pub fn refresh_status(&self, id: &ChatId) -> Result<()> {
        let Some(mut chat) = self.chat(id)? else {
            return Ok(());
        };
        let status = self.chat_status(id)?;
        if chat.status != status {
            chat.status = status;
            chat.updated_at = self.now;
            self.put_chat(&chat)?;
            if let Some(task) = &chat.task_id {
                self.refresh_task(task)?;
            }
        }
        Ok(())
    }

    // Endings

    /// Settles everything after an agent's process ended. If it was cut off, it gets
    /// one new start. After a second time in a row, the user has to step in.
    pub fn session_ended(
        &self,
        session: &Session,
        detail: &str,
        drivers: &Drivers,
        dir: &DataDir,
    ) -> Result<()> {
        let was_recovering = self.exists(
            "SELECT 1 FROM chats WHERE id = ?1 AND recover",
            [&session.chat_id.0],
        )?;
        self.all_returned(session)?;
        let was_running = was_recovering || self.running_turn(&session.chat_id)?.is_some();
        let was_cut_off = was_running || self.needs_agent(&session.chat_id)?;

        self.withdraw("open AND session_id = ?1", &[&session.id])?;
        self.end_turn(&session.chat_id, TurnEndReason::AgentLost, None)?;
        let unfinished: Vec<Item> = self.many(
            "SELECT value FROM items WHERE session_id = ?1 AND unfinished ORDER BY position",
            [&session.id],
        )?;
        for mut item in unfinished {
            stop(&mut item.content);
            self.put_agent_item(&item)?;
        }
        self.run("UPDATE sessions SET live = 0 WHERE id = ?1", [&session.id])?;
        self.run("DELETE FROM inputs WHERE session_id = ?1", [&session.id])?;

        if let Some(chat) = self.chat(&session.chat_id)?
            && chat.next_agent_id.is_some()
        {
            return self.switch_now(chat, was_running, drivers, dir);
        }
        if was_cut_off {
            self.after_loss(session, was_running, detail)?;
        }
        self.refresh_status(&session.chat_id)
    }

    fn after_loss(&self, session: &Session, was_running: bool, detail: &str) -> Result<()> {
        let chat = &session.chat_id;
        let (losses, can_resume): (u32, bool) = self.sql.query_row(
            "SELECT losses, resume_id IS NOT NULL FROM chats WHERE id = ?1",
            [&chat.0],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        let gives_up = losses > 0 || (was_running && !can_resume);
        self.run(
            "UPDATE chats SET losses = losses + 1, failed = ?2, recover = ?3 WHERE id = ?1",
            params![chat.0, gives_up, was_running && !gives_up],
        )?;
        let (level, text) = if gives_up {
            let mut text = "The agent stopped and could not continue by itself. \
                            Send a message to try again."
                .to_owned();
            if !detail.is_empty() {
                text.push_str("\n\n");
                text.push_str(detail);
            }
            (NoticeLevel::Error, text)
        } else {
            let text = "The agent was interrupted and is starting again.".to_owned();
            (NoticeLevel::Warning, text)
        };
        self.set_item(
            session,
            &format!("skipper-{}", new_id()),
            None,
            ItemContent::Notice(Notice { level, text }),
        )
    }
}

/// Joins text that arrived in small pieces, so that each batch is one event per text.
fn merge_text(events: Vec<AgentEvent>) -> Vec<AgentEvent> {
    let mut merged: Vec<AgentEvent> = Vec::with_capacity(events.len());
    for event in events {
        match (merged.last_mut(), &event) {
            (
                Some(AgentEvent::Text { key, text, .. }),
                AgentEvent::Text {
                    key: next_key,
                    text: next,
                    ..
                },
            )
            | (
                Some(AgentEvent::ShellOutput { key, text }),
                AgentEvent::ShellOutput {
                    key: next_key,
                    text: next,
                },
            ) if key == next_key => text.push_str(next),
            _ => merged.push(event),
        }
    }
    merged
}

fn is_unfinished(content: &ItemContent) -> bool {
    match content {
        ItemContent::AgentMessage(text) | ItemContent::Thought(text) => !text.complete,
        ItemContent::ToolCall(call) => {
            matches!(call.status, ToolStatus::Pending | ToolStatus::Running)
        }
        ItemContent::Subagent(subagent) => subagent.status == WorkStatus::Running,
        ItemContent::Shell(shell) => shell.status == WorkStatus::Running,
        _ => false,
    }
}

fn stop(content: &mut ItemContent) {
    match content {
        ItemContent::AgentMessage(text) | ItemContent::Thought(text) => text.complete = true,
        ItemContent::ToolCall(call) => call.status = ToolStatus::Failed,
        ItemContent::Subagent(subagent) => subagent.status = WorkStatus::Stopped,
        ItemContent::Shell(shell) => shell.status = WorkStatus::Stopped,
        _ => {}
    }
}
