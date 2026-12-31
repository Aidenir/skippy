//! Runs the real OpenCode, with a stand-in for the model. These tests need OpenCode and no
//! account: `cargo test -p skipper-server --test opencode -- --ignored`.

mod common;

use std::io::{BufRead, BufReader};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::model::Model;
use common::repository::{git, is_pushed, repository, unpushed};
use common::{App, Client, TestServer, tool_server};
use serde_json::{Value, json};
use skipper_protocol::*;

async fn begin_with(delay_ms: u64, settings: &Value) -> (Model, TestServer, Client, ChatId) {
    let model = Model::start(delay_ms).await;
    let server = TestServer::start_with_opencode(&model.url, settings);
    let device = server.pair().await;
    let mut client = server.connect(&device, App::default()).await;
    let chat = client.create_chat(&server, "opencode").await;
    (model, server, client, chat)
}

async fn begin(delay_ms: u64) -> (Model, TestServer, Client, ChatId) {
    begin_with(delay_ms, &json!({})).await
}

fn tool(name: &str, input: &Value) -> Value {
    json!({ "name": name, "input": input })
}

fn run(command: &str) -> Value {
    tool("shell", &json!({ "command": command }))
}

fn script(code: &str) -> Value {
    tool("execute", &json!({ "code": code }))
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

fn interrupt(chat: &ChatId) -> Command {
    Command::Interrupt(Interrupt {
        chat_id: chat.clone(),
    })
}

#[tokio::test]
#[ignore = "needs OpenCode"]
async fn a_conversation_streams_and_continues() {
    let (_model, _server, mut client, chat) = begin(0).await;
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
    let context = client.app.chats[&chat].context.clone().unwrap();
    assert_eq!(context.used_tokens, 1020);
    assert!(context.size_tokens >= 200_000);
}

#[tokio::test]
#[ignore = "needs OpenCode"]
async fn an_answer_continues_when_the_server_is_killed() {
    let (_model, mut server, mut client, chat) = begin(20).await;
    let device = server.pair().await;
    client.say(&chat, "count 100000").await;
    client.until(|app| words(app) > 10).await;
    server.kill();
    let app = client.leave();
    let seen = words(&app);
    server.restart();
    let mut client = server.connect(&device, app).await;
    client.until(|app| words(app) > seen + 10).await;
    assert_eq!(client.command(interrupt(&chat)).await, CommandOutcome::Done);
    client.until_idle(&chat).await;

    let count = words(&client.app);
    let numbers: String = (1..=count).map(|number| format!("{number} ")).collect();
    assert_eq!(client.app.said(), [numbers]);
    assert_eq!(ends(&client.app), [TurnEndReason::Interrupted]);

    client.say(&chat, "hello").await;
    client.until(|app| app.said().len() == 2).await;
    client.until_idle(&chat).await;
    assert_eq!(client.app.said()[1], "Done: hello");
}

/// Also if the user's own settings allow everything.
#[tokio::test]
#[ignore = "needs OpenCode"]
async fn opencode_only_asks_before_what_the_user_decides() {
    let model = Model::start(0).await;
    let outside = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let allow = json!([{ "action": "*", "resource": "*", "effect": "allow" }]);
    let github = tool_server(outside.path());
    let mut server = TestServer::start_with_opencode(
        &model.url,
        &json!({
            "permissions": allow,
            "agents": { "build": { "permissions": allow } },
            "mcp": { "servers": { "github": {
                "type": "local", "command": ["sh", github],
            }}},
        }),
    );
    let repo = unpushed(&PathBuf::from(server.folder()));
    let device = server.pair().await;
    let mut client = server.connect(&device, App::default()).await;
    let chat = client.create_chat(&server, "opencode").await;

    let file = outside.path().join("outside.txt");
    let write = json!({ "path": file, "content": "one\n" });
    let edit = json!({ "path": file, "oldString": "one", "newString": "two" });
    let push = "cd repo && git push -q origin main";
    let merge = "return await tools.github.merge_pull_request({})";
    let message = calls(&[
        tool("write", &write),
        tool("edit", &edit),
        run("cd repo && git push -q origin HEAD:refs/heads/mine"),
        script("return await tools.github.add_comment({})"),
        script(merge),
        run(push),
    ]);
    client.say(&chat, &message).await;

    let request = asked(&mut client).await;
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "two\n");
    assert!(is_pushed(&repo, "mine"));
    assert_eq!(title(&request), format!("Run a script: {merge}"));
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
    assert!(!is_pushed(&repo, "main"));

    // It is answered by a server that did not see the question.
    server.restart();
    let mut client = server.connect(&device, client.leave()).await;
    assert_eq!(client.answer(pick("allow")).await, CommandOutcome::Done);
    client.until_idle(&chat).await;
    assert!(is_pushed(&repo, "main"));
    assert_eq!(client.app.requests.len(), 2);
    assert_eq!(ends(&client.app), [TurnEndReason::Finished]);

    let tools = tools(&client.app);
    let titles: Vec<&str> = tools.iter().map(|tool| tool.title.as_str()).collect();
    assert_eq!(titles[0], format!("Write {}", file.display()));
    assert_eq!(titles[3], "add_comment (github)");
    assert_eq!(tools[1].kind, ToolKind::Edit);
    let [Block::Diff(diff)] = tools[1].content.as_slice() else {
        panic!("expected a change, got {:?}", tools[1].content);
    };
    assert_eq!(
        (diff.old_text.as_deref(), diff.new_text.as_str()),
        (Some("one\n"), "two\n")
    );
}

/// OpenCode stops altogether after a no, and is not told why.
#[tokio::test]
#[ignore = "needs OpenCode"]
async fn it_goes_on_after_a_no_and_knows_the_reason() {
    let (model, server, mut client, chat) = begin(0).await;
    let repo = unpushed(&PathBuf::from(server.folder()));
    let push = run("cd repo && git push -q origin main");
    client.say(&chat, &calls(&[push])).await;
    asked(&mut client).await;
    let no = Answer::Permission(PermissionAnswer {
        option_id: "deny".into(),
        note: Some("Not on a Friday".into()),
    });
    client.answer(no).await;
    client.until(|app| ends(app).len() == 1).await;
    client.until_idle(&chat).await;

    assert!(!is_pushed(&repo, "main"));
    assert_eq!(ends(&client.app), [TurnEndReason::Finished]);
    assert!(model.seen.lock().unwrap().contains("Not on a Friday"));
    assert_eq!(tools(&client.app)[0].status, ToolStatus::Failed);
    assert_eq!(client.app.said().len(), 1);
}

#[tokio::test]
#[ignore = "needs OpenCode"]
async fn an_interrupt_ends_a_turn_that_waits_for_the_user() {
    let (_model, server, mut client, chat) = begin(0).await;
    let repo = unpushed(&PathBuf::from(server.folder()));
    let push = run("cd repo && git push -q origin main");
    client.say(&chat, &calls(&[push])).await;
    asked(&mut client).await;
    client.command(interrupt(&chat)).await;
    client.until(|app| ends(app).len() == 1).await;
    client.until_idle(&chat).await;
    assert_eq!(ends(&client.app), [TurnEndReason::Interrupted]);
    assert!(!is_pushed(&repo, "main"));

    client.say(&chat, "hello").await;
    client.until(|app| ends(app).len() == 2).await;
    assert_eq!(client.app.said(), ["Done: hello"]);
}

#[tokio::test]
#[ignore = "needs OpenCode"]
async fn it_asks_the_user_questions() {
    let (model, _server, mut client, chat) = begin(0).await;
    let option = |label: &str| json!({ "label": label, "description": "" });
    let options = [option("Red"), option("Blue")];
    let questions = json!({ "questions": [
        { "question": "Which color?", "header": "Color", "options": options },
        { "question": "Where?", "header": "Place", "options": options, "multiple": true },
    ]});
    client
        .say(&chat, &calls(&[tool("question", &questions)]))
        .await;
    let request = asked(&mut client).await;
    let RequestContent::Questions(asked) = &request.content else {
        panic!("expected questions");
    };
    let [color, place] = asked.questions.as_slice() else {
        panic!("expected two questions");
    };
    assert_eq!(color.text, "Which color?");
    assert_eq!(color.options[1].label, "Blue");
    assert!(color.allows_text && !color.allows_several && place.allows_several);
    let answer = |question: &Question, options: &[usize], text: Option<&str>| QuestionAnswer {
        question_id: question.id.clone(),
        option_ids: options
            .iter()
            .map(|option| question.options[*option].id.clone())
            .collect(),
        text: text.map(str::to_owned),
    };
    let answers = vec![answer(color, &[1], None), answer(place, &[0], Some("Roof"))];
    let answers = Answer::Questions(QuestionsAnswer { answers });
    assert_eq!(client.answer(answers).await, CommandOutcome::Done);
    client.until_idle(&chat).await;
    let seen: Value = serde_json::from_str(&model.seen.lock().unwrap()).unwrap();
    // OpenCode can add a note of its own after them, like one about tools that came late.
    let mut messages = seen["messages"].as_array().unwrap().iter().rev();
    let answers = messages.find(|message| message["role"] == "user").unwrap();
    assert_eq!(answers["content"][0]["type"], "tool_result", "{seen:#}");
    let answers = answers.to_string();
    let is_there = |answer: &str| answers.contains(answer);
    assert!(is_there("Blue") && is_there("Red, Roof"), "{answers}");
}

#[tokio::test]
#[ignore = "needs OpenCode"]
async fn a_task_in_a_project_uses_skippers_tools() {
    let (model, server, mut client, _) = begin(0).await;
    let place = PathBuf::from(server.folder());
    let folder = repository(&place, "website").to_string_lossy().into_owned();
    let (_, chat) = client.create_project("opencode", vec![folder]).await;
    let trust = TrustRepository {
        repository_id: client.app.repositories.keys().next().unwrap().clone(),
        trusted: true,
    };
    client.command(Command::TrustRepository(trust)).await;

    let skipper =
        |name: &str, input: Value| script(&format!("return await tools.skipper.{name}({input})"));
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
    assert!(model.system.lock().unwrap().contains("The trip is called"));
}

#[tokio::test]
#[ignore = "needs OpenCode"]
async fn a_subagent_shows_its_work_and_asks() {
    let (_model, server, mut client, chat) = begin(0).await;
    let repo = unpushed(&PathBuf::from(server.folder()));
    let work = calls(&[run("cd repo && git push -q origin main")]);
    let start = json!({
        "agent": "general", "description": "Push it", "prompt": format!("Do this.\n\n{work}"),
    });
    // The main turn ends long before the user answers.
    client.say(&chat, &calls(&[tool("subagent", &start)])).await;
    client
        .until(|app| ends(app).len() == 1 && app.open_request().is_some())
        .await;
    let request = client.app.open_request().unwrap().clone();
    client.answer(pick("allow")).await;
    let id = request.subagent_id.unwrap();
    // It then tells the chat, which goes on by itself.
    client
        .until(|app| ends(app).len() == 2 && app.status(&chat) == ChatStatus::Idle)
        .await;
    assert_eq!(
        client.app.turns_started_by(),
        [TurnStart::Message, TurnStart::Agent]
    );
    assert_eq!(ends(&client.app), [TurnEndReason::Finished; 2]);

    let ItemContent::Subagent(subagent) = &client.app.items[&id].content else {
        unreachable!();
    };
    assert_eq!(subagent.status, WorkStatus::Succeeded);
    assert_eq!(subagent.title, "Push it");
    assert!(is_pushed(&repo, "main"));
    let tool = &client.app.items[&request.tool_call_id.unwrap()];
    assert_eq!(tool.parent_id.as_ref(), Some(&id));
    let said = client.app.items.values().any(|item| {
        item.parent_id.as_ref() == Some(&id)
            && matches!(&item.content, ItemContent::AgentMessage(text) if text.complete)
    });
    assert!(said, "the subagent's own words are missing");
}

#[tokio::test]
#[ignore = "needs OpenCode"]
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

/// Three at once, of which the agent only takes one as the start of a turn.
#[tokio::test]
#[ignore = "needs OpenCode"]
async fn messages_right_after_each_other_all_arrive() {
    let (model, _server, mut client, chat) = begin(5).await;
    let mut sent = Vec::new();
    for text in ["count 40", "second", "third"] {
        sent.push(client.say(&chat, text).await);
    }
    let is_there = |app: &App, id| app.delivery(id) == Some(Delivery::Delivered);
    client
        .until(|app| sent.iter().all(|id| is_there(app, id)))
        .await;
    client.until_idle(&chat).await;
    let seen = model.seen.lock().unwrap().clone();
    for text in ["count 40", "second", "third"] {
        assert_eq!(seen.matches(&format!("\"{text}\"")).count(), 1, "{seen}");
    }
}

#[tokio::test]
#[ignore = "needs OpenCode"]
async fn a_message_right_before_an_interrupt_is_not_lost() {
    let (_model, _server, mut client, chat) = begin(0).await;
    client.say(&chat, &calls(&[run("sleep 5")])).await;
    client.until(|app| !tools(app).is_empty()).await;
    let second = client.say(&chat, "still here").await;
    client.command(interrupt(&chat)).await;
    client
        .until(|app| app.delivery(&second) == Some(Delivery::Delivered))
        .await;
    client.until(|app| ends(app).len() == 2).await;
    client.until_idle(&chat).await;
    assert_eq!(client.app.said(), ["Done: still here"]);
}

#[tokio::test]
#[ignore = "needs OpenCode"]
async fn it_continues_after_its_process_is_killed() {
    let (model, server, mut client, chat) = begin(20).await;
    client.say(&chat, "count 100000").await;
    client.until(|app| words(app) > 10).await;
    server.kill_agent();
    // It would take half an hour to say all of it.
    client
        .until(|app| ends(app).len() == 2 || words(app) > 1000)
        .await;
    assert_eq!(
        ends(&client.app).len(),
        2,
        "{:?} {:?}",
        client.app.turns,
        client.app.said()
    );
    client.until_idle(&chat).await;

    assert_eq!(
        client.app.turns_started_by(),
        [TurnStart::Message, TurnStart::Recovery]
    );
    assert_eq!(
        ends(&client.app),
        [TurnEndReason::AgentLost, TurnEndReason::Finished]
    );
    let said = client.app.said();
    assert!(
        said[1].contains("You were interrupted"),
        "{said:?} {:?} {}",
        client.app.in_order(),
        model.seen.lock().unwrap()
    );
    assert!(model.seen.lock().unwrap().contains("count 100000"));
}

#[tokio::test]
#[ignore = "needs OpenCode"]
async fn a_lost_conversation_does_not_block_the_chat() {
    let (_model, server, mut client, chat) = begin(0).await;
    client.say(&chat, "one").await;
    client.until_idle(&chat).await;
    server.kill_agent();
    std::fs::remove_dir_all(server.opencode_data()).unwrap();

    client.say(&chat, "two").await;
    client.until(|app| app.said().len() == 2).await;
    client.until_idle(&chat).await;
    assert_eq!(client.app.said()[1], "Done: two");
    assert!(told(&client.app, "does not remember it"));
}

#[tokio::test]
#[ignore = "needs OpenCode"]
async fn an_error_of_the_model_ends_the_turn_with_its_reason() {
    let (_model, _server, mut client, chat) = begin(0).await;
    client.say(&chat, "fail").await;
    client.until(|app| ends(app).len() == 1).await;
    let end = client.app.turns.values().next().unwrap().end.clone();
    let end = end.unwrap();
    assert_eq!(end.reason, TurnEndReason::Failed);
    assert!(end.message.unwrap().contains("The model said no"));
}

/// OpenCode says that this one is done before it begins.
#[tokio::test]
#[ignore = "needs OpenCode"]
async fn a_command_works_in_one_turn() {
    let (_model, _server, mut client, chat) = begin(0).await;
    client.say(&chat, "/review").await;
    client.until(|app| ends(app).len() == 1).await;
    client.until_idle(&chat).await;
    assert_eq!(client.app.turns_started_by(), [TurnStart::Message]);
    assert!(client.app.said()[0].contains("You are a code reviewer"));
}

fn change(chat: &ChatId, model: Option<&str>, effort: Option<&str>) -> Command {
    Command::EditChatSettings(EditChatSettings {
        chat_id: chat.clone(),
        settings: ChatSettings {
            model: model.map(str::to_owned),
            effort: effort.map(str::to_owned),
            plan_first: false,
            fast: false,
        },
    })
}

/// The model of the last request, and the effort that was last asked for.
fn used(model: &Model) -> (String, Option<String>) {
    let seen: Value = serde_json::from_str(&model.seen.lock().unwrap()).unwrap();
    let whole = seen["output_config"]["effort"].as_str().map(str::to_owned);
    let messages = seen["messages"].as_array().unwrap().iter().rev();
    let mut efforts = messages.filter_map(|one| one["output_config"]["effort"].as_str());
    let effort = efforts.next().map(str::to_owned).or(whole);
    (seen["model"].as_str().unwrap().to_owned(), effort)
}

#[tokio::test]
#[ignore = "needs OpenCode"]
async fn a_chat_uses_the_chosen_model_and_effort() {
    let (model, mut server, mut client, chat) = begin(0).await;
    let device = server.pair().await;
    let query = Query::AgentOptions(AgentOptionsQuery {
        agent_id: AgentId("opencode".into()),
        chat_id: Some(chat.clone()),
    });
    let other = "anthropic/claude-opus-5-6";
    let mut tries = 0;
    let offered = loop {
        let offered = match client.query(query.clone()).await {
            QueryOutcome::AgentOptions(options) => options,
            other => panic!("expected the options, got {other:?}"),
        };
        let mut models = offered.models.iter();
        let is_whole = models.any(|model| model.id == other && !model.effort_levels.is_empty());
        tries += 1;
        if is_whole || tries == 3 {
            break offered;
        }
        // Without the time to hear everything, Skipper soon asks again.
        tokio::time::sleep(Duration::from_secs(21)).await;
    };
    let find = |id: &str| offered.models.iter().find(|model| model.id == id).unwrap();
    assert!(find("anthropic/claude-haiku-5-5").is_default);
    assert!(find(other).effort_levels.contains(&"high".to_owned()));
    assert!(
        offered
            .commands
            .iter()
            .any(|command| command.name == "review")
    );
    assert_eq!(*model.seen.lock().unwrap(), "");

    let mut count = 0;
    let mut say = async |client: &mut Client| {
        count += 1;
        client.say(&chat, "hello").await;
        client.until(|app| ends(app).len() == count).await;
        client.until_idle(&chat).await;
        used(&model)
    };
    assert_eq!(say(&mut client).await.0, "claude-haiku-5-5");

    // It is running already.
    let choose = change(&chat, Some(other), Some("high"));
    assert_eq!(client.command(choose).await, CommandOutcome::Done);
    let chosen = ("claude-opus-5-6".to_owned(), Some("high".to_owned()));
    assert_eq!(say(&mut client).await, chosen);

    // A new process has not forgotten.
    server.kill_agent();
    assert_eq!(say(&mut client).await, chosen);
    server.restart();
    let mut client = server.connect(&device, client.leave()).await;
    assert_eq!(say(&mut client).await, chosen);

    // Back to the usual ones, in a process that did not begin the conversation.
    let usual = "claude-haiku-5-5";
    client.command(change(&chat, None, None)).await;
    assert_eq!(say(&mut client).await.0, usual);

    // And while none runs.
    client
        .command(change(&chat, Some(other), Some("high")))
        .await;
    assert_eq!(say(&mut client).await, chosen);
    server.kill_agent();
    client.command(change(&chat, None, None)).await;
    assert_eq!(say(&mut client).await.0, usual);
}

/// Takes the place of the internet. It notes what OpenCode looks for there, and gives nothing.
fn internet() -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let notes = seen.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut line = String::new();
            let _ = BufReader::new(stream).read_line(&mut line);
            notes.lock().unwrap().push(line);
        }
    });
    (url, seen)
}

const FREE: &str = "opencode/big-pickle";

#[tokio::test]
#[ignore = "needs OpenCode"]
async fn only_a_user_who_picks_a_free_online_model_gets_one() {
    let model = Model::start(0).await;
    let (url, online) = internet();
    let is_online = || {
        online
            .lock()
            .unwrap()
            .iter()
            .any(|line| line.contains("opencode.ai"))
    };
    let server = TestServer::start_with_opencode_behind(&url, &model.url, &json!({}));
    let device = server.pair().await;
    let mut client = server.connect(&device, App::default()).await;
    let chat = client.create_chat(&server, "opencode").await;
    client.say(&chat, "one").await;
    client.until_idle(&chat).await;
    assert!(!is_online());

    // It runs without them, so it is started again.
    client.command(change(&chat, Some(FREE), None)).await;
    client.say(&chat, "two").await;
    let start = std::time::Instant::now();
    while !is_online() {
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "{:?}",
            client.app.said()
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    client
        .until(|app| told(app, "has to be started again"))
        .await;
    assert!(!model.seen.lock().unwrap().contains("two"));
}

#[tokio::test]
#[ignore = "needs OpenCode"]
async fn without_a_login_nothing_goes_to_a_free_online_model() {
    let (url, online) = internet();
    let nothing = json!({ "model": null, "providers": {} });
    let server = TestServer::start_with_opencode_behind(&url, "http://127.0.0.1:9", &nothing);
    let device = server.pair().await;
    let mut client = server.connect(&device, App::default()).await;
    let chat = client.create_chat(&server, "opencode").await;
    client.say(&chat, "one").await;
    client.until(|app| told(app, "opencode auth login")).await;
    assert_eq!(*online.lock().unwrap(), Vec::<String>::new());
}

#[tokio::test]
#[ignore = "needs OpenCode"]
async fn opencode_sees_attached_files() {
    let (model, _server, mut client, chat) = begin(0).await;
    client.send_files(&chat).await;
    client.until(|app| app.said().len() == 1).await;
    client.until_idle(&chat).await;
    let seen = model.seen.lock().unwrap().clone();
    assert!(seen.contains("\"type\":\"image\""));
    let rest = seen.split("notes.txt: ").nth(1).expect("the file's path");
    let path = rest.split(['"', '\\']).next().unwrap().to_owned();

    // OpenCode can open it without a question.
    let open = calls(&[tool("read", &json!({ "path": path }))]);
    client.say(&chat, &open).await;
    client
        .until(|app| app.said().len() == 2 || app.open_request().is_some())
        .await;
    assert_eq!(client.app.open_request(), None);
    assert!(model.seen.lock().unwrap().contains("remember"));
}

/// The plan is in the agent's own words, because it has no tool for that.
#[tokio::test]
#[ignore = "needs OpenCode"]
async fn it_plans_first_and_waits_for_a_yes() {
    let (model, mut server, mut client, chat) = begin(0).await;
    let device = server.pair().await;
    let plan_first = Command::EditChatSettings(EditChatSettings {
        chat_id: chat.clone(),
        settings: ChatSettings {
            plan_first: true,
            ..ChatSettings::default()
        },
    });
    assert_eq!(client.command(plan_first).await, CommandOutcome::Done);
    let folder = PathBuf::from(server.folder());
    std::fs::write(folder.join("there.txt"), "old\n").unwrap();
    let file = folder.join("made.txt");
    let write = tool("write", &json!({ "path": file, "content": "made\n" }));
    // OpenCode begins anew after each no.
    for (count, change) in [write.clone(), run("touch by-command.txt")]
        .iter()
        .enumerate()
    {
        let work = calls(&[run("cat there.txt"), change.clone()]);
        client.say(&chat, &work).await;
        client.until(|app| ends(app).len() == count + 1).await;
        client.until_idle(&chat).await;
    }
    // Without a plan, the turn just ends.
    assert_eq!(client.app.requests.len(), 0);
    let statuses: Vec<ToolStatus> = tools(&client.app).iter().map(|tool| tool.status).collect();
    use ToolStatus::{Failed, Succeeded};
    assert_eq!(statuses, [Succeeded, Failed, Succeeded, Failed]);
    assert!(!file.exists() && !folder.join("by-command.txt").exists());

    let propose = "Look:\n<proposed_plan>\n1. Make a file\n</proposed_plan>";
    client.say(&chat, propose).await;
    let request = asked(&mut client).await;
    let expected = RequestContent::Plan(ProposedPlan {
        text: "1. Make a file".into(),
    });
    assert_eq!(request.content, expected);
    assert_eq!(client.app.said().last().unwrap().trim(), "Done: Look:");

    let carry_out = ("approved the plan".to_owned(), json!([write]));
    model.plans.lock().unwrap().push(carry_out);
    let answer = |approved, note: Option<&str>| {
        Answer::Plan(PlanAnswer {
            approved,
            note: note.map(str::to_owned),
        })
    };
    let change = format!("Shorter. {propose}");
    client.answer(answer(false, Some(&change))).await;
    client
        .until(|app| app.open_request().is_some_and(|open| open.id != request.id))
        .await;
    assert!(client.app.chats[&chat].settings.plan_first);
    assert_eq!(ends(&client.app).len(), 2);

    // It is approved by a server that did not see the plan.
    server.restart();
    let mut client = server.connect(&device, client.leave()).await;
    client.answer(answer(true, None)).await;
    client.until(|app| ends(app).len() == 3).await;
    client.until_idle(&chat).await;
    assert_eq!(ends(&client.app), [TurnEndReason::Finished; 3]);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "made\n");
    assert!(!client.app.chats[&chat].settings.plan_first);
}

#[tokio::test]
#[ignore = "needs OpenCode"]
async fn an_interrupt_ends_a_turn_that_waits_for_a_yes() {
    let (_model, _server, mut client, chat) = begin(0).await;
    let plan_first = Command::EditChatSettings(EditChatSettings {
        chat_id: chat.clone(),
        settings: ChatSettings {
            plan_first: true,
            ..ChatSettings::default()
        },
    });
    client.command(plan_first).await;
    client
        .say(&chat, "<proposed_plan>\nOne\n</proposed_plan>")
        .await;
    asked(&mut client).await;
    let next = client.say(&chat, "never mind").await;
    client.command(interrupt(&chat)).await;
    client
        .until(|app| app.delivery(&next) == Some(Delivery::Delivered) && ends(app).len() == 2)
        .await;
    client.until_idle(&chat).await;
    assert_eq!(client.app.open_request(), None);
    assert_eq!(
        ends(&client.app),
        [TurnEndReason::Interrupted, TurnEndReason::Finished]
    );
}
