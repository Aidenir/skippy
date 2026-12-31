use serde::{Deserialize, Serialize};
use typeshare::typeshare;

use crate::{
    AgentDefaults, AgentId, AgentOptions, Answer, AttachmentId, AttachmentPart, AttachmentQuery,
    ChangedFiles, ChangesPlace, ChatId, ChatSettings, DecisionId, DeviceId, FileChange,
    FileChanged, FileContent, FileSaved, FolderContents, Item, ItemId, ListFolderQuery,
    MergeMethod, ProjectId, PullRequestId, ReadFileQuery, RemoveStandingAnswer, RepositoryId,
    Request, RequestId, SaveFile, SearchResults, Secret, SetStandingAnswer, TaskClosure, TaskId,
    TerminalId, TerminalPlace, Ticket, TicketId, Timestamp, Turn, UploadAttachment, WorktreeId,
};

/// Something the client wants done.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "camelCase")]
pub enum Command {
    CreateChat(CreateChat),
    RenameChat(RenameChat),
    ArchiveChat(ArchiveChat),
    EditChatSettings(EditChatSettings),
    UploadAttachment(UploadAttachment),
    SendMessage(SendMessage),
    EditMessage(EditMessage),
    RemoveMessage(RemoveMessage),
    Interrupt(Interrupt),
    AnswerRequest(AnswerRequest),
    SwitchAgent(SwitchAgent),
    AnswerDecision(AnswerDecision),
    SetStandingAnswer(SetStandingAnswer),
    RemoveStandingAnswer(RemoveStandingAnswer),
    ContinueAutomaticWork(ContinueAutomaticWork),
    RemoveDevice(RemoveDevice),
    EditSettings(EditSettings),
    CreateProject(CreateProject),
    EditProject(EditProject),
    AddRepository(AddRepository),
    RemoveRepository(RemoveRepository),
    CloneRepository(CloneRepository),
    TrustRepository(TrustRepository),
    SetRepositorySetup(SetRepositorySetup),
    CreateTask(CreateTask),
    EditTask(EditTask),
    StartTask(StartTask),
    CloseTask(CloseTask),
    RemoveWorktree(RemoveWorktree),
    SaveFile(SaveFile),
    AddPullRequest(AddPullRequest),
    MergePullRequest(MergePullRequest),
    DismissOutsideMerge(DismissOutsideMerge),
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
    /// A path on the server. The start folder when missing. A chat in a task gets the
    /// task's folder instead.
    pub folder: Option<String>,
    /// Taken from the first message when missing.
    pub title: Option<String>,
    /// Missing for a quick chat.
    pub project_id: Option<ProjectId>,
    /// Another chat in a task of that project.
    pub task_id: Option<TaskId>,
    /// The defaults for the agent when missing.
    pub settings: Option<ChatSettings>,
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
    /// Uploaded before.
    pub attachments: Vec<AttachmentId>,
}

/// Replaces all settings of a chat.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EditChatSettings {
    pub chat_id: ChatId,
    pub settings: ChatSettings,
}

/// Changes a message that the agent has not taken in yet. It fails with `wrongState` when
/// the agent was faster.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EditMessage {
    pub item_id: ItemId,
    pub text: String,
    /// Those it keeps, and new ones that were uploaded.
    pub attachments: Vec<AttachmentId>,
}

/// Takes back a message that the agent has not taken in yet. It fails with `wrongState`
/// when the agent was faster.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoveMessage {
    pub item_id: ItemId,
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

/// Gives the chat to another agent, which gets a short account of it so far.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SwitchAgent {
    pub chat_id: ChatId,
    /// The current agent takes back a switch that has not happened yet.
    pub agent_id: AgentId,
    /// Interrupts the running turn. Otherwise the switch waits for its end.
    pub interrupt: bool,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnswerDecision {
    pub decision_id: DecisionId,
    pub option_id: String,
}

/// Goes on until the limit resets, although the plan with this agent is used up. That
/// can cost extra.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContinueAutomaticWork {
    pub agent_id: AgentId,
}

/// Removes a paired device and cuts its connections.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoveDevice {
    pub device_id: DeviceId,
}

/// Changes only what is given.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EditSettings {
    /// A path on the server. It becomes the one that new chats start in, and joins the list.
    pub start_folder: Option<String>,
    /// A path on the server.
    pub add_start_folder: Option<String>,
    /// Only takes it off the list. If new chats started there, the first one left takes over.
    pub remove_start_folder: Option<String>,
    pub default_agent_id: Option<AgentId>,
    /// Replaces the defaults of this one agent.
    pub agent_defaults: Option<AgentDefaults>,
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
    /// A folder on the server that the work is about. If it is a repository, the project uses
    /// it. Otherwise the project's agents get the repositories in it as they need them.
    pub start_folder: Option<String>,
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
    pub automatic_fixes: Option<bool>,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AddRepository {
    pub project_id: ProjectId,
    /// A folder on the server, inside a git repository.
    pub folder: String,
}

/// Copies a repository to the server, with the server's own git and logins. This can take
/// minutes. It is not added to a project yet.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CloneRepository {
    /// An address with `https://`, `ssh://` or `git@`, or `owner/name` on GitHub.
    pub address: String,
    /// The folder on the server that the new one is made in. Missing means the start folder, or the
    /// user's home until that is set.
    pub parent: Option<String>,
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

/// Sets the command that prepares each new worktree. A client approves a suggestion by
/// sending the exact text that the user saw, because the file it came from can change.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetRepositorySetup {
    pub repository_id: RepositoryId,
    /// No command when missing.
    pub command: Option<String>,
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
    /// Removes it although something would get lost: the snapshot of the kept worktree that the
    /// user saw. If anything has changed since, the worktree is kept again. Commits stay in the
    /// repository, on the worktree's branch.
    pub discard: Option<String>,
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

/// The user has seen that a pull request was merged outside Skipper.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DismissOutsideMerge {
    pub pull_request_id: PullRequestId,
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
    RepositoryCloned(RepositoryCloned),
    TaskCreated(TaskCreated),
    PullRequestAdded(PullRequestAdded),
    TerminalOpened(TerminalOpened),
    FileSaved(FileSaved),
    /// Nothing was saved, because the file is not the opened version any more.
    FileChanged(FileChanged),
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
pub struct RepositoryCloned {
    /// Where it is, for `AddRepository` or `CreateProject`.
    pub folder: String,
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
    FindFolders(FindFoldersQuery),
    FindFiles(FindFilesQuery),
    ListFolder(ListFolderQuery),
    ReadFile(ReadFileQuery),
    AgentOptions(AgentOptionsQuery),
    Attachment(AttachmentQuery),
    ChangedFiles(ChangedFilesQuery),
    FileChange(FileChangeQuery),
    Search(SearchQuery),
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

/// Suggests folders while the user types. Other results can arrive before this one.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FindFoldersQuery {
    /// Completes a path that starts with `/` or `~`. Anything else is searched for by name
    /// below the start folder. Empty lists what is in the start folder.
    pub text: String,
    /// Leaves out other folders. While a path is typed, repositories come first instead.
    pub repositories_only: bool,
    /// The server may return fewer.
    pub limit: u32,
}

/// Finds files in a chat's folder while the user types a mention.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FindFilesQuery {
    pub chat_id: ChatId,
    /// Part of a name or path.
    pub text: String,
    /// The server may return fewer.
    pub limit: u32,
}

/// Asks the agent what it offers. Other results can arrive before this one.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentOptionsQuery {
    pub agent_id: AgentId,
    /// Also returns the commands that come with this chat's folder.
    pub chat_id: Option<ChatId>,
}

/// Lists what changed. Other results can arrive before this one.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangedFilesQuery {
    pub place: ChangesPlace,
}

/// Reads what changed in one file. Other results can arrive before this one.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileChangeQuery {
    pub place: ChangesPlace,
    /// The file's path now, or the one it had when it is deleted.
    pub path: String,
}

/// Searches everything on this server, also archived chats.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchQuery {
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
    Folders(Folders),
    Files(FoundFiles),
    Folder(FolderContents),
    File(FileContent),
    AgentOptions(AgentOptions),
    Attachment(AttachmentPart),
    ChangedFiles(ChangedFiles),
    FileChange(FileChange),
    SearchResults(SearchResults),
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
pub struct FoundFiles {
    pub files: Vec<FoundFile>,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FoundFile {
    /// Relative to the chat's folder.
    pub path: String,
    pub is_folder: bool,
}

/// Best match first.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Folders {
    pub folders: Vec<Folder>,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Folder {
    /// The whole path, without `~`.
    pub path: String,
    /// A git repository starts here.
    pub is_repository: bool,
}

/// Best match first.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Tickets {
    pub tickets: Vec<Ticket>,
}
