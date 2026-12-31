//! What only shows inside the database.

use std::path::Path;

use skipper_protocol::*;
use skipper_server::driver::{AgentEvent, Drivers};
use skipper_server::fake_driver::FakeDriver;
use skipper_server::paths::DataDir;
use skipper_server::store::{Store, Tx, new_id};

fn open() -> (tempfile::TempDir, Store) {
    let folder = tempfile::tempdir().unwrap();
    let store = Store::open(&folder.path().join("test.db")).unwrap();
    (folder, store)
}

fn chat(tx: &Tx) -> Chat {
    Chat {
        settings: ChatSettings::default(),
        id: ChatId(new_id()),
        project_id: None,
        task_id: None,
        title: "Test".into(),
        agent_id: AgentId("fake".into()),
        next_agent_id: None,
        folder: "/".into(),
        status: ChatStatus::Idle,
        archived: false,
        context: None,
        created_at: tx.now,
        updated_at: tx.now,
    }
}

fn message(chat: &Chat, text: &str, complete: bool) -> Item {
    Item {
        id: ItemId("item".into()),
        chat_id: chat.id.clone(),
        turn_id: None,
        parent_id: None,
        position: 1,
        created_at: 0,
        content: ItemContent::AgentMessage(AgentText {
            text: text.into(),
            attachments: vec![],
            complete,
        }),
    }
}

#[test]
fn a_pairing_code_expires_after_five_minutes() {
    let (_folder, store) = open();
    let pair = |code: String| {
        Pair {
        code,
        device_name: "Test".into(),
        // The curve's base point, which is a valid public key.
        public_key: "BGsX0fLhLEJH+Lzm5WOkQPJ3A32BLeszoPShOUXYmMKWT+NC4v4af5uO5+tKfA+eFivOM1drMV7Oy7ZAaDe/UfU=".into(),
    }
    };
    let minutes = |minutes: u64| minutes * 60 * 1000;
    for (later, works) in [(minutes(5) - 1, true), (minutes(5), false)] {
        let (code, start) = store
            .write(|tx| Ok((tx.create_pairing_code()?, tx.now)))
            .unwrap();
        let paired = store
            .write_at(start + later, |tx| tx.pair(&pair(code)))
            .unwrap();
        assert_eq!(paired.is_some(), works);
    }
}

#[test]
fn a_finished_text_replaces_its_steps_in_the_log() {
    let (_folder, store) = open();
    let start = store.read(|tx| tx.latest_seq()).unwrap();
    store
        .write(|tx| {
            let chat = chat(tx);
            tx.put_chat(&chat)?;
            tx.put_item(&message(&chat, "a", false))?;
            tx.put_appended(&message(&chat, "ab", false), "b")?;
            tx.put_appended(&message(&chat, "abc", false), "c")?;
            assert_eq!(tx.events_after(start, 100)?.len(), 4);
            tx.put_item(&message(&chat, "abc", true))
        })
        .unwrap();
    let events = store.read(|tx| tx.events_after(start, 100)).unwrap();
    let numbers: Vec<u64> = events.iter().map(|event| event.seq - start).collect();
    assert_eq!(numbers, [1, 2, 5]);
}

#[test]
fn a_failed_change_leaves_nothing_behind() {
    let (_folder, store) = open();
    let watch = store.watch();
    let result: anyhow::Result<()> = store.write(|tx| {
        tx.put_chat(&chat(tx))?;
        anyhow::bail!("stop")
    });
    assert!(result.is_err());
    assert!(store.read(|tx| tx.snapshot()).unwrap().chats.is_empty());
    assert!(!watch.has_changed().unwrap());
}

#[test]
fn a_backup_opens_and_makes_clients_start_over() {
    let (folder, store) = open();
    store.write(|tx| tx.put_chat(&chat(tx))).unwrap();
    let copies = folder.path().join("copies");
    std::fs::create_dir(&copies).unwrap();
    for day in 1..=9 {
        std::fs::write(copies.join(format!("skipper-2020-01-0{day}.db")), "").unwrap();
    }
    store.back_up(&copies).unwrap();
    store.back_up(&copies).unwrap();

    let mut names: Vec<_> = std::fs::read_dir(&copies)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    names.sort();
    assert_eq!(names.len(), 7);

    let copy = Store::open(names.last().unwrap()).unwrap();
    let old = store.read(|tx| tx.snapshot()).unwrap();
    let new = copy.read(|tx| tx.snapshot()).unwrap();
    assert_eq!(old.chats, new.chats);
    assert_ne!(old.cursor.log_id, new.cursor.log_id);
}

#[test]
fn a_database_can_be_opened_by_several_at_once() {
    for _ in 0..20 {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("test.db");
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| {
                    let store = Store::open(&path).unwrap();
                    store.write(|tx| tx.put_chat(&chat(tx))).unwrap();
                });
            }
        });
        let chats = Store::open(&path).unwrap().read(|tx| tx.snapshot());
        assert_eq!(chats.unwrap().chats.len(), 8);
    }
}

#[test]
fn a_recovery_that_never_starts_is_not_forgotten() {
    let (_folder, store) = open();
    for steers in [false, true] {
        let driver = FakeDriver {
            program: String::new(),
            steers,
        };
        let place = tempfile::tempdir().unwrap();
        let dir = DataDir::open(place.path().join("data")).unwrap();
        let status = store
            .write(|tx| {
                let chat = chat(tx);
                tx.put_chat(&chat)?;
                let (first, _) = tx.create_session(&chat, &driver, Path::new("/"), &dir, "")?;
                let working = vec![
                    AgentEvent::Conversation {
                        resume_id: "conversation".into(),
                    },
                    AgentEvent::TurnStarted {
                        by: TurnStart::Message,
                    },
                ];
                tx.apply(&first, working, &dir)?;
                tx.session_ended(&first, "", &Drivers::default(), &dir)?;
                assert!(tx.needs_agent(&chat.id)?);

                // The server is killed before the new agent is up.
                let (second, start) =
                    tx.create_session(&chat, &driver, Path::new("/"), &dir, "")?;
                assert_eq!(start.resume.as_deref(), Some("conversation"));
                assert_eq!(tx.chat_status(&chat.id)?, ChatStatus::Working);
                tx.session_ended(&second, "", &Drivers::default(), &dir)?;
                tx.chat_status(&chat.id)
            })
            .unwrap();
        assert_eq!(status, ChatStatus::Failed);
    }
}

#[test]
fn a_database_from_before_projects_keeps_its_chats() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("test.db");
    // What the first version wrote, so this must not follow later changes.
    let chat = r#"{"id":"chat-1","title":"Old","agentId":"claude","folder":"/","status":"idle",
        "archived":false,"context":null,"createdAt":1,"updatedAt":2}"#;
    let old = rusqlite::Connection::open(&path).unwrap();
    old.execute_batch(include_str!("../src/schema/001_start.sql"))
        .unwrap();
    old.execute(
        "INSERT INTO chats (id, value, resume_id) VALUES ('chat-1', ?1, 'conversation')",
        [chat],
    )
    .unwrap();
    old.execute(
        "INSERT INTO events (at, change) VALUES (1, ?1)",
        [format!(r#"{{"type":"chat","data":{chat}}}"#)],
    )
    .unwrap();
    old.execute("INSERT INTO meta VALUES ('log_id', 'log-1')", [])
        .unwrap();
    old.pragma_update(None, "user_version", 1).unwrap();
    drop(old);

    let store = Store::open(&path).unwrap();
    let snapshot = store.read(|tx| tx.snapshot()).unwrap();
    let [chat] = &snapshot.chats[..] else {
        panic!("expected one chat");
    };
    assert_eq!((chat.title.as_str(), &chat.project_id), ("Old", &None));
    // The saved events are too old to read, so an app that was connected starts over.
    assert_ne!(snapshot.cursor.log_id, LogId("log-1".into()));
    assert!(store.read(|tx| tx.events_after(0, 10)).unwrap().is_empty());
    store
        .write(|tx| {
            tx.put_chat(&Chat {
                title: "New".into(),
                ..chat.clone()
            })
        })
        .unwrap();
    let new = store.read(|tx| tx.chat(&chat.id)).unwrap().unwrap();
    assert_eq!(new.title, "New");
}

#[test]
fn a_database_from_before_automatic_work_keeps_its_content() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("test.db");
    // What the server wrote before, so this must not follow later changes.
    let old = rusqlite::Connection::open(&path).unwrap();
    for schema in [
        include_str!("../src/schema/001_start.sql"),
        include_str!("../src/schema/002_projects.sql"),
        include_str!("../src/schema/003_agent_tools.sql"),
    ] {
        old.execute_batch(schema).unwrap();
    }
    old.execute_batch(
        r#"
        INSERT INTO meta VALUES ('log_id', 'log-1');
        INSERT INTO projects VALUES ('project-1', '{"id":"project-1","title":"Old",
            "chatId":"chat-1","agentId":"claude","repositoryIds":[],"ticketId":null,
            "pinned":true,"archived":false,"createdAt":1,"updatedAt":2}');
        INSERT INTO chats (id, project_id, value) VALUES ('chat-1', 'project-1',
            '{"id":"chat-1","projectId":"project-1","taskId":null,"title":"Old",
            "agentId":"claude","folder":"/","status":"working","archived":false,
            "context":null,"createdAt":1,"updatedAt":2}');
        INSERT INTO items (id, chat_id, position, value) VALUES ('item-1', 'chat-1', 1,
            '{"id":"item-1","chatId":"chat-1","turnId":null,"parentId":null,"position":1,
            "createdAt":1,"content":{"type":"userMessage","data":{"text":"Hej! 👋",
            "delivery":"delivered"}}}');
        INSERT INTO items (id, chat_id, position, value, unfinished) VALUES ('item-2',
            'chat-1', 2, '{"id":"item-2","chatId":"chat-1","turnId":null,"parentId":null,
            "position":2,"createdAt":1,"content":{"type":"shell","data":{"command":"npm test",
            "status":"running","output":"","exitCode":null}}}', 1);
        INSERT INTO pull_requests VALUES ('pull-1', 'project-1', NULL, 'github.com',
            'example/website', 12, '{"id":"pull-1","projectId":"project-1","taskId":null,
            "repository":{"host":"github.com","name":"example/website"},"number":12,
            "url":"https://github.com/example/website/pull/12","details":{"title":"Old",
            "state":"open","draft":false,"branch":"old","targetBranch":"main","commit":"abc",
            "checks":[],"openComments":[
            {"author":"a","text":"One","path":null,"line":null,"url":"https://github.com/1"},
            {"author":"b","text":"Två","path":"a.rs","line":2,"url":"https://github.com/2"}],
            "blockers":["openComments"],"mergeMethods":["squash"],"defaultMergeMethod":null},
            "problem":null,"merge":null,"updatedAt":1}');
        INSERT INTO pull_requests VALUES ('pull-2', 'project-1', NULL, 'github.com',
            'example/website', 13, '{"id":"pull-2","projectId":"project-1","taskId":null,
            "repository":{"host":"github.com","name":"example/website"},"number":13,
            "url":"https://github.com/example/website/pull/13","details":null,
            "problem":null,"merge":null,"updatedAt":1}');
        INSERT INTO plan_limits VALUES ('claude', '{"agentId":"claude","limits":[],
            "usesPaidExtra":false,"readAt":1}');
        INSERT INTO events (at, change) VALUES (1, '{"type":"project","data":{}}');
        "#,
    )
    .unwrap();
    old.pragma_update(None, "user_version", 3).unwrap();
    drop(old);

    let store = Store::open(&path).unwrap();
    let snapshot = store.read(|tx| tx.snapshot()).unwrap();
    let [project] = &snapshot.projects[..] else {
        panic!("expected one project");
    };
    assert_eq!((project.title.as_str(), project.pinned), ("Old", true));
    assert!(project.automatic_fixes);
    assert_eq!(snapshot.chats.len(), 1);
    let [pull, unread] = &snapshot.pull_requests[..] else {
        panic!("expected two pull requests");
    };
    assert_eq!((pull.number, unread.number), (12, 13));
    assert_eq!(unread.details, None);
    let comments = &pull.details.as_ref().unwrap().open_comments;
    let texts: Vec<_> = comments
        .iter()
        .map(|comment| comment.text.as_str())
        .collect();
    assert_eq!(texts, ["One", "Två"]);
    assert_eq!(comments[1].line, Some(2));
    assert!(comments.iter().all(|comment| !comment.author_can_push));
    let allowed = AutomaticWork::Allowed;
    assert_eq!(snapshot.plan_limits[0].automatic_work, allowed);
    let (items, _) = store
        .read(|tx| tx.items(&ChatId("chat-1".into()), None, 10))
        .unwrap();
    let message = UserMessage {
        attachments: vec![],
        text: "Hej! 👋".into(),
        sender: Sender::User,
        delivery: Delivery::Delivered,
    };
    assert_eq!(items[0].content, ItemContent::UserMessage(message));
    // What was said before is searched too.
    assert_eq!(search(&store, "hej").len(), 1);
    assert_eq!(snapshot.running_work, items[1..]);
    // Old messages may hold text from a ticket, so none of them can allow anything.
    let too_old: u32 = rusqlite::Connection::open(&path)
        .unwrap()
        .query_row(
            "SELECT count(*) FROM taken_back, items
             WHERE at > value ->> 'createdAt' AND items.id = 'item-1' AND action IN ('\"merge\"', '\"paidUsage\"')",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(too_old, 2);
    // Numbers go on from before, but apps start over.
    assert_eq!(snapshot.cursor.seq, 1);
    assert_ne!(snapshot.cursor.log_id, LogId("log-1".into()));
}

#[test]
fn a_project_and_all_that_belongs_to_it_is_saved_and_announced() {
    let (_folder, store) = open();
    let project_id = ProjectId("project".into());
    let task_id = TaskId("task".into());
    let github = GitHubRepository {
        host: "github.com".into(),
        name: "example/website".into(),
    };
    let project = Project {
        id: project_id.clone(),
        title: "Test".into(),
        chat_id: ChatId("chat".into()),
        agent_id: AgentId("fake".into()),
        repository_ids: vec![RepositoryId("repository".into())],
        start_folder: None,
        ticket_id: None,
        pinned: false,
        archived: false,
        automatic_fixes: true,
        created_at: 1,
        updated_at: 1,
    };
    let repository = Repository {
        setup: None,
        suggested_setup: None,
        main_branch: None,
        id: RepositoryId("repository".into()),
        name: "website".into(),
        folder: "/work/website".into(),
        github: Some(github.clone()),
        trust: RepositoryTrust::Undecided,
    };
    let task = ProjectTask {
        id: task_id.clone(),
        project_id: project_id.clone(),
        parent_id: None,
        title: "Test".into(),
        description: String::new(),
        ticket_id: Some(TicketId("ticket".into())),
        status: TaskStatus::NotStarted,
        progress: None,
        closed: None,
        created_at: 1,
        updated_at: 1,
    };
    let ticket = Ticket {
        id: TicketId("ticket".into()),
        key: "ABC-1".into(),
        title: "Test".into(),
        url: "https://linear.app/example/issue/ABC-1".into(),
        state: TicketState {
            name: "Todo".into(),
            kind: TicketStateKind::Unstarted,
        },
        parent_id: None,
        assignee: None,
        is_mine: true,
        archived: false,
        updated_at: 1,
    };
    let worktree = Worktree {
        setup: None,
        id: WorktreeId("worktree".into()),
        project_id: project_id.clone(),
        task_id: Some(task_id.clone()),
        repository_id: repository.id.clone(),
        folder: "/work/tree".into(),
        branch: "fix".into(),
        state: WorktreeState::Ready,
        created_at: 1,
    };
    let pull = PullRequest {
        id: PullRequestId("pull".into()),
        project_id: project_id.clone(),
        task_id: Some(task_id.clone()),
        repository: github,
        number: 1,
        url: "https://github.com/example/website/pull/1".into(),
        details: None,
        problem: None,
        merge: None,
        fix: None,
        outside_merge: None,
        updated_at: 1,
    };
    let terminal = Terminal {
        id: TerminalId("terminal".into()),
        project_id: Some(project_id.clone()),
        task_id: Some(task_id.clone()),
        title: "zsh".into(),
        folder: "/work/tree".into(),
        columns: 80,
        rows: 24,
        state: TerminalState::Running,
        created_at: 1,
    };
    let limits = PlanLimits {
        agent_id: AgentId("fake".into()),
        limits: vec![],
        uses_paid_extra: false,
        automatic_work: AutomaticWork::Allowed,
        read_at: 1,
    };
    let service = Service {
        id: ServiceId::GitHub,
        state: ServiceState::Connected,
        account: None,
    };
    let decision = Decision {
        id: DecisionId("decision".into()),
        kind: DecisionKind::FixesFailed,
        text: "Try again?".into(),
        details: None,
        quote: None,
        quotes: Vec::new(),
        options: vec![],
        project_id: Some(project_id.clone()),
        task_id: Some(task_id.clone()),
        pull_request_id: Some(pull.id.clone()),
        created_at: 1,
        state: DecisionState::Open,
    };
    let start = store.read(|tx| tx.latest_seq()).unwrap();
    store
        .write(|tx| {
            let task_chat = Chat {
                project_id: Some(project_id.clone()),
                task_id: Some(task_id.clone()),
                ..chat(tx)
            };
            // Twice, because each is also changed later.
            for _ in 0..2 {
                tx.put_project(&project)?;
                tx.put_repository(&repository)?;
                tx.put_task(&task)?;
                tx.put_ticket(&ticket, "What to do")?;
                tx.put_worktree(&worktree)?;
                tx.put_pull_request(&pull)?;
                tx.put_decision(&decision)?;
                tx.put_terminal(&terminal)?;
                tx.put_plan_limits(&limits)?;
                tx.put_service(&service)?;
                tx.put_chat(&task_chat)?;
            }
            Ok(())
        })
        .unwrap();
    let snapshot = store.read(|tx| tx.snapshot()).unwrap();
    // An open question changes the task, and that is news in the project.
    assert_eq!(snapshot.tasks[0].status, TaskStatus::NeedsYou);
    assert_eq!(snapshot.projects.len(), 1);
    assert_eq!(snapshot.repositories, [repository]);
    assert_eq!(snapshot.tickets, [ticket]);
    assert_eq!(snapshot.worktrees, std::slice::from_ref(&worktree));
    assert_eq!(snapshot.pull_requests, [pull]);
    assert_eq!(snapshot.open_decisions, std::slice::from_ref(&decision));
    assert_eq!(snapshot.terminals, std::slice::from_ref(&terminal));
    assert_eq!(snapshot.plan_limits, [limits]);
    // Linear was never checked, and is listed all the same.
    assert_eq!(snapshot.services.len(), 2);
    assert_eq!(snapshot.services[1], service);
    let events = store.read(|tx| tx.events_after(start, 100)).unwrap();
    let kinds: std::collections::BTreeSet<String> = events
        .iter()
        .map(|event| serde_json::to_value(&event.change).unwrap()["type"].to_string())
        .collect();
    assert_eq!(kinds.len(), 11);

    store
        .write(|tx| {
            tx.put_worktree(&Worktree {
                state: WorktreeState::Removed,
                ..worktree
            })?;
            tx.put_decision(&Decision {
                state: DecisionState::Withdrawn,
                ..decision
            })?;
            tx.put_terminal(&Terminal {
                state: TerminalState::Closed,
                ..terminal
            })
        })
        .unwrap();
    let snapshot = store.read(|tx| tx.snapshot()).unwrap();
    assert!(snapshot.worktrees.is_empty() && snapshot.terminals.is_empty());
    assert!(snapshot.open_decisions.is_empty());
}

fn search(store: &Store, text: &str) -> Vec<SearchResult> {
    let query = Query::Search(SearchQuery {
        text: text.into(),
        limit: 20,
    });
    let nobody = DeviceId("nobody".into());
    match store.read(|tx| tx.run_query(&nobody, &query)).unwrap() {
        QueryOutcome::SearchResults(found) => found.results,
        other => panic!("{other:?}"),
    }
}

#[test]
fn an_unfinished_message_is_not_searched() {
    let (_folder, store) = open();
    let chat = store
        .write(|tx| {
            let chat = chat(tx);
            tx.put_chat(&chat)?;
            tx.put_appended(&message(&chat, "One two", false), "One two")?;
            Ok(chat)
        })
        .unwrap();
    assert_eq!(search(&store, "two"), []);
    let done = message(&chat, "One two three", true);
    store.write(|tx| tx.put_item(&done)).unwrap();
    assert_eq!(search(&store, "two").len(), 1);
    // A changed text is found by its new words only.
    let changed = message(&chat, "Four", true);
    store.write(|tx| tx.put_item(&changed)).unwrap();
    assert_eq!(search(&store, "two"), []);
    assert_eq!(search(&store, "four").len(), 1);
}
