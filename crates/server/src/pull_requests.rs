//! The pull requests of tasks.

use anyhow::Result;
use rusqlite::params;
use skipper_protocol::{
    AddPullRequest, Change, CommandOutcome, DismissOutsideMerge, FailureReason, GitHubRepository,
    MergeProgress, MergePullRequest, ProjectTask, PullRequest, PullRequestAdded, PullRequestId,
    PullRequestState, TaskId,
};

use crate::chats::failed;
use crate::store::{Tx, new_id, to_json};

impl Tx<'_> {
    pub fn pull_request(&self, id: &PullRequestId) -> Result<Option<PullRequest>> {
        self.one("SELECT value FROM pull_requests WHERE id = ?1", [&id.0])
    }

    pub fn pull_requests(&self) -> Result<Vec<PullRequest>> {
        self.many("SELECT value FROM pull_requests ORDER BY id", [])
    }

    pub fn pull_requests_of(&self, task: &TaskId) -> Result<Vec<PullRequest>> {
        self.many(
            "SELECT value FROM pull_requests WHERE task_id = ?1 ORDER BY id",
            [&task.0],
        )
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
        self.append(&Change::PullRequest(pull.clone()), None)?;
        if let Some(task) = &pull.task_id {
            self.refresh_task(task)?;
        }
        Ok(())
    }

    pub(crate) fn add_pull_request(&self, command: &AddPullRequest) -> Result<CommandOutcome> {
        let Some(task) = self.task(&command.task_id)? else {
            return Ok(failed(FailureReason::NotFound, "That task does not exist."));
        };
        let Some((repository, number)) = parse_url(&command.url) else {
            return Ok(failed(
                FailureReason::Invalid,
                "That is not the address of a pull request on GitHub.",
            ));
        };
        let pull = self.link_pull_request(&task, repository, number)?;
        Ok(CommandOutcome::PullRequestAdded(PullRequestAdded {
            pull_request_id: pull.id,
        }))
    }

    /// The pull request, if Skipper follows it already.
    pub fn known_pull_request(
        &self,
        repository: &GitHubRepository,
        number: u32,
    ) -> Result<Option<PullRequest>> {
        self.one(
            "SELECT value FROM pull_requests WHERE host = ?1 AND repository = ?2 AND number = ?3",
            params![repository.host, repository.name, number],
        )
    }

    /// Makes a pull request part of a task. What it says on GitHub is read later.
    pub fn link_pull_request(
        &self,
        task: &ProjectTask,
        repository: GitHubRepository,
        number: u32,
    ) -> Result<PullRequest> {
        let known = self.known_pull_request(&repository, number)?;
        let old_task = known.as_ref().and_then(|pull| pull.task_id.clone());
        let mut pull = known.unwrap_or_else(|| PullRequest {
            id: PullRequestId(new_id()),
            project_id: task.project_id.clone(),
            task_id: None,
            url: format!(
                "https://{}/{}/pull/{number}",
                repository.host, repository.name
            ),
            repository,
            number,
            details: None,
            problem: None,
            merge: None,
            fix: None,
            outside_merge: None,
            updated_at: self.now,
        });
        if old_task.as_ref() == Some(&task.id) {
            return Ok(pull);
        }
        pull.project_id = task.project_id.clone();
        pull.task_id = Some(task.id.clone());
        pull.updated_at = self.now;
        self.put_pull_request(&pull)?;
        if let Some(old) = old_task {
            self.refresh_task(&old)?;
        }
        Ok(pull)
    }

    /// The commit that Skipper tried to merge, unless that certainly failed.
    pub(crate) fn tried_commit(&self, id: &PullRequestId) -> Result<Option<String>> {
        let mut found = self
            .sql
            .prepare_cached("SELECT tried_commit FROM pull_requests WHERE id = ?1")?;
        Ok(found.query_row([&id.0], |row| row.get(0))?)
    }

    pub(crate) fn set_tried_commit(&self, id: &PullRequestId, commit: Option<&str>) -> Result<()> {
        self.run(
            "UPDATE pull_requests SET tried_commit = ?2 WHERE id = ?1",
            params![id.0, commit],
        )?;
        Ok(())
    }

    pub(crate) fn dismiss_outside_merge(
        &self,
        command: &DismissOutsideMerge,
    ) -> Result<CommandOutcome> {
        let Some(mut pull) = self.pull_request(&command.pull_request_id)? else {
            let message = "That pull request does not exist.";
            return Ok(failed(FailureReason::NotFound, message));
        };
        if pull.outside_merge.take().is_some() {
            pull.updated_at = self.now;
            self.put_pull_request(&pull)?;
        }
        Ok(CommandOutcome::Done)
    }

    /// Saves that the user wants this merged. `github` does it.
    pub fn merge_pull_request(&self, command: &MergePullRequest) -> Result<CommandOutcome> {
        let Some(pull) = self.pull_request(&command.pull_request_id)? else {
            let message = "That pull request does not exist.";
            return Ok(failed(FailureReason::NotFound, message));
        };
        let wrong = |message| Ok(failed(FailureReason::WrongState, message));
        let Some(details) = &pull.details else {
            return wrong("Skipper has not read that pull request yet.");
        };
        if details.state != PullRequestState::Open {
            return wrong("That pull request is no longer open.");
        }
        if details.commit != command.commit {
            return wrong("There are newer commits than the one you saw.");
        }
        if !details.merge_methods.contains(&command.method) {
            return wrong("The repository does not allow merging that way.");
        }
        if pull.merge == Some(MergeProgress::Requested) {
            return wrong("It is already being merged.");
        }
        self.request_merge(pull, command, false)?;
        Ok(CommandOutcome::Done)
    }

    /// `automatic` when Skipper does it without a command from the user.
    pub(crate) fn request_merge(
        &self,
        mut pull: PullRequest,
        merge: &MergePullRequest,
        automatic: bool,
    ) -> Result<()> {
        self.run(
            "INSERT INTO merges (pull_request_id, at, command, automatic) VALUES (?1, ?2, ?3, ?4)",
            params![pull.id.0, self.now as i64, to_json(merge)?, automatic],
        )?;
        pull.merge = Some(MergeProgress::Requested);
        pull.updated_at = self.now;
        self.put_pull_request(&pull)
    }
}

/// Reads an address such as `https://github.com/example/website/pull/12`.
pub fn parse_url(url: &str) -> Option<(GitHubRepository, u32)> {
    let path = url.trim().strip_prefix("https://")?;
    let path = path.split(['?', '#']).next()?;
    let mut parts = path.split('/');
    let (host, owner, name) = (parts.next()?, parts.next()?, parts.next()?);
    let allowed = |part: &str| {
        let is_plain = |letter: char| letter.is_ascii_alphanumeric() || "-_.".contains(letter);
        !part.is_empty() && !part.starts_with('.') && part.chars().all(is_plain)
    };
    if parts.next()? != "pull" || ![host, owner, name].into_iter().all(allowed) {
        return None;
    }
    let number = parts.next()?.parse().ok()?;
    let repository = GitHubRepository {
        host: host.to_lowercase(),
        name: format!("{owner}/{name}"),
    };
    Some((repository, number))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_addresses_of_pull_requests_are_read() {
        let (repository, number) =
            parse_url("https://GitHub.com/example/website/pull/12/files?w=1#top").unwrap();
        assert_eq!((repository.host.as_str(), number), ("github.com", 12));
        assert_eq!(repository.name, "example/website");
        for bad in [
            "http://github.com/example/website/pull/12",
            "https://github.com/example/website/issues/12",
            "https://github.com/example/website/pull/x",
            "https://user@github.com/example/website/pull/12",
            "https://github.com/../website/pull/12",
        ] {
            assert_eq!(parse_url(bad), None, "{bad}");
        }
    }
}
