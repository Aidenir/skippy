//! Messages that the user changes or takes back before the agent reads them.

mod common;

use common::{App, Client, TestServer};
use skipper_protocol::{
    ChatId, ChatStatus, ClientMessage, Command, CommandCall, CommandId, CommandOutcome,
    EditMessage, EditSettings, FailureReason, ItemId, RemoveMessage,
};

async fn edit(client: &mut Client, id: &ItemId, text: &str) -> CommandOutcome {
    let edit = Command::EditMessage(EditMessage {
        item_id: id.clone(),
        text: text.into(),
        attachments: Vec::new(),
    });
    client.command(edit).await
}

async fn remove(client: &mut Client, id: &ItemId) -> CommandOutcome {
    let item_id = id.clone();
    client
        .command(Command::RemoveMessage(RemoveMessage { item_id }))
        .await
}

fn is_too_late(outcome: &CommandOutcome) -> bool {
    matches!(outcome, CommandOutcome::Failed(failure) if failure.reason == FailureReason::WrongState)
}

async fn busy(server: &TestServer, client: &mut Client, agent: &str) -> (ChatId, ItemId) {
    let chat = client.create_chat(server, agent).await;
    let first = client.say(&chat, "count 200").await;
    client.until(|app| !app.said().is_empty()).await;
    (chat, first)
}

#[tokio::test]
async fn a_waiting_message_can_change_or_go_away() {
    let server = TestServer::start(10);
    let device = server.pair().await;
    let mut client = server.connect(&device, App::default()).await;
    let (chat, first) = busy(&server, &mut client, "fake").await;
    let second = client.say(&chat, "one").await;
    let third = client.say(&chat, "two").await;
    let fourth = client.say(&chat, "three").await;

    assert_eq!(remove(&mut client, &second).await, CommandOutcome::Done);
    assert!(!client.app.items.contains_key(&second));
    assert_eq!(
        edit(&mut client, &third, "count 5").await,
        CommandOutcome::Done
    );
    assert_eq!(
        edit(&mut client, &third, "count 7").await,
        CommandOutcome::Done
    );
    assert!(is_too_late(&edit(&mut client, &first, "no").await));
    assert!(is_too_late(&remove(&mut client, &first).await));
    let empty = edit(&mut client, &third, " ").await;
    assert!(matches!(empty, CommandOutcome::Failed(_)));

    client
        .until(|app| app.status(&chat) == ChatStatus::Idle)
        .await;
    // The fake agent counts only when a message says so.
    let said = client.app.said();
    let has_counted_to = |end: &str| {
        said.iter()
            .any(|text| text.starts_with("1 2 ") && text.trim_end().ends_with(end))
    };
    assert!(has_counted_to(" 200") && has_counted_to(" 7"), "{said:?}");
    assert!(!has_counted_to(" 5"), "{said:?}");
    // A client that starts over sees the same.
    let again = server.connect(&device, App::default()).await;
    let chat_items = |app: &App| app.items.keys().cloned().collect::<Vec<_>>();
    assert!(!chat_items(&again.app).contains(&second));
    assert!(client.app.items.contains_key(&fourth));
}

#[tokio::test]
async fn the_latest_of_several_changes_counts() {
    let server = TestServer::start(10);
    let device = server.pair().await;
    let mut client = server.connect(&device, App::default()).await;
    let (chat, _) = busy(&server, &mut client, "fake").await;
    let item_id = client.say(&chat, "one").await;
    for number in 1..=20 {
        client
            .wire
            .send(&ClientMessage::Command(CommandCall {
                id: CommandId(format!("change-{number}")),
                command: Command::EditMessage(EditMessage {
                    item_id: item_id.clone(),
                    text: format!("count {number}"),
                    attachments: Vec::new(),
                }),
            }))
            .await;
    }
    client.until(|app| app.results.len() >= 20).await;
    client.until_idle(&chat).await;
    let said = client.app.said();
    let counted = |end: &str| said.iter().any(|text| text.trim_end().ends_with(end));
    assert!(counted(" 20") && !counted(" 19"), "{said:?}");
}

#[tokio::test]
async fn a_change_is_finished_although_the_app_hangs_up() {
    let server = TestServer::start(10);
    let device = server.pair().await;
    let mut client = server.connect(&device, App::default()).await;
    let (chat, _) = busy(&server, &mut client, "fake").await;
    let changed = client.say(&chat, "one").await;
    let gone = client.say(&chat, "two").await;
    let commands = [
        Command::EditMessage(EditMessage {
            item_id: changed.clone(),
            text: "count 7".into(),
            attachments: Vec::new(),
        }),
        Command::RemoveMessage(RemoveMessage {
            item_id: gone.clone(),
        }),
    ];
    let calls: Vec<CommandCall> = commands
        .into_iter()
        .enumerate()
        .map(|(number, command)| CommandCall {
            id: CommandId(format!("change-{number}")),
            command,
        })
        .collect();
    for call in &calls {
        client
            .wire
            .send(&ClientMessage::Command(call.clone()))
            .await;
    }
    // Commands start in order, so after this one the server has both. Then the app hangs up.
    let nothing = Command::EditSettings(EditSettings {
        start_folder: None,
        add_start_folder: None,
        remove_start_folder: None,
        default_agent_id: None,
        agent_defaults: None,
    });
    assert_eq!(client.command(nothing).await, CommandOutcome::Done);
    let app = client.leave();
    let mut client = server.connect(&device, app).await;
    client.until(|app| !app.items.contains_key(&gone)).await;
    client.until_idle(&chat).await;
    // The app sends again what it has no result for, even after the agent read the rest.
    for call in calls {
        assert_eq!(
            client.command_as(call.id, call.command).await,
            CommandOutcome::Done
        );
    }
    let said = client.app.said();
    assert_eq!(
        said.iter()
            .filter(|text| text.trim_end().ends_with(" 7"))
            .count(),
        1
    );
}

#[tokio::test]
async fn an_agent_that_reads_at_once_keeps_the_message() {
    let server = TestServer::start(10);
    let device = server.pair().await;
    let mut client = server.connect(&device, App::default()).await;
    let (chat, _) = busy(&server, &mut client, "fake-steering").await;
    let second = client.say(&chat, "one").await;
    client
        .until(|app| app.delivery(&second) == Some(skipper_protocol::Delivery::Delivered))
        .await;
    assert!(is_too_late(&remove(&mut client, &second).await));
}
