//! What only shows inside the database.

use std::path::Path;

use skipper_protocol::*;
use skipper_server::driver::AgentEvent;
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
        id: ChatId(new_id()),
        project_id: None,
        task_id: None,
        title: "Test".into(),
        agent_id: AgentId("fake".into()),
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
                let (first, _) = tx.create_session(&chat, &driver, Path::new("/"), &dir)?;
                let working = vec![
                    AgentEvent::Conversation {
                        resume_id: "conversation".into(),
                    },
                    AgentEvent::TurnStarted {
                        by: TurnStart::Message,
                    },
                ];
                tx.apply(&first, working)?;
                tx.session_ended(&first, "")?;
                assert!(tx.needs_agent(&chat.id)?);

                // The server is killed before the new agent is up.
                let (second, start) = tx.create_session(&chat, &driver, Path::new("/"), &dir)?;
                assert_eq!(start.resume.as_deref(), Some("conversation"));
                assert_eq!(tx.chat_status(&chat.id)?, ChatStatus::Working);
                tx.session_ended(&second, "")?;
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
    assert_eq!(snapshot.cursor.log_id, LogId("log-1".into()));
    // An app that was already connected carries on where it was.
    let events = store.read(|tx| tx.events_after(0, 10)).unwrap();
    assert_eq!(events[0].change, Change::Chat(chat.clone()));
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
        ticket_id: None,
        pinned: false,
        archived: false,
        created_at: 1,
        updated_at: 1,
    };
    let repository = Repository {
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
        read_at: 1,
    };
    let service = Service {
        id: ServiceId::GitHub,
        state: ServiceState::Connected,
        account: None,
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
                tx.put_terminal(&terminal)?;
                tx.put_plan_limits(&limits)?;
                tx.put_service(&service)?;
                tx.put_chat(&task_chat)?;
            }
            Ok(())
        })
        .unwrap();
    let snapshot = store.read(|tx| tx.snapshot()).unwrap();
    // An open pull request changes the task, and that is news in the project.
    assert_eq!(snapshot.tasks[0].status, TaskStatus::InReview);
    assert_eq!(snapshot.projects.len(), 1);
    assert_eq!(snapshot.repositories, [repository]);
    assert_eq!(snapshot.tickets, [ticket]);
    assert_eq!(snapshot.worktrees, std::slice::from_ref(&worktree));
    assert_eq!(snapshot.pull_requests, [pull]);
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
    assert_eq!(kinds.len(), 10);

    store
        .write(|tx| {
            tx.put_worktree(&Worktree {
                state: WorktreeState::Removed,
                ..worktree
            })?;
            tx.put_terminal(&Terminal {
                state: TerminalState::Closed,
                ..terminal
            })
        })
        .unwrap();
    let snapshot = store.read(|tx| tx.snapshot()).unwrap();
    assert!(snapshot.worktrees.is_empty() && snapshot.terminals.is_empty());
}
