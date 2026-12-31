//! What clients can ask for.

use std::collections::HashSet;
use std::path::Path;

use anyhow::{Result, bail};
use rusqlite::params;
use skipper_protocol::{
    AgentId, Answer, AnswerRequest, Attachment, Chat, ChatCreated, ChatId, ChatItems, ChatStatus,
    Command, CommandCall, CommandId, CommandOutcome, CreateChat, Delivery, DeviceId, Devices,
    EditChatSettings, Failure, FailureReason, Item, ItemContent, ItemId, MessageSaved,
    PermissionKind, PlanAnswer, Query, QueryOutcome, RequestContent, RequestState, SendMessage,
    Sender, UserMessage,
};

use crate::attachments::MAX_PER_MESSAGE;
use crate::driver::Drivers;
use crate::folders::expand;
use crate::paths::{DataDir, create_private_dir};
use crate::projects::no_agent;
use crate::settings::check;
use crate::store::{Tx, new_id, to_json};

const MAX_ITEMS: u32 = 200;
const MAX_TITLE_CHARS: usize = 80;
const COMMAND_MEMORY_MS: u64 = 7 * 24 * 60 * 60 * 1000;

pub(crate) fn failed(reason: FailureReason, message: &str) -> CommandOutcome {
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

/// The chats whose agents may now have something to do.
pub type Affected = Vec<ChatId>;

impl Tx<'_> {
    /// Runs a command once. Sent again, it returns the first outcome.
    pub fn run_command(
        &self,
        device: &DeviceId,
        call: &CommandCall,
        drivers: &Drivers,
        dir: &DataDir,
    ) -> Result<(CommandOutcome, Affected)> {
        if let Some(outcome) = self.earlier_outcome(device, &call.id)? {
            return Ok((outcome, Vec::new()));
        }
        // Saved first, because removing a device also removes its commands.
        self.remember_outcome(device, &call.id, &CommandOutcome::Done)?;
        let (outcome, affected) = self.execute(&call.command, drivers, dir)?;
        self.run(
            "UPDATE commands SET outcome = ?3 WHERE device_id = ?1 AND id = ?2",
            params![device.0, call.id.0, to_json(&outcome)?],
        )?;
        Ok((outcome, affected))
    }

    pub(crate) fn earlier_outcome(
        &self,
        device: &DeviceId,
        command: &CommandId,
    ) -> Result<Option<CommandOutcome>> {
        self.one(
            "SELECT outcome FROM commands WHERE device_id = ?1 AND id = ?2",
            [&device.0, &command.0],
        )
    }

    /// Does nothing if the command has an outcome already.
    pub(crate) fn remember_outcome(
        &self,
        device: &DeviceId,
        command: &CommandId,
        outcome: &CommandOutcome,
    ) -> Result<()> {
        self.run(
            "INSERT OR IGNORE INTO commands (device_id, id, at, outcome) VALUES (?1, ?2, ?3, ?4)",
            params![device.0, command.0, self.now as i64, to_json(outcome)?],
        )?;
        Ok(())
    }

    pub(crate) fn forget_outcome(&self, device: &DeviceId, command: &CommandId) -> Result<()> {
        self.run(
            "DELETE FROM commands WHERE device_id = ?1 AND id = ?2",
            params![device.0, command.0],
        )?;
        Ok(())
    }

    /// Replaces an outcome that was saved before.
    pub(crate) fn save_outcome(
        &self,
        device: &DeviceId,
        command: &CommandId,
        outcome: &CommandOutcome,
    ) -> Result<()> {
        self.run(
            "INSERT OR REPLACE INTO commands (device_id, id, at, outcome)
             VALUES (?1, ?2, ?3, ?4)",
            params![device.0, command.0, self.now as i64, to_json(outcome)?],
        )?;
        Ok(())
    }

    pub fn forget_old_commands(&self) -> Result<()> {
        self.run(
            "DELETE FROM commands WHERE at < ?1",
            [self.now.saturating_sub(COMMAND_MEMORY_MS) as i64],
        )?;
        Ok(())
    }

    fn execute(
        &self,
        command: &Command,
        drivers: &Drivers,
        dir: &DataDir,
    ) -> Result<(CommandOutcome, Affected)> {
        match command {
            Command::CreateChat(create) => {
                Ok((self.create_chat(create, drivers, dir)?, Vec::new()))
            }
            Command::RenameChat(rename) => {
                let title = short_title(&rename.title);
                if title.is_empty() {
                    let outcome = failed(FailureReason::Invalid, "A title cannot be empty.");
                    return Ok((outcome, Vec::new()));
                }
                let outcome = self.edit_chat(&rename.chat_id, |chat| chat.title = title)?;
                Ok((outcome, Vec::new()))
            }
            Command::ArchiveChat(archive) => {
                let outcome =
                    self.edit_chat(&archive.chat_id, |chat| chat.archived = archive.archived)?;
                Ok((outcome, vec![archive.chat_id.clone()]))
            }
            Command::SendMessage(send) => Ok((
                self.save_message(send, drivers)?,
                vec![send.chat_id.clone()],
            )),
            Command::EditChatSettings(edit) => {
                Ok((self.edit_chat_settings(edit, drivers)?, Vec::new()))
            }
            Command::SetStandingAnswer(command) => {
                Ok((self.set_standing_answer(command)?, Vec::new()))
            }
            Command::RemoveStandingAnswer(command) => {
                Ok((self.remove_standing_answer(command)?, Vec::new()))
            }
            Command::UploadAttachment(upload) => Ok((self.upload(upload, dir)?, Vec::new())),
            Command::Interrupt(interrupt) => {
                let outcome = self.interrupt(&interrupt.chat_id, drivers)?;
                Ok((outcome, vec![interrupt.chat_id.clone()]))
            }
            Command::AnswerRequest(answer) => self.answer_request(answer, drivers),
            Command::AnswerDecision(command) => self.answer_decision(command, drivers, dir),
            Command::SwitchAgent(command) => self.switch_agent(command, drivers, dir),
            Command::SaveFile(file) => Ok((self.save_file(file, dir)?, Vec::new())),
            Command::ContinueAutomaticWork(command) => {
                self.continue_automatic_work(&command.agent_id, drivers, dir)
            }
            // Handled where the server can wait for the agent.
            Command::CloneRepository(_) | Command::EditMessage(_) | Command::RemoveMessage(_) => {
                Ok((not_yet(), Vec::new()))
            }
            Command::RemoveDevice(remove) => {
                let outcome = if self.remove_device(&remove.device_id)? {
                    CommandOutcome::Done
                } else {
                    failed(FailureReason::NotFound, "That device is not paired.")
                };
                Ok((outcome, Vec::new()))
            }
            Command::EditSettings(command) => {
                Ok((self.edit_settings(command, drivers)?, Vec::new()))
            }
            Command::CreateProject(command) => {
                Ok((self.create_project(command, drivers, dir)?, Vec::new()))
            }
            Command::EditProject(command) => self.edit_project(command, drivers),
            Command::AddRepository(command) => Ok((self.add_repository(command)?, Vec::new())),
            Command::RemoveRepository(command) => self.remove_repository(command),
            Command::DismissOutsideMerge(command) => {
                Ok((self.dismiss_outside_merge(command)?, Vec::new()))
            }
            Command::SetRepositorySetup(command) => {
                Ok((self.set_repository_setup(command)?, Vec::new()))
            }
            Command::TrustRepository(command) => self.trust_repository(command),
            Command::CreateTask(command) => Ok((self.create_task(command)?, Vec::new())),
            Command::EditTask(command) => Ok((self.edit_task(command)?, Vec::new())),
            Command::StartTask(command) => self.start_task(command, drivers, dir),
            Command::CloseTask(command) => self.close_task(command),
            Command::RemoveWorktree(command) => Ok((self.remove_worktree(command)?, Vec::new())),
            Command::AddPullRequest(command) => Ok((self.add_pull_request(command)?, Vec::new())),
            Command::MergePullRequest(command) => {
                Ok((self.merge_pull_request(command)?, Vec::new()))
            }
            Command::OpenTerminal(command) => Ok((self.open_terminal(command)?, Vec::new())),
            Command::ResizeTerminal(command) => Ok((self.resize_terminal(command)?, Vec::new())),
            Command::CloseTerminal(command) => Ok((self.close_terminal(command)?, Vec::new())),
            // These wait for others on the internet, which a transaction must not.
            Command::ConnectLinear(_) | Command::DisconnectLinear | Command::UpdateServer => {
                bail!("this command does not run in a transaction")
            }
        }
    }

    fn create_chat(
        &self,
        create: &CreateChat,
        drivers: &Drivers,
        dir: &DataDir,
    ) -> Result<CommandOutcome> {
        if drivers.find(&create.agent_id).is_none() {
            return Ok(no_agent());
        }
        let settings = match &create.settings {
            Some(settings) => settings.clone(),
            None => self.default_settings(&create.agent_id)?,
        };
        if let Some(refusal) = check(&settings, &create.agent_id, drivers) {
            return Ok(refusal);
        }
        let folder;
        if let Some(task_id) = &create.task_id {
            let task = self.task(task_id)?;
            let task = task.filter(|task| Some(&task.project_id) == create.project_id.as_ref());
            let Some(task) = task else {
                return Ok(failed(
                    FailureReason::NotFound,
                    "That task does not exist in the project.",
                ));
            };
            let path = dir.task(&task.project_id, &task.id);
            create_private_dir(&path)?;
            folder = path.to_string_lossy().into_owned();
        } else if create.project_id.is_some() {
            return Ok(failed(
                FailureReason::Invalid,
                "A project has one chat of its own. Other chats belong to a task.",
            ));
        } else if let Some(given) = &create.folder {
            folder = expand(given);
        } else if let Some(start) = self.settings()?.start_folder {
            folder = start;
        } else {
            return Ok(failed(
                FailureReason::Invalid,
                "Choose the folder that new chats start in first.",
            ));
        }
        let path = Path::new(&folder);
        if !path.is_absolute() || !path.is_dir() {
            return Ok(failed(
                FailureReason::Invalid,
                "That folder does not exist on the server.",
            ));
        }
        let title = create.title.as_deref().map(short_title).unwrap_or_default();
        let mut chat = self.new_chat(&title, &create.agent_id, &folder)?;
        chat.settings = settings;
        chat.project_id = create.project_id.clone();
        chat.task_id = create.task_id.clone();
        self.put_chat(&chat)?;
        if let Some(task) = &chat.task_id {
            self.refresh_task(task)?;
        }
        Ok(CommandOutcome::ChatCreated(ChatCreated {
            chat_id: chat.id,
        }))
    }

    /// A chat that is not saved yet, and belongs to no project.
    pub(crate) fn new_chat(&self, title: &str, agent_id: &AgentId, folder: &str) -> Result<Chat> {
        Ok(Chat {
            id: ChatId(new_id()),
            project_id: None,
            task_id: None,
            title: title.to_owned(),
            agent_id: agent_id.clone(),
            next_agent_id: None,
            settings: self.default_settings(agent_id)?,
            folder: folder.to_owned(),
            status: ChatStatus::Idle,
            archived: false,
            context: None,
            created_at: self.now,
            updated_at: self.now,
        })
    }

    fn edit_chat_settings(
        &self,
        edit: &EditChatSettings,
        drivers: &Drivers,
    ) -> Result<CommandOutcome> {
        let Some(chat) = self.chat(&edit.chat_id)? else {
            return Ok(no_chat());
        };
        if let Some(refusal) = check(&edit.settings, &chat.agent_id, drivers) {
            return Ok(refusal);
        }
        self.edit_chat(&edit.chat_id, |chat| chat.settings = edit.settings.clone())
    }

    fn edit_chat(&self, id: &ChatId, edit: impl FnOnce(&mut Chat)) -> Result<CommandOutcome> {
        let Some(mut chat) = self.chat(id)? else {
            return Ok(no_chat());
        };
        edit(&mut chat);
        self.put_chat(&chat)?;
        Ok(CommandOutcome::Done)
    }

    fn save_message(&self, send: &SendMessage, drivers: &Drivers) -> Result<CommandOutcome> {
        let Some(chat) = self.chat(&send.chat_id)? else {
            return Ok(no_chat());
        };
        if send.text.trim().is_empty() && send.attachments.is_empty() {
            return Ok(failed(FailureReason::Invalid, "The message is empty."));
        }
        let agent = drivers.find(&chat.agent_id).map(|driver| driver.agent());
        if !send.attachments.is_empty() && !agent.is_some_and(|agent| agent.abilities.attachments) {
            return Ok(not_yet());
        }
        if send.attachments.len() > MAX_PER_MESSAGE {
            return Ok(failed(
                FailureReason::Invalid,
                "That is too many files for one message.",
            ));
        }
        let Some(attachments) = self.uploaded(&send.attachments, None)? else {
            return Ok(failed(
                FailureReason::NotFound,
                "A file did not arrive. Attach it again.",
            ));
        };
        let item_id = self.add_user_message(chat, &send.text, attachments, Sender::User)?;
        Ok(CommandOutcome::MessageSaved(MessageSaved { item_id }))
    }

    /// Saves a message for the chat's agent, which then has work to do.
    pub(crate) fn add_user_message(
        &self,
        mut chat: Chat,
        text: &str,
        attachments: Vec<Attachment>,
        sender: Sender,
    ) -> Result<ItemId> {
        let item = Item {
            id: ItemId(new_id()),
            chat_id: chat.id.clone(),
            turn_id: None,
            parent_id: None,
            position: self.next_position(&chat.id)?,
            created_at: self.now,
            content: ItemContent::UserMessage(UserMessage {
                text: text.to_owned(),
                attachments: attachments.clone(),
                sender,
                delivery: Delivery::Waiting,
            }),
        };
        self.put_item(&item)?;
        self.run("UPDATE items SET waiting = 1 WHERE id = ?1", [&item.id.0])?;
        self.attach(&item.id, &attachments)?;
        // The user is here, so the agent gets a fresh chance.
        self.run(
            "UPDATE chats SET failed = 0, losses = 0 WHERE id = ?1",
            [&chat.id.0],
        )?;
        if chat.title.is_empty() {
            chat.title = match (text.trim(), attachments.first()) {
                ("", Some(first)) => short_title(&first.name),
                _ => short_title(text),
            };
            self.name_project(&chat)?;
        }
        chat.archived = false;
        chat.updated_at = self.now;
        chat.status = self.chat_status(&chat.id)?;
        self.put_chat(&chat)?;
        if let Some(task) = &chat.task_id {
            self.refresh_task(task)?;
        }
        if let Some(project) = &chat.project_id {
            self.touch_project(project)?;
        }
        Ok(item.id)
    }

    /// A project without a title is called what its first message says.
    fn name_project(&self, chat: &Chat) -> Result<()> {
        let project = match &chat.project_id {
            Some(id) => self.project(id)?,
            None => None,
        };
        if let Some(mut project) = project
            && project.title.is_empty()
        {
            project.title = chat.title.clone();
            self.put_project(&project)?;
        }
        Ok(())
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
            return Ok((outcome, Vec::new()));
        };
        if request.state != RequestState::Open {
            let outcome = failed(FailureReason::WrongState, "That request is already closed.");
            return Ok((outcome, Vec::new()));
        }
        if !fits(&request.content, &command.answer) {
            let outcome = failed(
                FailureReason::Invalid,
                "That answer does not fit the request.",
            );
            return Ok((outcome, Vec::new()));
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
        if let Answer::Plan(PlanAnswer { approved: true, .. }) = &command.answer
            && let Some(mut chat) = self.chat(&request.chat_id)?
        {
            // The agent leaves its planning with this answer.
            chat.settings.plan_first = false;
            self.put_chat(&chat)?;
            self.told_plan_approved(&session)?;
        }
        if let (RequestContent::Permission(permission), Answer::Permission(answer)) =
            (&request.content, &command.answer)
            && let Some(option) = permission
                .options
                .iter()
                .find(|it| it.id == answer.option_id)
            && let Some(lasting) = &option.lasting
        {
            let allowed = matches!(
                option.kind,
                PermissionKind::AllowOnce | PermissionKind::AllowAlways
            );
            let answer = self.answer_lastingly(lasting, allowed, None)?;
            self.note_answer(&request.chat_id, &answer)?;
        }
        request.state = RequestState::Answered(command.answer.clone());
        self.put_request(&request)?;
        self.refresh_status(&request.chat_id)?;
        Ok((CommandOutcome::Done, vec![request.chat_id]))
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
            Query::Search(query) => self.search(query),
            Query::FindTickets(_) => bail!("this query does not run in a transaction"),
            // These read from the disk or from GitHub, not from the database.
            Query::FindFolders(_)
            | Query::FindFiles(_)
            | Query::ListFolder(_)
            | Query::ReadFile(_)
            | Query::AgentOptions(_)
            | Query::Attachment(_)
            | Query::ChangedFiles(_)
            | Query::FileChange(_) => Ok(QueryOutcome::Failed(Failure {
                reason: FailureReason::Unsupported,
                message: "This server cannot do that yet.".into(),
            })),
            Query::Devices => Ok(QueryOutcome::Devices(Devices {
                devices: self.devices(Some(device))?,
            })),
        }
    }
}

pub(crate) fn short_title(text: &str) -> String {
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
        (RequestContent::Plan(_), Answer::Plan(_)) => true,
        _ => false,
    }
}
