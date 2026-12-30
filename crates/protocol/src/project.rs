use serde::{Deserialize, Serialize};
use typeshare::typeshare;

use crate::{AgentId, ChatId, ProjectId, RepositoryId, TicketId, Timestamp};

/// Work towards one goal, with its own chat, repositories and tasks.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub id: ProjectId,
    pub title: String,
    /// The project's own chat, which plans the work and hands it out.
    pub chat_id: ChatId,
    /// The agent that new tasks get.
    pub agent_id: AgentId,
    pub repository_ids: Vec<RepositoryId>,
    /// The ticket the project was started from.
    pub ticket_id: Option<TicketId>,
    pub pinned: bool,
    pub archived: bool,
    /// Agents fix failing checks and review comments without being asked.
    pub automatic_fixes: bool,
    /// Skipper may answer reviewers on GitHub, in the user's name.
    pub automatic_replies: bool,
    pub created_at: Timestamp,
    /// When something last happened in the project.
    pub updated_at: Timestamp,
}

/// A repository on this server. Several projects can use it.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Repository {
    pub id: RepositoryId,
    pub name: String,
    /// The user's own checkout.
    pub folder: String,
    /// Missing when it is not on GitHub.
    pub github: Option<GitHubRepository>,
    pub trust: RepositoryTrust,
    /// The user's command that prepares each new worktree, such as `npm install`.
    pub setup: Option<String>,
    /// What a file in the repository suggests for it. It never runs by itself.
    pub suggested_setup: Option<String>,
    /// Missing until Skipper has checked.
    pub main_branch: Option<MainBranchRule>,
}

/// Whether GitHub itself keeps this account from changing the main branch without a
/// review.
#[typeshare]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MainBranchRule {
    NeedsApproval,
    /// There is a rule, but this account may pass it.
    CanBeBypassed,
    Unprotected,
    /// GitHub does not let this account see it.
    Unknown,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitHubRepository {
    /// `github.com`, or a company's own server.
    pub host: String,
    /// Owner and name, such as `example/website`.
    pub name: String,
}

/// Whether agents may start in a repository. An agent can run a repository's own
/// hooks without asking, so the user is asked once.
#[typeshare]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RepositoryTrust {
    /// The user has to decide. Until then no agent starts in it.
    Undecided,
    Trusted,
    Refused,
}
