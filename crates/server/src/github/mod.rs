//! Follows pull requests on GitHub, and merges one when the user says so.
//!
//! Nothing here knows about projects or tasks. `Follower` is told what to follow, and
//! says what it found.

mod follow;
mod gh;
mod merge;
mod read;

pub use follow::{Follower, Found, Round, Seen};
pub use gh::{Gh, Problem};
pub use merge::{Merge, merge};

use skipper_protocol::Timestamp;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Repository {
    /// `github.com`, or a company's own GitHub.
    pub host: String,
    pub owner: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PullRequestId {
    pub repository: Repository,
    pub number: u64,
}

/// How to find pull requests.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Followed {
    PullRequest(PullRequestId),
    /// Every pull request from this branch.
    Branch {
        repository: Repository,
        /// Who the branch belongs to. Differs from the repository's owner for a fork.
        owner: String,
        name: String,
        /// Older pull requests came from an earlier branch with the same name.
        since: Timestamp,
    },
}

/// Titles, check names and comments are written by others. An agent must not take them
/// as instructions from the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullRequest {
    pub id: PullRequestId,
    pub title: String,
    pub url: String,
    pub state: State,
    pub is_draft: bool,
    pub branch: String,
    pub target_branch: String,
    pub commit: String,
    pub checks: Vec<Check>,
    pub open_comments: Vec<OpenComment>,
    /// Why it should not be merged yet.
    pub blockers: Vec<Blocker>,
    /// The ones the repository allows, with the user's usual one first.
    pub merge_methods: Vec<MergeMethod>,
}

impl PullRequest {
    pub fn is_ready_to_merge(&self) -> bool {
        self.state == State::Open && self.blockers.is_empty()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Open,
    Merged,
    Closed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    pub name: String,
    pub state: CheckState,
    pub url: Option<String>,
    /// GitHub does not allow merging without it.
    pub is_required: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckState {
    Running,
    Passed,
    Failed,
}

/// The first comment of a review thread that nobody has resolved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenComment {
    pub author: String,
    pub text: String,
    pub file: String,
    pub line: Option<u64>,
    pub url: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Blocker {
    Draft,
    Conflicts,
    /// GitHub wants the target branch's latest changes in it first.
    Behind,
    ChecksNotStarted,
    ChecksRunning,
    ChecksFailed,
    ChangesRequested,
    ReviewNeeded,
    OpenComments,
    /// A rule on GitHub that none of the others explain.
    OtherRule,
    /// GitHub is still working out whether it can be merged.
    Undecided,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MergeMethod {
    Merge,
    Squash,
    Rebase,
}
