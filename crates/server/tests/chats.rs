//! Chats while everything keeps running.

mod common;

use common::{App, TestServer, allow};
use skipper_protocol::*;

#[tokio::test]
async fn a_message_during_a_turn_waits_or_joins() {
    let server = TestServer::start(30);
    let device = server.pair().await;
    let mut client = server.connect(&device, App::default()).await;

    for (agent, joins) in [("fake", false), ("fake-steering", true)] {
        let chat = client.create_chat(&server, agent).await;
        // Joining only shows if the turn outlasts even a very slow server.
        let work = if joins { "count 10000" } else { "count 60" };
        client.say(&chat, work).await;
        client
            .until(|app| app.said().last().is_some_and(|text| text.contains("2 ")))
            .await;
        let id = client.say(&chat, "hello").await;
        if !joins {
            assert_eq!(client.app.delivery(&id), Some(Delivery::Waiting));
        }
        client
            .until(|app| app.delivery(&id) == Some(Delivery::Delivered))
            .await;

        let turns = client
            .app
            .turns
            .values()
            .filter(|turn| turn.chat_id == chat);
        assert_eq!(turns.count(), if joins { 1 } else { 2 });
        let last = client
            .app
            .in_order()
            .into_iter()
            .rfind(|i| i.chat_id == chat);
        assert_eq!(last.unwrap().id, id, "a delivered message moves to the end");
        if joins {
            let interrupt = Command::Interrupt(Interrupt {
                chat_id: chat.clone(),
            });
            assert_eq!(client.command(interrupt).await, CommandOutcome::Done);
        }
        client.until_idle(&chat).await;
        client.app.items.clear();
    }
}

#[tokio::test]
async fn an_agent_can_start_a_turn_by_itself() {
    let server = TestServer::start(10);
    let device = server.pair().await;
    let mut client = server.connect(&device, App::default()).await;
    let chat = client.create_chat(&server, "fake").await;
    client.say(&chat, "shell").await;
    client.until(|app| app.said().len() == 2).await;
    client.until_idle(&chat).await;
    assert_eq!(
        client.app.turns_started_by(),
        [TurnStart::Message, TurnStart::Agent]
    );
    let items = client.app.in_order();
    let shell = items.iter().find_map(|item| match &item.content {
        ItemContent::Shell(shell) => Some(shell),
        _ => None,
    });
    assert_eq!(shell.unwrap().status, WorkStatus::Succeeded);
    assert_eq!(shell.unwrap().output, "working\ndone\n");
}

#[tokio::test]
async fn a_turn_can_be_interrupted() {
    let server = TestServer::start(20);
    let device = server.pair().await;
    let mut client = server.connect(&device, App::default()).await;
    let chat = client.create_chat(&server, "fake").await;
    let interrupt = Command::Interrupt(Interrupt {
        chat_id: chat.clone(),
    });
    let outcome = client.command(interrupt.clone()).await;
    assert!(
        matches!(outcome, CommandOutcome::Failed(failure) if failure.reason == FailureReason::WrongState)
    );

    client.say(&chat, "count 1000").await;
    client.until(|app| !app.said().is_empty()).await;
    assert_eq!(client.command(interrupt).await, CommandOutcome::Done);
    client.until_idle(&chat).await;
    let turn = client.app.turns.values().next().unwrap();
    assert_eq!(
        turn.end.as_ref().unwrap().reason,
        TurnEndReason::Interrupted
    );
    let is_complete = client.app.items.values().all(|item| match &item.content {
        ItemContent::AgentMessage(text) => text.complete,
        _ => true,
    });
    assert!(is_complete);
}

#[tokio::test]
async fn questions_need_a_fitting_answer() {
    let server = TestServer::start(10);
    let device = server.pair().await;
    let mut client = server.connect(&device, App::default()).await;
    let chat = client.create_chat(&server, "fake").await;
    client.say(&chat, "question").await;

    let answer = |options: &[&str], text: Option<&str>| {
        Answer::Questions(QuestionsAnswer {
            answers: vec![QuestionAnswer {
                question_id: "colour".into(),
                option_ids: options.iter().map(|id| (*id).to_owned()).collect(),
                text: text.map(str::to_owned),
            }],
        })
    };
    for wrong in [
        allow(),
        answer(&[], None),
        answer(&["red"], None),
        answer(&["blue", "green"], None),
        Answer::Questions(QuestionsAnswer { answers: vec![] }),
    ] {
        let outcome = client.answer(wrong).await;
        assert!(
            matches!(outcome, CommandOutcome::Failed(failure) if failure.reason == FailureReason::Invalid)
        );
    }
    let outcome = client.answer(answer(&["blue"], Some("but dark"))).await;
    assert_eq!(outcome, CommandOutcome::Done);
    client.until_idle(&chat).await;
    assert_eq!(client.app.said()[0], "You picked blue, but dark.");
}

#[tokio::test]
async fn a_command_sent_twice_runs_once() {
    let mut server = TestServer::start(10);
    let device = server.pair().await;
    let mut client = server.connect(&device, App::default()).await;
    let chat = client.create_chat(&server, "fake").await;
    let id = CommandId("the-same".into());
    let send = Command::SendMessage(SendMessage {
        attachments: vec![],
        chat_id: chat.clone(),
        text: "hello".into(),
    });
    let first = client.command_as(id.clone(), send.clone()).await;
    assert_eq!(client.command_as(id.clone(), send.clone()).await, first);
    client.until_idle(&chat).await;

    server.restart();
    let mut client = server.connect(&device, client.leave()).await;
    assert_eq!(client.command_as(id, send).await, first);
    client.until_idle(&chat).await;
    assert_eq!(client.app.said(), ["Done. I remember 1 messages."]);
}

#[tokio::test]
async fn an_unknown_place_in_the_log_starts_over() {
    let server = TestServer::start(10);
    let device = server.pair().await;
    let mut client = server.connect(&device, App::default()).await;
    client.create_chat(&server, "fake").await;
    let cursor = client.app.cursor.clone().unwrap();

    let cursors = [
        Cursor {
            log_id: LogId("another".into()),
            ..cursor.clone()
        },
        Cursor {
            seq: cursor.seq + 1000,
            ..cursor.clone()
        },
    ];
    for unknown in cursors {
        let app = App {
            cursor: Some(unknown),
            ..App::default()
        };
        let client = server.connect(&device, app).await;
        assert_eq!(client.app.snapshots, 1);
        assert_eq!(client.app.chats.len(), 1);
        // News can come at any time, such as whether the server is signed in to GitHub.
        let given = client.app.cursor.unwrap();
        assert_eq!(given.log_id, cursor.log_id);
        assert!((cursor.seq..cursor.seq + 1000).contains(&given.seq));
    }
}

#[tokio::test]
async fn chats_are_checked_named_paged_and_archived() {
    let server = TestServer::start(5);
    let device = server.pair().await;
    let mut client = server.connect(&device, App::default()).await;
    for (agent, folder) in [
        ("nobody", server.folder()),
        ("fake", "/does/not/exist".into()),
        ("fake", ".".into()),
    ] {
        let create = Command::CreateChat(CreateChat {
            settings: None,
            agent_id: AgentId(agent.into()),
            folder: Some(folder),
            title: None,
            project_id: None,
            task_id: None,
        });
        assert!(matches!(
            client.command(create).await,
            CommandOutcome::Failed(_)
        ));
    }

    let chat = client.create_chat(&server, "fake").await;
    client.say(&chat, "First line\nsecond line").await;
    assert_eq!(client.app.chats[&chat].title, "First line");
    client.until_idle(&chat).await;
    client.say(&chat, "more").await;
    client.until_idle(&chat).await;

    let all = client.stored_items(&chat).await;
    assert_eq!(all.len(), 4);
    let page = Query::ChatItems(ChatItemsQuery {
        chat_id: chat.clone(),
        before: Some(all[3].position),
        limit: 2,
    });
    let QueryOutcome::ChatItems(page) = client.query(page).await else {
        panic!("no items");
    };
    assert_eq!(page.items, all[1..3]);
    assert!(page.has_more);
    assert_eq!(page.turns.len(), 2);

    // An archived chat does not keep its agent, but can go on with a new one.
    let archive = Command::ArchiveChat(ArchiveChat {
        chat_id: chat.clone(),
        archived: true,
    });
    assert_eq!(client.command(archive).await, CommandOutcome::Done);
    let agents = server.data_dir().join("agents");
    while std::fs::read_dir(&agents).unwrap().count() > 0 {
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    client.say(&chat, "again").await;
    client.until(|app| app.said().len() == 3).await;
    client.until_idle(&chat).await;
    assert!(!client.app.chats[&chat].archived);
    assert_eq!(client.app.said()[2], "Done. I remember 3 messages.");
    assert_eq!(client.app.notices(), 0);
}

#[tokio::test]
async fn interrupting_settles_what_the_turn_was_doing() {
    let server = TestServer::start(10);
    let device = server.pair().await;
    let mut client = server.connect(&device, App::default()).await;
    let chat = client.create_chat(&server, "fake").await;
    client.say(&chat, "subagent").await;
    client.until(|app| app.open_request().is_some()).await;
    let interrupt = Command::Interrupt(Interrupt {
        chat_id: chat.clone(),
    });
    assert_eq!(client.command(interrupt).await, CommandOutcome::Done);
    client.until_idle(&chat).await;

    let stored = client.stored(&chat).await;
    assert_eq!(stored.requests[0].state, RequestState::Withdrawn);
    let mut settled = 0;
    for item in &stored.items {
        match &item.content {
            ItemContent::ToolCall(call) => assert_eq!(call.status, ToolStatus::Failed),
            ItemContent::Subagent(agent) => assert_eq!(agent.status, WorkStatus::Stopped),
            _ => continue,
        }
        settled += 1;
    }
    assert_eq!(settled, 2);
}
