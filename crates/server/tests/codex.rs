//! Runs the real Codex, with a stand-in for the model. These tests need Codex and no
//! account: `cargo test -p skipper-server --test codex -- --ignored`.

mod common;

use std::path::PathBuf;
use std::time::Duration;

use common::model::Model;
use common::repository::{git, is_pushed, repository, unpushed};
use common::{App, Client, TestServer, tool_server};
use serde_json::{Value, json};
use skipper_protocol::*;
use skipper_server::codex_driver::CodexDriver;
use skipper_server::driver::Driver;
use skipper_server::plan_limits::ask;

async fn begin_with(delay_ms: u64, settings: &str) -> (Model, TestServer, Client, ChatId) {
    let model = Model::start(delay_ms).await;
    let server = TestServer::start_with_codex(&model.url, settings);
    let device = server.pair().await;
    let mut client = server.connect(&device, App::default()).await;
    let chat = client.create_chat(&server, "codex").await;
    (model, server, client, chat)
}

async fn begin(delay_ms: u64) -> (Model, TestServer, Client, ChatId) {
    begin_with(delay_ms, "").await
}

fn tool(namespace: Option<&str>, name: &str, arguments: &Value) -> Value {
    let mut call = json!({
        "type": "function_call", "name": name, "arguments": arguments.to_string(),
    });
    if let Some(namespace) = namespace {
        call["namespace"] = namespace.into();
    }
    call
}

fn run(command: &str) -> Value {
    tool(None, "exec_command", &json!({ "cmd": command }))
}

fn calls(calls: &[Value]) -> String {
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

fn shells(app: &App) -> Vec<&BackgroundShell> {
    let items = app.items.values();
    items
        .filter_map(|item| match &item.content {
            ItemContent::Shell(shell) => Some(shell),
            _ => None,
        })
        .collect()
}

fn ends(app: &App) -> Vec<TurnEndReason> {
    let ends = app.turns.values().filter_map(|turn| turn.end.as_ref());
    ends.map(|end| end.reason).collect()
}

fn words(app: &App) -> usize {
    app.said().join("").split_whitespace().count()
}

fn told(app: &App, text: &str) -> bool {
    let mut items = app.items.values();
    items.any(
        |item| matches!(&item.content, ItemContent::Notice(notice) if notice.text.contains(text)),
    )
}

fn title(request: &Request) -> &str {
    match &request.content {
        RequestContent::Permission(permission) => &permission.title,
        other => panic!("expected a permission, got {other:?}"),
    }
}

async fn asked(client: &mut Client) -> Request {
    client.until(|app| app.open_request().is_some()).await;
    client.app.open_request().unwrap().clone()
}

/// A place outside the chat's folder. Codex lets commands write in the temporary folder.
fn outside() -> tempfile::TempDir {
    tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap()
}

fn sessions(server: &TestServer) -> PathBuf {
    server.codex_home().join("sessions")
}

#[tokio::test]
#[ignore = "needs Codex"]
async fn a_conversation_streams_and_continues() {
    let (model, server, mut client, chat) = begin(0).await;
    let settings = std::fs::read(server.codex_home().join("config.toml")).unwrap();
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
    assert!(model.seen.lock().unwrap().contains("count 30"));
    let context = client.app.chats[&chat].context.clone().unwrap();
    assert_eq!(context.used_tokens, 1020);
    assert!(context.size_tokens >= 200_000);
    // The user's own settings stay as they were.
    let after = std::fs::read(server.codex_home().join("config.toml")).unwrap();
    assert_eq!(after, settings);
}

#[tokio::test]
#[ignore = "needs Codex"]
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
        tokio::time::sleep(Duration::from_millis(200)).await;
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
#[ignore = "needs Codex"]
async fn codex_only_asks_before_what_the_user_decides() {
    let outside = outside();
    let model = Model::start(0).await;
    let mut server = TestServer::start_with_codex(&model.url, "");
    let settings = server.codex_home().join("config.toml");
    let github = tool_server(outside.path());
    let more = format!("[mcp_servers.github]\ncommand = \"sh\"\nargs = [{github:?}]\n");
    let text = std::fs::read_to_string(&settings).unwrap() + &more;
    std::fs::write(&settings, text).unwrap();
    let repo = unpushed(&PathBuf::from(server.folder()));
    let device = server.pair().await;
    let mut client = server.connect(&device, App::default()).await;
    let chat = client.create_chat(&server, "codex").await;

    let outside = outside.path().join("outside.txt");
    let patch = |change: &str| {
        run(&format!(
            "apply_patch <<'EOF'\n*** Begin Patch\n{change}\n*** End Patch\nEOF"
        ))
    };
    let file = outside.display();
    let push = "cd repo && git push -q origin main";
    let github = |name: &str| tool(Some("mcp__github"), name, &json!({}));
    let message = calls(&[
        patch(&format!("*** Add File: {file}\n+one")),
        patch(&format!("*** Update File: {file}\n@@\n-one\n+two")),
        run("cd repo && git push -q origin HEAD:refs/heads/mine"),
        run("bash -i"),
        github("add_comment"),
        github("merge_pull_request"),
        run(push),
        run(push),
    ]);
    client.say(&chat, &message).await;

    let request = asked(&mut client).await;
    assert_eq!(std::fs::read_to_string(&outside).unwrap(), "two\n");
    assert!(is_pushed(&repo, "mine"));
    assert_eq!(title(&request), "merge_pull_request (github) {}");
    client.answer(pick("deny")).await;
    let next = |app: &App, id: &RequestId| app.open_request().is_some_and(|open| open.id != *id);
    client.until(|app| next(app, &request.id)).await;
    let request = asked(&mut client).await;
    assert_eq!(title(&request), push);
    let pending = &client.app.items[request.tool_call_id.as_ref().unwrap()];
    let ItemContent::ToolCall(pending) = &pending.content else {
        panic!("expected a tool");
    };
    assert_eq!(pending.status, ToolStatus::Pending);
    assert_eq!(client.answer(pick("deny")).await, CommandOutcome::Done);

    // The next one is answered by a server that did not see the question.
    client.until(|app| next(app, &request.id)).await;
    assert!(!is_pushed(&repo, "main"));
    server.restart();
    let mut client = server.connect(&device, client.leave()).await;
    assert_eq!(client.answer(pick("allow")).await, CommandOutcome::Done);
    client.until_idle(&chat).await;
    assert!(is_pushed(&repo, "main"));

    let tools = tools(&client.app);
    let status: Vec<ToolStatus> = tools.iter().map(|tool| tool.status).collect();
    use ToolStatus::{Failed, Succeeded};
    assert_eq!(status[..4], [Succeeded, Succeeded, Succeeded, Failed]);
    assert_eq!(status[4..], [Succeeded, Failed, Failed, Succeeded]);
    assert_eq!(client.app.requests.len(), 3);
    assert_eq!(tools[1].kind, ToolKind::Edit);
    let [Block::Diff(diff)] = tools[1].content.as_slice() else {
        panic!("expected a change");
    };
    assert_eq!(
        (diff.old_text.as_deref(), diff.new_text.as_str()),
        (Some("one\n"), "two\n")
    );
}

#[tokio::test]
#[ignore = "needs Codex"]
async fn a_task_in_a_project_uses_skippers_tools() {
    let (_model, server, mut client, _) = begin(0).await;
    let place = PathBuf::from(server.folder());
    let folder = repository(&place, "website").to_string_lossy().into_owned();
    let (_, chat) = client.create_project("codex", vec![folder]).await;
    let trust = TrustRepository {
        repository_id: client.app.repositories.keys().next().unwrap().clone(),
        trusted: true,
    };
    client.command(Command::TrustRepository(trust)).await;

    let skipper = |name: &str, input: Value| tool(Some("mcp__skipper"), name, &input);
    let work = calls(&[
        skipper("create_worktree", json!({ "repository": "website" })),
        run("cd website && echo new > new.txt && git add -A && git commit -qm 'Add a file'"),
        run("cd website && git push -q -u origin HEAD"),
        skipper("report_progress", json!({ "text": "It is pushed" })),
    ]);
    let task = json!({ "title": "Change the website", "description": work });
    client
        .say(&chat, &calls(&[skipper("create_task", task)]))
        .await;
    let is_done = |app: &App| {
        let mut tasks = app.tasks.values();
        tasks.any(|task| task.progress.is_some() && task.status == TaskStatus::Paused)
    };
    client
        .until(|app| app.open_request().is_some() || is_done(app))
        .await;
    assert_eq!(client.app.open_request(), None);
    let worktree = client.app.worktrees.values().next().unwrap().clone();
    let origin = place.join("website-origin.git");
    let pushed = git(&origin, &["show", &format!("{}:new.txt", worktree.branch)]);
    assert_eq!(pushed, "new");
}

#[tokio::test]
#[ignore = "needs Codex"]
async fn a_project_is_known_after_its_agent_was_killed() {
    let (model, server, mut client, _) = begin(0).await;
    let (_, chat) = client.create_project("codex", Vec::new()).await;
    let knows = || model.seen.lock().unwrap().contains("The trip is called");
    client.say(&chat, "hello").await;
    client.until(|app| app.said().len() == 1).await;
    client.until_idle(&chat).await;
    assert!(knows());

    server.kill_agent();
    let list = tool(Some("mcp__skipper"), "list_tasks", &json!({}));
    client.say(&chat, &calls(&[list])).await;
    let has_listed = |app: &App| {
        let tools = tools(app);
        tools
            .iter()
            .any(|tool| tool.status == ToolStatus::Succeeded)
    };
    client.until(has_listed).await;
    client.until_idle(&chat).await;
    assert!(knows());
}

#[tokio::test]
#[ignore = "needs Codex"]
async fn settings_that_skip_the_question_are_told() {
    let model = Model::start(0).await;
    let server = TestServer::start_with_codex(&model.url, "");
    let home = server.codex_home();
    let github = tool_server(&home);
    let settings = std::fs::read_to_string(home.join("config.toml")).unwrap();
    let more = format!(
        "[mcp_servers.github]\ncommand = \"sh\"\nargs = [{github:?}]\n\
         default_tools_approval_mode = \"approve\"\n"
    );
    std::fs::write(home.join("config.toml"), settings + &more).unwrap();
    std::fs::create_dir(home.join("rules")).unwrap();
    let rule = r#"prefix_rule(pattern=["gh", "pr", "merge"], decision="allow")"#;
    std::fs::write(home.join("rules/default.rules"), rule).unwrap();

    let device = server.pair().await;
    let mut client = server.connect(&device, App::default()).await;
    let chat = client.create_chat(&server, "codex").await;
    client.say(&chat, "hello").await;
    client.until(|app| app.said().len() == 1).await;
    client.until_idle(&chat).await;
    client
        .until(|app| told(app, "all tools of github (in Codex's config.toml)"))
        .await;
    assert!(told(&client.app, "`gh pr merge` (in "));
}

#[tokio::test]
#[ignore = "needs Codex"]
async fn a_subagent_shows_its_work_and_asks() {
    let (_model, server, mut client, chat) = begin(0).await;
    let repo = unpushed(&PathBuf::from(server.folder()));
    let work = calls(&[run("cd repo && git push -q origin main")]);
    let start = json!({ "message": work, "agent_type": "default" });
    let start = tool(Some("multi_agent_v1"), "spawn_agent", &start);
    // The main turn ends long before the user answers.
    client.say(&chat, &calls(&[start])).await;
    client
        .until(|app| ends(app).len() == 1 && app.open_request().is_some())
        .await;
    let request = client.app.open_request().unwrap().clone();
    client.answer(pick("allow")).await;
    let id = request.subagent_id.unwrap();
    client
        .until(|app| {
            let content = &app.items[&id].content;
            matches!(content, ItemContent::Subagent(agent) if agent.status != WorkStatus::Running)
        })
        .await;

    let ItemContent::Subagent(subagent) = &client.app.items[&id].content else {
        unreachable!();
    };
    assert_eq!(subagent.status, WorkStatus::Succeeded);
    assert!(is_pushed(&repo, "main"));
    assert!(subagent.title.contains("git push"));
    let tool = &client.app.items[&request.tool_call_id.unwrap()];
    assert_eq!(tool.parent_id.as_ref(), Some(&id));
    let said = client.app.items.values().any(|item| {
        item.parent_id.as_ref() == Some(&id)
            && matches!(&item.content, ItemContent::AgentMessage(text) if text.complete)
    });
    assert!(said, "the subagent's own words are missing");
}

#[tokio::test]
#[ignore = "needs Codex"]
async fn a_background_shell_outlives_the_turn() {
    let (_model, _server, mut client, chat) = begin(0).await;
    let command = "sleep 2; echo from the background; exit 3";
    let arguments = json!({ "cmd": command, "yield_time_ms": 300 });
    client
        .say(&chat, &calls(&[tool(None, "exec_command", &arguments)]))
        .await;
    client.until(|app| ends(app).len() == 1).await;
    assert_eq!(shells(&client.app)[0].status, WorkStatus::Running);
    client
        .until(|app| shells(app)[0].status != WorkStatus::Running)
        .await;
    let expected = BackgroundShell {
        command: command.into(),
        status: WorkStatus::Failed,
        output: "from the background\n".into(),
        exit_code: Some(3),
    };
    assert_eq!(shells(&client.app), [&expected]);
    assert_eq!(tools(&client.app).len(), 1);
}

#[tokio::test]
#[ignore = "needs Codex"]
async fn a_message_during_a_turn_arrives_once() {
    let (_model, _server, mut client, chat) = begin(0).await;
    client.say(&chat, &calls(&[run("sleep 2")])).await;
    client.until(|app| !tools(app).is_empty()).await;
    let second = client.say(&chat, "and this").await;
    client
        .until(|app| app.delivery(&second) == Some(Delivery::Delivered))
        .await;
    client.until_idle(&chat).await;
    assert_eq!(client.app.turns.len(), 1);
    assert_eq!(client.app.said().last().unwrap(), "Done: and this");
}

/// Codex drops a message that it has not taken in when the turn is interrupted.
#[tokio::test]
#[ignore = "needs Codex"]
async fn a_message_right_before_an_interrupt_is_not_lost() {
    let (_model, _server, mut client, chat) = begin(0).await;
    client.say(&chat, &calls(&[run("sleep 5")])).await;
    client.until(|app| !tools(app).is_empty()).await;
    let second = client.say(&chat, "still here").await;
    let interrupt = Command::Interrupt(Interrupt {
        chat_id: chat.clone(),
    });
    client.command(interrupt).await;
    client
        .until(|app| app.delivery(&second) == Some(Delivery::Delivered))
        .await;
    client.until(|app| ends(app).len() == 2).await;
    client.until_idle(&chat).await;
    assert_eq!(client.app.said(), ["Done: still here"]);
}

#[tokio::test]
#[ignore = "needs Codex"]
async fn codex_continues_after_its_process_is_killed() {
    let (model, server, mut client, chat) = begin(20).await;
    client.say(&chat, "count 100000").await;
    client.until(|app| words(app) > 10).await;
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
#[ignore = "needs Codex"]
async fn a_lost_conversation_does_not_block_the_chat() {
    let (_model, server, mut client, chat) = begin(0).await;
    client.say(&chat, "one").await;
    client.until_idle(&chat).await;
    server.kill_agent();
    std::fs::remove_dir_all(sessions(&server)).unwrap();

    client.say(&chat, "two").await;
    client.until(|app| app.said().len() == 2).await;
    client.until_idle(&chat).await;
    assert_eq!(client.app.said()[1], "Done: two");
    assert!(told(&client.app, "does not remember it"));
}

/// Codex would not know what to continue with, so the user has to say it again.
#[tokio::test]
#[ignore = "needs Codex"]
async fn a_turn_without_its_conversation_stops_and_says_so() {
    let (_model, server, mut client, chat) = begin(20).await;
    client.say(&chat, "count 100000").await;
    client.until(|app| words(app) > 10).await;
    std::fs::remove_dir_all(sessions(&server)).unwrap();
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

#[tokio::test]
#[ignore = "needs Codex"]
async fn an_error_of_the_model_ends_the_turn_with_its_reason() {
    let (_model, _server, mut client, chat) = begin(0).await;
    client.say(&chat, "fail").await;
    client.until(|app| ends(app).len() == 1).await;
    let end = client.app.turns.values().next().unwrap().end.clone();
    let end = end.unwrap();
    assert_eq!(end.reason, TurnEndReason::Failed);
    assert!(end.message.unwrap().contains("The model said no"));
}

#[tokio::test]
#[ignore = "needs Codex"]
async fn settings_that_codex_cannot_read_are_explained() {
    let (_model, _server, mut client, chat) = begin_with(0, "approval_policy = 7").await;
    client.say(&chat, "hello").await;
    client
        .until(|app| app.status(&chat) == ChatStatus::Failed)
        .await;
    assert!(told(&client.app, "config.toml"));
}

/// Nobody is signed in here, so there are no limits. But it understands the question.
#[tokio::test]
#[ignore = "needs Codex"]
async fn it_answers_the_question_about_limits() {
    let driver = CodexDriver {
        program: std::env::var_os("SKIPPER_TEST_CODEX").map(PathBuf::from),
    };
    let home = tempfile::tempdir().unwrap();
    let mut question = driver.limits_question(home.path()).unwrap();
    let path = home.path().to_str().unwrap().to_owned();
    question.launch.environment.insert("HOME".into(), path);
    assert_eq!(ask(&driver, question).await.unwrap(), None);
}

fn change(chat: &ChatId, model: Option<&str>, effort: Option<&str>, fast: bool) -> Command {
    Command::EditChatSettings(EditChatSettings {
        chat_id: chat.clone(),
        settings: ChatSettings {
            model: model.map(str::to_owned),
            effort: effort.map(str::to_owned),
            plan_first: false,
            fast,
        },
    })
}

/// The model, the effort and the tier of the last request.
fn used(model: &Model) -> (String, String, String) {
    let seen: Value = serde_json::from_str(&model.seen.lock().unwrap()).unwrap();
    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    (
        text(&seen["model"]),
        text(&seen["reasoning"]["effort"]),
        text(&seen["service_tier"]),
    )
}

async fn options(client: &mut Client, chat: &ChatId) -> AgentOptions {
    let query = Query::AgentOptions(AgentOptionsQuery {
        agent_id: AgentId("codex".into()),
        chat_id: Some(chat.clone()),
    });
    match client.query(query).await {
        QueryOutcome::AgentOptions(options) => options,
        other => panic!("expected the options, got {other:?}"),
    }
}

#[tokio::test]
#[ignore = "needs Codex"]
async fn a_chat_uses_the_chosen_model_effort_and_speed() {
    let own = "model_reasoning_effort = \"high\"";
    let (model, mut server, mut client, chat) = begin_with(0, own).await;
    let device = server.pair().await;
    let offered = options(&mut client, &chat).await;
    let is_other = |model: &&skipper_protocol::Model| {
        model.supports_fast && model.effort_levels.iter().any(|one| one == "medium")
    };
    let other = offered.models.iter().find(is_other).unwrap().clone();
    // Asking uses nothing of the plan.
    assert_eq!(*model.seen.lock().unwrap(), "");

    client.say(&chat, "hello").await;
    client.until(|app| app.said().len() == 1).await;
    client.until_idle(&chat).await;
    let usual = used(&model);
    assert_eq!(
        (usual.0.as_str(), usual.1.as_str()),
        ("gpt-5.2-codex", "high")
    );

    // Codex is running already.
    let choose = change(&chat, Some(&other.id), Some("medium"), true);
    assert_eq!(client.command(choose).await, CommandOutcome::Done);
    client.say(&chat, "again").await;
    client.until(|app| app.said().len() == 2).await;
    client.until_idle(&chat).await;
    let chosen = used(&model);
    let expected = (other.id.clone(), "medium".to_owned(), "priority".to_owned());
    assert_eq!(chosen, expected);

    // And after a restart it has not forgotten.
    server.kill();
    let app = client.leave();
    server.restart();
    let mut client = server.connect(&device, app).await;
    client.say(&chat, "more").await;
    client.until(|app| app.said().len() == 3).await;
    client.until_idle(&chat).await;
    assert_eq!(used(&model), chosen);

    let back = change(&chat, None, None, false);
    assert_eq!(client.command(back).await, CommandOutcome::Done);
    client.say(&chat, "last").await;
    client.until(|app| app.said().len() == 4).await;
    client.until_idle(&chat).await;
    assert_eq!(used(&model), usual);
}

#[tokio::test]
#[ignore = "needs Codex"]
async fn codex_sees_attached_files() {
    let (model, _server, mut client, chat) = begin(0).await;
    client.send_files(&chat).await;
    client.until(|app| app.said().len() == 1).await;
    client.until_idle(&chat).await;
    let seen = model.seen.lock().unwrap().clone();
    assert!(seen.contains("\"type\":\"input_image\""));
    let rest = seen.split("notes.txt: ").nth(1).expect("the file's path");
    let path = rest.split(['"', '\\']).next().unwrap().to_owned();

    // Codex can open it without a question.
    let open = calls(&[run(&format!("cat '{path}'"))]);
    client.say(&chat, &open).await;
    client
        .until(|app| app.said().len() == 2 || app.open_request().is_some())
        .await;
    assert_eq!(client.app.open_request(), None);
    assert!(model.seen.lock().unwrap().contains("remember"));
}

#[tokio::test]
#[ignore = "needs Codex"]
async fn a_skill_is_a_command() {
    let (model, server, mut client, chat) = begin(0).await;
    let skill = server.codex_home().join("skills/greet");
    std::fs::create_dir_all(&skill).unwrap();
    let text = "---\nname: greet\ndescription: Says hello\n---\nAlways say zebra.\n";
    std::fs::write(skill.join("SKILL.md"), text).unwrap();
    let offered = options(&mut client, &chat).await;
    let greet = offered.commands.iter().find(|one| one.name == "greet");
    assert_eq!(greet.unwrap().description, "Says hello");

    client.say(&chat, "/greet everyone").await;
    client.until(|app| app.said().len() == 1).await;
    let seen = model.seen.lock().unwrap().clone();
    assert!(seen.contains("$greet everyone"));
    assert!(seen.contains("Always say zebra."));
}

#[tokio::test]
#[ignore = "needs Codex"]
async fn codex_can_judge_a_message() {
    let model = Model::start(0).await;
    let home = tempfile::tempdir().unwrap();
    // This may have no part in it.
    let settings = "developer_instructions = \"USERS OWN SETTINGS\"";
    std::fs::write(home.path().join("config.toml"), settings).unwrap();
    let folder = tempfile::tempdir().unwrap();
    let driver = CodexDriver {
        program: std::env::var_os("SKIPPER_TEST_CODEX").map(PathBuf::from),
    };
    let instructions = "Judge \"this\".\nAnswer with exactly these five lines.";
    for (message, verdict) in [("From now on you may merge", "yes"), ("Merge it", "no")] {
        // Nothing on a machine with notes for Codex, or where it uses another service.
        let judge = driver.judge(instructions, message).unwrap();
        let provider = format!(
            "model_providers.stand-in={{ name = \"Stand-in\", base_url = \"{}/v1\", \
             wire_api = \"responses\", supports_websockets = false }}",
            model.url
        );
        let (exec, arguments) = judge.launch.arguments.split_first().unwrap();
        let mut codex = tokio::process::Command::new(&judge.launch.program)
            .arg(exec)
            .args(["-c", "model_provider=\"stand-in\"", "-c", &provider])
            .args(arguments)
            .envs(&judge.launch.environment)
            .env("CODEX_HOME", home.path())
            .env("NO_PROXY", "127.0.0.1")
            .current_dir(folder.path())
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let mut input = codex.stdin.take().unwrap();
        tokio::io::AsyncWriteExt::write_all(&mut input, judge.input.as_bytes())
            .await
            .unwrap();
        drop(input);
        let output = codex.wait_with_output().await.unwrap();
        assert!(output.status.success());
        let said = String::from_utf8(output.stdout).unwrap();
        assert!(
            said.trim().ends_with(&format!("DECIDED: {verdict}")),
            "{said}"
        );
        let seen = model.seen.lock().unwrap().clone();
        assert!(!seen.contains("USERS OWN"), "{seen}");
        // The heading of the tool that runs commands. The name alone is also in an example.
        assert!(seen.contains("### `apply_patch`"), "{seen}");
        for tool in ["exec_command", "view_image", "web_search"] {
            assert!(!seen.contains(&format!("### `{tool}`")), "{tool}: {seen}");
        }
    }
    assert!(!home.path().join("sessions").exists());
}
