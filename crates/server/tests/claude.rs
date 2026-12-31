//! Runs the real Claude Code, with a stand-in for the model. These tests need Claude Code
//! and no account: `cargo test -p skipper-server --test claude -- --ignored`.

mod common;
#[path = "claude/whole_path.rs"]
mod whole_path;

use std::path::PathBuf;

use common::agent_tools::{call_tool, tools_key};
use common::model::Model;
use common::repository::{git, is_pushed, repository, unpushed};
use common::{App, Client, TestServer, tool_server};
use serde_json::json;
use skipper_protocol::*;
use skipper_server::agent_tools;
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
    let repo = unpushed(&PathBuf::from(server.folder()));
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
        // This one fails, so the shell stays in the repository.
        run("cd .. && false"),
        run(push),
        run(push),
    ]);
    client.say(&chat, &message).await;

    client.until(|app| app.open_request().is_some()).await;
    assert_eq!(std::fs::read_to_string(&outside).unwrap(), "two\n");
    assert!(is_pushed(&repo, "mine"));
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
    assert!(!is_pushed(&repo, "main"));
    server.restart();
    let mut client = server.connect(&device, client.leave()).await;
    assert_eq!(client.answer(pick("allow")).await, CommandOutcome::Done);
    client.until_idle(&chat).await;
    assert!(is_pushed(&repo, "main"));

    let tools = tools(&client.app);
    let status: Vec<ToolStatus> = tools.iter().map(|tool| tool.status).collect();
    use ToolStatus::{Failed, Succeeded};
    assert_eq!(status[..4], [Succeeded; 4]);
    assert_eq!(status[4..], [Failed, Failed, Failed, Succeeded]);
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
async fn claudes_own_sandbox_does_not_skip_the_question() {
    let sandbox = json!({ "enabled": true, "autoAllowBashIfSandboxed": true });
    let settings = json!({ "sandbox": sandbox }).to_string();
    // The user's own settings, the repository's, and those that are not checked in.
    for file in [
        "home/.claude/settings.json",
        ".claude/settings.json",
        ".claude/settings.local.json",
    ] {
        let model = Model::start(0).await;
        let server = TestServer::start_with_claude(&model.url);
        let place = PathBuf::from(server.folder());
        std::fs::create_dir_all(place.join(file).parent().unwrap()).unwrap();
        std::fs::write(place.join(file), &settings).unwrap();
        let repo = unpushed(&place);
        let device = server.pair().await;
        let mut client = server.connect(&device, App::default()).await;
        let chat = client.create_chat(&server, "claude").await;
        let push = tool(
            "Bash",
            json!({ "command": "git -C repo push -q origin main" }),
        );
        client.say(&chat, &calls(&[push])).await;
        client
            .until(|app| app.open_request().is_some() || !app.said().is_empty())
            .await;
        assert!(client.app.open_request().is_some(), "{file}");
        client.answer(pick("deny")).await;
        client.until_idle(&chat).await;
        assert!(!is_pushed(&repo, "main"), "{file}");
    }
}

#[tokio::test]
#[ignore = "needs Claude Code"]
async fn nothing_runs_unchecked_while_the_server_is_away() {
    let (_model, mut server, mut client, chat) = begin(0).await;
    let device = server.pair().await;
    let repo = unpushed(&PathBuf::from(server.folder()));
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
    assert!(!is_pushed(&repo, "main"));
}

#[tokio::test]
#[ignore = "needs Claude Code"]
async fn claude_hears_when_it_goes_to_a_folder_twice() {
    let (model, server, mut client, chat) = begin(0).await;
    let repo = unpushed(&PathBuf::from(server.folder()));
    let run = |command: &str| tool("Bash", json!({ "command": command }));
    let message = calls(&[
        run("cd repo && git status"),
        run("cd repo && git push -q origin main"),
    ]);
    client.say(&chat, &message).await;
    client
        .until(|app| app.open_request().is_some() || !app.said().is_empty())
        .await;
    assert!(client.app.open_request().is_none());
    client.until_idle(&chat).await;
    let seen = model.seen.lock().unwrap().clone();
    assert!(seen.contains("there is no folder `repo` here"), "{seen}");
    assert!(!is_pushed(&repo, "main"));

    // From the right folder, it is a real question.
    client
        .say(&chat, &calls(&[run("git push -q origin main")]))
        .await;
    client.until(|app| app.open_request().is_some()).await;
    client.answer(pick("deny")).await;
    client.until_idle(&chat).await;
    assert!(!is_pushed(&repo, "main"));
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
    let repo = unpushed(&PathBuf::from(server.folder()));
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
    assert!(is_pushed(&repo, "main"));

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

#[tokio::test]
#[ignore = "needs Claude Code"]
async fn a_project_splits_work_over_two_repositories() {
    let model = Model::start(20).await;
    let mut server = TestServer::start_with_claude(&model.url);
    let device = server.pair().await;
    let mut client = server.connect(&device, App::default()).await;
    let place = PathBuf::from(server.folder());
    let folders: Vec<String> = ["website", "server"]
        .iter()
        .map(|name| repository(&place, name).to_string_lossy().into_owned())
        .collect();
    let (_, chat) = client.create_project("claude", folders.clone()).await;
    for id in client.app.repositories.keys().cloned().collect::<Vec<_>>() {
        let trust = TrustRepository {
            repository_id: id,
            trusted: true,
        };
        client.command(Command::TrustRepository(trust)).await;
    }

    // What the agent of each task does. None of it should need the user.
    let work = |name: &str| {
        let command = |command: &str| tool("Bash", json!({ "command": command }));
        calls(&[
            tool(
                "mcp__skipper__create_worktree",
                json!({ "repository": name }),
            ),
            tool(
                "Write",
                json!({ "file_path": format!("{name}/new.txt"), "content": "new\n" }),
            ),
            command(&format!("git -C {name} add -A")),
            command(&format!("cd {name}")),
            command("git commit -m 'Add a file' && git push -u origin HEAD"),
            tool(
                "mcp__skipper__report_progress",
                json!({ "text": format!("{name} is pushed") }),
            ),
        ])
    };
    let task = |name: &str| {
        let input = json!({ "title": format!("Change {name}"), "description": work(name) });
        tool("mcp__skipper__create_task", input)
    };
    let read = format!("{}/README.md", folders[0]);
    let plan = [
        tool("Read", json!({ "file_path": read })),
        task("website"),
        task("server"),
    ];
    client.say(&chat, &calls(&plan)).await;
    client
        .until(|app| app.worktrees.len() == 1 || app.open_request().is_some())
        .await;
    assert_eq!(client.app.open_request(), None);

    // The server goes away in the middle of it all.
    server.kill();
    let app = client.leave();
    server.restart();
    let mut client = server.connect(&device, app).await;
    client
        .until(|app| {
            let is_done =
                |task: &ProjectTask| task.progress.is_some() && task.status == TaskStatus::Paused;
            app.open_request().is_some()
                || (app.tasks.len() == 2 && app.tasks.values().all(is_done))
        })
        .await;
    assert_eq!(client.app.open_request(), None);
    assert_eq!(client.app.worktrees.len(), 2);
    for worktree in client.app.worktrees.values() {
        assert_eq!(worktree.state, WorktreeState::Ready);
        let folder = PathBuf::from(&worktree.folder);
        let name = folder.file_name().unwrap().to_str().unwrap();
        let origin = place.join(format!("{name}-origin.git"));
        let pushed = git(&origin, &["show", &format!("{}:new.txt", worktree.branch)]);
        assert_eq!(pushed, "new");
        // The user's own checkout is as it was.
        assert_eq!(git(&place.join(name), &["status", "--porcelain"]), "");
    }

    // The project's chat passes more work on to one of them, and its agent goes on there.
    let mut tasks = client.app.tasks.values();
    let website = tasks.find(|task| task.title == "Change website").unwrap();
    let website = website.id.clone();
    let mut worktrees = client.app.worktrees.values();
    let theirs = worktrees.find(|one| one.task_id.as_ref() == Some(&website));
    let written = PathBuf::from(&theirs.unwrap().folder).join("more.txt");
    let more = calls(&[
        tool(
            "Write",
            json!({ "file_path": written, "content": "more\n" }),
        ),
        tool(
            "mcp__skipper__report_progress",
            json!({ "text": "Added more" }),
        ),
    ]);
    let pass_on = [
        tool("mcp__skipper__list_tasks", json!({})),
        tool("mcp__skipper__read_task", json!({ "task": website.0 })),
        tool(
            "mcp__skipper__message_task",
            json!({ "task": website.0, "text": more }),
        ),
    ];
    client.say(&chat, &calls(&pass_on)).await;
    client
        .until(|app| {
            app.open_request().is_some()
                || (app.tasks[&website].progress.as_deref() == Some("Added more")
                    && app.tasks[&website].status == TaskStatus::Paused)
        })
        .await;
    assert_eq!(client.app.open_request(), None);
    assert_eq!(client.app.tasks.len(), 2);
    assert_eq!(client.app.worktrees.len(), 2);
    assert_eq!(std::fs::read_to_string(written).unwrap(), "more\n");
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

fn change(chat: &ChatId, model: Option<&str>, effort: Option<&str>, plan_first: bool) -> Command {
    Command::EditChatSettings(EditChatSettings {
        chat_id: chat.clone(),
        settings: ChatSettings {
            model: model.map(str::to_owned),
            effort: effort.map(str::to_owned),
            plan_first,
            fast: false,
        },
    })
}

#[tokio::test]
#[ignore = "needs Claude Code"]
async fn claude_says_what_it_offers() {
    let (model, _server, mut client, chat) = begin(0).await;
    let query = Query::AgentOptions(AgentOptionsQuery {
        agent_id: AgentId("claude".into()),
        chat_id: Some(chat),
    });
    let QueryOutcome::AgentOptions(options) = client.query(query).await else {
        panic!("expected the options");
    };
    let defaults = options.models.iter().filter(|model| model.is_default);
    assert_eq!(defaults.count(), 1);
    assert!(options.models.iter().any(|m| !m.effort_levels.is_empty()));
    let fast = |id: &str| options.models.iter().any(|m| m.id == id && m.supports_fast);
    assert!(fast("fable") && !fast("haiku"));
    assert!(options.commands.iter().any(|c| c.name == "compact"));
    // Asking uses nothing of the plan.
    assert_eq!(*model.seen.lock().unwrap(), "");
}

#[tokio::test]
#[ignore = "needs Claude Code"]
async fn a_chat_uses_the_chosen_model_and_effort() {
    let (model, mut server, mut client, chat) = begin(0).await;
    let device = server.pair().await;
    let used = || {
        let seen: serde_json::Value = serde_json::from_str(&model.seen.lock().unwrap()).unwrap();
        let text = |value: &serde_json::Value| value.as_str().unwrap_or_default().to_owned();
        (text(&seen["model"]), text(&seen["output_config"]["effort"]))
    };
    client.say(&chat, "hello").await;
    client.until(|app| app.said().len() == 1).await;
    client.until_idle(&chat).await;
    let usual = used();

    // Claude is running already.
    let sonnet = change(&chat, Some("sonnet"), Some("low"), false);
    assert_eq!(client.command(sonnet).await, CommandOutcome::Done);
    client.say(&chat, "again").await;
    client.until(|app| app.said().len() == 2).await;
    client.until_idle(&chat).await;
    let chosen = used();
    assert!(chosen.0.contains("sonnet"), "{chosen:?}");
    assert_eq!(chosen.1, "low");

    // And after a restart it has not forgotten.
    server.kill();
    let app = client.leave();
    server.restart();
    let mut client = server.connect(&device, app).await;
    client.say(&chat, "more").await;
    client.until(|app| app.said().len() == 3).await;
    client.until_idle(&chat).await;
    assert_eq!(used(), chosen);

    let back = change(&chat, None, None, false);
    assert_eq!(client.command(back).await, CommandOutcome::Done);
    client.say(&chat, "last").await;
    client.until(|app| app.said().len() == 4).await;
    client.until_idle(&chat).await;
    assert_eq!(used(), usual);
    assert_eq!(client.app.notices(), 0);
}

#[tokio::test]
#[ignore = "needs Claude Code"]
async fn fast_mode_is_only_on_when_the_chat_says_so() {
    let (model, mut server, mut client, chat) = begin(0).await;
    let device = server.pair().await;
    let choose = |model: &str, fast| {
        Command::EditChatSettings(EditChatSettings {
            chat_id: chat.clone(),
            settings: ChatSettings {
                model: Some(model.into()),
                effort: Some("low".into()),
                plan_first: false,
                fast,
            },
        })
    };
    let used = || {
        let seen: serde_json::Value = serde_json::from_str(&model.seen.lock().unwrap()).unwrap();
        (
            seen["speed"] == "fast",
            seen["output_config"]["effort"] == "low",
        )
    };
    // Not every model has it.
    let steps = [
        ("fable", false, false),
        ("fable", true, true),
        ("haiku", true, false),
        ("fable", true, true),
        ("fable", false, false),
        ("fable", true, true),
    ];
    let mut answers = 0;
    for (model, fast, expected) in steps {
        assert_eq!(
            client.command(choose(model, fast)).await,
            CommandOutcome::Done
        );
        client.say(&chat, "hello").await;
        answers += 1;
        client.until(|app| app.said().len() == answers).await;
        client.until_idle(&chat).await;
        assert_eq!(used(), (expected, true), "{model} {fast}");
    }
    assert_eq!(client.app.notices(), 0);
    // A new process gets it from the start.
    server.kill_agent();
    server.restart();
    let app = client.leave();
    let mut client = server.connect(&device, app).await;
    client.say(&chat, "more").await;
    client.until(|app| app.said().len() == answers + 1).await;
    client.until_idle(&chat).await;
    assert_eq!(used(), (true, true));
}

#[tokio::test]
#[ignore = "needs Claude Code"]
async fn claude_plans_first_and_waits_for_a_yes() {
    let (_model, server, mut client, chat) = begin(0).await;
    let plan_first = change(&chat, None, None, true);
    assert_eq!(client.command(plan_first).await, CommandOutcome::Done);
    let file = PathBuf::from(server.folder()).join("made.txt");
    let work = calls(&[
        tool(
            "Write",
            json!({ "file_path": "PLAN_FILE", "content": "1. Make a file" }),
        ),
        tool("ExitPlanMode", json!({ "plan": "1. Make a file" })),
        tool("ExitPlanMode", json!({ "plan": "1. Make a file" })),
        tool("Write", json!({ "file_path": file, "content": "made\n" })),
    ]);
    client.say(&chat, &work).await;
    client.until(|app| app.open_request().is_some()).await;
    let request = client.app.open_request().unwrap().clone();
    let RequestContent::Plan(plan) = &request.content else {
        panic!("expected a plan, got {request:?}");
    };
    assert_eq!(plan.text, "1. Make a file");
    let answer = |approved, note: Option<&str>| {
        Answer::Plan(PlanAnswer {
            approved,
            note: note.map(str::to_owned),
        })
    };
    let no = answer(false, Some("Shorter, please"));
    assert_eq!(client.answer(no).await, CommandOutcome::Done);
    client
        .until(|app| app.open_request().is_some_and(|open| open.id != request.id))
        .await;
    assert!(client.app.chats[&chat].settings.plan_first);
    assert!(!file.exists());

    assert_eq!(
        client.answer(answer(true, None)).await,
        CommandOutcome::Done
    );
    client.until_idle(&chat).await;
    assert_eq!(client.app.open_request(), None);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "made\n");
    assert!(!client.app.chats[&chat].settings.plan_first);
}

#[tokio::test]
#[ignore = "needs Claude Code"]
async fn claude_sees_attached_files() {
    let (model, _server, mut client, chat) = begin(0).await;
    client.send_files(&chat).await;
    client.until(|app| app.said().len() == 1).await;
    client.until_idle(&chat).await;
    let seen = model.seen.lock().unwrap().clone();
    assert!(seen.contains("\"type\":\"image\""));
    let rest = seen
        .split("notes.txt: ")
        .nth(1)
        .expect("the path of the file");
    let path = rest.split(['"', '\\']).next().unwrap().to_owned();

    // Claude can open it without a question.
    let open = calls(&[tool("Read", json!({ "file_path": path }))]);
    client.say(&chat, &open).await;
    client
        .until(|app| app.said().len() == 2 || app.open_request().is_some())
        .await;
    assert_eq!(client.app.open_request(), None);
    assert!(model.seen.lock().unwrap().contains("remember"));
}

#[tokio::test]
#[ignore = "needs Claude Code"]
async fn a_message_can_be_taken_back_from_claude() {
    let (model, _server, mut client, chat) = begin(20).await;
    client.say(&chat, "count 150").await;
    client.until(|app| words(app) > 5).await;
    let removed = client.say(&chat, "zebra-removed").await;
    let edited = client.say(&chat, "zebra-changed").await;
    let remove = Command::RemoveMessage(RemoveMessage { item_id: removed });
    assert_eq!(client.command(remove).await, CommandOutcome::Done);
    let edit = Command::EditMessage(EditMessage {
        item_id: edited.clone(),
        text: "right".into(),
        attachments: Vec::new(),
    });
    assert_eq!(client.command(edit).await, CommandOutcome::Done);
    assert_eq!(client.app.delivery(&edited), Some(Delivery::Waiting));
    client.until(|app| app.said().len() == 2).await;
    client.until_idle(&chat).await;
    assert_eq!(client.app.said()[1], "Done: right");
    assert_eq!(client.app.delivery(&edited), Some(Delivery::Delivered));
    let seen = model.seen.lock().unwrap().clone();
    assert!(!seen.contains("zebra"));
}

#[tokio::test]
#[ignore = "needs Claude Code"]
async fn claude_remembers_what_the_user_allows() {
    let (model, server, mut client, chat) = begin(0).await;
    // This could be pasted, so the user gets a question.
    let work = |words: &str| {
        let answer = json!({ "action": "merge", "allowed": true, "words": words });
        let work = calls(&[tool("mcp__skipper__set_standing_answer", answer)]);
        format!("{words}\n\n{work}")
    };
    client.say(&chat, &work("Merge this one.")).await;
    client.until(|app| app.said().len() == 1).await;
    client.until_idle(&chat).await;
    assert!(client.app.standing_answers.is_empty());
    assert_eq!(client.app.decisions.len(), 1);

    // Typed by hand, it gets a look from the second Claude. The call cannot be in the message
    // then, so it comes from here.
    let words = "From now on you may merge.";
    client.say(&chat, words).await;
    client.until(|app| app.said().len() == 2).await;
    client.until_idle(&chat).await;
    let call = agent_tools::ToolCall {
        key: tools_key(&server, &chat),
        id: "from-the-test".into(),
        tool: "set_standing_answer".into(),
        arguments: json!({ "action": "merge", "allowed": true, "words": words }),
    };
    let told = call_tool(&server, &call).await;
    assert!(!told.is_error, "{}", told.text);
    client.until(|app| !app.standing_answers.is_empty()).await;
    let [answer] = client.app.standing_answers.as_slice() else {
        panic!("{:?}", client.app.standing_answers);
    };
    assert_eq!(answer.place, AnswerPlace::Chat(chat.clone()));
    client.say(&chat, "hello").await;
    client.until(|app| app.said().len() == 3).await;
    client.until_idle(&chat).await;
    let seen = model.seen.lock().unwrap().clone();
    assert!(seen.contains("without a question: merging pull requests"));
}

#[tokio::test]
#[ignore = "needs Claude Code"]
async fn nothing_changes_while_claude_plans() {
    let (_model, server, mut client, chat) = begin(0).await;
    let plan_first = change(&chat, None, None, true);
    assert_eq!(client.command(plan_first).await, CommandOutcome::Done);
    let folder = PathBuf::from(server.folder());
    std::fs::write(folder.join("there.txt"), "old\n").unwrap();
    let file = folder.join("made.txt");
    let work = calls(&[
        tool("Bash", json!({ "command": "cat there.txt" })),
        tool("Write", json!({ "file_path": file, "content": "made\n" })),
        tool("Bash", json!({ "command": "touch by-command.txt" })),
        tool("Bash", json!({ "command": "echo new > there.txt" })),
        tool("Bash", json!({ "command": "git init -q made" })),
    ]);
    client.say(&chat, &work).await;
    client
        .until(|app| !app.said().is_empty() || app.open_request().is_some())
        .await;
    assert_eq!(client.app.open_request(), None);
    let cat = client
        .app
        .items
        .values()
        .find_map(|item| match &item.content {
            ItemContent::ToolCall(call) if call.title == "cat there.txt" => Some(call.status),
            _ => None,
        });
    assert_eq!(cat, Some(ToolStatus::Succeeded));
    for made in ["made.txt", "by-command.txt", "made"] {
        assert!(!folder.join(made).exists(), "{made}");
    }
    let there = std::fs::read_to_string(folder.join("there.txt")).unwrap();
    assert_eq!(there, "old\n");
}
