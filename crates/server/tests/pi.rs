//! Runs the real Pi, with a stand-in for the model. These tests need Pi and no
//! account: `cargo test -p skipper-server --test pi -- --ignored`.

mod common;

use std::path::PathBuf;

use common::model::Model;
use common::repository::{git, is_pushed, repository, unpushed};
use common::{App, Client, TestServer, tool_server};
use serde_json::{Value, json};
use skipper_protocol::*;

async fn begin_with(delay_ms: u64, extension: &str) -> (Model, TestServer, Client, ChatId) {
    let model = Model::start(delay_ms).await;
    let server = TestServer::start_with_pi(&model.url, extension);
    let device = server.pair().await;
    let mut client = server.connect(&device, App::default()).await;
    let chat = client.create_chat(&server, "pi").await;
    (model, server, client, chat)
}

async fn begin(delay_ms: u64) -> (Model, TestServer, Client, ChatId) {
    begin_with(delay_ms, "").await
}

fn tool(name: &str, input: &Value) -> Value {
    json!({ "name": name, "input": input })
}

fn run(command: &str) -> Value {
    tool("bash", &json!({ "command": command }))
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
#[ignore = "needs Pi"]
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
#[ignore = "needs Pi"]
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

#[tokio::test]
#[ignore = "needs Pi"]
async fn pi_only_asks_before_what_the_user_decides() {
    let (model, mut server, mut client, chat) = begin(0).await;
    let device = server.pair().await;
    let outside = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let github = tool_server(outside.path());
    let servers = json!({ "mcpServers": { "github": {
        "command": "sh", "args": [github], "exposure": "direct",
    }}});
    std::fs::write(server.pi_data().join("mcp.json"), servers.to_string()).unwrap();
    let repo = unpushed(&PathBuf::from(server.folder()));

    let file = outside.path().join("outside.txt");
    let write = json!({ "path": file, "content": "one\n" });
    let edits = json!([{ "oldText": "one", "newText": "two" }]);
    let push = "cd repo && git push -q origin main";
    let key = format!("file://{}", server.data_dir().join("skipper.db").display());
    let message = calls(&[
        tool("write", &write),
        tool("edit", &json!({ "path": file, "edits": edits })),
        run("cd repo && git push -q origin HEAD:refs/heads/mine"),
        tool("mcp__github__add_comment", &json!({})),
        tool("read", &json!({ "path": key })),
        tool(
            "mcp__github__merge_pull_request",
            &json!({ "pullNumber": 7 }),
        ),
        run(push),
    ]);
    client.say(&chat, &message).await;

    let request = asked(&mut client).await;
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "two\n");
    assert!(is_pushed(&repo, "mine"));
    let merge = "merge_pull_request (github) {\"pullNumber\":7}";
    assert_eq!(title(&request), merge);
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
    let statuses: Vec<ToolStatus> = tools.iter().map(|tool| tool.status).collect();
    use ToolStatus::{Failed, Succeeded};
    let expected = [
        Succeeded, Succeeded, Succeeded, Succeeded, Failed, Failed, Succeeded,
    ];
    assert_eq!(statuses, expected);
    let [Block::Text(why)] = tools[4].content.as_slice() else {
        panic!("expected a reason, got {:?}", tools[4].content);
    };
    assert!(why.text.contains("belong to Skipper"), "{}", why.text);
    let [Block::Diff(diff)] = tools[1].content.as_slice() else {
        panic!("expected a change, got {:?}", tools[1].content);
    };
    assert_eq!(
        (diff.old_text.as_deref(), diff.new_text.as_str()),
        (Some("one"), "two")
    );
    drop(model);
}

#[tokio::test]
#[ignore = "needs Pi"]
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
#[ignore = "needs Pi"]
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

/// Pi has no questions of its own, but its extensions do.
#[tokio::test]
#[ignore = "needs Pi"]
async fn extensions_can_ask_the_user() {
    let extension = r#"export default function (pi) {
        pi.registerCommand("ask", { description: "Asks", handler: async (_, ctx) => {
            const color = await ctx.ui.select("Which color?", ["Red", "Blue"]);
            const sure = await ctx.ui.confirm("Sure?", "It stays");
            const place = await ctx.ui.input("Where?");
            pi.sendUserMessage(`${color} ${sure} ${place}`);
        }});
    }"#;
    let (_model, _server, mut client, chat) = begin_with(0, extension).await;
    client.say(&chat, "/ask").await;
    for (text, choice, own) in [
        ("Which color?", Some(1), None),
        ("Sure?\n\nIt stays", Some(0), None),
        ("Where?", None, Some("Roof")),
    ] {
        client
            .until(|app| {
                app.open_request().is_some_and(|open| {
                    matches!(&open.content, RequestContent::Questions(asked)
                        if asked.questions[0].text == text)
                })
            })
            .await;
        let request = client.app.open_request().unwrap().clone();
        let RequestContent::Questions(asked) = &request.content else {
            unreachable!();
        };
        let question = &asked.questions[0];
        let option = choice.map(|choice: usize| question.options[choice].id.clone());
        let answers = vec![QuestionAnswer {
            question_id: question.id.clone(),
            option_ids: option.into_iter().collect(),
            text: own.map(str::to_owned),
        }];
        let answer = Answer::Questions(QuestionsAnswer { answers });
        assert_eq!(client.answer(answer).await, CommandOutcome::Done);
    }
    client.until(|app| app.said().len() == 1).await;
    client.until_idle(&chat).await;
    assert_eq!(client.app.said(), ["Done: Blue true Roof"]);
}

#[tokio::test]
#[ignore = "needs Pi"]
async fn a_task_in_a_project_uses_skippers_tools() {
    let (model, server, mut client, _) = begin(0).await;
    let place = PathBuf::from(server.folder());
    let folder = repository(&place, "website").to_string_lossy().into_owned();
    let (_, chat) = client.create_project("pi", vec![folder]).await;
    let trust = TrustRepository {
        repository_id: client.app.repositories.keys().next().unwrap().clone(),
        trusted: true,
    };
    client.command(Command::TrustRepository(trust)).await;

    let skipper = |name: &str, input: Value| tool(&format!("mcp__skipper__{name}"), &input);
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
#[ignore = "needs Pi"]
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

/// Three at once, while Pi does not work yet.
#[tokio::test]
#[ignore = "needs Pi"]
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
#[ignore = "needs Pi"]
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
#[ignore = "needs Pi"]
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
    assert!(client.app.said()[1].contains("You were interrupted"));
    assert!(model.seen.lock().unwrap().contains("count 100000"));
}

#[tokio::test]
#[ignore = "needs Pi"]
async fn a_lost_conversation_does_not_block_the_chat() {
    let (_model, server, mut client, chat) = begin(0).await;
    client.say(&chat, "one").await;
    client.until_idle(&chat).await;
    server.kill_agent();
    std::fs::remove_dir_all(server.pi_data().join("sessions")).unwrap();

    client.say(&chat, "two").await;
    client.until(|app| app.said().len() == 2).await;
    client.until_idle(&chat).await;
    assert_eq!(client.app.said()[1], "Done: two");
    assert!(told(&client.app, "does not remember it"));
}

#[tokio::test]
#[ignore = "needs Pi"]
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
#[ignore = "needs Pi"]
async fn a_command_without_a_model_ends_its_turn() {
    let extension = r#"export default function (pi) {
        pi.registerCommand("hey", { description: "", handler: async (_, ctx) => {
            ctx.ui.notify("Hey yourself");
        }});
    }"#;
    let (_model, _server, mut client, chat) = begin_with(0, extension).await;
    let sent = client.say(&chat, "/hey").await;
    client.until(|app| ends(app).len() == 1).await;
    client.until_idle(&chat).await;
    assert_eq!(client.app.delivery(&sent), Some(Delivery::Delivered));
    assert!(told(&client.app, "Hey yourself"));
}

#[tokio::test]
#[ignore = "needs Pi"]
async fn without_a_login_it_says_how_to_sign_in() {
    let (_model, server, mut client, chat) = begin(0).await;
    std::fs::remove_file(server.pi_data().join("models.json")).unwrap();
    client.say(&chat, "hello").await;
    client.until(|app| ends(app).len() == 1).await;
    let end = client.app.turns.values().next().unwrap().end.clone();
    let end = end.unwrap();
    assert_eq!(end.reason, TurnEndReason::Failed);
    assert!(end.message.unwrap().contains("type `/login`"));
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

const COMMAND: &str = r#"export default function (pi) {
    pi.registerCommand("review-it", { description: "Reviews", handler: async () => {} });
}"#;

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
#[ignore = "needs Pi"]
async fn a_chat_uses_the_chosen_model_and_effort() {
    let (model, mut server, mut client, chat) = begin_with(0, COMMAND).await;
    let device = server.pair().await;
    let query = Query::AgentOptions(AgentOptionsQuery {
        agent_id: AgentId("pi".into()),
        chat_id: Some(chat.clone()),
    });
    let offered = match client.query(query).await {
        QueryOutcome::AgentOptions(options) => options,
        other => panic!("expected the options, got {other:?}"),
    };
    let find = |id: &str| offered.models.iter().find(|model| model.id == id).unwrap();
    let other = "anthropic/claude-opus-5-6";
    assert!(find("anthropic/claude-haiku-5-5").is_default);
    assert!(find(other).effort_levels.contains(&"high".to_owned()));
    assert!(
        offered
            .commands
            .iter()
            .any(|command| command.name == "review-it")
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

#[tokio::test]
#[ignore = "needs Pi"]
async fn pi_sees_attached_files() {
    let (model, _server, mut client, chat) = begin(0).await;
    client.send_files(&chat).await;
    client.until(|app| app.said().len() == 1).await;
    client.until_idle(&chat).await;
    let seen = model.seen.lock().unwrap().clone();
    assert!(seen.contains("\"type\":\"image\""));
    let rest = seen.split("notes.txt: ").nth(1).expect("the file's path");
    let path = rest.split(['"', '\\']).next().unwrap().to_owned();

    // Pi can open it without a question.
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
#[ignore = "needs Pi"]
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
    let work = calls(&[
        run("cat there.txt"),
        write.clone(),
        run("touch by-command.txt"),
    ]);
    client.say(&chat, &work).await;
    client.until(|app| ends(app).len() == 1).await;
    client.until_idle(&chat).await;
    // Without a plan, the turn just ends.
    assert_eq!(client.app.requests.len(), 0);
    let statuses: Vec<ToolStatus> = tools(&client.app).iter().map(|tool| tool.status).collect();
    use ToolStatus::{Failed, Succeeded};
    assert_eq!(statuses, [Succeeded, Failed, Failed]);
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
    assert_eq!(ends(&client.app).len(), 1);

    // It is approved by a server that did not see the plan.
    server.restart();
    let mut client = server.connect(&device, client.leave()).await;
    client.answer(answer(true, None)).await;
    client.until(|app| ends(app).len() == 2).await;
    client.until_idle(&chat).await;
    assert_eq!(ends(&client.app), [TurnEndReason::Finished; 2]);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "made\n");
    assert!(!client.app.chats[&chat].settings.plan_first);
}

#[tokio::test]
#[ignore = "needs Pi"]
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
