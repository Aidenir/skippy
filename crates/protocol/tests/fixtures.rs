//! Compares one example of every message with the JSON in `fixtures/`. The Swift
//! tests read the same files, so both sides are held to the same format.
//!
//! After an intended change: `UPDATE_FIXTURES=1 cargo test -p skipper-protocol`.

use std::fmt::Debug;
use std::path::Path;

use serde::Serialize;
use serde::de::DeserializeOwned;
use skipper_protocol::*;

fn check<T: Serialize + DeserializeOwned + PartialEq + Debug>(name: &str, examples: &[T]) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("fixtures")
        .join(name);
    let json = serde_json::to_string_pretty(examples).unwrap() + "\n";
    if std::env::var_os("UPDATE_FIXTURES").is_some() {
        std::fs::write(&path, &json).unwrap();
    }
    let saved = std::fs::read_to_string(&path).unwrap();
    assert_eq!(saved, json, "{name} differs from the Rust types");
    let decoded: Vec<T> = serde_json::from_str(&saved).unwrap();
    assert_eq!(decoded, examples);
}

fn chat_id() -> ChatId {
    ChatId("chat-1".into())
}

fn turn_id() -> TurnId {
    TurnId("turn-1".into())
}

fn cursor() -> Cursor {
    Cursor {
        log_id: LogId("log-1".into()),
        seq: 41,
    }
}

fn agent() -> Agent {
    Agent {
        id: AgentId("fake".into()),
        name: "Fake agent".into(),
        abilities: AgentAbilities {
            interrupt: true,
            steer: false,
            resume: true,
            attachments: true,
            edit_waiting: true,
            plan_first: true,
        },
        version: Some(AgentVersion {
            installed: "1.2.0".into(),
            tested: "1.1.0".into(),
        }),
    }
}

fn chat_settings() -> ChatSettings {
    ChatSettings {
        model: Some("large".into()),
        effort: Some("high".into()),
        plan_first: true,
        fast: true,
    }
}

fn attachment() -> Attachment {
    Attachment {
        id: AttachmentId("attachment-1".into()),
        name: "Screen.png".into(),
        mime_type: "image/png".into(),
        size_bytes: 8,
    }
}

fn web_page(chat_id: Option<ChatId>, open: bool) -> WebPage {
    WebPage {
        id: WebPageId("web-page-1".into()),
        project_id: Some(project_id()),
        task_id: Some(task_id()),
        terminal_id: chat_id.is_none().then(terminal_id),
        chat_id,
        port: 3000,
        only_local: true,
        open,
    }
}

fn standing_answer(place: AnswerPlace, words: Option<&str>) -> StandingAnswer {
    StandingAnswer {
        id: StandingAnswerId("standing-answer-1".into()),
        action: AskedFirst::Merge,
        place,
        allowed: true,
        words: words.map(|text| UsersWords {
            chat_id: chat_id(),
            item_id: ItemId("item-1".into()),
            text: text.into(),
        }),
        given_at: 1_800_000_000_000,
    }
}

fn plan() -> RequestContent {
    RequestContent::Plan(ProposedPlan {
        text: "1. Add the form".into(),
    })
}

fn plan_answer() -> Answer {
    Answer::Plan(PlanAnswer {
        approved: false,
        note: Some("Use the old form".into()),
    })
}

fn chat(status: ChatStatus) -> Chat {
    Chat {
        id: chat_id(),
        project_id: Some(project_id()),
        task_id: Some(task_id()),
        title: "Fix the login page".into(),
        agent_id: AgentId("fake".into()),
        next_agent_id: Some(AgentId("other".into())),
        settings: chat_settings(),
        folder: "/work/example".into(),
        status,
        archived: false,
        context: Some(ContextUsage {
            used_tokens: 12_000,
            size_tokens: 200_000,
            cost: Some(Cost {
                amount: 0.25,
                currency: "USD".into(),
            }),
        }),
        created_at: 1_800_000_000_000,
        updated_at: 1_800_000_001_000,
    }
}

fn turn(started_by: TurnStart, end: Option<TurnEndReason>) -> Turn {
    Turn {
        id: turn_id(),
        chat_id: chat_id(),
        agent_id: AgentId("fake".into()),
        started_by,
        started_at: 1_800_000_000_000,
        end: end.map(|reason| TurnEnd {
            reason,
            at: 1_800_000_002_000,
            message: None,
        }),
    }
}

fn item(position: u64, content: ItemContent) -> Item {
    Item {
        id: ItemId(format!("item-{position}")),
        chat_id: chat_id(),
        turn_id: Some(turn_id()),
        parent_id: None,
        position,
        created_at: 1_800_000_000_000,
        content,
    }
}

fn project_id() -> ProjectId {
    ProjectId("project-1".into())
}

fn repository_id() -> RepositoryId {
    RepositoryId("repository-1".into())
}

fn task_id() -> TaskId {
    TaskId("task-1".into())
}

fn terminal_id() -> TerminalId {
    TerminalId("terminal-1".into())
}

fn github() -> GitHubRepository {
    GitHubRepository {
        host: "github.com".into(),
        name: "example/website".into(),
    }
}

fn project() -> Project {
    Project {
        id: project_id(),
        title: "New website".into(),
        chat_id: chat_id(),
        agent_id: AgentId("fake".into()),
        repository_ids: vec![repository_id()],
        start_folder: Some("/work".into()),
        ticket_id: Some(TicketId("ticket-1".into())),
        pinned: true,
        archived: false,
        automatic_fixes: true,
        created_at: 1_800_000_000_000,
        updated_at: 1_800_000_001_000,
    }
}

fn repository(trust: RepositoryTrust) -> Repository {
    Repository {
        id: repository_id(),
        name: "website".into(),
        folder: "/work/website".into(),
        github: Some(github()),
        trust,
        setup: Some("npm install".into()),
        suggested_setup: Some("npm ci".into()),
        main_branch: Some(MainBranchRule::CanBeBypassed),
    }
}

fn task(status: TaskStatus, closed: Option<TaskClosure>) -> ProjectTask {
    ProjectTask {
        id: task_id(),
        project_id: project_id(),
        parent_id: None,
        title: "Add a form".into(),
        description: "With **two** fields".into(),
        ticket_id: Some(TicketId("ticket-1".into())),
        status,
        progress: Some("The first field works".into()),
        closed,
        created_at: 1_800_000_000_000,
        updated_at: 1_800_000_001_000,
    }
}

fn ticket() -> Ticket {
    Ticket {
        id: TicketId("ticket-1".into()),
        key: "ABC-12".into(),
        title: "Add a form".into(),
        url: "https://linear.app/example/issue/ABC-12".into(),
        state: TicketState {
            name: "In progress".into(),
            kind: TicketStateKind::Started,
        },
        parent_id: Some(TicketId("ticket-0".into())),
        assignee: Some("Example Person".into()),
        is_mine: true,
        archived: false,
        updated_at: 1_800_000_000_000,
    }
}

fn pull_request(details: Option<PullRequestDetails>, merge: Option<MergeProgress>) -> PullRequest {
    PullRequest {
        id: PullRequestId("pull-request-1".into()),
        project_id: project_id(),
        task_id: Some(task_id()),
        repository: github(),
        number: 12,
        url: "https://github.com/example/website/pull/12".into(),
        details,
        problem: None,
        merge,
        fix: None,
        outside_merge: Some(OutsideMerge {
            account: Some("example".into()),
            at: 1_800_000_000_000,
        }),
        updated_at: 1_800_000_000_000,
    }
}

fn pull_request_details() -> PullRequestDetails {
    PullRequestDetails {
        title: "Add a form".into(),
        state: PullRequestState::Open,
        draft: false,
        outsider: None,
        branch: "add-form".into(),
        target_branch: "main".into(),
        commit: "0123abcd".into(),
        checks: vec![Check {
            name: "Build".into(),
            status: CheckStatus::Failed,
            url: Some("https://github.com/example/website/actions/runs/1".into()),
            required: true,
        }],
        open_comments: vec![ReviewComment {
            author: "example".into(),
            author_can_push: true,
            text: "Why two?".into(),
            path: Some("form.html".into()),
            line: Some(3),
            url: "https://github.com/example/website/pull/12#discussion_r1".into(),
        }],
        blockers: vec![MergeBlocker::ChecksFailed, MergeBlocker::OpenComments],
        merge_methods: vec![MergeMethod::Squash, MergeMethod::Rebase],
        default_merge_method: Some(MergeMethod::Squash),
    }
}

fn worktree(state: WorktreeState) -> Worktree {
    Worktree {
        id: WorktreeId("worktree-1".into()),
        project_id: project_id(),
        task_id: Some(task_id()),
        repository_id: repository_id(),
        folder: "/work/trees/website-1".into(),
        branch: "add-form".into(),
        state,
        setup: Some(WorktreeSetup::Done),
        created_at: 1_800_000_000_000,
    }
}

fn terminal(state: TerminalState) -> Terminal {
    Terminal {
        id: terminal_id(),
        project_id: Some(project_id()),
        task_id: None,
        title: "zsh".into(),
        folder: "/work/website".into(),
        columns: 80,
        rows: 24,
        state,
        created_at: 1_800_000_000_000,
    }
}

fn plan_limits(automatic_work: AutomaticWork) -> PlanLimits {
    PlanLimits {
        agent_id: AgentId("fake".into()),
        limits: vec![
            PlanLimit {
                kind: PlanLimitKind::Session,
                scope: None,
                used_percent: 42.5,
                resets_at: Some(1_800_000_000_000),
                period_minutes: Some(300),
            },
            PlanLimit {
                kind: PlanLimitKind::Weekly,
                scope: Some("Large model".into()),
                used_percent: 7.25,
                resets_at: None,
                period_minutes: None,
            },
        ],
        uses_paid_extra: false,
        automatic_work,
        read_at: 1_800_000_000_000,
    }
}

fn quote_by(author: &str) -> Quote {
    Quote {
        author: author.into(),
        text: "Why two?".into(),
        url: None,
    }
}

fn decision(state: DecisionState) -> Decision {
    Decision {
        id: DecisionId("decision-1".into()),
        kind: DecisionKind::FixesFailed,
        text: "Try to fix Build again?".into(),
        details: Some("Three attempts did not help.".into()),
        quote: Some(Quote {
            author: "example".into(),
            text: "Why two?".into(),
            url: Some("https://github.com/example/website/pull/12#discussion_r1".into()),
        }),
        quotes: Vec::new(),
        options: vec![
            QuestionOption {
                id: "again".into(),
                label: "Try again".into(),
                description: Some("Three more attempts".into()),
            },
            QuestionOption {
                id: "stop".into(),
                label: "Leave it".into(),
                description: None,
            },
        ],
        project_id: Some(project_id()),
        task_id: Some(task_id()),
        pull_request_id: Some(PullRequestId("pull-request-1".into())),
        created_at: 1_800_000_000_000,
        state,
    }
}

fn changed_file() -> ChangedFile {
    ChangedFile {
        path: "src/form.html".into(),
        old_path: Some("form.html".into()),
        kind: FileChangeKind::Renamed,
        added_lines: Some(1),
        removed_lines: Some(1),
        uncommitted: true,
    }
}

fn file_change(content: FileChangeContent) -> QueryOutcome {
    QueryOutcome::FileChange(FileChange {
        file: changed_file(),
        content,
    })
}

fn changed_line(kind: LineKind, text: &str) -> ChangedLine {
    ChangedLine {
        kind,
        text: text.into(),
    }
}

fn found(target: SearchTarget) -> SearchResult {
    let piece = |text: &str, matches| SearchText {
        text: text.into(),
        matches,
    };
    SearchResult {
        target,
        title: vec![piece("Add a ", false), piece("form", true)],
        excerpt: Some(vec![piece("With two fields", false)]),
        updated_at: 1_800_000_000_000,
    }
}

fn service(id: ServiceId, state: ServiceState) -> Service {
    Service {
        id,
        state,
        account: Some("example".into()),
    }
}

fn project_changes() -> Vec<Change> {
    vec![
        Change::Project(project()),
        Change::Repository(repository(RepositoryTrust::Undecided)),
        Change::Task(task(TaskStatus::ReadyToMerge, None)),
        Change::Task(task(TaskStatus::Done, Some(TaskClosure::Done))),
        Change::Ticket(ticket()),
        Change::PullRequest(pull_request(
            Some(pull_request_details()),
            Some(MergeProgress::Requested),
        )),
        Change::PullRequest(pull_request(
            None,
            Some(MergeProgress::Failed(MergeFailure {
                message: "There are newer commits.".into(),
            })),
        )),
        Change::Worktree(worktree(WorktreeState::Creating)),
        Change::Worktree(worktree(WorktreeState::Kept(KeptWorktree {
            message: "One commit is not pushed.".into(),
            snapshot: Some("5e884898da28".into()),
        }))),
        Change::Worktree(worktree(WorktreeState::Failed(WorktreeFailure {
            message: "The branch exists already.".into(),
        }))),
        Change::Worktree(worktree(WorktreeState::Removed)),
        Change::Worktree(Worktree {
            setup: Some(WorktreeSetup::Running),
            ..worktree(WorktreeState::Ready)
        }),
        Change::Worktree(Worktree {
            setup: Some(WorktreeSetup::Failed(SetupFailure {
                message: "The command ended with code 1.".into(),
                output: "npm error\n".into(),
            })),
            ..worktree(WorktreeState::Ready)
        }),
        Change::StandingAnswer(standing_answer(
            AnswerPlace::Project(project_id()),
            Some("You can merge everything in this project"),
        )),
        Change::StandingAnswerRemoved(StandingAnswerRemoved {
            standing_answer_id: StandingAnswerId("standing-answer-1".into()),
        }),
        Change::WebPage(web_page(None, true)),
        Change::WebPage(web_page(Some(chat_id()), false)),
        Change::Terminal(terminal(TerminalState::Exited(TerminalExit {
            code: Some(1),
        }))),
        Change::Terminal(terminal(TerminalState::Lost)),
        Change::Terminal(terminal(TerminalState::Closed)),
        Change::PlanLimits(plan_limits(AutomaticWork::Paused(PausedWork {
            since: 1_800_000_000_000,
            until: Some(1_800_000_003_000),
        }))),
        Change::PlanLimits(plan_limits(AutomaticWork::Continued(ContinuedWork {
            until: None,
        }))),
        Change::PullRequest(PullRequest {
            fix: Some(AutomaticFix {
                state: FixState::Working,
                problems: vec![
                    FixProblem::Check(FailedCheck {
                        name: "Build".into(),
                        url: Some("https://github.com/example/website/actions/runs/1".into()),
                    }),
                    FixProblem::Comment(FixedComment {
                        author: "example".into(),
                        url: "https://github.com/example/website/pull/12#discussion_r1".into(),
                    }),
                    FixProblem::Conflicts,
                ],
                attempt: 2,
                max_attempts: 3,
                chat_id: Some(chat_id()),
            }),
            ..pull_request(None, None)
        }),
        Change::Decision(decision(DecisionState::Answered(DecisionAnswer {
            option_id: "again".into(),
        }))),
        Change::Decision(decision(DecisionState::Withdrawn)),
        Change::Decision(Decision {
            quote: None,
            quotes: ["example", "another"].map(quote_by).into(),
            ..decision(DecisionState::Open)
        }),
        Change::Settings(ServerSettings {
            start_folder: Some("/work".into()),
            start_folders: vec!["/work".into(), "/home/me/tool".into()],
            default_agent_id: Some(AgentId("fake".into())),
            agent_defaults: vec![AgentDefaults {
                agent_id: AgentId("fake".into()),
                settings: chat_settings(),
            }],
        }),
        Change::Service(service(ServiceId::Linear, ServiceState::SignInRejected)),
        Change::Service(service(
            ServiceId::GitHub,
            ServiceState::LimitReached(LimitReached {
                until: Some(1_800_000_000_000),
            }),
        )),
    ]
}

fn blocks() -> Vec<Block> {
    vec![
        Block::Text(TextBlock {
            text: "2 files".into(),
        }),
        Block::Image(ImageBlock {
            mime_type: "image/png".into(),
            data: "iVBORw0KGgo=".into(),
        }),
        Block::Link(LinkBlock {
            uri: "file:///work/example/a.txt".into(),
            name: "a.txt".into(),
        }),
        Block::Diff(DiffBlock {
            path: "/work/example/a.txt".into(),
            old_text: None,
            new_text: "hello\n".into(),
        }),
        Block::Other(OtherContent {
            kind: "audio".into(),
            json: "{}".into(),
        }),
    ]
}

fn items() -> Vec<Item> {
    let mut child = item(
        8,
        ItemContent::Thought(AgentText {
            text: "Looking".into(),
            attachments: vec![],
            complete: false,
        }),
    );
    child.parent_id = Some(ItemId("item-5".into()));
    vec![
        Item {
            turn_id: None,
            ..item(
                1,
                ItemContent::UserMessage(UserMessage {
                    text: "Hej! 👋 \"quotes\" and\nnew lines".into(),
                    attachments: vec![attachment()],
                    sender: Sender::User,
                    delivery: Delivery::Waiting,
                }),
            )
        },
        item(
            2,
            ItemContent::AgentMessage(AgentText {
                text: "Done.".into(),
                attachments: blocks(),
                complete: true,
            }),
        ),
        item(
            3,
            ItemContent::ToolCall(ToolCall {
                name: Some("Read".into()),
                title: "Read a.txt".into(),
                kind: ToolKind::Read,
                status: ToolStatus::Succeeded,
                content: blocks(),
                locations: vec![FileLocation {
                    path: "/work/example/a.txt".into(),
                    line: Some(3),
                }],
                input_json: Some("{\"path\":\"a.txt\"}".into()),
                output_json: None,
            }),
        ),
        item(
            4,
            ItemContent::Plan(Plan {
                entries: vec![PlanEntry {
                    text: "Read the code".into(),
                    priority: PlanPriority::High,
                    status: PlanStatus::InProgress,
                }],
            }),
        ),
        item(
            5,
            ItemContent::Subagent(Subagent {
                title: "Search the tests".into(),
                status: WorkStatus::Running,
            }),
        ),
        item(
            6,
            ItemContent::Shell(BackgroundShell {
                command: "npm test".into(),
                status: WorkStatus::Failed,
                output: "1 failed\n".into(),
                exit_code: Some(1),
            }),
        ),
        item(
            7,
            ItemContent::Notice(Notice {
                level: NoticeLevel::Warning,
                text: "The agent was restarted.".into(),
            }),
        ),
        child,
        item(
            10,
            ItemContent::StandingAnswer(StandingAnswerNote {
                answer: standing_answer(AnswerPlace::Task(task_id()), Some("Go ahead")),
                removed: false,
            }),
        ),
        item(
            10,
            ItemContent::AgentSwitch(AgentSwitch {
                from: AgentId("fake".into()),
                to: AgentId("other".into()),
                brief: "The user wants a form.".into(),
            }),
        ),
        item(
            11,
            ItemContent::UserMessage(UserMessage {
                text: "The check Build failed.".into(),
                attachments: vec![],
                sender: Sender::Skipper,
                delivery: Delivery::Delivered,
            }),
        ),
        item(
            9,
            ItemContent::Other(OtherContent {
                kind: "compaction".into(),
                json: "{\"a\":1}".into(),
            }),
        ),
    ]
}

fn request(content: RequestContent, state: RequestState) -> Request {
    Request {
        id: RequestId("request-1".into()),
        chat_id: chat_id(),
        turn_id: Some(turn_id()),
        subagent_id: Some(ItemId("item-5".into())),
        tool_call_id: Some(ItemId("item-3".into())),
        created_at: 1_800_000_000_000,
        content,
        state,
    }
}

fn permission() -> RequestContent {
    RequestContent::Permission(Permission {
        title: "Run npm test".into(),
        options: vec![
            PermissionOption {
                id: "yes".into(),
                label: "Allow".into(),
                kind: PermissionKind::AllowOnce,
                lasting: None,
            },
            PermissionOption {
                id: "no".into(),
                label: "Reject".into(),
                kind: PermissionKind::RejectOnce,
                lasting: None,
            },
            PermissionOption {
                id: "always".into(),
                label: "Allow, and don't ask again in this project".into(),
                kind: PermissionKind::AllowAlways,
                lasting: Some(LastingChoice {
                    action: AskedFirst::Merge,
                    place: AnswerPlace::Project(project_id()),
                }),
            },
        ],
    })
}

fn questions() -> RequestContent {
    RequestContent::Questions(Questions {
        questions: vec![Question {
            id: "q1".into(),
            text: "Which database?".into(),
            options: vec![QuestionOption {
                id: "sqlite".into(),
                label: "SQLite".into(),
                description: Some("One file".into()),
            }],
            allows_several: false,
            allows_text: true,
        }],
    })
}

fn permission_answer() -> Answer {
    Answer::Permission(PermissionAnswer {
        option_id: "yes".into(),
        note: None,
    })
}

fn questions_answer() -> Answer {
    Answer::Questions(QuestionsAnswer {
        answers: vec![QuestionAnswer {
            question_id: "q1".into(),
            option_ids: vec!["sqlite".into()],
            text: Some("In one file".into()),
        }],
    })
}

#[test]
fn client_messages() {
    let commands = [
        Command::CreateChat(CreateChat {
            agent_id: AgentId("fake".into()),
            folder: Some("/work/example".into()),
            title: None,
            project_id: None,
            task_id: None,
            settings: None,
        }),
        Command::CreateChat(CreateChat {
            agent_id: AgentId("fake".into()),
            folder: None,
            title: None,
            project_id: None,
            task_id: None,
            settings: Some(chat_settings()),
        }),
        Command::EditSettings(EditSettings {
            start_folder: Some("~/code".into()),
            add_start_folder: Some("~/code/acme".into()),
            remove_start_folder: Some("/work/old".into()),
            default_agent_id: None,
            agent_defaults: Some(AgentDefaults {
                agent_id: AgentId("fake".into()),
                settings: ChatSettings::default(),
            }),
        }),
        Command::EditChatSettings(EditChatSettings {
            chat_id: chat_id(),
            settings: chat_settings(),
        }),
        Command::UploadAttachment(UploadAttachment {
            attachment: attachment(),
            offset: 0,
            data: "iVBORw0KGgo=".into(),
        }),
        Command::EditMessage(EditMessage {
            item_id: ItemId("item-1".into()),
            text: "Hello again".into(),
            attachments: vec![],
        }),
        Command::RemoveMessage(RemoveMessage {
            item_id: ItemId("item-1".into()),
        }),
        Command::DismissOutsideMerge(DismissOutsideMerge {
            pull_request_id: PullRequestId("pull-request-1".into()),
        }),
        Command::SetStandingAnswer(SetStandingAnswer {
            action: AskedFirst::PushToMainBranch,
            place: AnswerPlace::Chat(chat_id()),
            allowed: false,
        }),
        Command::RemoveStandingAnswer(RemoveStandingAnswer {
            standing_answer_id: StandingAnswerId("standing-answer-1".into()),
        }),
        Command::SaveFile(SaveFile {
            place: FilesPlace::Worktree(WorktreeId("worktree-1".into())),
            path: "src/form.html".into(),
            text: "<form>\n".into(),
            version: Some("version-1".into()),
        }),
        Command::SetRepositorySetup(SetRepositorySetup {
            repository_id: repository_id(),
            command: Some("npm install".into()),
        }),
        Command::AnswerRequest(AnswerRequest {
            request_id: RequestId("request-3".into()),
            answer: plan_answer(),
        }),
        Command::RenameChat(RenameChat {
            chat_id: chat_id(),
            title: "New title".into(),
        }),
        Command::ArchiveChat(ArchiveChat {
            chat_id: chat_id(),
            archived: true,
        }),
        Command::SendMessage(SendMessage {
            chat_id: chat_id(),
            text: "Hello".into(),
            attachments: vec![AttachmentId("attachment-1".into())],
        }),
        Command::Interrupt(Interrupt { chat_id: chat_id() }),
        Command::AnswerRequest(AnswerRequest {
            request_id: RequestId("request-1".into()),
            answer: permission_answer(),
        }),
        Command::AnswerRequest(AnswerRequest {
            request_id: RequestId("request-2".into()),
            answer: questions_answer(),
        }),
        Command::SwitchAgent(SwitchAgent {
            chat_id: chat_id(),
            agent_id: AgentId("other".into()),
            interrupt: true,
        }),
        Command::AnswerDecision(AnswerDecision {
            decision_id: DecisionId("decision-1".into()),
            option_id: "again".into(),
        }),
        Command::ContinueAutomaticWork(ContinueAutomaticWork {
            agent_id: AgentId("fake".into()),
        }),
        Command::RemoveDevice(RemoveDevice {
            device_id: DeviceId("device-2".into()),
        }),
        Command::CreateProject(CreateProject {
            title: Some("New website".into()),
            agent_id: AgentId("fake".into()),
            ticket_id: Some(TicketId("ticket-1".into())),
            repository_folders: vec!["/work/website".into()],
            start_folder: Some("~/code/acme".into()),
        }),
        Command::EditProject(EditProject {
            project_id: project_id(),
            title: None,
            agent_id: None,
            pinned: Some(true),
            archived: None,
            automatic_fixes: Some(false),
        }),
        Command::AddRepository(AddRepository {
            project_id: project_id(),
            folder: "/work/website".into(),
        }),
        Command::RemoveRepository(RemoveRepository {
            project_id: project_id(),
            repository_id: repository_id(),
        }),
        Command::TrustRepository(TrustRepository {
            repository_id: repository_id(),
            trusted: true,
        }),
        Command::CreateTask(CreateTask {
            project_id: project_id(),
            parent_id: Some(task_id()),
            title: "Add a form".into(),
            description: "With **two** fields".into(),
            ticket_id: None,
        }),
        Command::EditTask(EditTask {
            task_id: task_id(),
            title: Some("Add two forms".into()),
            description: None,
        }),
        Command::StartTask(StartTask {
            task_id: task_id(),
            agent_id: Some(AgentId("fake".into())),
        }),
        Command::CloseTask(CloseTask {
            task_id: task_id(),
            closed: Some(TaskClosure::Canceled),
        }),
        Command::RemoveWorktree(RemoveWorktree {
            worktree_id: WorktreeId("worktree-1".into()),
            discard: None,
        }),
        Command::RemoveWorktree(RemoveWorktree {
            worktree_id: WorktreeId("worktree-1".into()),
            discard: Some("It has 1 changed file that is not committed.".into()),
        }),
        Command::CloneRepository(CloneRepository {
            address: "example/website".into(),
            parent: Some("/work".into()),
        }),
        Command::AddPullRequest(AddPullRequest {
            task_id: task_id(),
            url: "https://github.com/example/website/pull/12".into(),
        }),
        Command::MergePullRequest(MergePullRequest {
            pull_request_id: PullRequestId("pull-request-1".into()),
            commit: "0123abcd".into(),
            method: MergeMethod::Squash,
        }),
        Command::OpenTerminal(OpenTerminal {
            place: TerminalPlace::Folder("/work/website".into()),
            columns: 80,
            rows: 24,
        }),
        Command::OpenTerminal(OpenTerminal {
            place: TerminalPlace::Worktree(WorktreeId("worktree-1".into())),
            columns: 80,
            rows: 24,
        }),
        Command::OpenTerminal(OpenTerminal {
            place: TerminalPlace::Project(project_id()),
            columns: 80,
            rows: 24,
        }),
        Command::ResizeTerminal(ResizeTerminal {
            terminal_id: terminal_id(),
            columns: 120,
            rows: 40,
        }),
        Command::CloseTerminal(CloseTerminal {
            terminal_id: terminal_id(),
        }),
        Command::ConnectLinear(ConnectLinear {
            api_key: Secret("example-key".into()),
        }),
        Command::DisconnectLinear,
        Command::UpdateServer,
    ];
    let queries = [
        Query::ChatItems(ChatItemsQuery {
            chat_id: chat_id(),
            before: Some(200),
            limit: 50,
        }),
        Query::ChatItems(ChatItemsQuery {
            chat_id: chat_id(),
            before: None,
            limit: 50,
        }),
        Query::Devices,
        Query::FindTickets(FindTicketsQuery {
            text: "login".into(),
            limit: 20,
        }),
        Query::FindFolders(FindFoldersQuery {
            text: "~/code/we".into(),
            repositories_only: true,
            limit: 20,
        }),
        Query::FindFiles(FindFilesQuery {
            chat_id: chat_id(),
            text: "form".into(),
            limit: 20,
        }),
        Query::ListFolder(ListFolderQuery {
            place: FilesPlace::Chat(chat_id()),
            path: String::new(),
        }),
        Query::ReadFile(ReadFileQuery {
            place: FilesPlace::Worktree(WorktreeId("worktree-1".into())),
            path: "src/form.html".into(),
        }),
        Query::AgentOptions(AgentOptionsQuery {
            agent_id: AgentId("fake".into()),
            chat_id: Some(chat_id()),
        }),
        Query::Attachment(AttachmentQuery {
            attachment_id: AttachmentId("attachment-1".into()),
            offset: 0,
        }),
        Query::ChangedFiles(ChangedFilesQuery {
            place: ChangesPlace::Worktree(WorktreeId("worktree-1".into())),
        }),
        Query::FileChange(FileChangeQuery {
            place: ChangesPlace::PullRequest(PullRequestId("pull-request-1".into())),
            path: "src/form.html".into(),
        }),
        Query::Search(SearchQuery {
            text: "form".into(),
            limit: 20,
        }),
    ];
    let mut messages = vec![
        ClientMessage::Pair(Pair {
            code: "example-code".into(),
            device_name: "Example Mac".into(),
            public_key: "BAEC".into(),
        }),
        ClientMessage::SignIn(SignIn {
            device_id: DeviceId("device-1".into()),
            protocol: 1,
            signature: "MEUC".into(),
        }),
        ClientMessage::Subscribe(Subscribe { after: None }),
        ClientMessage::Subscribe(Subscribe {
            after: Some(cursor()),
        }),
        ClientMessage::AttachTerminal(AttachTerminal {
            terminal_id: terminal_id(),
            channel: 1,
            after: Some(4_096),
        }),
        ClientMessage::DetachTerminal(DetachTerminal { channel: 1 }),
    ];
    messages.extend(commands.into_iter().enumerate().map(|(n, command)| {
        ClientMessage::Command(CommandCall {
            id: CommandId(format!("command-{n}")),
            command,
        })
    }));
    messages.extend(queries.into_iter().enumerate().map(|(n, query)| {
        ClientMessage::Query(QueryCall {
            id: QueryId(format!("query-{n}")),
            query,
        })
    }));
    check("client-messages.json", &messages);
}

#[test]
fn server_messages() {
    let failure = || Failure {
        reason: FailureReason::NotFound,
        message: "That chat does not exist.".into(),
    };
    let mut changes = vec![
        Change::Chat(chat(ChatStatus::Idle)),
        Change::Turn(turn(TurnStart::Agent, Some(TurnEndReason::AgentLost))),
        Change::TextAppended(TextAppended {
            chat_id: chat_id(),
            item_id: ItemId("item-2".into()),
            text: " More".into(),
        }),
        Change::Request(request(
            permission(),
            RequestState::Answered(permission_answer()),
        )),
        Change::Request(request(
            questions(),
            RequestState::Answered(questions_answer()),
        )),
        Change::Request(request(permission(), RequestState::Withdrawn)),
        Change::Request(request(plan(), RequestState::Answered(plan_answer()))),
        Change::ItemRemoved(ItemRemoved {
            chat_id: chat_id(),
            item_id: ItemId("item-1".into()),
        }),
    ];
    changes.extend(items().into_iter().map(Change::Item));
    changes.extend(project_changes());

    let mut messages = vec![
        ServerMessage::Hello(Hello {
            oldest_protocol: 1,
            newest_protocol: 1,
            challenge: "example-challenge".into(),
        }),
        ServerMessage::Paired(Paired {
            device_id: DeviceId("device-1".into()),
        }),
        ServerMessage::Welcome(Welcome {
            server_name: "Example server".into(),
            server_version: "0.1.0".into(),
            log_id: LogId("log-1".into()),
            agents: vec![agent()],
        }),
        ServerMessage::Refused(Refused {
            reason: RefusedReason::PairingFailed,
        }),
        ServerMessage::Snapshot(Snapshot {
            cursor: cursor(),
            chats: vec![chat(ChatStatus::NeedsYou)],
            running_turns: vec![turn(TurnStart::Message, None)],
            open_requests: vec![
                request(permission(), RequestState::Open),
                request(questions(), RequestState::Open),
            ],
            open_decisions: vec![decision(DecisionState::Open)],
            running_work: vec![item(
                5,
                ItemContent::Subagent(Subagent {
                    title: "Search the tests".into(),
                    status: WorkStatus::Running,
                }),
            )],
            projects: vec![project()],
            repositories: vec![repository(RepositoryTrust::Trusted)],
            tasks: vec![task(TaskStatus::Working, None)],
            tickets: vec![ticket()],
            pull_requests: vec![pull_request(None, None)],
            worktrees: vec![worktree(WorktreeState::Ready)],
            terminals: vec![terminal(TerminalState::Running)],
            plan_limits: vec![plan_limits(AutomaticWork::Allowed)],
            web_pages: vec![web_page(Some(chat_id()), true)],
            services: vec![service(ServiceId::Linear, ServiceState::Connected)],
            standing_answers: vec![standing_answer(AnswerPlace::Server, None)],
            settings: ServerSettings::default(),
        }),
        ServerMessage::CaughtUp,
        ServerMessage::TerminalDetached(TerminalDetached {
            channel: 1,
            reason: DetachReason::Ended,
        }),
    ];
    messages.extend(changes.into_iter().zip(42..).map(|(change, seq)| {
        ServerMessage::Event(Event {
            seq,
            at: 1_800_000_000_000,
            change,
        })
    }));
    messages.extend(
        [
            CommandOutcome::Done,
            CommandOutcome::ChatCreated(ChatCreated { chat_id: chat_id() }),
            CommandOutcome::MessageSaved(MessageSaved {
                item_id: ItemId("item-1".into()),
            }),
            CommandOutcome::ProjectCreated(ProjectCreated {
                project_id: project_id(),
                chat_id: chat_id(),
            }),
            CommandOutcome::RepositoryAdded(RepositoryAdded {
                repository_id: repository_id(),
            }),
            CommandOutcome::TaskCreated(TaskCreated { task_id: task_id() }),
            CommandOutcome::PullRequestAdded(PullRequestAdded {
                pull_request_id: PullRequestId("pull-request-1".into()),
            }),
            CommandOutcome::TerminalOpened(TerminalOpened {
                terminal_id: terminal_id(),
            }),
            CommandOutcome::FileSaved(FileSaved {
                version: "version-2".into(),
            }),
            CommandOutcome::FileChanged(FileChanged {
                version: Some("version-3".into()),
            }),
            CommandOutcome::Failed(failure()),
        ]
        .map(|outcome| {
            ServerMessage::CommandResult(CommandResult {
                id: CommandId("command-1".into()),
                outcome,
            })
        }),
    );
    messages.extend(
        [
            QueryOutcome::ChatItems(ChatItems {
                chat_id: chat_id(),
                items: items(),
                turns: vec![turn(TurnStart::Message, Some(TurnEndReason::Finished))],
                requests: vec![request(
                    permission(),
                    RequestState::Answered(permission_answer()),
                )],
                has_more: true,
            }),
            QueryOutcome::Devices(Devices {
                devices: vec![Device {
                    id: DeviceId("device-1".into()),
                    name: "Example Mac".into(),
                    paired_at: 1_800_000_000_000,
                    last_used_at: None,
                    is_this_device: true,
                }],
            }),
            QueryOutcome::Tickets(Tickets {
                tickets: vec![ticket()],
            }),
            QueryOutcome::Folders(Folders {
                folders: vec![Folder {
                    path: "/work/website".into(),
                    is_repository: true,
                }],
            }),
            QueryOutcome::Files(FoundFiles {
                files: vec![FoundFile {
                    path: "src/form.html".into(),
                    is_folder: false,
                }],
            }),
            QueryOutcome::Folder(FolderContents {
                entries: vec![FolderEntry {
                    name: "src".into(),
                    is_folder: true,
                }],
                has_more: false,
            }),
            QueryOutcome::File(FileContent::Text(TextFile {
                text: "<form>\n".into(),
                version: "version-1".into(),
            })),
            QueryOutcome::File(FileContent::Binary),
            QueryOutcome::File(FileContent::TooLarge),
            QueryOutcome::AgentOptions(AgentOptions {
                models: vec![Model {
                    id: "large".into(),
                    name: "Large".into(),
                    description: Some("For hard work".into()),
                    effort_levels: vec!["low".into(), "high".into()],
                    default_effort: Some("low".into()),
                    is_default: true,
                    supports_fast: true,
                }],
                commands: vec![AgentCommand {
                    name: "review".into(),
                    description: "Reads the changes".into(),
                    argument_hint: Some("[file]".into()),
                }],
            }),
            QueryOutcome::Attachment(AttachmentPart {
                data: "iVBORw0KGgo=".into(),
            }),
            QueryOutcome::ChangedFiles(ChangedFiles {
                files: vec![changed_file()],
                has_more: false,
            }),
            file_change(FileChangeContent::Text(TextChange {
                hunks: vec![Hunk {
                    old_start: 3,
                    new_start: 3,
                    heading: Some("<body>".into()),
                    lines: vec![
                        changed_line(LineKind::Unchanged, "<form>"),
                        changed_line(LineKind::Removed, "<input>"),
                        changed_line(LineKind::Added, "<input name=\"a\">"),
                    ],
                }],
            })),
            file_change(FileChangeContent::Binary),
            file_change(FileChangeContent::TooLarge),
            QueryOutcome::SearchResults(SearchResults {
                results: vec![
                    found(SearchTarget::Project(project_id())),
                    found(SearchTarget::Task(task_id())),
                    found(SearchTarget::Chat(chat_id())),
                    found(SearchTarget::Message(MessageTarget {
                        chat_id: chat_id(),
                        item_id: ItemId("item-2".into()),
                        position: 2,
                    })),
                    found(SearchTarget::Ticket(TicketId("ticket-1".into()))),
                    found(SearchTarget::PullRequest(PullRequestId(
                        "pull-request-1".into(),
                    ))),
                ],
            }),
            QueryOutcome::Failed(failure()),
        ]
        .map(|outcome| {
            ServerMessage::QueryResult(QueryResult {
                id: QueryId("query-1".into()),
                outcome,
            })
        }),
    );
    check("server-messages.json", &messages);
}

#[test]
fn unknown_fields_are_ignored() {
    let json = r#"{"type":"subscribe","data":{"after":null,"later":true}}"#;
    let message: ClientMessage = serde_json::from_str(json).unwrap();
    assert_eq!(message, ClientMessage::Subscribe(Subscribe { after: None }));
}

#[test]
fn pairing_link() {
    let link = PairingLink {
        address: "[::1]:7420".into(),
        fingerprint: "ab".repeat(32),
        code: "example-code".into(),
    };
    let text = link.to_string();
    assert_eq!(
        text,
        format!(
            "skipper://pair?address=[::1]:7420&fingerprint={}&code=example-code",
            "ab".repeat(32)
        )
    );
    assert_eq!(text.parse(), Ok(link.clone()));
    assert!(!format!("{link:?}").contains("example-code"));

    for bad in [
        "",
        "https://pair?address=a:1",
        &text.replace("&code=example-code", ""),
        &text.replace("example-code", ""),
        &text.replace("abab", "AB"),
        &format!("{text}&code=other"),
    ] {
        assert_eq!(bad.parse::<PairingLink>(), Err(InvalidPairingLink), "{bad}");
    }
}

#[test]
fn sign_in_text_is_fixed() {
    assert_eq!(
        sign_in_text("challenge", "fingerprint", &DeviceId("device-1".into()), 1),
        "skipper-sign-in\nchallenge\nfingerprint\ndevice-1\n1"
    );
}

#[test]
fn terminal_frames_are_fixed() {
    let output = |position, reset, bytes: &[u8]| {
        TerminalFrame::Output(TerminalOutput {
            channel: 258,
            position,
            reset,
            bytes: bytes.to_vec(),
        })
    };
    let input = TerminalFrame::Input {
        channel: 258,
        bytes: b"ls\n".to_vec(),
    };
    // The Swift tests have the same examples.
    for (frame, bytes) in [
        (
            output(259, false, b"\x1b[0m"),
            &b"\x01\0\0\x01\x02\0\0\0\0\0\0\x01\x03\x1b[0m"[..],
        ),
        (output(0, true, b""), b"\x02\0\0\x01\x02\0\0\0\0\0\0\0\0"),
        (input, b"\x03\0\0\x01\x02ls\n"),
    ] {
        assert_eq!(frame.encode(), bytes);
        assert_eq!(TerminalFrame::decode(bytes), Some(frame));
    }
    for bad in [
        &b""[..],
        b"\x03\0\0\x01",
        b"\x01\0\0\x01\x02\0",
        b"\x04\0\0\x01\x02ls",
    ] {
        assert_eq!(TerminalFrame::decode(bad), None);
    }
}

#[test]
fn a_secret_does_not_show_in_logs() {
    let command = Command::ConnectLinear(ConnectLinear {
        api_key: Secret("example-key".into()),
    });
    assert!(!format!("{command:?}").contains("example-key"));
}
