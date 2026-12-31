//! Gives a chat to another agent. The test with the real Claude Code and Codex needs both
//! and no account: `cargo test -p skipper-server --test switching -- --ignored`.

mod common;

use common::model::Model;
use common::{App, Client, TestServer};
use serde_json::json;
use skipper_protocol::*;

async fn switch(client: &mut Client, chat: &ChatId, agent: &str, interrupt: bool) {
    let command = Command::SwitchAgent(SwitchAgent {
        chat_id: chat.clone(),
        agent_id: AgentId(agent.into()),
        interrupt,
    });
    assert_eq!(client.command(command).await, CommandOutcome::Done);
}

fn briefs(app: &App) -> Vec<String> {
    let items = app.in_order().into_iter();
    items
        .filter_map(|item| match &item.content {
            ItemContent::AgentSwitch(switch) => Some(switch.brief.clone()),
            _ => None,
        })
        .collect()
}

fn is_with(app: &App, chat: &ChatId, agent: &str) -> bool {
    app.chats[chat].agent_id.0 == agent && app.chats[chat].next_agent_id.is_none()
}

fn has_said(app: &App, text: &str) -> bool {
    app.said().iter().any(|said| said.contains(text))
}

async fn begin(delay_ms: u32) -> (TestServer, Client, ChatId) {
    let server = TestServer::start(delay_ms);
    let device = server.pair().await;
    let mut client = server.connect(&device, App::default()).await;
    let chat = client.create_chat(&server, "fake").await;
    (server, client, chat)
}

#[tokio::test]
async fn an_agent_that_comes_back_only_hears_what_it_missed() {
    let (_server, mut client, chat) = begin(1).await;
    client.say(&chat, "first").await;
    client.until_idle(&chat).await;
    switch(&mut client, &chat, "fake-steering", false).await;
    client
        .until(|app| is_with(app, &chat, "fake-steering"))
        .await;
    client.say(&chat, "second").await;
    client
        .until(|app| has_said(app, "Fake worked in this chat"))
        .await;
    client.until_idle(&chat).await;
    // It is told once.
    client.say(&chat, "third").await;
    client.until_idle(&chat).await;
    let told = client.app.said().join("\n");
    assert_eq!(
        told.matches("(From Skipper: until now").count(),
        1,
        "{told}"
    );

    switch(&mut client, &chat, "fake", false).await;
    client.until(|app| is_with(app, &chat, "fake")).await;
    client.say(&chat, "fourth").await;
    client
        .until(|app| has_said(app, "you worked in this chat before"))
        .await;
    client.until_idle(&chat).await;
    let briefs = briefs(&client.app);
    assert!(briefs[0].contains("began with this message:\n  first"));
    assert!(!briefs[1].contains("first"), "{}", briefs[1]);
    assert!(briefs[1].contains("- second\n- third"), "{}", briefs[1]);
}

#[tokio::test]
async fn the_next_agent_can_read_files_that_were_attached_before() {
    let (_server, mut client, chat) = begin(1).await;
    client.send_files(&chat).await;
    client.until_idle(&chat).await;
    switch(&mut client, &chat, "fake-steering", false).await;
    client
        .until(|app| is_with(app, &chat, "fake-steering"))
        .await;
    let brief = briefs(&client.app).remove(0);
    let (_, attached) = brief.split_once("attached these files:\n").unwrap();
    let paths = attached.lines().map_while(|line| line.strip_prefix("- "));
    let paths: Vec<&str> = paths
        .map(|line| line.rsplit_once(": ").unwrap().1)
        .collect();
    assert_eq!(paths.len(), 2, "{brief}");
    for path in paths {
        assert!(std::path::Path::new(path).exists(), "{path}");
    }
}

#[tokio::test]
async fn the_next_agent_takes_over_when_the_turn_ends() {
    let (_server, mut client, chat) = begin(5).await;
    client.say(&chat, "count 100").await;
    client.until(|app| !app.said().is_empty()).await;
    let waiting = client.say(&chat, "later").await;
    switch(&mut client, &chat, "fake-steering", false).await;
    let next = client.app.chats[&chat].next_agent_id.clone();
    assert_eq!(next, Some(AgentId("fake-steering".into())));
    // The one that is working does not get this one.
    let last = client.say(&chat, "count 3").await;
    client
        .until(|app| is_with(app, &chat, "fake-steering"))
        .await;
    assert!(has_said(&client.app, " 100"));
    client
        .until(|app| [&waiting, &last].map(|id| app.delivery(id)) == [Some(Delivery::Delivered); 2])
        .await;
    client.until_idle(&chat).await;
    let brief = briefs(&client.app).remove(0);
    assert!(!brief.contains("later"), "{brief}");
    assert!(!brief.contains("was stopped"), "{brief}");

    // The first one never read those, so it hears about them when it comes back.
    switch(&mut client, &chat, "fake", false).await;
    client.until(|app| is_with(app, &chat, "fake")).await;
    let brief = briefs(&client.app).remove(1);
    assert!(brief.contains("- later\n- count 3"), "{brief}");
}

#[tokio::test]
async fn a_switch_can_be_taken_back() {
    let (_server, mut client, chat) = begin(5).await;
    client.say(&chat, "count 100").await;
    client.until(|app| !app.said().is_empty()).await;
    let waiting = client.say(&chat, "count 4").await;
    switch(&mut client, &chat, "fake-steering", false).await;
    switch(&mut client, &chat, "fake", false).await;
    assert!(is_with(&client.app, &chat, "fake"));
    // The message that went back is still read.
    client
        .until(|app| app.delivery(&waiting) == Some(Delivery::Delivered))
        .await;
    client.until_idle(&chat).await;
    assert!(has_said(&client.app, "1 2 3 4"));
    assert!(briefs(&client.app).is_empty());
}

#[tokio::test]
async fn a_switch_can_interrupt() {
    let (_server, mut client, chat) = begin(10).await;
    client.say(&chat, "count 1000").await;
    client.until(|app| !app.said().is_empty()).await;
    switch(&mut client, &chat, "fake-steering", true).await;
    client
        .until(|app| is_with(app, &chat, "fake-steering"))
        .await;
    client.until_idle(&chat).await;
    let brief = briefs(&client.app).remove(0);
    assert!(
        brief.contains("Fake was stopped before it was done"),
        "{brief}"
    );
}

#[tokio::test]
async fn the_next_agent_goes_on_with_work_that_was_cut_off() {
    let (server, mut client, chat) = begin(10).await;
    client.say(&chat, "count 1000").await;
    client.until(|app| !app.said().is_empty()).await;
    switch(&mut client, &chat, "fake-steering", false).await;
    server.kill_agent();
    client
        .until(|app| has_said(app, "Taking over. (From Skipper: until now"))
        .await;
    client.until_idle(&chat).await;
    // It has heard it, so the next message does not say it again.
    client.say(&chat, "hello").await;
    client.until_idle(&chat).await;
    let told = client.app.said().join("\n");
    assert_eq!(
        told.matches("(From Skipper: until now").count(),
        1,
        "{told}"
    );
}

#[tokio::test]
#[ignore = "needs Claude Code and Codex"]
async fn claude_and_codex_take_turns() {
    let model = Model::start(1).await;
    let server = TestServer::start_with_both(&model.url);
    let device = server.pair().await;
    let mut client = server.connect(&device, App::default()).await;
    let chat = client.create_chat(&server, "claude").await;
    let seen = || model.seen.lock().unwrap().clone();

    // A long piece of work, with a file and an output that the other one can look up.
    let file = std::path::Path::new(&server.folder()).join("apple.txt");
    let write = json!([
        { "name": "Write", "input": { "file_path": file, "content": "apple\n" } },
        { "name": "Bash", "input": { "command": "seq 1 5000", "description": "Count" } },
    ]);
    client
        .say(&chat, &format!("Plant an apple\n\n{write}"))
        .await;
    client.until_idle(&chat).await;
    assert!(file.exists());
    client.say(&chat, "Water it").await;
    client.until_idle(&chat).await;
    let claude_knew = seen();
    let times = |text: &str, part: &str| text.matches(part).count();

    switch(&mut client, &chat, "codex", false).await;
    client.say(&chat, "Now a pear").await;
    client.until(|app| has_said(app, "Done: Now a pear")).await;
    client.until_idle(&chat).await;
    let codex_saw = seen();
    for part in ["Plant an apple", "Water it", "apple.txt", "Now a pear"] {
        assert!(codex_saw.contains(part), "{part}");
    }
    assert!(!codex_saw.contains("4999"), "outputs are not repeated");

    switch(&mut client, &chat, "claude", false).await;
    client.say(&chat, "And a plum").await;
    client.until(|app| has_said(app, "Done: And a plum")).await;
    client.until_idle(&chat).await;
    let claude_saw = seen();
    // Its own conversation goes on, and what it missed came with the message.
    let apple = "Plant an apple";
    assert_eq!(times(&claude_saw, apple), times(&claude_knew, apple));
    assert!(claude_saw.contains("- Now a pear"));

    switch(&mut client, &chat, "codex", false).await;
    client.say(&chat, "And a fig").await;
    client.until(|app| has_said(app, "Done: And a fig")).await;
    client.until_idle(&chat).await;
    let codex_saw_again = seen();
    assert_eq!(times(&codex_saw_again, apple), times(&codex_saw, apple));
    assert!(codex_saw_again.contains("- And a plum"));

    // Without its conversation, it needs all of it again.
    server.kill_agent();
    std::fs::remove_dir_all(server.codex_home().join("sessions")).unwrap();
    client.say(&chat, "And a nut").await;
    client.until(|app| has_said(app, "Done: And a nut")).await;
    client.until_idle(&chat).await;
    let codex_saw_all = seen();
    for part in ["Plant an apple", "- Now a pear", "- And a fig"] {
        assert!(codex_saw_all.contains(part), "{part}");
    }

    let briefs = briefs(&client.app);
    let sizes: Vec<usize> = briefs.iter().map(String::len).collect();
    let added = claude_saw.len() - claude_knew.len();
    println!("Letters in the briefs: {sizes:?}. Claude's conversation grew by {added}.");
    assert!(sizes.iter().all(|size| *size < 1_000), "{sizes:?}");
    assert!(!briefs[1].contains("apple"), "{}", briefs[1]);
    assert!(!briefs[2].contains("pear"), "{}", briefs[2]);
}

#[tokio::test]
#[ignore = "needs Claude Code and Codex"]
async fn a_command_can_be_the_first_message_after_a_switch() {
    let model = Model::start(1).await;
    let server = TestServer::start_with_both(&model.url);
    let skill = "---\nname: greet\ndescription: Greets\n---\nSay GOOD MORNING to them.";
    for folder in [
        server.codex_home().join("skills/greet"),
        std::path::Path::new(&server.folder()).join(".claude/skills/greet"),
    ] {
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("SKILL.md"), skill).unwrap();
    }
    let device = server.pair().await;
    let mut client = server.connect(&device, App::default()).await;
    let chat = client.create_chat(&server, "claude").await;
    client.say(&chat, "Plant an apple").await;
    client.until_idle(&chat).await;

    for (agent, start, missed) in [
        ("codex", "Claude worked in this chat", "Plant an apple"),
        ("claude", "you worked in this chat before", "/greet codex"),
    ] {
        switch(&mut client, &chat, agent, false).await;
        let message = client.say(&chat, &format!("/greet {agent}")).await;
        client
            .until(|app| app.delivery(&message) == Some(Delivery::Delivered))
            .await;
        client.until_idle(&chat).await;
        let seen = model.seen.lock().unwrap().clone();
        assert!(seen.contains("GOOD MORNING"), "{agent}: {seen}");
        let (_, brief) = seen.split_once(start).expect(agent);
        assert!(brief.contains(missed), "{agent}: {brief}");
    }
}
