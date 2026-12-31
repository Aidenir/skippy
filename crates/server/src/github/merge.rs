use std::time::Duration;

use serde_json::json;
use skipper_protocol::{MergeBlocker, MergeMethod, PullRequestState};

use super::follow::Address;
use super::gh::{Gh, Problem};
use super::read::read;

/// How often to ask again while GitHub works out whether it can be merged.
const ATTEMPTS: u32 = 5;
const PAUSE: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Merge {
    /// Also when it already was.
    Merged,
    Closed,
    /// There are newer commits than the one the user saw.
    Outdated,
    /// GitHub was asked to merge, and the answer got lost. It can have gone through.
    Unconfirmed(String),
    /// GitHub lets an administrator merge past its rules without a word, so Skipper
    /// checks first.
    NotReady(Vec<MergeBlocker>),
    /// The user has changed their mind in the meantime.
    Unwanted,
}

/// Call this only when the user said so, or allowed it for good. `commit` is the latest one
/// that was seen, and
/// `known` is what the follower says stands in its way.
pub async fn merge(
    gh: &Gh,
    address: &Address,
    known: &[MergeBlocker],
    commit: &str,
    method: MergeMethod,
) -> Result<Merge, Problem> {
    merge_if(gh, address, known, commit, method, || true).await
}

/// Asks `is_wanted` once everything else is clear, right before the merge.
pub async fn merge_if(
    gh: &Gh,
    address: &Address,
    known: &[MergeBlocker],
    commit: &str,
    method: MergeMethod,
    is_wanted: impl Fn() -> bool,
) -> Result<Merge, Problem> {
    // Only the follower knows how long ago the commit was pushed.
    let had_time = !known.contains(&MergeBlocker::ChecksNotStarted);
    let had_time = had_time.then_some(commit);
    let mut attempt = 1;
    loop {
        let now = read(gh, address, had_time).await?.details;
        match now.state {
            PullRequestState::Merged => return Ok(Merge::Merged),
            PullRequestState::Closed => return Ok(Merge::Closed),
            PullRequestState::Open => {}
        }
        if now.commit != commit {
            return Ok(Merge::Outdated);
        }
        if now.blockers.is_empty() {
            break;
        }
        if now.blockers != [MergeBlocker::Unknown] || attempt == ATTEMPTS {
            return Ok(Merge::NotReady(now.blockers));
        }
        attempt += 1;
        tokio::time::sleep(PAUSE).await;
    }

    let host = &address.repository.host;
    let path = format!(
        "/repos/{}/pulls/{}",
        address.repository.name, address.number
    );
    let method = match method {
        MergeMethod::Merge => "merge",
        MergeMethod::Squash => "squash",
        MergeMethod::Rebase => "rebase",
    };
    let request = json!({ "sha": commit, "merge_method": method });
    if !is_wanted() {
        return Ok(Merge::Unwanted);
    }
    let result = gh.put(host, &format!("{path}/merge"), &request).await;
    let Err(problem) = result else {
        return Ok(Merge::Merged);
    };
    // The answer can get lost after the merge went through.
    let after = gh.get(host, &path, &[], None).await;
    match after {
        Ok(Some(reply)) if reply.body["merged"] == true => Ok(Merge::Merged),
        Ok(Some(reply)) if reply.body["head"]["sha"] != commit => Ok(Merge::Outdated),
        _ => match problem {
            Problem::Unreachable(detail) => Ok(Merge::Unconfirmed(detail)),
            problem => Err(problem),
        },
    }
}
