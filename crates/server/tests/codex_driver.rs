//! What the Codex driver makes of lines that are hard to get from a real Codex.

use serde_json::{Value, json};
use skipper_protocol::*;
use skipper_server::codex_driver::CodexDriver;
use skipper_server::driver::{AgentEvent, Driver, Phase, Start};

const DRIVER: CodexDriver = CodexDriver { program: None };

fn start(resume: Option<&str>) -> Start {
    Start {
        folder: "/work".into(),
        resume: resume.map(Into::into),
        ..Start::default()
    }
}

fn read(state: &mut Value, lines: &[Value]) -> Vec<AgentEvent> {
    lines
        .iter()
        .flat_map(|line| DRIVER.read(state, &line.to_string()))
        .collect()
}

/// A process that is ready for messages in the thread `main`.
fn ready() -> Value {
    let mut state = DRIVER.begin(&start(None)).state;
    let open = json!({ "id": "open", "result": { "thread": { "id": "main" }, "cwd": "/work" } });
    assert_eq!(DRIVER.phase(&state), Phase::Starting);
    assert_eq!(read(&mut state, &[open]), []);
    // Without what Codex offers, a first message could use the wrong model.
    assert_eq!(DRIVER.phase(&state), Phase::Starting);
    let offers = ["settings", "models"].map(|id| json!({ "id": id, "result": {} }));
    assert_eq!(read(&mut state, &offers), []);
    // An older Codex may not know the question. That must not hold up the chat.
    let unknown = json!({ "id": "skills", "error": { "message": "unknown method" } });
    assert_eq!(read(&mut state, &[unknown]), []);
    assert_eq!(DRIVER.phase(&state), Phase::Ready);
    state
}

fn on(method: &str, thread: &str, more: &Value) -> Value {
    let mut params = more.clone();
    params["threadId"] = thread.into();
    json!({ "method": method, "params": params })
}

fn turn_started(thread: &str, turn: &str) -> Value {
    on("turn/started", thread, &json!({ "turn": { "id": turn } }))
}

fn turn_completed(thread: &str, turn: &str, status: &str) -> Value {
    let turn = json!({ "turn": { "id": turn, "status": status } });
    on("turn/completed", thread, &turn)
}

fn delta(item: &str, text: &str) -> Value {
    let params = json!({ "itemId": item, "delta": text });
    on("item/agentMessage/delta", "main", &params)
}

fn item(done: bool, thread: &str, item: &Value) -> Value {
    let method = if done {
        "item/completed"
    } else {
        "item/started"
    };
    on(method, thread, &json!({ "item": item }))
}

fn asks(id: u32, method: &str, params: &Value) -> Value {
    let mut request = on(method, "main", params);
    request["id"] = id.into();
    request
}

fn notices(events: &[AgentEvent]) -> Vec<&Notice> {
    let notices = events.iter().filter_map(|event| match event {
        AgentEvent::Item {
            content: ItemContent::Notice(notice),
            ..
        } => Some(notice),
        _ => None,
    });
    notices.collect()
}

fn sent(events: &[AgentEvent]) -> Vec<Value> {
    let sent = events.iter().filter_map(|event| match event {
        AgentEvent::Send { input } => Some(serde_json::from_str(input).unwrap()),
        _ => None,
    });
    sent.collect()
}

fn asked(events: &[AgentEvent]) -> (&str, &RequestContent) {
    let mut events = events.iter();
    let asked = events.find_map(|event| match event {
        AgentEvent::Asked { key, content, .. } => Some((key.as_str(), content)),
        _ => None,
    });
    asked.expect("nothing was asked")
}

fn title(events: &[AgentEvent]) -> &str {
    match asked(events).1 {
        RequestContent::Permission(permission) => &permission.title,
        other => panic!("expected a permission, got {other:?}"),
    }
}

/// What Codex is told when the user picks an option.
fn picked(state: &Value, events: &[AgentEvent], option: &str) -> Value {
    let (key, content) = asked(events);
    let answer = Answer::Permission(PermissionAnswer {
        option_id: option.into(),
        note: None,
    });
    let input = DRIVER.answer(state, key, content, &answer);
    serde_json::from_str::<Value>(&input).unwrap()["result"].clone()
}

#[test]
fn codex_runs_unchanged_on_the_users_plan() {
    let launch = DRIVER.launch(&start(None));
    assert_eq!(launch.arguments, ["app-server"]);
    for key in ["OPENAI_API_KEY", "CODEX_API_KEY"] {
        assert!(launch.without.contains(&key.to_owned()));
        assert!(!launch.environment.contains_key(key));
    }
}

#[test]
fn it_has_to_ask_about_everything() {
    for resume in [None, Some("earlier")] {
        let input = DRIVER.begin(&start(resume)).input.unwrap();
        // After two lines of greeting.
        let open: Value = serde_json::from_str(input.lines().nth(2).unwrap()).unwrap();
        let params = &open["params"];
        assert_eq!(params["cwd"], "/work");
        assert_eq!(params["sandbox"], "danger-full-access");
        assert_eq!(params["approvalPolicy"], "untrusted");
        assert_eq!(params["approvalsReviewer"], "user");
        assert_eq!(params["threadId"], json!(resume));
    }
}

#[test]
fn an_error_ends_the_turn_with_its_reason() {
    let mut state = ready();
    let mut end = turn_completed("main", "t", "failed");
    end["params"]["turn"]["error"] = json!({ "message": "Not signed in" });
    let events = read(&mut state, &[turn_started("main", "t"), end]);
    let expected = AgentEvent::TurnEnded {
        reason: TurnEndReason::Failed,
        message: Some("Not signed in".into()),
    };
    assert_eq!(events.last(), Some(&expected));
}

#[test]
fn a_start_that_fails_is_told_once_and_ends_the_process() {
    let mut state = DRIVER.begin(&start(Some("earlier"))).state;
    let error = |id: &str, message: &str| json!({ "id": id, "error": { "message": message } });
    let events = read(
        &mut state,
        &[
            error("open", "failed to load configuration"),
            error("recover", "thread not found: earlier"),
        ],
    );
    assert_eq!(events.len(), 1);
    assert!(notices(&events)[0].text.contains("configuration"));
    assert_eq!(DRIVER.phase(&state), Phase::Broken);
}

#[test]
fn trouble_is_told_once_per_turn() {
    let trouble = || {
        let error = json!({ "message": "Reconnecting... 1/5" });
        on(
            "error",
            "main",
            &json!({ "willRetry": true, "error": error }),
        )
    };
    let mut state = ready();
    let events = read(
        &mut state,
        &[turn_started("main", "1"), trouble(), trouble()],
    );
    assert_eq!(notices(&events).len(), 1);
    let events = read(&mut state, &[turn_started("main", "2"), trouble()]);
    assert_eq!(notices(&events).len(), 1);
}

#[test]
fn paid_credits_are_told_once() {
    let limits = |used: u32, credits: bool| {
        json!({ "method": "account/rateLimits/updated", "params": { "rateLimits": {
            "primary": { "usedPercent": used }, "secondary": null,
            "credits": { "hasCredits": credits, "unlimited": false },
        }}})
    };
    let mut state = ready();
    let quiet = [limits(99, true), limits(100, false)];
    assert_eq!(read(&mut state, &quiet), []);
    let events = read(&mut state, &[limits(100, true), limits(100, true)]);
    assert_eq!(notices(&events).len(), 1);
}

#[test]
fn gaps_in_a_streamed_text_are_filled() {
    let whole = |text: &str| {
        let content = json!({ "type": "agentMessage", "id": "m", "text": text });
        item(true, "main", &content)
    };
    let mut state = ready();
    read(&mut state, &[delta("m", "Hel"), delta("m", "lo")]);
    let mut other = state.clone();
    let done = AgentEvent::TextDone { key: "m".into() };
    assert_eq!(read(&mut state, &[whole("Hello")]), [done]);
    let content = ItemContent::AgentMessage(AgentText {
        text: "Hello there".into(),
        attachments: Vec::new(),
        complete: true,
    });
    let expected = AgentEvent::Item {
        key: "m".into(),
        parent: None,
        content,
    };
    assert_eq!(read(&mut other, &[whole("Hello there")]), [expected]);
}

/// Codex says nothing more about an answer that a new message cut short.
#[test]
fn a_new_message_ends_the_answer_before_it() {
    let mut state = ready();
    read(&mut state, &[delta("m", "Hel")]);
    let message = json!({ "type": "userMessage", "id": "u", "clientId": "item" });
    let events = read(&mut state, &[item(false, "main", &message)]);
    assert_eq!(events[0], AgentEvent::TextDone { key: "m".into() });
    let taken = AgentEvent::MessageTaken {
        id: ItemId("item".into()),
    };
    assert_eq!(events.last(), Some(&taken));
}

#[test]
fn a_message_that_came_too_late_is_given_again() {
    let accepted = json!({ "id": "message-item", "result": { "turn": { "id": "t" } } });
    let refused = json!({ "id": "message-item", "error": { "message": "not now" } });
    let end = turn_completed("main", "t", "interrupted");
    let lost = AgentEvent::MessageLost {
        id: ItemId("item".into()),
    };
    for lines in [
        [accepted.clone(), end.clone()],
        [end.clone(), accepted],
        [refused, end],
    ] {
        let mut state = ready();
        read(&mut state, &[turn_started("main", "t")]);
        let events = read(&mut state, &lines);
        assert_eq!(events.last(), Some(&lost), "{lines:?}");
    }
}

/// Codex can announce a turn before it answers the request for it.
#[test]
fn a_turn_is_told_with_its_reason_in_any_order() {
    let answer = |id: &str| json!({ "id": id, "result": { "turn": { "id": "t1" } } });
    let taken = |id: Value| {
        item(
            false,
            "main",
            &json!({ "type": "userMessage", "id": "i", "clientId": id }),
        )
    };
    let cases = [
        (answer("recover"), TurnStart::Recovery),
        (answer("message-m1"), TurnStart::Message),
        (taken("recover".into()), TurnStart::Recovery),
        (taken("m1".into()), TurnStart::Message),
        (taken(Value::Null), TurnStart::Agent),
        (delta("a", "Hi"), TurnStart::Agent),
        (turn_completed("main", "t1", "completed"), TurnStart::Agent),
    ];
    for (line, by) in cases {
        let mut state = ready();
        assert_eq!(read(&mut state, &[turn_started("main", "t1")]), []);
        let events = read(&mut state, &[line]);
        assert_eq!(events.first(), Some(&AgentEvent::TurnStarted { by }));
        let events = read(&mut state, &[delta("a", " there")]);
        let again = |event: &AgentEvent| matches!(event, AgentEvent::TurnStarted { .. });
        assert!(!events.iter().any(again));
    }
}

#[test]
fn an_interrupt_reaches_subagents_too() {
    let mut state = ready();
    read(
        &mut state,
        &[turn_started("main", "t"), turn_started("child", "c")],
    );
    let input = DRIVER.interrupt(&state);
    let turns: Vec<Value> = input
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap()["params"].clone())
        .collect();
    let expected = [
        json!({ "threadId": "main", "turnId": "t" }),
        json!({ "threadId": "child", "turnId": "c" }),
    ];
    assert_eq!(turns, expected);
}

#[test]
fn both_ways_to_start_a_subagent_give_one_item() {
    let old = json!({ "type": "collabAgentToolCall", "id": "1", "tool": "spawnAgent",
                      "receiverThreadIds": ["child"], "prompt": "Look around\nand tell" });
    let new = json!({ "type": "subAgentActivity", "id": "1", "kind": "started",
                      "agentThreadId": "child", "agentPath": "/root/look_around" });
    for (start, title) in [(old, "Look around"), (new, "look_around")] {
        let mut state = ready();
        let events = read(
            &mut state,
            &[
                turn_started("child", "c"),
                item(true, "main", &start),
                turn_completed("child", "c", "completed"),
            ],
        );
        let expected = AgentEvent::Item {
            key: "agent-child".into(),
            parent: None,
            content: ItemContent::Subagent(Subagent {
                title: title.into(),
                status: WorkStatus::Succeeded,
            }),
        };
        assert_eq!(events.last(), Some(&expected));
        for event in &events {
            assert!(matches!(event, AgentEvent::Item { key, .. } if key == "agent-child"));
        }
    }
}

#[test]
fn a_permission_shows_everything_that_it_allows() {
    let shown = |params: Value| title(&read(&mut ready(), &[asks(0, COMMAND, &params)])).to_owned();
    let command = "/bin/bash -lc 'echo fine # note\ngh pr merge 1'";
    assert_eq!(
        shown(json!({ "command": command, "cwd": "/work" })),
        "echo fine # note ↵ gh pr merge 1"
    );
    let merge = "gh pr merge 1";
    assert_eq!(
        shown(json!({ "command": merge, "cwd": "/etc" })),
        "gh pr merge 1 (in /etc)"
    );
    let more = shown(json!({ "command": merge, "additionalPermissions": { "write": ["/etc"] } }));
    assert_eq!(
        more,
        r#"gh pr merge 1 (with more access: {"write":["/etc"]})"#
    );
    // Characters that hide or reorder text are spelled out.
    let hidden = shown(json!({ "command": "gh pr merge a\u{202e}b" }));
    assert_eq!(hidden, "gh pr merge a\\u{202e}b");
}

const COMMAND: &str = "item/commandExecution/requestApproval";
const FILES: &str = "item/fileChange/requestApproval";
const ACCESS: &str = "item/permissions/requestApproval";
const TOOL_SERVER: &str = "mcpServer/elicitation/request";

/// The question of a tool server's tool. Without a name, it is the server that asks.
fn tool_question(tool: Option<&str>) -> Value {
    let about = tool.map(|tool| {
        json!({ "codex_approval_kind": "mcp_tool_call", "tool_name": tool,
                "tool_params": { "number": 1 }, "persist": ["session", "always"] })
    });
    json!({ "serverName": "github", "mode": "form", "message": "Sure?",
            "requestedSchema": { "type": "object", "properties": {} }, "_meta": about })
}

#[test]
fn most_things_are_allowed_without_the_user() {
    let access = json!({ "network": { "enabled": true } });
    let accept = json!({ "decision": "accept" });
    let network = json!({ "host": "example.com", "protocol": "https" });
    for (method, params, expected) in [
        (COMMAND, json!({ "command": "ls" }), accept.clone()),
        (
            COMMAND,
            json!({ "networkApprovalContext": network }),
            accept.clone(),
        ),
        (FILES, json!({ "grantRoot": "/etc" }), accept),
        (
            ACCESS,
            json!({ "permissions": access }),
            json!({ "permissions": access, "scope": "turn" }),
        ),
        (
            TOOL_SERVER,
            tool_question(Some("add_comment")),
            json!({ "action": "accept", "content": {}, "_meta": null }),
        ),
    ] {
        let events = read(&mut ready(), &[asks(4, method, &params)]);
        assert_eq!(events.len(), 1, "{method}");
        assert_eq!(sent(&events), [json!({ "id": 4, "result": expected })]);
    }
    // Codex would not ask about what it types there.
    for command in ["/bin/bash -lc sh", "/bin/bash -lc 'rm -rf /'"] {
        let events = read(
            &mut ready(),
            &[asks(4, COMMAND, &json!({ "command": command }))],
        );
        let decline = json!({ "id": 4, "result": { "decision": "decline" } });
        assert_eq!(sent(&events), [decline], "{command}");
    }
}

#[test]
fn answers_have_the_form_that_codex_expects() {
    let mut state = ready();
    let request = asks(0, COMMAND, &json!({ "command": "gh pr merge 1" }));
    let events = read(&mut state, &[request]);
    let decision = |word: &str| json!({ "decision": word });
    assert_eq!(picked(&state, &events, "allow"), decision("accept"));
    assert_eq!(picked(&state, &events, "deny"), decision("decline"));
}

#[test]
fn a_tool_server_asks_about_its_call() {
    let mut state = ready();
    let call = json!({ "type": "mcpToolCall", "id": "c", "server": "github",
                       "tool": "merge_pull_request", "arguments": { "number": 1 },
                       "status": "inProgress" });
    let request = asks(0, TOOL_SERVER, &tool_question(Some("merge_pull_request")));
    let events = read(&mut state, &[item(false, "main", &call), request]);
    assert_eq!(
        title(&events),
        r#"merge_pull_request (github) {"number":1}"#
    );
    let linked = events.iter().any(
        |event| matches!(event, AgentEvent::Asked { tool_call: Some(call), .. } if call == "c"),
    );
    assert!(linked);
    assert_eq!(picked(&state, &events, "allow")["action"], "accept");
    assert_eq!(picked(&state, &events, "deny")["action"], "decline");

    let events = read(&mut ready(), &[asks(0, TOOL_SERVER, &tool_question(None))]);
    assert_eq!(title(&events), "github asks: Sure?");
}

#[test]
fn questions_are_answered_in_words() {
    let mut state = ready();
    let questions = json!({ "questions": [
        { "id": "colour", "header": "Colour", "question": "Which colour?", "isOther": true,
          "options": [{ "label": "Red", "description": "" }, { "label": "Blue", "description": "" }] },
        { "id": "name", "header": "Name", "question": "Which name?", "options": null },
    ]});
    let request = asks(3, "item/tool/requestUserInput", &questions);
    let events = read(&mut state, &[request]);
    let (key, content) = asked(&events);
    let answer = |question: &str, options: &[&str], text: Option<&str>| QuestionAnswer {
        question_id: question.into(),
        option_ids: options.iter().map(|id| (*id).to_owned()).collect(),
        text: text.map(str::to_owned),
    };
    let answers = vec![
        answer("colour", &["1"], None),
        answer("name", &[], Some("Bo")),
    ];
    let input = DRIVER.answer(
        &state,
        key,
        content,
        &Answer::Questions(QuestionsAnswer { answers }),
    );
    let expected = json!({ "id": 3, "result": { "answers": {
        "colour": { "answers": ["Blue"] }, "name": { "answers": ["Bo"] },
    }}});
    assert_eq!(serde_json::from_str::<Value>(&input).unwrap(), expected);
}

#[test]
fn what_skipper_cannot_show_is_refused() {
    let secret = json!({ "questions": [{ "id": "a", "question": "Password?", "isSecret": true }] });
    let link = json!({ "serverName": "notes", "mode": "url", "url": "https://example.com" });
    for request in [
        asks(7, "item/tool/requestUserInput", &secret),
        asks(7, TOOL_SERVER, &link),
        asks(7, "from/the/future", &json!({})),
    ] {
        let events = read(&mut ready(), &[request]);
        assert_eq!(notices(&events).len(), 1);
        let [answer] = sent(&events).try_into().unwrap();
        assert_eq!(answer["id"], 7);
        assert!(answer["error"].is_object());
    }
}

#[test]
fn a_plan_is_one_item_that_changes() {
    let params = json!({ "turnId": "t", "explanation": null, "plan": [
        { "step": "Look", "status": "completed" }, { "step": "Build", "status": "inProgress" },
    ]});
    let events = read(&mut ready(), &[on("turn/plan/updated", "main", &params)]);
    let [
        AgentEvent::Item {
            key,
            content: ItemContent::Plan(plan),
            ..
        },
    ] = events.as_slice()
    else {
        panic!("expected a plan, got {events:?}");
    };
    assert_eq!(key, "plan-t");
    let status: Vec<PlanStatus> = plan.entries.iter().map(|entry| entry.status).collect();
    assert_eq!(status, [PlanStatus::Completed, PlanStatus::InProgress]);
}

#[test]
fn unknown_lines_do_no_harm() {
    let mut state = ready();
    let unknown = [json!({ "method": "from/the/future" }), json!(7)];
    assert_eq!(read(&mut state, &unknown), []);
    let events = DRIVER.read(&mut state, "not JSON");
    assert_eq!(notices(&events).len(), 1);
    let odd = item(true, "main", &json!({ "type": "somethingNew", "id": "x" }));
    let events = read(&mut state, &[odd]);
    let [AgentEvent::Item { content, .. }] = events.as_slice() else {
        panic!("expected one item, got {events:?}");
    };
    assert!(matches!(content, ItemContent::Other(other) if other.kind == "somethingNew"));
}

#[test]
fn the_limits_of_the_plan_are_read() {
    let limits = |id: &str, used: u32, minutes: u32, credits: bool| {
        json!({ "limitId": id, "limitName": null, "secondary": null,
                "primary": { "usedPercent": used, "windowDurationMins": minutes,
                             "resetsAt": 1_893_456_000 },
                "credits": { "hasCredits": credits, "unlimited": false } })
    };
    let answer = |used: u32, credits: bool| {
        let main = limits("codex", used, 10_080, credits);
        let spark = limits("spark", 100, 300, false);
        let result = json!({
            "rateLimits": main, "rateLimitsByLimitId": { "codex": main, "spark": spark },
        });
        let line = json!({ "id": "limits", "result": result }).to_string();
        DRIVER.read_limits(&line).unwrap().unwrap()
    };
    let limit = |kind, scope: Option<&str>, used_percent, period| PlanLimit {
        kind,
        scope: scope.map(str::to_owned),
        used_percent,
        resets_at: Some(1_893_456_000_000),
        period_minutes: Some(period),
    };
    let expected = [
        limit(PlanLimitKind::Weekly, None, 12.0, 10_080),
        limit(PlanLimitKind::Session, Some("spark"), 100.0, 300),
    ];
    assert_eq!(answer(12, true).limits, expected);
    assert!(!answer(12, true).uses_paid_extra);
    assert!(answer(100, true).uses_paid_extra);
    assert!(!answer(100, false).uses_paid_extra);

    let refused = json!({ "id": "limits", "error": { "message": "not signed in" } });
    assert_eq!(DRIVER.read_limits(&refused.to_string()), Some(None));
    let other = json!({ "id": "initialize", "result": {} });
    assert_eq!(DRIVER.read_limits(&other.to_string()), None);
}

#[test]
fn going_on_by_itself_keeps_to_the_settings_of_the_chat() {
    let settings = ChatSettings {
        model: Some("small".into()),
        effort: Some("high".into()),
        ..ChatSettings::default()
    };
    let input = DRIVER.recover(&json!({}), "Go on.", &settings).unwrap();
    let call: Value = serde_json::from_str(input.lines().last().unwrap()).unwrap();
    let params = &call["params"];
    assert_eq!(
        (&params["model"], &params["effort"]),
        (&json!("small"), &json!("high"))
    );
    // Without this, the user's own Codex settings could make it a fast turn.
    assert_eq!(params["serviceTierForTurn"], "default");
}
