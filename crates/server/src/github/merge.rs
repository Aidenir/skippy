use std::time::Duration;

use serde_json::json;

use super::gh::{Gh, Problem};
use super::read::read;
use super::{Blocker, MergeMethod, PullRequest, State};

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
    /// GitHub lets an administrator merge past its rules without a word, so Skipper
    /// checks first.
    NotReady(Vec<Blocker>),
}

/// Call this only when the user said so. `commit` is the latest one they saw, and
/// `known` is what the follower knows now.
pub async fn merge(
    gh: &Gh,
    known: &PullRequest,
    commit: &str,
    method: MergeMethod,
) -> Result<Merge, Problem> {
    if known.commit != commit {
        return Ok(Merge::Outdated);
    }
    let id = &known.id;
    // Only the follower knows how long ago the commit was pushed.
    let had_time = !known.blockers.contains(&Blocker::ChecksNotStarted);
    let had_time = had_time.then_some(commit);
    let mut attempt = 1;
    loop {
        let now = read(gh, id, had_time).await?.pull_request;
        match now.state {
            State::Merged => return Ok(Merge::Merged),
            State::Closed => return Ok(Merge::Closed),
            State::Open => {}
        }
        if now.commit != commit {
            return Ok(Merge::Outdated);
        }
        if now.blockers.is_empty() {
            break;
        }
        if now.blockers != [Blocker::Undecided] || attempt == ATTEMPTS {
            return Ok(Merge::NotReady(now.blockers));
        }
        attempt += 1;
        tokio::time::sleep(PAUSE).await;
    }

    let repository = &id.repository;
    let path = format!(
        "/repos/{}/{}/pulls/{}",
        repository.owner, repository.name, id.number
    );
    let method = match method {
        MergeMethod::Merge => "merge",
        MergeMethod::Squash => "squash",
        MergeMethod::Rebase => "rebase",
    };
    let request = json!({ "sha": commit, "merge_method": method });
    let result = gh
        .put(&repository.host, &format!("{path}/merge"), &request)
        .await;
    let Err(problem) = result else {
        return Ok(Merge::Merged);
    };
    // The answer can get lost after the merge went through.
    let after = gh.get(&repository.host, &path, &[], None).await;
    match after {
        Ok(Some(reply)) if reply.body["merged"] == true => Ok(Merge::Merged),
        Ok(Some(reply)) if reply.body["head"]["sha"] != commit => Ok(Merge::Outdated),
        _ => Err(problem),
    }
}
