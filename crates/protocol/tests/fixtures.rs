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
        },
    }
}

fn chat(status: ChatStatus) -> Chat {
    Chat {
        id: chat_id(),
        title: "Fix the login page".into(),
        agent_id: AgentId("fake".into()),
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
            },
            PermissionOption {
                id: "no".into(),
                label: "Reject".into(),
                kind: PermissionKind::RejectOnce,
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
            folder: "/work/example".into(),
            title: None,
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
        Command::RemoveDevice(RemoveDevice {
            device_id: DeviceId("device-2".into()),
        }),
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
    ];
    changes.extend(items().into_iter().map(Change::Item));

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
        }),
        ServerMessage::CaughtUp,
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
