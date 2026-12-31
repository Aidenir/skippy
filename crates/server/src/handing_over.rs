//! How a project's own chat gives work to the agents of tasks, and looks at what they did.

use anyhow::{Context, Result};
use rusqlite::params;
use skipper_protocol::{
    AnswerPlace, AskedFirst, Attachment, Chat, ChatId, ChatStatus, CloseTask, Item, ItemContent,
    ProjectTask, Sender, TaskId, TaskStatus,
};

use crate::brief::shorten;
use crate::store::{Tx, to_json};

/// Goes before what the project's chat writes, so that nobody takes it for the user. The app
/// looks for these words.
const FROM_PROJECT: &str = "From the trip's chat:";
const MAX_READ_MESSAGE: usize = 2_000;
const MAX_READ: usize = 10_000;
const READ_AT_ONCE: u32 = 20;

/// Why a message did not reach a task, in words for the agent.
type Told<T> = Result<T, String>;

impl Tx<'_> {
    /// Files that the user attached in this chat, by name. Of several with one name, those
    /// in the newest message count.
    pub(crate) fn files_in_chat(
        &self,
        chat: &ChatId,
        names: &[&str],
    ) -> Result<Told<Vec<Attachment>>> {
        if names.is_empty() {
            return Ok(Ok(Vec::new()));
        }
        // One that waits can still be changed, and the agent has not seen it.
        let messages: Vec<Item> = self.many(
            "SELECT value FROM items
             WHERE chat_id = ?1 AND NOT waiting AND value ->> '$.content.type' = 'userMessage'
             ORDER BY position DESC",
            [&chat.0],
        )?;
        let mut found: Vec<Attachment> = Vec::new();
        for name in names {
            let fitting = messages.iter().find_map(|item| {
                let ItemContent::UserMessage(message) = &item.content else {
                    return None;
                };
                let files = message.attachments.iter();
                let files: Vec<_> = files.filter(|file| file.name == *name).cloned().collect();
                (!files.is_empty()).then_some(files)
            });
            let Some(files) = fitting else {
                return Ok(Err(format!(
                    "The user has not attached a file called {name} in this chat."
                )));
            };
            for file in files {
                if !found.contains(&file) {
                    found.push(file);
                }
            }
        }
        Ok(Ok(found))
    }

    /// The files that go with the task's first message.
    pub(crate) fn task_files(&self, task: &TaskId) -> Result<Vec<Attachment>> {
        let files = self.one("SELECT files FROM tasks WHERE id = ?1", [&task.0])?;
        Ok(files.unwrap_or_default())
    }

    pub(crate) fn add_task_files(&self, task: &TaskId, files: Vec<Attachment>) -> Result<()> {
        if files.is_empty() {
            return Ok(());
        }
        let mut all = self.task_files(task)?;
        all.extend(files);
        self.run(
            "UPDATE tasks SET files = ?2 WHERE id = ?1",
            params![task.0, to_json(&all)?],
        )?;
        Ok(())
    }

    /// Adds to a task that nobody works on yet.
    pub(crate) fn extend_task(
        &self,
        mut task: ProjectTask,
        text: &str,
        files: Vec<Attachment>,
    ) -> Result<ProjectTask> {
        let before = task.description.trim_end();
        task.description = if before.is_empty() {
            text.to_owned()
        } else {
            format!("{before}\n\n{text}")
        };
        task.closed = None;
        task.updated_at = self.now;
        self.put_task(&task)?;
        self.add_task_files(&task.id, files)?;
        self.refresh_task(&task.id)?;
        self.task(&task.id)?.context("the task is missing")
    }

    /// Passes a message on to the agent that works on a task, or did.
    pub(crate) fn message_to_task(
        &self,
        from: &ChatId,
        task: &ProjectTask,
        chat: Chat,
        text: &str,
        files: Vec<Attachment>,
        wake: &mut Vec<ChatId>,
    ) -> Result<Told<String>> {
        let is_busy = matches!(chat.status, ChatStatus::Working | ChatStatus::NeedsYou);
        if !is_busy && !self.may_go_on(from, &chat)? {
            return Ok(Err(
                "It was not sent, because the user's plan is used up. Tell the user. They can \
                 still write in the task's own chat themselves."
                    .into(),
            ));
        }
        if !is_busy && self.has_enough_work(&task.project_id)? {
            return Ok(Err(
                "It was not sent, because as many tasks as possible are being worked on \
                 already. Send it when one of them is finished."
                    .into(),
            ));
        }
        let was_done = task.status == TaskStatus::Done;
        if task.closed.is_some() {
            let reopen = CloseTask {
                task_id: task.id.clone(),
                closed: None,
            };
            wake.extend(self.close_task(&reopen)?.1);
        }
        let mut message = format!("{FROM_PROJECT}\n\n{text}");
        if was_done {
            message.push_str(
                "\n\n(From Skipper: this task was finished, and there is more to do now. Its \
                 worktrees may be gone. Get one with create_worktree, with a new name for the \
                 branch, and open a new pull request if the old one is merged.)",
            );
        }
        let is_waiting = chat.status == ChatStatus::NeedsYou;
        // Opening the task again may have changed it.
        let chat = self.chat(&chat.id)?.context("the chat is missing")?;
        let id = chat.id.clone();
        self.add_user_message(chat, &message, files, Sender::Skipper)?;
        wake.push(id);
        Ok(Ok(if is_waiting {
            "Sent. The task's agent is waiting for the user in the task's own chat, so tell them \
             that they have to answer there first."
        } else if was_done {
            "Sent. The task was finished, and its agent works on it again."
        } else {
            "Sent. The task's agent goes on with it."
        }
        .into()))
    }

    /// Whether a used-up plan allows more work in `chat`, which comes from another chat. That
    /// one decides, as for new tasks, but a no in the chat itself also counts.
    fn may_go_on(&self, from: &ChatId, chat: &Chat) -> Result<bool> {
        let from = AnswerPlace::Chat(from.clone());
        if !self.may_start_automatic_work(&chat.agent_id, &from)? {
            return Ok(false);
        }
        let own = AnswerPlace::Chat(chat.id.clone());
        Ok(self.may_start_automatic_work(&chat.agent_id, &own)?
            || !self.is_refused_at(AskedFirst::PaidUsage, &own)?)
    }

    /// The newest messages of a task's chat, oldest first.
    pub(crate) fn read_task(&self, task: &ProjectTask) -> Result<String> {
        let Some(chat) = self.task_chats(&task.id)?.pop() else {
            return Ok("Nobody has worked on this task yet.".into());
        };
        let items: Vec<Item> = self.many(
            "SELECT value FROM items
             WHERE chat_id = ?1 AND value ->> 'parentId' IS NULL
                 AND value ->> '$.content.type' IN ('userMessage', 'agentMessage')
             ORDER BY position DESC LIMIT ?2",
            params![chat.id.0, READ_AT_ONCE],
        )?;
        let mut left = MAX_READ;
        let mut entries = Vec::new();
        for item in items {
            let (from, text) = match &item.content {
                ItemContent::UserMessage(message) => match message.sender {
                    Sender::User => ("The user", &message.text),
                    Sender::Skipper => ("Skipper", &message.text),
                },
                ItemContent::AgentMessage(message) => ("The agent", &message.text),
                _ => continue,
            };
            let text = shorten(text, MAX_READ_MESSAGE);
            let length = text.chars().count();
            if length > left {
                break;
            }
            left -= length;
            entries.push(format!("{from} wrote:\n{text}"));
        }
        entries.reverse();
        Ok(format!(
            "The newest messages in the task's chat, for your information only:\n\n{}",
            entries.join("\n\n")
        ))
    }
}
