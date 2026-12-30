//! Runs the real Claude Code, with a stand-in for the model. These tests need Claude Code
//! and no account: `cargo test -p skipper-server --test claude -- --ignored`.

mod common;

use std::path::PathBuf;

use common::model::Model;
use common::{App, Client, TestServer, has_branch, repository, tool_server};
use serde_json::json;
use skipper_protocol::*;
use skipper_server::claude_driver::ClaudeDriver;
use skipper_server::driver::Driver;
use skipper_server::plan_limits::ask;

async fn begin(delay_ms: u64) -> (Model, TestServer, Client, ChatId) {
    let model = Model::start(delay_ms).await;
    let server = TestServer::start_with_claude(&model.url);
    let device = server.pair().await;
    let mut client = server.connect(&device, App::default()).await;
    let chat = client.create_chat(&server, "claude").await;
    (model, server, client, chat)
}

fn tool(name: &str, input: serde_json::Value) -> serde_json::Value {
    json!({ "name": name, "input": input })
}

fn calls(calls: &[serde_json::Value]) -> String {
    json!(calls).to_string()
}

fn pick(option: &str) -> Answer {
    Answer::Permission(PermissionAnswer {
        option_id: option.into(),
        note: None,
    })
}

fn tools(app: &App) -> Vec<&ToolCall> {
    let items = app.in_order().into_iter();
    items
        .filter_map(|item| match &item.content {
            ItemContent::ToolCall(call) => Some(call),
            _ => None,
        })
        .collect()
}

fn title(request: &Request) -> &str {
    match &request.content {
        RequestContent::Permission(permission) => &permission.title,
        other => panic!("expected a permission, not {other:?}"),
    }
}

fn ends(app: &App) -> Vec<TurnEndReason> {
    let ends = app.turns.values().filter_map(|turn| turn.end.as_ref());
    ends.map(|end| end.reason).collect()
}

fn words(app: &App) -> usize {
    app.said().join("").split_whitespace().count()
}

#[tokio::test]
#[ignore = "needs Claude Code"]
async fn a_conversation_streams_and_continues() {
    let (model, _server, mut client, chat) = begin(0).await;
    client.say(&chat, "count 30").await;
    client.until_idle(&chat).await;
    let second = client.say(&chat, "hello").await;
    client.until(|app| app.said().len() == 2).await;
    client.until_idle(&chat).await;

    let numbers: String = (1..=30).map(|number| format!("{number} ")).collect();
    assert_eq!(client.app.said(), [numbers, "Done: hello".to_owned()]);
    assert_eq!(client.app.delivery(&second), Some(Delivery::Delivered));
    assert_eq!(client.app.turns_started_by(), [TurnStart::Message; 2]);
    assert_eq!(ends(&client.app), [TurnEndReason::Finished; 2]);
    assert_eq!(client.app.notices(), 0);
    assert!(model.seen.lock().unwrap().contains("count 30"));
    let context = client.app.chats[&chat].context.clone().unwrap();
    assert_eq!(context.used_tokens, 1020);
    assert!(context.size_tokens >= 200_000);
    assert_eq!(context.cost, None);
}

#[tokio::test]
#[ignore = "needs Claude Code"]
async fn an_answer_continues_when_the_server_is_killed() {
    let (_model, mut server, mut client, chat) = begin(20).await;
    let device = server.pair().await;
    client.say(&chat, "count 100000").await;
    let mut seen = 0;
    for _ in 0..2 {
        client.until(|app| words(app) > seen + 10).await;
        server.kill();
        let app = client.leave();
        seen = words(&app);
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        server.restart();
        client = server.connect(&device, app).await;
        seen = seen.max(words(&client.app));
    }
    client.until(|app| words(app) > seen + 10).await;
    let interrupt = Command::Interrupt(Interrupt {
        chat_id: chat.clone(),
    });
    assert_eq!(client.command(interrupt).await, CommandOutcome::Done);
    client.until_idle(&chat).await;

    let count = words(&client.app);
    let numbers: String = (1..=count).map(|number| format!("{number} ")).collect();
    assert_eq!(client.app.said(), [numbers]);
    assert_eq!(client.app.turns_started_by(), [TurnStart::Message]);
    assert_eq!(ends(&client.app), [TurnEndReason::Interrupted]);

    client.say(&chat, "hello").await;
    client.until(|app| app.said().len() == 2).await;
    client.until_idle(&chat).await;
    assert_eq!(client.app.said()[1], "Done: hello");
}

#[tokio::test]
#[ignore = "needs Claude Code"]
async fn claude_only_asks_before_what_the_user_decides() {
    let model = Model::start(0).await;
    let mut server = TestServer::start_with_claude(&model.url);
    let home = PathBuf::from(server.folder()).join("home");
    // Also when the user lets their own Claude do these things.
    let settings = json!({ "permissions": { "allow": ["Bash(git push:*)", "mcp__github"] } });
    std::fs::create_dir_all(home.join(".claude")).unwrap();
    std::fs::write(home.join(".claude/settings.json"), settings.to_string()).unwrap();
    let github = json!({ "type": "stdio", "command": "sh", "args": [tool_server(&home)] });
    let settings = json!({ "mcpServers": { "github": github } });
    std::fs::write(home.join(".claude.json"), settings.to_string()).unwrap();
    let remote = repository(&server);
    let device = server.pair().await;
    let mut client = server.connect(&device, App::default()).await;
    let chat = client.create_chat(&server, "claude").await;

    let outside = tempfile::tempdir().unwrap();
    let outside = outside.path().join("outside.txt");
    let run = |command: &str| tool("Bash", json!({ "command": command }));
    let push = "git push -q origin main";
    let message = calls(&[
        tool("Write", json!({ "file_path": outside, "content": "one\n" })),
        tool(
            "Edit",
            json!({ "file_path": outside, "old_string": "one", "new_string": "two" }),
        ),
        run("cd repo && git push -q origin HEAD:refs/heads/mine"),
        tool("mcp__github__add_comment", json!({})),
        tool("mcp__github__merge_pull_request", json!({})),
        run(push),
        run(push),
    ]);
    client.say(&chat, &message).await;

    client.until(|app| app.open_request().is_some()).await;
    assert_eq!(std::fs::read_to_string(&outside).unwrap(), "two\n");
    assert!(has_branch(&remote, "mine"));
    let request = client.app.open_request().unwrap().clone();
    assert_eq!(title(&request), "merge_pull_request (github)");
    client.answer(pick("deny")).await;
    let next = |app: &App, id: &RequestId| app.open_request().is_some_and(|open| open.id != *id);
    client.until(|app| next(app, &request.id)).await;
    let request = client.app.open_request().unwrap().clone();
    assert_eq!(title(&request), push);
    assert_eq!(client.answer(pick("deny")).await, CommandOutcome::Done);

    // The next one is answered by a server that did not see the question.
    client.until(|app| next(app, &request.id)).await;
    assert!(!has_branch(&remote, "main"));
    server.restart();
    let mut client = server.connect(&device, client.leave()).await;
    assert_eq!(client.answer(pick("allow")).await, CommandOutcome::Done);
    client.until_idle(&chat).await;
    assert!(has_branch(&remote, "main"));

    let tools = tools(&client.app);
    let status: Vec<ToolStatus> = tools.iter().map(|tool| tool.status).collect();
    use ToolStatus::{Failed, Succeeded};
    assert_eq!(status[..4], [Succeeded; 4]);
    assert_eq!(status[4..], [Failed, Failed, Succeeded]);
    assert_eq!(client.app.requests.len(), 3);
    assert_eq!(tools[1].kind, ToolKind::Edit);
    let [Block::Diff(diff)] = tools[1].content.as_slice() else {
        panic!("expected a change");
    };
    assert_eq!(
        (diff.old_text.as_deref(), diff.new_text.as_str()),
        (Some("one"), "two")
    );
}

#[tokio::test]
#[ignore = "needs Claude Code"]
async fn nothing_runs_unchecked_while_the_server_is_away() {
    let (_model, mut server, mut client, chat) = begin(0).await;
    let device = server.pair().await;
    let remote = repository(&server);
    let folder = PathBuf::from(server.folder());
    let run = |command: &str| tool("Bash", json!({ "command": command }));
    let message = calls(&[
        run("touch started; sleep 1; touch finished"),
        run("touch after"),
        run("cd repo && git push -q origin main"),
    ]);
    client.say(&chat, &message).await;
    while !folder.join("started").exists() {
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    server.kill();
    let app = client.leave();
    tokio::time::sleep(std::time::Duration::from_millis(2500)).await;
    assert!(folder.join("finished").exists());
    assert!(!folder.join("after").exists(), "it ran without a check");

    server.restart();
    let mut client = server.connect(&device, app).await;
    client.until(|app| app.open_request().is_some()).await;
    assert!(folder.join("after").exists());
    client.answer(pick("deny")).await;
    client.until_idle(&chat).await;
    assert!(!has_branch(&remote, "main"));
}

#[tokio::test]
#[ignore = "needs Claude Code"]
async fn questions_reach_the_user() {
    let (model, _server, mut client, chat) = begin(0).await;
    let option = |label: &str| json!({ "label": label, "description": "" });
    let ask = tool(
        "AskUserQuestion",
        json!({ "questions": [
            { "question": "Which colour?", "header": "Colour", "multiSelect": false,
              "options": [option("Red"), option("Blue")] },
            { "question": "Which sizes?", "header": "Size", "multiSelect": true,
              "options": [option("Small"), option("Large")] },
        ]}),
    );
    client.say(&chat, &calls(&[ask])).await;
    client.until(|app| app.open_request().is_some()).await;
    let answer = |question: &str, options: &[&str], text: Option<&str>| QuestionAnswer {
        question_id: question.into(),
        option_ids: options.iter().map(|id| (*id).to_owned()).collect(),
        text: text.map(str::to_owned),
    };
    let answers = vec![answer("0", &["1"], None), answer("1", &["0"], Some("huge"))];
    let outcome = client
        .answer(Answer::Questions(QuestionsAnswer { answers }))
        .await;
    assert_eq!(outcome, CommandOutcome::Done);
    client.until_idle(&chat).await;
    let seen = model.seen.lock().unwrap().clone();
    assert!(seen.contains(r#"\"Which colour?\"=\"Blue\""#), "{seen}");
    assert!(seen.contains(r#"\"Which sizes?\"=\"Small, huge\""#));
}

#[tokio::test]
#[ignore = "needs Claude Code"]
async fn a_subagent_shows_its_work_and_asks() {
    let (_model, server, mut client, chat) = begin(0).await;
    let remote = repository(&server);
    let push = json!({ "command": "cd repo && git push -q origin main" });
    let work = calls(&[tool("Bash", push)]);
    let start = tool(
        "Agent",
        json!({ "description": "Look around", "prompt": work,
                "subagent_type": "general-purpose", "run_in_background": false }),
    );
    client.say(&chat, &calls(&[start])).await;
    client.until(|app| app.open_request().is_some()).await;
    let request = client.app.open_request().unwrap().clone();
    client.answer(pick("allow")).await;
    client.until_idle(&chat).await;
    assert!(has_branch(&remote, "main"));

    let subagent = &client.app.items[&request.subagent_id.unwrap()];
    let expected = Subagent {
        title: "Look around".into(),
        status: WorkStatus::Succeeded,
    };
    assert_eq!(subagent.content, ItemContent::Subagent(expected));
    let tool = &client.app.items[&request.tool_call_id.unwrap()];
    assert_eq!(tool.parent_id.as_ref(), Some(&subagent.id));
    let said = client.app.items.values().any(|item| {
        item.parent_id.as_ref() == Some(&subagent.id)
            && matches!(&item.content, ItemContent::AgentMessage(text) if text.complete)
    });
    assert!(said, "the subagent's own words are missing");
}

#[tokio::test]
#[ignore = "needs Claude Code"]
async fn a_background_shell_outlives_the_turn_and_starts_another() {
    let (_model, _server, mut client, chat) = begin(0).await;
    let command = "sleep 2; echo from the background";
    let run = tool(
        "Bash",
        json!({ "command": command, "run_in_background": true }),
    );
    client.say(&chat, &calls(&[run])).await;
    client.until(|app| ends(app).len() == 2).await;
    client.until_idle(&chat).await;

    assert_eq!(
        client.app.turns_started_by(),
        [TurnStart::Message, TurnStart::Agent]
    );
    let shells: Vec<&BackgroundShell> = client
        .app
        .items
        .values()
        .filter_map(|item| match &item.content {
            ItemContent::Shell(shell) => Some(shell),
            _ => None,
        })
        .collect();
    let [shell] = shells.as_slice() else {
        panic!("expected one shell, got {shells:?}");
    };
    assert_eq!(shell.command, command);
    assert_eq!(shell.status, WorkStatus::Succeeded);
    assert_eq!(shell.exit_code, Some(0));
    assert!(shell.output.starts_with("from the background\n"));
}

#[tokio::test]
#[ignore = "needs Claude Code"]
async fn a_message_during_a_turn_arrives_once() {
    let (_model, _server, mut client, chat) = begin(0).await;
    let run = tool("Bash", json!({ "command": "sleep 2" }));
    client.say(&chat, &calls(&[run])).await;
    client.until(|app| !tools(app).is_empty()).await;
    let second = client.say(&chat, "and this").await;
    client
        .until(|app| app.delivery(&second) == Some(Delivery::Delivered))
        .await;
    client.until_idle(&chat).await;
    // Claude takes it along with the result of the tool.
    assert_eq!(client.app.turns.len(), 1);
    assert!(client.app.said().last().unwrap().contains("and this"));
}

#[tokio::test]
#[ignore = "needs Claude Code"]
async fn claude_continues_after_its_process_is_killed() {
    let (model, server, mut client, chat) = begin(20).await;
    client.say(&chat, "count 100000").await;
    // Claude Code saves the conversation a moment after it begins.
    client.until(|app| words(app) > 50).await;
    server.kill_agent();
    client.until(|app| ends(app).len() == 2).await;
    client.until_idle(&chat).await;

    assert_eq!(
        client.app.turns_started_by(),
        [TurnStart::Message, TurnStart::Recovery]
    );
    assert_eq!(
        ends(&client.app),
        [TurnEndReason::AgentLost, TurnEndReason::Finished]
    );
    assert!(client.app.said()[1].contains("You were interrupted"));
    // It is the same conversation, and the user never sees Skipper's own message.
    assert!(model.seen.lock().unwrap().contains("count 100000"));
    let messages = client.app.items.values();
    let messages = messages.filter(|item| matches!(item.content, ItemContent::UserMessage(_)));
    assert_eq!(messages.count(), 1);
}

#[tokio::test]
#[ignore = "needs Claude Code"]
async fn a_lost_conversation_does_not_block_the_chat() {
    let (_model, server, mut client, chat) = begin(0).await;
    client.say(&chat, "one").await;
    client.until_idle(&chat).await;
    server.kill_agent();
    std::fs::remove_dir_all(PathBuf::from(server.folder()).join("home/.claude/projects")).unwrap();

    client.say(&chat, "two").await;
    client.until(|app| app.said().len() == 2).await;
    client.until_idle(&chat).await;
    assert_eq!(client.app.said()[1], "Done: two");
    assert!(told(&client.app, "does not remember it"));
}

/// Claude would not know what to continue with, so the user has to say it again.
#[tokio::test]
#[ignore = "needs Claude Code"]
async fn a_turn_without_its_conversation_stops_and_says_so() {
    let (_model, server, mut client, chat) = begin(20).await;
    client.say(&chat, "count 100000").await;
    client.until(|app| words(app) > 50).await;
    std::fs::remove_dir_all(PathBuf::from(server.folder()).join("home/.claude/projects")).unwrap();
    server.kill_agent();
    client
        .until(|app| app.status(&chat) == ChatStatus::Failed)
        .await;
    assert!(told(&client.app, "does not remember it"));
    assert!(told(&client.app, "Send a message to try again"));

    client.say(&chat, "hello").await;
    client.until_idle(&chat).await;
    assert_eq!(client.app.said().last().unwrap(), "Done: hello");
}

fn told(app: &App, text: &str) -> bool {
    let mut items = app.items.values();
    items.any(
        |item| matches!(&item.content, ItemContent::Notice(notice) if notice.text.contains(text)),
    )
}

/// Nobody is signed in here, so there are no limits. But it understands the question.
#[tokio::test]
#[ignore = "needs Claude Code"]
async fn it_answers_the_question_about_limits() {
    let driver = ClaudeDriver {
        program: std::env::var_os("SKIPPER_TEST_CLAUDE").map(PathBuf::from),
    };
    let home = tempfile::tempdir().unwrap();
    let mut question = driver.limits_question(home.path()).unwrap();
    let path = home.path().to_str().unwrap().to_owned();
    question.launch.environment.insert("HOME".into(), path);
    assert_eq!(ask(&driver, question).await.unwrap(), None);
}
