//! Merges pull requests without a command, where the user has allowed that for good.

use anyhow::Result;
use skipper_protocol::{
    ChatStatus, MergeProgress, MergePullRequest, PullRequest, PullRequestId, PullRequestState,
};

use super::gh::Problem;
use super::merge::Merge;
use crate::store::Tx;

/// Whether trying again later can help, so that the user need not hear of it.
pub(super) fn can_wait(result: &Result<Merge, Problem>) -> bool {
    match result {
        Ok(Merge::NotReady(_) | Merge::Outdated | Merge::Closed) => true,
        Ok(Merge::Merged | Merge::Unconfirmed(_)) => false,
        // The state of the connection says these already.
        Err(Problem::NotSignedIn | Problem::SignInRejected) => true,
        Err(problem) => problem.is_general(),
    }
}

impl Tx<'_> {
    /// The merges that Skipper can start by itself now.
    pub(super) fn allowed_merges(&self) -> Result<Vec<MergePullRequest>> {
        let mut allowed = Vec::new();
        for pull in self.pull_requests()? {
            if pull.merge == Some(MergeProgress::Requested) || !self.can_merge_by_itself(&pull)? {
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
    pub(super) fn is_still_allowed(&self, merge: &MergePullRequest) -> Result<bool> {
        let Some(pull) = self.pull_request(&merge.pull_request_id)? else {
            return Ok(false);
        };
        let is_same = (pull.details.as_ref()).is_some_and(|it| it.commit == merge.commit);
        Ok(is_same && self.can_merge_by_itself(&pull)?)
    }

    fn can_merge_by_itself(&self, pull: &PullRequest) -> Result<bool> {
        let Some(details) = &pull.details else {
            return Ok(false);
        };
        let is_ready = details.state == PullRequestState::Open
            && details.blockers.is_empty()
            && details.outsider.is_none()
            && pull.problem.is_none();
        if !is_ready
            || self.is_archived(&pull.project_id)?
            || self.refused_commit(&pull.id)?.as_ref() == Some(&details.commit)
        {
            return Ok(false);
        }
        if let Some(task) = &pull.task_id {
            if self.is_finished(task)? {
                return Ok(false);
            }
            // The agent may be about to push more, or waits for an answer that matters.
            let mut chats = self.task_chats(task)?.into_iter();
            if chats.any(|chat| !chat.archived && chat.status != ChatStatus::Idle) {
                return Ok(false);
            }
        }
        self.may_merge(pull)
    }

    fn refused_commit(&self, id: &PullRequestId) -> Result<Option<String>> {
        let mut found = self
            .sql
            .prepare_cached("SELECT refused_commit FROM pull_requests WHERE id = ?1")?;
        Ok(found.query_row([&id.0], |row| row.get(0))?)
    }

    pub(super) fn set_refused_commit(&self, merge: &MergePullRequest) -> Result<()> {
        self.run(
            "UPDATE pull_requests SET refused_commit = ?2 WHERE id = ?1",
            [&merge.pull_request_id.0, &merge.commit],
        )?;
        Ok(())
    }
}
