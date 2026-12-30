//! The tasks of a project.

use anyhow::Result;
use rusqlite::params;
use skipper_protocol::{
    Change, CloseTask, CommandOutcome, CreateTask, EditTask, ProjectTask, StartTask, TaskId,
};

use crate::chats::not_yet;
use crate::store::{Tx, to_json};

impl Tx<'_> {
    pub fn task(&self, id: &TaskId) -> Result<Option<ProjectTask>> {
        self.one("SELECT value FROM tasks WHERE id = ?1", [&id.0])
    }

    pub fn tasks(&self) -> Result<Vec<ProjectTask>> {
        self.many("SELECT value FROM tasks ORDER BY id", [])
    }

    pub fn put_task(&self, task: &ProjectTask) -> Result<()> {
        self.run(
            "INSERT INTO tasks (id, project_id, ticket_id, value)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (id) DO UPDATE SET project_id = excluded.project_id,
                 ticket_id = excluded.ticket_id,
                 value = excluded.value",
            params![
                task.id.0,
                task.project_id.0,
                task.ticket_id.as_ref().map(|id| &id.0),
                to_json(task)?
            ],
        )?;
        self.append(&Change::Task(task.clone()), None)
    }

    pub(crate) fn create_task(&self, _command: &CreateTask) -> Result<CommandOutcome> {
        Ok(not_yet())
    }

    pub(crate) fn edit_task(&self, _command: &EditTask) -> Result<CommandOutcome> {
        Ok(not_yet())
    }

    pub(crate) fn start_task(&self, _command: &StartTask) -> Result<CommandOutcome> {
        Ok(not_yet())
    }

    pub(crate) fn close_task(&self, _command: &CloseTask) -> Result<CommandOutcome> {
        Ok(not_yet())
    }
}
