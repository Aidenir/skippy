//! The worktrees agents work in.

use anyhow::Result;
use rusqlite::params;
use skipper_protocol::{
    Change, CommandOutcome, RemoveWorktree, Worktree, WorktreeId, WorktreeState,
};

use crate::chats::not_yet;
use crate::store::{Tx, to_json};

impl Tx<'_> {
    pub fn worktree(&self, id: &WorktreeId) -> Result<Option<Worktree>> {
        self.one("SELECT value FROM worktrees WHERE id = ?1", [&id.0])
    }

    pub fn worktrees(&self) -> Result<Vec<Worktree>> {
        self.many(
            "SELECT value FROM worktrees WHERE NOT removed ORDER BY id",
            [],
        )
    }

    pub fn put_worktree(&self, worktree: &Worktree) -> Result<()> {
        self.run(
            "INSERT INTO worktrees (id, project_id, task_id, repository_id, removed, value)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT (id) DO UPDATE SET project_id = excluded.project_id,
                 task_id = excluded.task_id, repository_id = excluded.repository_id,
                 removed = excluded.removed,
                 value = excluded.value",
            params![
                worktree.id.0,
                worktree.project_id.0,
                worktree.task_id.as_ref().map(|id| &id.0),
                worktree.repository_id.0,
                worktree.state == WorktreeState::Removed,
                to_json(worktree)?
            ],
        )?;
        self.append(&Change::Worktree(worktree.clone()), None)
    }

    pub(crate) fn remove_worktree(&self, _command: &RemoveWorktree) -> Result<CommandOutcome> {
        Ok(not_yet())
    }
}
