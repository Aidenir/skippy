//! What clients can ask for.

use std::collections::HashSet;
use std::path::Path;

use anyhow::Result;
use rusqlite::params;
use skipper_protocol::{
    Answer, AnswerRequest, Chat, ChatCreated, ChatId, ChatItems, ChatStatus, Command, CommandCall,
    CommandOutcome, CreateChat, Delivery, DeviceId, Devices, Failure, FailureReason, Item,
    ItemContent, ItemId, MessageSaved, Query, QueryOutcome, RequestContent, RequestState,
    SendMessage, UserMessage,
};

use crate::driver::Drivers;
use crate::store::{Tx, new_id};

const MAX_ITEMS: u32 = 200;
const MAX_TITLE_CHARS: usize = 80;
const COMMAND_MEMORY_MS: u64 = 7 * 24 * 60 * 60 * 1000;

fn failed(reason: FailureReason, message: &str) -> CommandOutcome {
    CommandOutcome::Failed(Failure {
        reason,
        message: message.to_owned(),
    })
}

/// For what the connection format has, but this server does not do yet.
pub(crate) fn not_yet() -> CommandOutcome {
    failed(
        FailureReason::Unsupported,
        "This server cannot do that yet.",
    )
}

fn no_chat() -> CommandOutcome {
    failed(FailureReason::NotFound, "That chat does not exist.")
}

/// The chat whose agent may now have something to do.
pub type Affected = Option<ChatId>;

impl Tx<'_> {
    /// Runs a command once. Sent again, it returns the first outcome.
    pub fn run_command(
        &self,
        device: &DeviceId,
        call: &CommandCall,
        drivers: &Drivers,
    ) -> Result<(CommandOutcome, Affected)> {
        let earlier = self.one(
            "SELECT outcome FROM commands WHERE device_id = ?1 AND id = ?2",
            [&device.0, &call.id.0],
        )?;
        if let Some(outcome) = earlier {
            return Ok((outcome, None));
        }
        // Saved first, because removing a device also removes its commands.
        let outcome_json = |outcome: &CommandOutcome| serde_json::to_string(outcome);
        self.run(
            "INSERT INTO commands (device_id, id, at, outcome) VALUES (?1, ?2, ?3, ?4)",
            params![
                device.0,
                call.id.0,
                self.now as i64,
                outcome_json(&CommandOutcome::Done)?
            ],
        )?;
        let (outcome, affected) = self.execute(&call.command, drivers)?;
        self.run(
            "UPDATE commands SET outcome = ?3 WHERE device_id = ?1 AND id = ?2",
            params![device.0, call.id.0, outcome_json(&outcome)?],
        )?;
        Ok((outcome, affected))
    }

    pub fn forget_old_commands(&self) -> Result<()> {
        self.run(
            "DELETE FROM commands WHERE at < ?1",
            [self.now.saturating_sub(COMMAND_MEMORY_MS) as i64],
        )?;
        Ok(())
    }

    fn execute(&self, command: &Command, drivers: &Drivers) -> Result<(CommandOutcome, Affected)> {
        match command {
            Command::CreateChat(create) => Ok((self.create_chat(create, drivers)?, None)),
            Command::RenameChat(rename) => {
                let title = short_title(&rename.title);
                if title.is_empty() {
                    let outcome = failed(FailureReason::Invalid, "A title cannot be empty.");
                    return Ok((outcome, None));
                }
                let outcome = self.edit_chat(&rename.chat_id, |chat| chat.title = title)?;
                Ok((outcome, None))
            }
            Command::ArchiveChat(archive) => {
                let outcome =
                    self.edit_chat(&archive.chat_id, |chat| chat.archived = archive.archived)?;
                Ok((outcome, Some(archive.chat_id.clone())))
            }
            Command::SendMessage(send) => {
                Ok((self.save_message(send)?, Some(send.chat_id.clone())))
            }
            Command::Interrupt(interrupt) => {
                let outcome = self.interrupt(&interrupt.chat_id, drivers)?;
                Ok((outcome, Some(interrupt.chat_id.clone())))
            }
            Command::AnswerRequest(answer) => self.answer_request(answer, drivers),
            Command::RemoveDevice(remove) => {
                let outcome = if self.remove_device(&remove.device_id)? {
                    CommandOutcome::Done
                } else {
                    failed(FailureReason::NotFound, "That device is not paired.")
                };
                Ok((outcome, None))
            }
            Command::CreateProject(command) => Ok((self.create_project(command)?, None)),
            Command::EditProject(command) => Ok((self.edit_project(command)?, None)),
            Command::AddRepository(command) => Ok((self.add_repository(command)?, None)),
            Command::RemoveRepository(command) => Ok((self.remove_repository(command)?, None)),
            Command::TrustRepository(command) => Ok((self.trust_repository(command)?, None)),
            Command::CreateTask(command) => Ok((self.create_task(command)?, None)),
            Command::EditTask(command) => Ok((self.edit_task(command)?, None)),
            Command::StartTask(command) => Ok((self.start_task(command)?, None)),
            Command::CloseTask(command) => Ok((self.close_task(command)?, None)),
            Command::RemoveWorktree(command) => Ok((self.remove_worktree(command)?, None)),
            Command::AddPullRequest(command) => Ok((self.add_pull_request(command)?, None)),
            Command::MergePullRequest(command) => Ok((self.merge_pull_request(command)?, None)),
            Command::OpenTerminal(command) => Ok((self.open_terminal(command)?, None)),
            Command::ResizeTerminal(command) => Ok((self.resize_terminal(command)?, None)),
            Command::CloseTerminal(command) => Ok((self.close_terminal(command)?, None)),
            Command::ConnectLinear(_) | Command::DisconnectLinear | Command::UpdateServer => {
                Ok((not_yet(), None))
            }
        }
    }

    fn create_chat(&self, create: &CreateChat, drivers: &Drivers) -> Result<CommandOutcome> {
        if create.project_id.is_some() || create.task_id.is_some() {
            return Ok(not_yet());
        }
        if drivers.find(&create.agent_id).is_none() {
            return Ok(failed(
                FailureReason::NotFound,
                "This server does not have that agent.",
            ));
        }
        let folder = Path::new(&create.folder);
        if !folder.is_absolute() || !folder.is_dir() {
            return Ok(failed(
                FailureReason::Invalid,
                "That folder does not exist on the server.",
            ));
        }
        let chat = Chat {
            id: ChatId(new_id()),
            project_id: None,
            task_id: None,
            title: create.title.as_deref().map(short_title).unwrap_or_default(),
            agent_id: create.agent_id.clone(),
            folder: create.folder.clone(),
            status: ChatStatus::Idle,
            archived: false,
            context: None,
            created_at: self.now,
            updated_at: self.now,
        };
        self.put_chat(&chat)?;
        Ok(CommandOutcome::ChatCreated(ChatCreated {
            chat_id: chat.id,
        }))
    }

    fn edit_chat(&self, id: &ChatId, edit: impl FnOnce(&mut Chat)) -> Result<CommandOutcome> {
        let Some(mut chat) = self.chat(id)? else {
            return Ok(no_chat());
        };
        edit(&mut chat);
        self.put_chat(&chat)?;
        Ok(CommandOutcome::Done)
    }

    fn save_message(&self, send: &SendMessage) -> Result<CommandOutcome> {
        let Some(mut chat) = self.chat(&send.chat_id)? else {
            return Ok(no_chat());
        };
        if send.text.trim().is_empty() {
            return Ok(failed(FailureReason::Invalid, "The message is empty."));
        }
        let item = Item {
            id: ItemId(new_id()),
            chat_id: chat.id.clone(),
            turn_id: None,
            parent_id: None,
            position: self.next_position(&chat.id)?,
            created_at: self.now,
            content: ItemContent::UserMessage(UserMessage {
                text: send.text.clone(),
                delivery: Delivery::Waiting,
            }),
        };
        self.put_item(&item)?;
        self.run("UPDATE items SET waiting = 1 WHERE id = ?1", [&item.id.0])?;
        // The user is here, so the agent gets a fresh chance.
        self.run(
            "UPDATE chats SET failed = 0, losses = 0 WHERE id = ?1",
            [&chat.id.0],
        )?;
        if chat.title.is_empty() {
            chat.title = short_title(&send.text);
        }
        chat.archived = false;
        chat.updated_at = self.now;
        chat.status = self.chat_status(&chat.id)?;
        self.put_chat(&chat)?;
        Ok(CommandOutcome::MessageSaved(MessageSaved {
            item_id: item.id,
        }))
    }

    fn interrupt(&self, id: &ChatId, drivers: &Drivers) -> Result<CommandOutcome> {
        let Some(chat) = self.chat(id)? else {
            return Ok(no_chat());
        };
        let (Some(session), Some(_)) = (self.live_session(id)?, self.running_turn(id)?) else {
            return Ok(failed(
                FailureReason::WrongState,
                "The agent is not working right now.",
            ));
        };
        match drivers.find(&chat.agent_id) {
            Some(driver) if driver.agent().abilities.interrupt => {
                self.add_input(&session.id, &driver.interrupt(&session.driver_state))?;
                Ok(CommandOutcome::Done)
            }
            _ => Ok(failed(
                FailureReason::Unsupported,
                "This agent cannot be interrupted.",
            )),
        }
    }

    fn answer_request(
        &self,
        command: &AnswerRequest,
        drivers: &Drivers,
    ) -> Result<(CommandOutcome, Affected)> {
        let Some(mut request) = self.request(&command.request_id)? else {
            let outcome = failed(FailureReason::NotFound, "That request does not exist.");
            return Ok((outcome, None));
        };
        if request.state != RequestState::Open {
            let outcome = failed(FailureReason::WrongState, "That request is already closed.");
            return Ok((outcome, None));
        }
        if !fits(&request.content, &command.answer) {
            let outcome = failed(
                FailureReason::Invalid,
                "That answer does not fit the request.",
            );
            return Ok((outcome, None));
        }
        let (session, key) = self.request_source(&request.id)?;
        let driver = drivers.get(&session.agent_id)?;
        let input = driver.answer(
            &session.driver_state,
            &key,
            &request.content,
            &command.answer,
        );
        self.add_input(&session.id, &input)?;
        request.state = RequestState::Answered(command.answer.clone());
        self.put_request(&request)?;
        self.refresh_status(&request.chat_id)?;
        Ok((CommandOutcome::Done, Some(request.chat_id)))
    }

    pub fn run_query(&self, device: &DeviceId, query: &Query) -> Result<QueryOutcome> {
        match query {
            Query::ChatItems(query) => {
                if self.chat(&query.chat_id)?.is_none() {
                    return Ok(QueryOutcome::Failed(Failure {
                        reason: FailureReason::NotFound,
                        message: "That chat does not exist.".into(),
                    }));
                }
                let limit = query.limit.clamp(1, MAX_ITEMS) as usize;
                let (items, has_more) = self.items(&query.chat_id, query.before, limit)?;
                let (turns, requests) =
                    self.around_items(&query.chat_id, &items, query.before.is_none())?;
                Ok(QueryOutcome::ChatItems(ChatItems {
                    chat_id: query.chat_id.clone(),
                    items,
                    turns,
                    requests,
                    has_more,
                }))
            }
            Query::FindTickets(query) => self.find_tickets(query),
            Query::Devices => Ok(QueryOutcome::Devices(Devices {
                devices: self.devices(Some(device))?,
            })),
        }
    }
}

fn short_title(text: &str) -> String {
    let line = text.trim().lines().next().unwrap_or_default().trim();
    if line.chars().count() <= MAX_TITLE_CHARS {
        return line.to_owned();
    }
    let cut: String = line.chars().take(MAX_TITLE_CHARS - 1).collect();
    format!("{}…", cut.trim_end())
}

fn fits(content: &RequestContent, answer: &Answer) -> bool {
    match (content, answer) {
        (RequestContent::Permission(permission), Answer::Permission(answer)) => permission
            .options
            .iter()
            .any(|option| option.id == answer.option_id),
        (RequestContent::Questions(asked), Answer::Questions(answered)) => {
            asked.questions.len() == answered.answers.len()
                && asked.questions.iter().all(|question| {
                    let mut answers = answered
                        .answers
                        .iter()
                        .filter(|answer| answer.question_id == question.id);
                    let (Some(answer), None) = (answers.next(), answers.next()) else {
                        return false;
                    };
                    let picked: HashSet<_> = answer.option_ids.iter().collect();
                    let has_text = answer.text.as_ref().is_some_and(|text| !text.is_empty());
                    picked.len() == answer.option_ids.len()
                        && (picked.len() <= 1 || question.allows_several)
                        && (!picked.is_empty() || has_text)
                        && (!has_text || question.allows_text)
                        && picked
                            .iter()
                            .all(|id| question.options.iter().any(|option| option.id == **id))
                })
        }
        _ => false,
    }
}
