//! Updates the server that runs in the background on this machine.
//!
//! Only for `scripts/test-update-*.sh`, which set everything up and say how to update.

mod common;

use common::{App, TestServer};
use skipper_protocol::*;

fn words(app: &App) -> usize {
    app.said().join("").split_whitespace().count()
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "changes this machine"]
async fn an_agent_works_on_while_the_machine_updates_skipper() {
    let update = std::env::var("SKIPPER_UPDATE_COMMAND").unwrap();
    let new_version = std::env::var("SKIPPER_UPDATE_TO").unwrap();
    let server = TestServer::installed();
    let device = server.pair().await;
    let mut client = server.connect(&device, App::default()).await;
    assert_ne!(client.server_version, new_version);
    let chat = client.create_chat(&server, "fake").await;
    client.say(&chat, "count 1000000").await;
    client.until(|app| words(app) > 10).await;
    let app = client.leave();

    let status = std::process::Command::new("sh")
        .args(["-c", &update])
        .status()
        .unwrap();
    assert!(status.success(), "the update failed");

    let mut client = server.connect(&device, app).await;
    assert_eq!(client.server_version, new_version);
    let seen = words(&client.app);
    client.until(|app| words(app) > seen + 10).await;
    let count = words(&client.app);
    let expected: String = (1..=count).map(|number| format!("{number} ")).collect();
    assert_eq!(client.app.said(), [expected]);
    // The same agent in the same turn, and the app did not have to start over.
    assert_eq!(client.app.turns_started_by(), [TurnStart::Message]);
    assert_eq!(client.app.notices(), 0);
    assert_eq!(client.app.snapshots, 1);

    let interrupt = Command::Interrupt(Interrupt {
        chat_id: chat.clone(),
    });
    assert_eq!(client.command(interrupt).await, CommandOutcome::Done);
    client.until_idle(&chat).await;
}
