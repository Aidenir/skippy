//! The pull requests of tasks.

use anyhow::Result;
use rusqlite::params;
use skipper_protocol::{
    AddPullRequest, Change, CommandOutcome, MergePullRequest, PullRequest, PullRequestId,
};

use crate::chats::not_yet;
use crate::store::{Tx, to_json};

impl Tx<'_> {
    pub fn pull_request(&self, id: &PullRequestId) -> Result<Option<PullRequest>> {
        self.one("SELECT value FROM pull_requests WHERE id = ?1", [&id.0])
    }

    pub fn pull_requests(&self) -> Result<Vec<PullRequest>> {
        self.many("SELECT value FROM pull_requests ORDER BY id", [])
    }

    pub fn put_pull_request(&self, pull: &PullRequest) -> Result<()> {
        self.run(
            "INSERT INTO pull_requests (id, project_id, task_id, host, repository, number, value)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT (id) DO UPDATE SET project_id = excluded.project_id,
                 task_id = excluded.task_id, host = excluded.host,
                 repository = excluded.repository, number = excluded.number,
                 value = excluded.value",
            params![
                pull.id.0,
                pull.project_id.0,
                pull.task_id.as_ref().map(|id| &id.0),
                pull.repository.host,
                pull.repository.name,
                pull.number,
                to_json(pull)?
            ],
        )?;
        self.append(&Change::PullRequest(pull.clone()), None)
    }

    pub(crate) fn add_pull_request(&self, _command: &AddPullRequest) -> Result<CommandOutcome> {
        Ok(not_yet())
    }

    pub(crate) fn merge_pull_request(&self, _command: &MergePullRequest) -> Result<CommandOutcome> {
        Ok(not_yet())
    }
}
