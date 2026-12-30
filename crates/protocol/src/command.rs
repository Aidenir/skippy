use serde::{Deserialize, Serialize};
use typeshare::typeshare;

use crate::{
    AgentId, Answer, ChatId, DeviceId, Item, ItemId, MergeMethod, ProjectId, PullRequestId,
    RepositoryId, Request, RequestId, Secret, TaskClosure, TaskId, TerminalId, TerminalPlace,
    Ticket, TicketId, Timestamp, Turn, WorktreeId,
};

/// Something the client wants done.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "camelCase")]
pub enum Command {
    CreateChat(CreateChat),
    RenameChat(RenameChat),
    ArchiveChat(ArchiveChat),
    SendMessage(SendMessage),
    Interrupt(Interrupt),
    AnswerRequest(AnswerRequest),
    RemoveDevice(RemoveDevice),
    CreateProject(CreateProject),
    EditProject(EditProject),
    AddRepository(AddRepository),
    RemoveRepository(RemoveRepository),
    TrustRepository(TrustRepository),
    CreateTask(CreateTask),
    EditTask(EditTask),
    StartTask(StartTask),
    CloseTask(CloseTask),
    RemoveWorktree(RemoveWorktree),
    AddPullRequest(AddPullRequest),
    MergePullRequest(MergePullRequest),
    OpenTerminal(OpenTerminal),
    ResizeTerminal(ResizeTerminal),
    CloseTerminal(CloseTerminal),
    ConnectLinear(ConnectLinear),
    /// Forgets the key.
    DisconnectLinear,
    /// Updates the server itself. The result is `done` once that has begun. After the
    /// restart, the new version is in `Welcome`.
    UpdateServer,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateChat {
    pub agent_id: AgentId,
    /// An absolute path on the server. A chat in a task gets the task's folder instead.
    pub folder: String,
    /// Taken from the first message when missing.
    pub title: Option<String>,
    /// Missing for a quick chat.
    pub project_id: Option<ProjectId>,
    /// Another chat in a task of that project.
    pub task_id: Option<TaskId>,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RenameChat {
    pub chat_id: ChatId,
    pub title: String,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchiveChat {
    pub chat_id: ChatId,
    /// False brings the chat back.
    pub archived: bool,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SendMessage {
    pub chat_id: ChatId,
    pub text: String,
}

/// Interrupts the chat's running turn.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Interrupt {
    pub chat_id: ChatId,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnswerRequest {
    pub request_id: RequestId,
    pub answer: Answer,
}

/// Removes a paired device and cuts its connections.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoveDevice {
    pub device_id: DeviceId,
}

/// Also creates the project's own chat.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateProject {
    /// Taken from the ticket or the first message when missing.
    pub title: Option<String>,
    pub agent_id: AgentId,
    /// Starts from this ticket, and makes a task of each of its subtickets.
    pub ticket_id: Option<TicketId>,
    /// Folders on the server, each inside a git repository.
    pub repository_folders: Vec<String>,
}

/// Changes only what is given.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EditProject {
    pub project_id: ProjectId,
    pub title: Option<String>,
    pub agent_id: Option<AgentId>,
    pub pinned: Option<bool>,
    pub archived: Option<bool>,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AddRepository {
    pub project_id: ProjectId,
    /// A folder on the server, inside a git repository.
    pub folder: String,
}

/// Takes a repository out of a project. Nothing is deleted.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoveRepository {
    pub project_id: ProjectId,
    pub repository_id: RepositoryId,
}

/// The user's decision on whether agents may start in a repository.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrustRepository {
    pub repository_id: RepositoryId,
    pub trusted: bool,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateTask {
    pub project_id: ProjectId,
    pub parent_id: Option<TaskId>,
    pub title: String,
    pub description: String,
    pub ticket_id: Option<TicketId>,
}

/// Changes only what is given.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EditTask {
    pub task_id: TaskId,
    pub title: Option<String>,
    pub description: Option<String>,
}

/// Creates a chat for the task and sets its agent to work.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartTask {
    pub task_id: TaskId,
    /// The project's agent when missing.
    pub agent_id: Option<AgentId>,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CloseTask {
    pub task_id: TaskId,
    /// Missing opens the task again.
    pub closed: Option<TaskClosure>,
}

/// The result is `done` once this is saved. A worktree with something that is not
/// pushed is kept instead.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoveWorktree {
    pub worktree_id: WorktreeId,
}

/// Tells Skipper that a pull request belongs to a task.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AddPullRequest {
    pub task_id: TaskId,
    pub url: String,
}

/// The result is `done` once this is saved. How it goes shows in the pull request.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MergePullRequest {
    pub pull_request_id: PullRequestId,
    /// The latest commit the user saw. With newer ones it is not merged.
    pub commit: String,
    pub method: MergeMethod,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenTerminal {
    pub place: TerminalPlace,
    pub columns: u16,
    pub rows: u16,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResizeTerminal {
    pub terminal_id: TerminalId,
    pub columns: u16,
    pub rows: u16,
}

/// Ends the shell and what runs in it.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CloseTerminal {
    pub terminal_id: TerminalId,
}

/// Whether the key works shows in the service's state.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectLinear {
    pub api_key: Secret,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "camelCase")]
pub enum CommandOutcome {
    Done,
    ChatCreated(ChatCreated),
    /// The message is saved, so it survives a restart from here on.
    MessageSaved(MessageSaved),
    ProjectCreated(ProjectCreated),
    RepositoryAdded(RepositoryAdded),
    TaskCreated(TaskCreated),
    PullRequestAdded(PullRequestAdded),
    TerminalOpened(TerminalOpened),
    Failed(Failure),
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatCreated {
    pub chat_id: ChatId,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MessageSaved {
    pub item_id: ItemId,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectCreated {
    pub project_id: ProjectId,
    pub chat_id: ChatId,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RepositoryAdded {
    pub repository_id: RepositoryId,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskCreated {
    pub task_id: TaskId,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestAdded {
    pub pull_request_id: PullRequestId,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalOpened {
    pub terminal_id: TerminalId,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Failure {
    pub reason: FailureReason,
    /// In words for the user.
    pub message: String,
}

#[typeshare]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FailureReason {
    NotFound,
    /// The values do not make sense, such as a folder that does not exist.
    Invalid,
    /// Not possible right now, such as answering a closed request.
    WrongState,
    /// The agent or this server cannot do this.
    Unsupported,
    /// Something went wrong in the server.
    Internal,
}

/// Something the client wants to know, that is not in the event stream.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "camelCase")]
pub enum Query {
    ChatItems(ChatItemsQuery),
    Devices,
    FindTickets(FindTicketsQuery),
}

/// Asks for the newest items of a chat, or for those before a position.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatItemsQuery {
    pub chat_id: ChatId,
    #[typeshare(serialized_as = "Option<U53>")]
    pub before: Option<u64>,
    /// The server may return fewer.
    pub limit: u32,
}

/// Looks for tickets in Linear itself, so the result can take a while. Other results
/// can arrive before it.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FindTicketsQuery {
    /// Words, a key or a link. Empty lists the user's own open tickets.
    pub text: String,
    /// The server may return fewer.
    pub limit: u32,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "camelCase")]
pub enum QueryOutcome {
    ChatItems(ChatItems),
    Devices(Devices),
    Tickets(Tickets),
    Failed(Failure),
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatItems {
    pub chat_id: ChatId,
    /// Oldest first.
    pub items: Vec<Item>,
    /// The turns these items belong to, also those that ended.
    pub turns: Vec<Turn>,
    /// What the agent asked in those turns, also when it is answered. The newest page
    /// adds what is open, and what was asked outside a turn.
    pub requests: Vec<Request>,
    /// There are older items than these.
    pub has_more: bool,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Devices {
    pub devices: Vec<Device>,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Device {
    pub id: DeviceId,
    pub name: String,
    pub paired_at: Timestamp,
    pub last_used_at: Option<Timestamp>,
    /// This is the device that asked.
    pub is_this_device: bool,
}

/// Best match first.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Tickets {
    pub tickets: Vec<Ticket>,
}
