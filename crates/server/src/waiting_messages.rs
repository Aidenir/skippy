//! Changes and removes messages that the agent has not taken in yet. A running agent may
//! hold such a message already, and has to give it back first.

use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Result;
use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};
use skipper_protocol::{
    Attachment, Change, ChatId, Command, CommandCall, CommandId, CommandOutcome, Delivery,
    DeviceId, FailureReason, Item, ItemContent, ItemId, ItemRemoved, Sender, UserMessage,
};

use crate::agent_events::Session;
use crate::attachments::MAX_PER_MESSAGE;
use crate::chats::{failed, not_yet};
use crate::driver::Drivers;
use crate::runner::Server;
use crate::store::{Tx, new_id, to_json};

const CHECK_EVERY: Duration = Duration::from_millis(30);
const MAX_WAIT: Duration = Duration::from_secs(20);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Edited {
    text: String,
    attachments: Vec<Attachment>,
}

/// What the message becomes. Nothing means that it goes away.
type Wish = Option<Edited>;

/// What came of a change right away.
pub enum Step {
    Answered(CommandOutcome),
    /// The agent was asked for the message.
    Asked(ChatId),
}

fn too_late() -> CommandOutcome {
    failed(
        FailureReason::WrongState,
        "The agent has read that message already.",
    )
}

fn invalid(message: &str) -> Step {
    Step::Answered(failed(FailureReason::Invalid, message))
}

/// The item, if it is a message that still waits.
fn waiting(item: Option<Item>) -> Option<(Item, UserMessage)> {
    let item = item?;
    match &item.content {
        ItemContent::UserMessage(message) if message.delivery == Delivery::Waiting => {
            let message = message.clone();
            Some((item, message))
        }
        _ => None,
    }
}

impl Server {
    /// Runs `EditMessage` or `RemoveMessage`. Nothing means that the device was removed.
    pub fn change_waiting(
        self: &Arc<Self>,
        device: &DeviceId,
        call: &CommandCall,
    ) -> Result<Option<Step>> {
        let step = self.store.write(|tx| {
            if !tx.is_paired(device)? {
                return Ok(None);
            }
            if let Some(outcome) = tx.earlier_outcome(device, &call.id)? {
                return Ok(Some(Step::Answered(outcome)));
            }
            // Sent again after the app was gone for a moment.
            if let Some(chat) = tx.waiting_wish(device, &call.id)? {
                return Ok(Some(Step::Asked(chat)));
            }
            let step = tx.change_waiting(device, call, &self.drivers)?;
            if let Step::Answered(outcome) = &step {
                tx.save_outcome(device, &call.id, outcome)?;
            }
            Ok(Some(step))
        })?;
        if let Some(Step::Asked(chat)) = &step {
            self.wake(chat);
        }
        Ok(step)
    }

    /// Waits for what the agent does with a message that it was asked for. The change goes
    /// on without this. Nothing means that the device was removed.
    pub async fn waiting_changed(
        &self,
        device: &DeviceId,
        id: &CommandId,
    ) -> Result<Option<CommandOutcome>> {
        let since = Instant::now();
        loop {
            tokio::time::sleep(CHECK_EVERY).await;
            let (is_paired, outcome) = self
                .store
                .read(|tx| Ok((tx.is_paired(device)?, tx.earlier_outcome(device, id)?)))?;
            if !is_paired || outcome.is_some() {
                return Ok(outcome.filter(|_| is_paired));
            }
            if since.elapsed() > MAX_WAIT {
                // It still happens if the agent gives the message back later.
                let outcome = failed(
                    FailureReason::Internal,
                    "The agent has not given the message back yet.",
                );
                return Ok(Some(outcome));
            }
        }
    }
}

impl Tx<'_> {
    fn waiting_wish(&self, device: &DeviceId, command: &CommandId) -> Result<Option<ChatId>> {
        Ok(self
            .sql
            .query_row(
                "SELECT items.chat_id FROM wishes JOIN items ON items.id = wishes.item_id
                 WHERE wishes.device_id = ?1 AND wishes.command_id = ?2",
                [&device.0, &command.0],
                |row| Ok(ChatId(row.get(0)?)),
            )
            .optional()?)
    }

    fn change_waiting(
        &self,
        device: &DeviceId,
        call: &CommandCall,
        drivers: &Drivers,
    ) -> Result<Step> {
        let command = &call.command;
        let id = match command {
            Command::EditMessage(edit) => &edit.item_id,
            Command::RemoveMessage(remove) => &remove.item_id,
            _ => return Ok(Step::Answered(not_yet())),
        };
        let item = self.item(id)?;
        if item.is_none() {
            return Ok(Step::Answered(failed(
                FailureReason::NotFound,
                "That message does not exist.",
            )));
        }
        let Some((item, message)) = waiting(item) else {
            return Ok(Step::Answered(too_late()));
        };
        if message.sender != Sender::User {
            return Ok(invalid("Only your own messages can be changed."));
        }
        let wish = match command {
            Command::EditMessage(edit) => {
                if edit.text.trim().is_empty() && edit.attachments.is_empty() {
                    return Ok(invalid("The message is empty."));
                }
                if edit.attachments.len() > MAX_PER_MESSAGE {
                    return Ok(invalid("That is too many files for one message."));
                }
                let agent = self
                    .chat(&item.chat_id)?
                    .and_then(|chat| drivers.find(&chat.agent_id));
                let takes_files = agent.is_some_and(|agent| agent.agent().abilities.attachments);
                if !edit.attachments.is_empty() && !takes_files {
                    return Ok(Step::Answered(not_yet()));
                }
                let Some(attachments) = self.uploaded(&edit.attachments, Some(id))? else {
                    return Ok(Step::Answered(failed(
                        FailureReason::NotFound,
                        "A file did not arrive. Attach it again.",
                    )));
                };
                Some(Edited {
                    text: edit.text.clone(),
                    attachments,
                })
            }
            _ => None,
        };

        let session = self.live_session(&item.chat_id)?;
        let has_it = |session: &Session| {
            self.exists(
                "SELECT 1 FROM items WHERE id = ?1 AND session_id = ?2",
                [&id.0, &session.id],
            )
        };
        let session = match session {
            Some(session) if has_it(&session)? => session,
            _ => {
                self.fulfil(item, message, &wish)?;
                return Ok(Step::Answered(CommandOutcome::Done));
            }
        };
        let driver = drivers.get(&session.agent_id)?;
        let Some(input) = driver.take_back(&session.driver_state, &self.given_as(id)?) else {
            return Ok(Step::Answered(not_yet()));
        };
        let is_asked = self.exists(
            "SELECT 1 FROM items WHERE id = ?1 AND wish IS NOT NULL",
            [&id.0],
        )?;
        self.run(
            "UPDATE items SET wish = ?2 WHERE id = ?1",
            [&id.0, &to_json(&wish)?],
        )?;
        self.run(
            "INSERT INTO wishes (device_id, command_id, item_id, wish) VALUES (?1, ?2, ?3, ?4)",
            [&device.0, &call.id.0, &id.0, &to_json(&wish)?],
        )?;
        if !is_asked {
            self.add_input(&session.id, &input)?;
        }
        Ok(Step::Asked(item.chat_id))
    }

    /// The id by which the agent knows a message.
    pub(crate) fn given_as(&self, id: &ItemId) -> Result<ItemId> {
        let given: Option<String> =
            self.sql
                .query_row("SELECT given_as FROM items WHERE id = ?1", [&id.0], |row| {
                    row.get(0)
                })?;
        Ok(given.map_or_else(|| id.clone(), ItemId))
    }

    /// The message that the agent means. Nothing for an id from before a change.
    pub(crate) fn message_given_as(&self, given: &ItemId) -> Result<Option<ItemId>> {
        Ok(self
            .sql
            .prepare_cached(
                "SELECT id FROM items WHERE given_as = ?1 OR (id = ?1 AND given_as IS NULL)",
            )?
            .query_row([&given.0], |row| Ok(ItemId(row.get(0)?)))
            .optional()?)
    }

    /// Gives every command that waits for this message its outcome, after what was done.
    fn settle_wishes(&self, id: &ItemId, done: Option<&Wish>) -> Result<()> {
        let mut statement = self
            .sql
            .prepare_cached("SELECT device_id, command_id, wish FROM wishes WHERE item_id = ?1")?;
        let rows = statement.query_map([&id.0], |row| {
            Ok((
                DeviceId(row.get(0)?),
                CommandId(row.get(1)?),
                row.get::<_, String>(2)?,
            ))
        })?;
        for row in rows.collect::<rusqlite::Result<Vec<_>>>()? {
            let (device, command, wish) = row;
            let wish: Wish = serde_json::from_str(&wish)?;
            // A message that is gone needs no other change.
            let outcome = match done {
                Some(None) => CommandOutcome::Done,
                Some(done) if *done == wish => CommandOutcome::Done,
                _ => too_late(),
            };
            self.save_outcome(&device, &command, &outcome)?;
        }
        self.run("DELETE FROM wishes WHERE item_id = ?1", [&id.0])?;
        Ok(())
    }

    /// The agent no longer has the message. Returns whether the user had asked for that.
    pub(crate) fn message_returned(&self, id: &ItemId) -> Result<bool> {
        let wish: Option<Wish> = self.one(
            "SELECT wish FROM items WHERE id = ?1 AND wish IS NOT NULL",
            [&id.0],
        )?;
        let (Some(wish), Some((item, message))) = (wish, waiting(self.item(id)?)) else {
            return Ok(false);
        };
        self.fulfil(item, message, &wish)?;
        Ok(true)
    }

    /// The agent keeps the message, so the user's wish came too late.
    pub(crate) fn message_kept(&self, id: &ItemId) -> Result<()> {
        self.run("UPDATE items SET wish = NULL WHERE id = ?1", [&id.0])?;
        self.settle_wishes(id, None)
    }

    /// An agent that is gone cannot hold on to a message.
    pub(crate) fn all_returned(&self, session: &Session) -> Result<()> {
        let items: Vec<Item> = self.many(
            "SELECT value FROM items WHERE session_id = ?1 AND waiting AND wish IS NOT NULL",
            [&session.id],
        )?;
        for item in items {
            self.message_returned(&item.id)?;
        }
        Ok(())
    }

    fn fulfil(&self, mut item: Item, mut message: UserMessage, wish: &Wish) -> Result<()> {
        // Files that the message no longer carries are forgotten with the other old ones.
        self.run(
            "UPDATE attachments SET item_id = NULL, created_at = ?2 WHERE item_id = ?1",
            rusqlite::params![item.id.0, self.now as i64],
        )?;
        self.settle_wishes(&item.id, Some(wish))?;
        let Some(edited) = wish else {
            return self.remove_item(&item);
        };
        self.attach(&item.id, &edited.attachments)?;
        message.text = edited.text.clone();
        message.attachments = edited.attachments.clone();
        item.content = ItemContent::UserMessage(message);
        self.put_item(&item)?;
        // It is handed over again.
        self.run(
            "UPDATE items SET session_id = NULL, wish = NULL, given_as = ?2 WHERE id = ?1",
            [&item.id.0, &new_id()],
        )?;
        Ok(())
    }

    fn remove_item(&self, item: &Item) -> Result<()> {
        self.run("DELETE FROM items WHERE id = ?1", [&item.id.0])?;
        self.run("DELETE FROM events WHERE step_of = ?1", [&item.id.0])?;
        let change = Change::ItemRemoved(ItemRemoved {
            chat_id: item.chat_id.clone(),
            item_id: item.id.clone(),
        });
        self.append(&change, None)?;
        self.refresh_status(&item.chat_id)
    }
}
