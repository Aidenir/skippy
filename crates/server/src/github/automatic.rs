//! Merges pull requests without a command, where the user has allowed that for good.
//!
//! Only what an agent made for its own task: the server's account opened it, from the branch
//! of one of that task's worktrees. An agent can be talked into registering anything else.

use std::time::Duration;

use anyhow::Result;
use rusqlite::params;
use skipper_protocol::{
    Chat, ChatStatus, MergeProgress, MergePullRequest, PullRequest, PullRequestDetails,
    PullRequestId, PullRequestState, Timestamp,
};

use super::follow::Seen;
use super::gh::Problem;
use super::merge::Merge;
use crate::store::Tx;

/// Whether trying again later can help, so that the user need not hear of it.
pub(super) fn can_wait(result: &Result<Merge, Problem>) -> bool {
    match result {
        Ok(Merge::NotReady(_) | Merge::Outdated | Merge::Closed | Merge::Unwanted) => true,
        Ok(Merge::Merged | Merge::Unconfirmed(_)) => false,
        // The state of the connection says these already.
        Err(Problem::NotSignedIn | Problem::SignInRejected) => true,
        Err(problem) => problem.is_general(),
    }
}

/// What decides whether Skipper can merge by itself, besides what the apps show.
struct Known {
    opened_by_user: bool,
    commit_since: Timestamp,
    refused_commit: Option<String>,
}

impl Tx<'_> {
    /// The merges that Skipper can start by itself now.
    pub(super) fn allowed_merges(&self, checks_start: Duration) -> Result<Vec<MergePullRequest>> {
        let mut allowed = Vec::new();
        for pull in self.pull_requests()? {
            if pull.merge == Some(MergeProgress::Requested)
                || !self.can_merge_by_itself(&pull, checks_start)?
            {
                continue;
            }
            if let Some(details) = pull.details
                && let Some(method) = details.default_merge_method
            {
                allowed.push(MergePullRequest {
                    pull_request_id: pull.id,
                    commit: details.commit,
                    method,
                });
            }
        }
        Ok(allowed)
    }

    /// Whether a merge that Skipper started by itself may still go on.
    pub(super) fn is_still_allowed(
        &self,
        merge: &MergePullRequest,
        checks_start: Duration,
    ) -> Result<bool> {
        let Some(pull) = self.pull_request(&merge.pull_request_id)? else {
            return Ok(false);
        };
        let is_same = (pull.details.as_ref()).is_some_and(|it| it.commit == merge.commit);
        Ok(is_same && self.can_merge_by_itself(&pull, checks_start)?)
    }

    /// `checks_start` is how long all checks of a new commit can take to appear.
    fn can_merge_by_itself(&self, pull: &PullRequest, checks_start: Duration) -> Result<bool> {
        let (Some(details), Some(task)) = (&pull.details, &pull.task_id) else {
            return Ok(false);
        };
        let is_ready = details.state == PullRequestState::Open
            && details.blockers.is_empty()
            && details.outsider.is_none()
            && pull.problem.is_none();
        if !is_ready || self.is_archived(&pull.project_id)? || self.is_finished(task)? {
            return Ok(false);
        }
        let known = self.known_for_merging(&pull.id)?;
        let made_for = self.task_of_branch(&pull.repository, &details.branch)?;
        if !known.opened_by_user
            || made_for.is_none_or(|made_for| made_for.id != *task)
            || self.now < known.commit_since + checks_start.as_millis() as Timestamp
            || known.refused_commit.as_ref() == Some(&details.commit)
        {
            return Ok(false);
        }
        // Archiving a chat does not stop its agent, but one that is stuck there is over.
        let is_over = |chat: &Chat| match chat.status {
            ChatStatus::Idle => true,
            ChatStatus::Failed => chat.archived,
            ChatStatus::Working | ChatStatus::NeedsYou => false,
        };
        if !self.task_chats(task)?.iter().all(is_over) {
            return Ok(false);
        }
        self.may_merge(pull)
    }

    fn known_for_merging(&self, id: &PullRequestId) -> Result<Known> {
        let mut found = self.sql.prepare_cached(
            "SELECT opened_by_user, commit_since, refused_commit FROM pull_requests WHERE id = ?1",
        )?;
        let known = found.query_row([&id.0], |row| {
            Ok(Known {
                opened_by_user: row.get(0)?,
                commit_since: row.get::<_, i64>(1)? as Timestamp,
                refused_commit: row.get(2)?,
            })
        });
        Ok(known?)
    }

    /// Saved apart, because the apps have no use for it.
    pub(super) fn save_for_merging(&self, old: &PullRequest, seen: &Seen) -> Result<()> {
        let commit = |details: &PullRequestDetails| details.commit.clone();
        let (before, after) = (&old.details, &seen.details);
        let is_new = before.is_some() && before.as_ref().map(commit) != after.as_ref().map(commit);
        // Reading everything can take minutes, and `seen` counts from when that began.
        let since = if is_new { self.now } else { seen.commit_since };
        self.run(
            "UPDATE pull_requests SET opened_by_user = ?2, commit_since = max(commit_since, ?3)
             WHERE id = ?1",
            params![old.id.0, seen.opened_by_user, since as i64],
        )?;
        Ok(())
    }

    pub(super) fn set_refused_commit(&self, merge: &MergePullRequest) -> Result<()> {
        self.run(
            "UPDATE pull_requests SET refused_commit = ?2 WHERE id = ?1",
            [&merge.pull_request_id.0, &merge.commit],
        )?;
        Ok(())
    }
}
