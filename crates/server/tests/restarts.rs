//! What a chat goes through when the server or the agent is killed.

mod common;

use common::{App, TestServer, allow};
use skipper_protocol::*;

fn numbers(to: u32) -> String {
    (1..=to).map(|number| format!("{number} ")).collect()
}

/// The first stage is done when this works: the answer goes on while no server is
/// running, and the app ends up with every word once.
#[tokio::test]
async fn an_answer_continues_when_the_server_is_killed() {
    let mut server = TestServer::start(20);
    let device = server.pair().await;
    let mut client = server.connect(&device, App::default()).await;
    let chat = client.create_chat(&server, "fake").await;
    // Far more than there is time for, so that a slow machine cannot reach the end.
    client.say(&chat, "count 100000").await;

    let mut seen = 0;
    for _ in 0..3 {
        // New words have to arrive after each restart, not only the missed ones.
        client.until(|app| words(app) > seen + 10).await;
        server.kill();
        let app = client.leave();
        seen = words(&app);
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        server.restart();
        client = server.connect(&device, app).await;
        assert_eq!(client.app.snapshots, 1, "the app had to start over");
        seen = seen.max(words(&client.app));
    }
    client.until(|app| words(app) > seen + 10).await;
    let interrupt = Command::Interrupt(Interrupt {
        chat_id: chat.clone(),
    });
    assert_eq!(client.command(interrupt).await, CommandOutcome::Done);
    client.until_idle(&chat).await;

    let count = words(&client.app);
    assert_eq!(client.app.said(), [numbers(count)]);
    // It was the same agent and the same turn all along.
    assert_eq!(client.app.turns_started_by(), [TurnStart::Message]);
    assert_eq!(client.app.notices(), 0);

    let seen: Vec<Item> = client.app.in_order().into_iter().cloned().collect();
    assert_eq!(client.stored_items(&chat).await, seen);
}

/// How many numbers the agent has said.
fn words(app: &App) -> u32 {
    let said = app.said().join("");
    said.split_whitespace().count() as u32
}

#[tokio::test]
async fn an_answer_that_ends_while_the_server_is_down_is_not_lost() {
    let mut server = TestServer::start(20);
    let device = server.pair().await;
    let mut client = server.connect(&device, App::default()).await;
    let chat = client.create_chat(&server, "fake").await;
    client.say(&chat, "count 20").await;
    client.until(|app| !app.said().is_empty()).await;
    server.kill();
    let app = client.leave();
    tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
    server.restart();

    let mut client = server.connect(&device, app).await;
    client.until_idle(&chat).await;
    assert_eq!(client.app.said()[0], numbers(20));

    // The conversation goes on with the same agent.
    client.say(&chat, "hello").await;
    client.until(|app| app.said().len() == 3).await;
    client.until_idle(&chat).await;
    assert_eq!(client.app.said()[2], "Done. I remember 2 messages.");
}

#[tokio::test]
async fn a_new_server_can_answer_what_the_old_one_was_asked() {
    let mut server = TestServer::start(10);
    let device = server.pair().await;
    let mut client = server.connect(&device, App::default()).await;
    let chat = client.create_chat(&server, "fake").await;
    client.say(&chat, "subagent").await;
    client.until(|app| app.open_request().is_some()).await;
    client
        .until(|app| app.status(&chat) == ChatStatus::NeedsYou)
        .await;
    server.restart();

    // A new app only has the snapshot to go by.
    let mut client = server.connect(&device, App::default()).await;
    let request = client.app.open_request().unwrap().clone();
    let items = client.stored_items(&chat).await;
    let find = |id: &Option<ItemId>| {
        let item = items.iter().find(|item| Some(&item.id) == id.as_ref());
        item.unwrap().clone()
    };
    let tool = find(&request.tool_call_id);
    assert!(matches!(tool.content, ItemContent::ToolCall(_)));
    assert_eq!(tool.parent_id, request.subagent_id);
    let subagent = find(&request.subagent_id);
    assert!(matches!(subagent.content, ItemContent::Subagent(_)));

    let wrong = Answer::Permission(PermissionAnswer {
        option_id: "maybe".into(),
        note: None,
    });
    let outcome = client.answer(wrong).await;
    assert!(
        matches!(outcome, CommandOutcome::Failed(failure) if failure.reason == FailureReason::Invalid)
    );

    assert_eq!(client.answer(allow()).await, CommandOutcome::Done);
    client.until_idle(&chat).await;
    assert!(client.app.said().contains(&"You allowed it.".to_owned()));

    // The question, the answer and the end of the turn are still there after a reload.
    let stored = client.stored(&chat).await;
    assert_eq!(stored.requests.len(), 1);
    let expected = RequestState::Answered(allow());
    assert_eq!(stored.requests[0].state, expected);
    assert_eq!(stored.turns.len(), 1);
    let end = stored.turns[0].end.as_ref().unwrap();
    assert_eq!(end.reason, TurnEndReason::Finished);

    let again = Command::AnswerRequest(AnswerRequest {
        request_id: request.id,
        answer: allow(),
    });
    let outcome = client.command(again).await;
    assert!(
        matches!(outcome, CommandOutcome::Failed(failure) if failure.reason == FailureReason::WrongState)
    );
}

#[tokio::test]
async fn a_message_saved_just_before_a_kill_still_arrives() {
    let mut server = TestServer::start(10);
    let device = server.pair().await;
    let mut client = server.connect(&device, App::default()).await;
    let chat = client.create_chat(&server, "fake").await;
    let mut app = client.leave();
    for round in 1..=5 {
        let mut client = server.connect(&device, app).await;
        client.say(&chat, "hello").await;
        server.restart();
        client = server.connect(&device, client.leave()).await;
        client.until(|app| app.said().len() == round).await;
        client.until_idle(&chat).await;
        app = client.leave();
    }
    let last = app.said().pop().unwrap();
    assert_eq!(last, "Done. I remember 5 messages.");
}

#[tokio::test]
async fn an_agent_that_dies_is_started_again_once() {
    // One agent continues by itself, and the other has to be told.
    for agent in ["fake", "fake-steering"] {
        let server = TestServer::start(10);
        let device = server.pair().await;
        let mut client = server.connect(&device, App::default()).await;
        let chat = client.create_chat(&server, agent).await;

        client.say(&chat, "crash").await;
        client.until(|app| app.said().len() == 3).await;
        client.until_idle(&chat).await;
        let app = &client.app;
        assert_eq!(app.said()[2], "Done. I remember 1 messages.");
        assert_eq!(app.notices(), 1);
        assert_eq!(
            app.turns_started_by(),
            [TurnStart::Message, TurnStart::Recovery]
        );
        let first = app.turns.values().next().unwrap().end.clone().unwrap();
        assert_eq!(first.reason, TurnEndReason::AgentLost);

        client.say(&chat, "crash twice").await;
        client
            .until(|app| app.status(&chat) == ChatStatus::Failed)
            .await;
        // The user is told why.
        let told = client.app.items.values().any(|item| {
            matches!(&item.content, ItemContent::Notice(notice)
                if notice.level == NoticeLevel::Error && notice.text.contains("told to crash"))
        });
        assert!(told);

        // A new message gives it another chance.
        client.say(&chat, "hello").await;
        client.until_idle(&chat).await;
        let last = client.app.said().pop().unwrap();
        assert_eq!(last, "Done. I remember 3 messages.");
    }
}
