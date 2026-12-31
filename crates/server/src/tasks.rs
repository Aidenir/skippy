//! The tasks of a project, and how far each has come.

use anyhow::{Context, Result};
use rusqlite::params;
use skipper_protocol::{
    Change, Chat, ChatStatus, CloseTask, CommandOutcome, CreateTask, EditTask, FailureReason,
    ProjectId, ProjectTask, PullRequest, PullRequestState, RepositoryTrust, Sender, StartTask,
    TaskClosure, TaskCreated, TaskId, TaskStatus, TicketId, TicketStateKind,
};

use crate::chats::{Affected, failed, short_title};
use crate::driver::Drivers;
use crate::paths::{DataDir, create_private_dir};
use crate::projects::{no_agent, no_project};
use crate::store::{Tx, new_id, to_json};
use crate::tickets::marked;

fn no_task() -> CommandOutcome {
    failed(FailureReason::NotFound, "That task does not exist.")
}

/// What a new task is made of.
#[derive(Debug, Clone, Default)]
pub struct NewTask {
    pub parent_id: Option<TaskId>,
    pub title: String,
    pub description: String,
    pub ticket_id: Option<TicketId>,
}

impl Tx<'_> {
    pub fn task(&self, id: &TaskId) -> Result<Option<ProjectTask>> {
        self.one("SELECT value FROM tasks WHERE id = ?1", [&id.0])
    }

    pub fn tasks(&self) -> Result<Vec<ProjectTask>> {
        self.many("SELECT value FROM tasks ORDER BY id", [])
    }

    pub fn project_tasks(&self, project: &ProjectId) -> Result<Vec<ProjectTask>> {
        self.many(
            "SELECT value FROM tasks WHERE project_id = ?1 ORDER BY id",
            [&project.0],
        )
    }

    pub fn task_chats(&self, task: &TaskId) -> Result<Vec<Chat>> {
        self.many(
            "SELECT value FROM chats WHERE task_id = ?1 ORDER BY id",
            [&task.0],
        )
    }

    /// Use `refresh_task` after a change that can matter for the status.
    pub fn put_task(&self, task: &ProjectTask) -> Result<()> {
        self.run(
            "INSERT INTO tasks (id, project_id, ticket_id, value) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (id) DO UPDATE SET project_id = excluded.project_id,
                 ticket_id = excluded.ticket_id, value = excluded.value",
            params![
                task.id.0,
                task.project_id.0,
                task.ticket_id.as_ref().map(|id| &id.0),
                to_json(task)?
            ],
        )?;
        self.append(&Change::Task(task.clone()), None)
    }

    pub fn add_task(&self, project: &ProjectId, new: NewTask) -> Result<ProjectTask> {
        let task = ProjectTask {
            id: TaskId(new_id()),
            project_id: project.clone(),
            parent_id: new.parent_id,
            title: short_title(&new.title),
            description: new.description,
            ticket_id: new.ticket_id,
            status: TaskStatus::NotStarted,
            progress: None,
            closed: None,
            created_at: self.now,
            updated_at: self.now,
        };
        self.put_task(&task)?;
        // The ticket or the subtasks may already say more.
        self.refresh_task(&task.id)?;
        // The task above has something new to do, whatever state this one is in.
        if let Some(parent) = &task.parent_id {
            self.refresh_task(parent)?;
        }
        self.touch_project(project)?;
        self.task(&task.id)?.context("the task is missing")
    }

    pub(crate) fn create_task(&self, command: &CreateTask) -> Result<CommandOutcome> {
        if self.project(&command.project_id)?.is_none() {
            return Ok(no_project());
        }
        if command.title.trim().is_empty() {
            return Ok(failed(FailureReason::Invalid, "A title cannot be empty."));
        }
        if let Some(parent) = &command.parent_id {
            let parent = self.task(parent)?;
            if parent.is_none_or(|parent| parent.project_id != command.project_id) {
                return Ok(no_task());
            }
        }
        let task = self.add_task(
            &command.project_id,
            NewTask {
                parent_id: command.parent_id.clone(),
                title: command.title.clone(),
                description: command.description.clone(),
                ticket_id: command.ticket_id.clone(),
            },
        )?;
        Ok(CommandOutcome::TaskCreated(TaskCreated {
            task_id: task.id,
        }))
    }

    pub(crate) fn edit_task(&self, command: &EditTask) -> Result<CommandOutcome> {
        let Some(mut task) = self.task(&command.task_id)? else {
            return Ok(no_task());
        };
        if let Some(title) = &command.title {
            task.title = short_title(title);
            if task.title.is_empty() {
                return Ok(failed(FailureReason::Invalid, "A title cannot be empty."));
            }
        }
        if let Some(description) = &command.description {
            task.description = description.clone();
        }
        task.updated_at = self.now;
        self.put_task(&task)?;
        Ok(CommandOutcome::Done)
    }

    /// Creates the chat a task is worked on in, and gives it the first message.
    pub(crate) fn start_task(
        &self,
        command: &StartTask,
        drivers: &Drivers,
        dir: &DataDir,
    ) -> Result<(CommandOutcome, Affected)> {
        let (outcome, affected) = self.begin_task(command, drivers, dir)?;
        if !matches!(outcome, CommandOutcome::Failed(_)) {
            self.settle_later_task(&command.task_id)?;
        }
        Ok((outcome, affected))
    }

    pub(crate) fn begin_task(
        &self,
        command: &StartTask,
        drivers: &Drivers,
        dir: &DataDir,
    ) -> Result<(CommandOutcome, Affected)> {
        let fail = |outcome| Ok((outcome, Vec::new()));
        let Some(task) = self.task(&command.task_id)? else {
            return fail(no_task());
        };
        let project = self.project(&task.project_id)?;
        let project = project.context("the project is missing")?;
        let agent_id = command.agent_id.as_ref().unwrap_or(&project.agent_id);
        if drivers.find(agent_id).is_none() {
            return fail(no_agent());
        }
        if task.closed.is_some() || project.archived {
            return fail(failed(FailureReason::WrongState, "That task is closed."));
        }
        if !self.task_chats(&task.id)?.is_empty() {
            return fail(failed(
                FailureReason::WrongState,
                "That task has already been started.",
            ));
        }
        let folder = dir.task(&project.id, &task.id);
        create_private_dir(&folder)?;
        let mut chat = self.new_chat(&task.title, agent_id, &folder.to_string_lossy())?;
        chat.project_id = Some(project.id.clone());
        chat.task_id = Some(task.id.clone());
        self.put_chat(&chat)?;
        self.add_user_message(
            chat.clone(),
            &self.assignment(&task)?,
            self.task_files(&task.id)?,
            Sender::Skipper,
        )?;
        self.stop_waiting(&task.id)?;
        Ok((
            CommandOutcome::ChatCreated(skipper_protocol::ChatCreated {
                chat_id: chat.id.clone(),
            }),
            vec![chat.id],
        ))
    }

    /// The first message to a task's agent.
    fn assignment(&self, task: &ProjectTask) -> Result<String> {
        // A title from Linear is not the user's own words, so it goes with the ticket's text.
        let mut text = match &task.ticket_id {
            Some(ticket) => format!("Work on {}.", self.ticket_name(ticket)?),
            None => task.title.clone(),
        };
        if !task.description.trim().is_empty() {
            text.push_str("\n\n");
            text.push_str(task.description.trim());
        }
        if let Some(ticket) = &task.ticket_id {
            let ticket = self.ticket_for_agent(ticket, &task.title)?;
            text.push_str("\n\n");
            text.push_str(&ticket.unwrap_or_else(|| marked(&task.title)));
        }
        Ok(text)
    }

    pub(crate) fn close_task(&self, command: &CloseTask) -> Result<(CommandOutcome, Affected)> {
        let Some(mut task) = self.task(&command.task_id)? else {
            return Ok((no_task(), Vec::new()));
        };
        task.closed = command.closed;
        task.updated_at = self.now;
        self.put_task(&task)?;
        if task.closed.is_some() {
            self.settle_later_task(&task.id)?;
        }
        let mut affected = Vec::new();
        for mut chat in self.task_chats(&task.id)? {
            chat.archived = task.closed.is_some();
            self.put_chat(&chat)?;
            affected.push(chat.id);
        }
        self.refresh_task(&task.id)?;
        Ok((CommandOutcome::Done, affected))
    }

    /// Whether an agent has to wait for the user to decide on a repository.
    pub fn waits_for_trust(&self, project: &ProjectId) -> Result<bool> {
        let Some(project) = self.project(project)? else {
            return Ok(false);
        };
        let repositories = self.project_repositories(&project)?;
        Ok(repositories
            .iter()
            .any(|repository| repository.trust == RepositoryTrust::Undecided))
    }

    /// Works out a task's status again, and that of the tasks above it.
    pub fn refresh_task(&self, id: &TaskId) -> Result<()> {
        let mut next = Some(id.clone());
        while let Some(id) = next.take() {
            let Some(mut task) = self.task(&id)? else {
                break;
            };
            let status = self.task_status(&task)?;
            if status == task.status {
                break;
            }
            task.status = status;
            task.updated_at = self.now;
            self.put_task(&task)?;
            self.touch_project(&task.project_id)?;
            next = task.parent_id;
        }
        match self.task(id)? {
            Some(task) => self.tell_ticket(&task),
            None => Ok(()),
        }
    }

    fn task_status(&self, task: &ProjectTask) -> Result<TaskStatus> {
        if let Some(closed) = task.closed {
            return Ok(match closed {
                TaskClosure::Done => TaskStatus::Done,
                TaskClosure::Canceled => TaskStatus::Canceled,
            });
        }
        let chats = self.task_chats(&task.id)?;
        let is = |status| chats.iter().any(|chat| chat.status == status);
        let is_asked = self.exists(
            "SELECT 1 FROM decisions WHERE task_id = ?1 AND open",
            [&task.id.0],
        )?;
        if is_asked || is(ChatStatus::NeedsYou) || is(ChatStatus::Failed) {
            return Ok(TaskStatus::NeedsYou);
        }
        if is(ChatStatus::Working) {
            return Ok(TaskStatus::Working);
        }
        let pulls = self.pull_requests_of(&task.id)?;
        if let Some(status) = status_of_pulls(&pulls) {
            return Ok(status);
        }
        let ticket = match &task.ticket_id {
            Some(id) => self.ticket(id)?,
            None => None,
        };
        match ticket.map(|ticket| ticket.state.kind) {
            Some(TicketStateKind::Completed) => return Ok(TaskStatus::Done),
            Some(TicketStateKind::Canceled) => return Ok(TaskStatus::Canceled),
            _ => {}
        }
        if !chats.is_empty() || !pulls.is_empty() {
            return Ok(TaskStatus::Paused);
        }
        let subtasks: Vec<ProjectTask> = self.many(
            "SELECT value FROM tasks WHERE project_id = ?1 AND value ->> 'parentId' = ?2",
            [&task.project_id.0, &task.id.0],
        )?;
        let statuses: Vec<_> = subtasks.iter().map(|task| task.status).collect();
        Ok(status_of_subtasks(&statuses))
    }
}

fn status_of_pulls(pulls: &[PullRequest]) -> Option<TaskStatus> {
    let details: Vec<_> = pulls.iter().map(|pull| pull.details.as_ref()).collect();
    // One that has not been read yet was just opened.
    let mut open = details
        .iter()
        .filter(|details| details.is_none_or(|details| details.state == PullRequestState::Open))
        .peekable();
    if open.peek().is_some() {
        let ready = open.all(|details| details.is_some_and(|details| details.blockers.is_empty()));
        return Some(if ready {
            TaskStatus::ReadyToMerge
        } else {
            TaskStatus::InReview
        });
    }
    let merged =
        |details: &&skipper_protocol::PullRequestDetails| details.state == PullRequestState::Merged;
    details
        .iter()
        .flatten()
        .any(merged)
        .then_some(TaskStatus::Done)
}

/// For a task that nobody works on directly.
fn status_of_subtasks(all: &[TaskStatus]) -> TaskStatus {
    use TaskStatus::*;
    let unfinished: Vec<_> = all
        .iter()
        .copied()
        .filter(|status| !matches!(status, Done | Canceled))
        .collect();
    if unfinished.is_empty() {
        return if all.contains(&Done) {
            Done
        } else if all.is_empty() {
            NotStarted
        } else {
            Canceled
        };
    }
    for status in [NeedsYou, Working] {
        if unfinished.contains(&status) {
            return status;
        }
    }
    if unfinished.iter().all(|status| *status == ReadyToMerge) {
        return ReadyToMerge;
    }
    if unfinished
        .iter()
        .any(|status| matches!(status, InReview | ReadyToMerge))
    {
        return InReview;
    }
    if all.iter().all(|status| *status == NotStarted) {
        NotStarted
    } else {
        Paused
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_task_follows_its_subtasks() {
        use TaskStatus::*;
        for (subtasks, expected) in [
            (&[][..], NotStarted),
            (&[NotStarted, NotStarted], NotStarted),
            (&[NotStarted, Done], Paused),
            (&[Working, NeedsYou, InReview], NeedsYou),
            (&[Working, ReadyToMerge], Working),
            (&[ReadyToMerge, InReview], InReview),
            (&[ReadyToMerge, Done], ReadyToMerge),
            (&[Done, Canceled], Done),
            (&[Canceled], Canceled),
        ] {
            assert_eq!(status_of_subtasks(subtasks), expected, "{subtasks:?}");
        }
    }
}
