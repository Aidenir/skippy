//! What only shows inside the database.

use skipper_protocol::*;
use skipper_server::driver::AgentEvent;
use skipper_server::fake_driver::FakeDriver;
use skipper_server::store::{Store, Tx, new_id};

fn open() -> (tempfile::TempDir, Store) {
    let folder = tempfile::tempdir().unwrap();
    let store = Store::open(&folder.path().join("test.db")).unwrap();
    (folder, store)
}

fn chat(tx: &Tx) -> Chat {
    Chat {
        id: ChatId(new_id()),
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
        let status = store
            .write(|tx| {
                let chat = chat(tx);
                tx.put_chat(&chat)?;
                let (first, _) = tx.create_session(&chat.id, &driver)?;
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
                let (second, resume) = tx.create_session(&chat.id, &driver)?;
                assert_eq!(resume.as_deref(), Some("conversation"));
                assert_eq!(tx.chat_status(&chat.id)?, ChatStatus::Working);
                tx.session_ended(&second, "")?;
                tx.chat_status(&chat.id)
            })
            .unwrap();
        assert_eq!(status, ChatStatus::Failed);
    }
}
