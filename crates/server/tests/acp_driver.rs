//! What the driver for the Agent Client Protocol makes of lines that are hard to get from a
//! real agent.

use serde_json::{Value, json};
use skipper_protocol::*;
use skipper_server::acp_driver::AcpDriver;
use skipper_server::driver::{AgentEvent, Driver, Message, Phase, ProjectStart, Start, ToolServer};
use skipper_server::opencode::OpenCode;

const DRIVER: AcpDriver<OpenCode> = AcpDriver(OpenCode { program: None });

fn read(state: &mut Value, lines: &[Value]) -> Vec<AgentEvent> {
    lines
        .iter()
        .flat_map(|line| DRIVER.read(state, &line.to_string()))
        .collect()
}

fn greeting(version: &str, steers: bool) -> Value {
    json!({ "id": "initialize", "result": {
        "protocolVersion": 1,
        "agentInfo": { "name": "OpenCode", "version": version },
        "_meta": { "steering": { "supported": steers } },
    }})
}

/// A process that is ready for messages in the conversation `main`.
fn ready(steers: bool) -> Value {
    let start = Start {
        folder: "/work".into(),
        ..Start::default()
    };
    let mut state = DRIVER.begin(&start).state;
    let open = json!({ "id": "open", "result": { "sessionId": "main" } });
    assert_eq!(read(&mut state, &[greeting("2.7.0", steers)]), []);
    assert_eq!(DRIVER.phase(&state), Phase::Starting);
    assert_eq!(read(&mut state, &[open]), []);
    assert_eq!(DRIVER.phase(&state), Phase::Ready);
    state
}

fn mark(id: &str) -> Value {
    json!({ "id": id, "error": { "code": -32601, "message": "Method not found" } })
}

fn working(steers: bool) -> Value {
    let mut state = ready(steers);
    let events = read(&mut state, &[mark("began:prompt-one")]);
    let taken = AgentEvent::MessageTaken {
        id: ItemId("one".into()),
    };
    assert!(events.contains(&taken));
    state
}

fn update(update: &Value) -> Value {
    let params = json!({ "sessionId": "main", "update": update });
    json!({ "method": "session/update", "params": params })
}

fn says(message: &str, text: &str) -> Value {
    update(&json!({
        "sessionUpdate": "agent_message_chunk", "messageId": message,
        "content": { "type": "text", "text": text },
    }))
}

fn asks(id: u32, name: &str, input: &Value) -> Value {
    json!({ "id": id, "method": "session/request_permission", "params": {
        "sessionId": "main",
        "toolCall": { "toolCallId": "call", "name": name, "status": "pending", "rawInput": input },
        "options": [
            { "optionId": "always", "kind": "allow_always", "name": "" },
            { "optionId": "once", "kind": "allow_once", "name": "" },
            { "optionId": "no", "kind": "reject_once", "name": "" },
        ],
    }})
}

fn ended(id: &str, reason: &str) -> Value {
    json!({ "id": id, "result": { "stopReason": reason } })
}

/// Everything that is sent back, line by line.
fn sent(events: &[AgentEvent]) -> Vec<Value> {
    let inputs = events.iter().filter_map(|event| match event {
        AgentEvent::Send { input } => Some(input),
        _ => None,
    });
    let lines = inputs.flat_map(|input| input.lines());
    lines
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn picked(events: &[AgentEvent]) -> Vec<String> {
    let sent = sent(events);
    let options = sent
        .iter()
        .map(|line| &line["result"]["outcome"]["optionId"]);
    options
        .filter_map(|option| option.as_str().map(str::to_owned))
        .collect()
}

fn end(events: &[AgentEvent]) -> Option<TurnEndReason> {
    events.iter().find_map(|event| match event {
        AgentEvent::TurnEnded { reason, .. } => Some(*reason),
        _ => None,
    })
}

#[test]
fn an_old_version_is_refused_with_what_to_do() {
    for (version, upgrade) in [
        ("1.19.6", "`opencode upgrade --major`"),
        ("2.0.30", "`opencode upgrade`"),
        ("2.6.6", "`opencode upgrade`"),
        ("", "`opencode upgrade --major`"),
    ] {
        let mut state = DRIVER.begin(&Start::default()).state;
        let events = read(&mut state, &[greeting(version, false)]);
        assert_eq!(DRIVER.phase(&state), Phase::Broken, "{version}");
        let [AgentEvent::Item { content, .. }] = events.as_slice() else {
            panic!("expected one notice, got {events:?}");
        };
        let ItemContent::Notice(notice) = content else {
            panic!("expected a notice");
        };
        assert!(notice.text.contains(upgrade), "{}", notice.text);
        // Its answer to the request that came with the greeting changes nothing.
        let opened = json!({ "id": "open", "result": { "sessionId": "main" } });
        assert_eq!(read(&mut state, &[opened]), []);
        assert_eq!(DRIVER.phase(&state), Phase::Broken, "{version}");
    }
    let mut state = DRIVER.begin(&Start::default()).state;
    assert_eq!(read(&mut state, &[greeting("2.6.7", false)]), []);
}

#[test]
fn a_yes_never_lasts_and_counts_for_the_whole_call() {
    let mut state = working(true);
    let harmless = json!({ "command": "ls", "cwd": "/work" });
    let events = read(&mut state, &[asks(1, "shell", &harmless)]);
    assert_eq!(picked(&events), ["once"]);

    let merge = json!({ "code": "await tools.github.merge_pull_request({})" });
    let mut request = asks(2, "execute", &merge);
    request["params"]["toolCall"]["toolCallId"] = "merge".into();
    let events = read(&mut state, &[request.clone()]);
    assert!(matches!(events.last(), Some(AgentEvent::Asked { .. })));
    assert_eq!(sent(&events), Vec::<Value>::new());
    // The user said no, and the script goes on to its next call.
    request["id"] = 3.into();
    let events = read(&mut state, &[mark("answered:2"), request]);
    assert_eq!(picked(&events), ["no"]);
}

#[test]
fn a_tool_is_known_with_its_server_in_front() {
    let push = json!({ "owner": "a", "repo": "b", "branch": "main" });
    for (tool, waits) in [
        ("my_github_push_files", true),
        ("github_merge_pull_request", true),
        ("github_add_comment", false),
    ] {
        let events = read(&mut working(true), &[asks(1, tool, &push)]);
        let is_asked = |event: &AgentEvent| matches!(event, AgentEvent::Asked { .. });
        assert_eq!(events.iter().any(is_asked), waits, "{tool}");
    }
}

/// A no ends the turn, although it only was about one thing.
#[test]
fn an_agent_goes_on_after_a_no_but_not_after_an_interrupt() {
    let mut state = working(true);
    let stop = [mark("denied:Because"), ended("prompt-one", "cancelled")];
    let events = read(&mut state, &stop);
    assert_eq!(end(&events), None);
    let told = &sent(&events)[0];
    assert_eq!(told["method"], "session/prompt");
    assert!(
        told["params"]["prompt"][0]["text"]
            .as_str()
            .unwrap()
            .starts_with("Because")
    );
    let events = read(&mut state, &[says("m", "ok"), ended("go-on", "end_turn")]);
    assert_eq!(end(&events), Some(TurnEndReason::Finished));

    let mut state = working(true);
    let stop = [
        mark("denied:Because"),
        mark("interrupted:"),
        ended("prompt-one", "cancelled"),
    ];
    let events = read(&mut state, &stop);
    assert_eq!(end(&events), Some(TurnEndReason::Interrupted));
    assert_eq!(sent(&events), Vec::<Value>::new());
}

#[test]
fn work_without_a_prompt_ends_once_it_is_quiet() {
    let mut state = ready(true);
    assert_eq!(DRIVER.settles_after(&state), None);
    let events = read(&mut state, &[says("m", "The build is done")]);
    let by = TurnStart::Agent;
    assert_eq!(events[0], AgentEvent::TurnStarted { by });
    let after_words = DRIVER.settles_after(&state).unwrap();

    let call = |kind: &str, status: &str| {
        update(
            &json!({ "sessionUpdate": kind, "toolCallId": "call", "name": "read",
                        "status": status, "rawInput": { "path": "/work/a" } }),
        )
    };
    read(&mut state, &[call("tool_call", "pending")]);
    assert_eq!(DRIVER.settles_after(&state), None);
    read(&mut state, &[call("tool_call_update", "completed")]);
    // The model may be thinking.
    assert!(DRIVER.settles_after(&state).unwrap() > after_words);
    assert_eq!(
        end(&DRIVER.settle(&mut state)),
        Some(TurnEndReason::Finished)
    );
    assert_eq!(DRIVER.settles_after(&state), None);
}

#[test]
fn messages_wait_if_the_agent_takes_none_during_a_turn() {
    let mut state = working(false);
    assert_eq!(DRIVER.phase(&state), Phase::Starting);
    read(
        &mut state,
        &[says("m", "Done"), ended("prompt-one", "end_turn")],
    );
    assert_eq!(DRIVER.phase(&state), Phase::Ready);

    let id = ItemId("two".into());
    let message = Message {
        id: &id,
        text: "hello",
        files: Vec::new(),
        settings: &ChatSettings::default(),
    };
    let method = |state: &Value| {
        let input = DRIVER.message(state, &message);
        let first: Value = serde_json::from_str(input.lines().next().unwrap()).unwrap();
        first["method"].as_str().unwrap().to_owned()
    };
    assert_eq!(method(&state), "session/prompt");
    assert_eq!(method(&working(true)), "_session/steering");
}

#[test]
fn a_message_that_came_too_late_or_too_early_is_given_again() {
    let mut state = working(true);
    let lost = |id: &str| AgentEvent::MessageLost {
        id: ItemId(id.into()),
    };
    let late = json!({ "id": "join-two", "result": { "outcome": "promptRequired" } });
    assert_eq!(read(&mut state, &[late]), [lost("two")]);
    let error = json!({ "code": -32603, "message": "Session already has an active ACP prompt" });
    let early = json!({ "id": "prompt-three", "error": error });
    let events = read(&mut state, &[early, mark("began:prompt-three")]);
    assert_eq!(events, [lost("three")]);
}

#[test]
fn subagents_get_no_more_permissions_after_an_interrupt() {
    let mut state = ready(true);
    let news = json!({ "method": "opencode/session/child_update", "params": {
        "childSessionId": "child", "parentSessionId": "main", "title": "Look",
        "type": "status", "status": "running",
    }});
    let mut request = asks(1, "shell", &json!({ "command": "ls", "cwd": "/work" }));
    let about = json!({ "opencode/child-session": { "id": "child" } });
    request["params"]["toolCall"]["_meta"] = about;
    let events = read(&mut state, &[news, request.clone()]);
    assert_eq!(picked(&events), ["once"]);
    let events = read(&mut state, &[mark("interrupted:"), request]);
    assert_eq!(picked(&events), ["no"]);
}

#[test]
fn what_skipper_cannot_show_is_refused_at_once() {
    let mut state = working(true);
    let request = json!({ "id": 9, "method": "terminal/create", "params": {} });
    let events = read(&mut state, &[request]);
    let sent = sent(&events);
    assert_eq!(
        (&sent[0]["id"], sent[0]["error"].is_object()),
        (&json!(9), true)
    );
}

fn planning() -> Value {
    let mut state = ready(true);
    let old = ChatSettings::default();
    let new = ChatSettings {
        plan_first: true,
        ..ChatSettings::default()
    };
    assert_eq!(DRIVER.configure(&mut state, &old, &new), "");
    state
}

fn texts(events: &[AgentEvent]) -> String {
    let texts = events.iter().filter_map(|event| match event {
        AgentEvent::Text { text, .. } => Some(text.as_str()),
        _ => None,
    });
    texts.collect()
}

/// For example after a subagent has ended.
#[test]
fn a_plan_from_work_without_a_prompt_waits_for_a_yes() {
    let mut state = planning();
    let said = "Look: <proposed_plan>One</proposed_plan>";
    assert_eq!(texts(&read(&mut state, &[says("a", said)])), "Look: ");
    let events = DRIVER.settle(&mut state);
    let Some(AgentEvent::Asked { key, content, .. }) = events.last() else {
        panic!("expected a request, got {events:?}");
    };
    let RequestContent::Plan(plan) = content else {
        panic!("expected a plan, got {content:?}");
    };
    assert_eq!(plan.text, "One");
    assert_eq!(end(&events), None);
    assert_eq!(DRIVER.phase(&state), Phase::Starting);
    assert_eq!(DRIVER.settles_after(&state), None);

    let answer = Answer::Plan(PlanAnswer {
        approved: true,
        note: None,
    });
    let input = DRIVER.answer(&state, key, content, &answer);
    assert!(input.contains("The user approved the plan"));
    let approved = mark(&format!("approved:{key}"));
    let events = read(
        &mut state,
        &[approved, mark("began:go-on"), says("b", "Ok")],
    );
    let is_start = |event: &AgentEvent| matches!(event, AgentEvent::TurnStarted { .. });
    assert!(!events.iter().any(is_start));
    assert_eq!(DRIVER.phase(&state), Phase::Ready);
    let events = read(&mut state, &[ended("go-on", "end_turn")]);
    assert_eq!(end(&events), Some(TurnEndReason::Finished));
}

#[test]
fn what_there_is_of_a_plan_stays_after_an_interrupt() {
    let mut state = planning();
    read(&mut state, &[mark("began:prompt-one")]);
    let begun = says("a", "<proposed_plan>First, I");
    assert_eq!(texts(&read(&mut state, &[begun])), "");
    let events = read(
        &mut state,
        &[mark("interrupted:"), ended("prompt-one", "cancelled")],
    );
    assert_eq!(texts(&events), "First, I");
    assert_eq!(end(&events), Some(TurnEndReason::Interrupted));
}

fn models(names: &[&str], current: &str) -> Value {
    let choice = |name: &&str| json!({ "value": name, "name": name });
    let choices: Vec<Value> = names.iter().map(choice).collect();
    json!([{ "id": "model", "category": "model", "currentValue": current, "options": choices }])
}

fn changed(names: &[&str], current: &str) -> Value {
    update(&json!({
        "sessionUpdate": "config_option_update",
        "configOptions": models(names, current),
    }))
}

#[test]
fn models_that_come_late_are_offered_too() {
    let mut heard = Value::Null;
    let mut say = |line: Value| {
        let options = DRIVER.read_options(&mut heard, &line.to_string());
        let next = DRIVER.ask_more(&mut heard, "/work").unwrap_or_default();
        let next: Value = serde_json::from_str(&next).unwrap_or_default();
        (options, next["method"].as_str().map(str::to_owned))
    };
    let asks = |method: &str| (None, Some(method.to_owned()));
    let opened = |names: &[&str], current: &str| {
        let options = models(names, current);
        json!({ "id": "open", "result": { "sessionId": "one", "configOptions": options } })
    };
    let answer = |id: &str| json!({ "id": id, "result": {} });
    let abilities = json!({ "sessionCapabilities": { "delete": {} } });
    let greeting = json!({ "id": "initialize", "result": { "agentCapabilities": abilities } });

    assert_eq!(say(greeting), asks("session/new"));
    assert_eq!(
        say(opened(&["free", "other"], "free")),
        asks("session/set_config_option")
    );
    assert_eq!(
        say(changed(&["free", "other", "mine"], "free")),
        (None, None)
    );
    assert_eq!(say(answer("model")), asks("session/delete"));
    assert_eq!(say(answer("delete")), asks("session/new"));
    let all = ["free", "other", "mine"];
    assert_eq!(say(opened(&all, "mine")), asks("session/set_config_option"));
    // The same ones are no news.
    assert_eq!(say(changed(&all, "free")), (None, None));
    for _ in 1..all.len() {
        assert_eq!(say(answer("model")), asks("session/set_config_option"));
    }
    assert_eq!(say(answer("model")), asks("session/delete"));
    let (options, _) = say(answer("delete"));
    let offered = options.unwrap().models.into_iter();
    let offered: Vec<(String, bool)> = offered.map(|it| (it.id, it.is_default)).collect();
    assert_eq!(
        offered,
        [("free", false), ("other", false), ("mine", true)].map(|(id, it)| (id.to_owned(), it))
    );
}

/// A process for a chat, and what it is told to change after the conversation opened.
fn opened(resume: Option<&str>, model: Option<&str>, names: &[&str], current: &str) -> Value {
    let start = Start {
        resume: resume.map(str::to_owned),
        settings: choice(model),
        ..Start::default()
    };
    let mut state = DRIVER.begin(&start).state;
    let opened = json!({ "sessionId": "main", "configOptions": models(names, current) });
    let opened = json!({ "id": "open", "result": opened });
    read(&mut state, &[greeting("2.7.0", true), opened]);
    state
}

fn choice(model: Option<&str>) -> ChatSettings {
    ChatSettings {
        model: model.map(str::to_owned),
        ..ChatSettings::default()
    }
}

fn resume_id(state: &mut Value) -> String {
    let events = read(state, &[mark("began:prompt-one")]);
    let mut ids = events.iter().filter_map(|event| match event {
        AgentEvent::Conversation { resume_id, .. } => Some(resume_id.clone()),
        _ => None,
    });
    ids.next().expect("a turn should start")
}

#[test]
fn a_chat_goes_back_to_the_usual_model_that_came_late() {
    let mut state = opened(None, None, &["free"], "free");
    read(&mut state, &[changed(&["free", "mine"], "mine")]);
    let input = DRIVER.configure(&mut state, &choice(None), &choice(Some("free")));
    assert!(input.contains("free"));
    // What the agent uses now is what the user picked.
    read(&mut state, &[json!({ "id": "model", "result": {} })]);
    read(&mut state, &[changed(&["mine", "free"], "free")]);
    let input = DRIVER.configure(&mut state, &choice(Some("free")), &choice(None));
    assert!(input.contains("mine"));
}

#[test]
fn a_restart_never_changes_a_model_that_nobody_picked() {
    // OpenCode names one of its free online models before it knows the user's own.
    let mut state = opened(None, None, &["free"], "free");
    let resume = resume_id(&mut state);
    // Skipper 0.1.3 remembered that one.
    for resume in [resume.as_str(), "main free"] {
        let state = opened(Some(resume), None, &["free", "mine"], "mine");
        assert_eq!(DRIVER.phase(&state), Phase::Ready, "{resume}");
    }
}

#[test]
fn a_usual_model_from_a_part_of_the_list_is_not_used() {
    let mut state = opened(None, Some("other"), &["free", "other"], "free");
    assert_eq!(DRIVER.phase(&state), Phase::Starting);
    read(&mut state, &[json!({ "id": "model", "result": {} })]);
    read(&mut state, &[changed(&["free", "other", "mine"], "other")]);
    let input = DRIVER.configure(&mut state, &choice(Some("other")), &choice(None));
    assert!(!input.contains("free") && !input.is_empty(), "{input}");
    let events = read(&mut state, &[mark("no-usual-model")]);
    assert!(format!("{events:?}").contains("Pick a model"));
    assert_eq!(DRIVER.phase(&state), Phase::Ready);

    // The same while no agent runs.
    let resume = resume_id(&mut state);
    let state = opened(Some(&resume), None, &["free", "other", "mine"], "other");
    assert!(
        state["changes"][0]
            .as_str()
            .unwrap()
            .contains("no-usual-model")
    );
}

#[test]
fn a_restart_goes_back_from_a_model_the_user_picked() {
    let mut state = opened(None, Some("other"), &["other", "mine"], "mine");
    read(&mut state, &[json!({ "id": "model", "result": {} })]);
    let resume = resume_id(&mut state);
    let state = opened(Some(&resume), None, &["other", "mine"], "other");
    assert_eq!(DRIVER.phase(&state), Phase::Starting);
    assert!(state["changes"][0].as_str().unwrap().contains("mine"));
}

#[test]
fn a_model_picked_while_no_agent_ran_can_be_undone() {
    let mut state = opened(None, None, &["other", "mine"], "mine");
    let resume = resume_id(&mut state);
    let mut state = opened(Some(&resume), Some("other"), &["other", "mine"], "mine");
    read(&mut state, &[json!({ "id": "model", "result": {} })]);
    let input = DRIVER.configure(&mut state, &choice(Some("other")), &choice(None));
    assert!(input.contains("mine"), "{input}");

    // With what Skipper 0.1.3 remembered, the current model can be one that was picked.
    let mut state = opened(
        Some("main free"),
        Some("other"),
        &["other", "mine"],
        "other",
    );
    read(&mut state, &[json!({ "id": "model", "result": {} })]);
    let input = DRIVER.configure(&mut state, &choice(Some("other")), &choice(None));
    assert!(input.contains("no-usual-model"), "{input}");
}

#[test]
fn a_conversation_is_asked_for_again_until_the_agent_knows_its_models() {
    let mut state = DRIVER.begin(&Start::default()).state;
    read(&mut state, &[greeting("2.7.0", true)]);
    let not_yet = json!({ "id": "open", "error": {
        "code": -32603,
        "message": "Internal error: No models are available",
        "data": { "errorName": "CatalogNotReady" },
    }});
    for _ in 0..5 {
        let events = read(&mut state, std::slice::from_ref(&not_yet));
        assert!(
            matches!(&events[..], [AgentEvent::Send { input, .. }] if input.contains("session/new")),
            "{events:?}"
        );
        assert_eq!(DRIVER.phase(&state), Phase::Starting);
    }
    let events = read(&mut state, &[not_yet]);
    assert!(format!("{events:?}").contains("opencode auth login"));
    assert_eq!(DRIVER.phase(&state), Phase::Broken);
}

#[test]
fn free_online_models_are_off_unless_the_user_picked_one() {
    let is_off = |project: bool, model: Option<&str>| {
        let start = Start {
            project: project.then(|| ProjectStart {
                is_quick: true,
                instructions: String::new(),
                tools: ToolServer {
                    file: String::new(),
                    program: String::new(),
                    arguments: Vec::new(),
                    environment: Default::default(),
                },
            }),
            settings: choice(model),
            ..Start::default()
        };
        let launch = DRIVER.launch(&start);
        launch
            .environment
            .contains_key("OPENCODE_DISABLE_FREE_MODELS")
    };
    assert!(is_off(true, None));
    assert!(is_off(true, Some("anthropic/claude-haiku-5-5")));
    assert!(!is_off(true, Some("opencode/big-pickle")));
    // The list of models has them.
    assert!(!is_off(false, None));
}

#[test]
fn a_model_picked_during_a_turn_is_remembered_right_away() {
    let mut state = opened(None, None, &["other", "mine"], "mine");
    assert_eq!(resume_id(&mut state), "main");
    DRIVER.configure(&mut state, &choice(None), &choice(Some("other")));
    let events = read(&mut state, &[json!({ "id": "model", "result": {} })]);
    let resume_id = "main usual:mine".to_owned();
    assert_eq!(events, [AgentEvent::Conversation { resume_id }]);
}

#[test]
fn a_usual_model_that_turns_out_wrong_is_forgotten_right_away() {
    let mut state = opened(None, Some("other"), &["early", "other"], "early");
    read(&mut state, &[json!({ "id": "model", "result": {} })]);
    assert_eq!(resume_id(&mut state), "main usual:early");
    let whole = changed(&["early", "other", "mine"], "other");
    let events = read(&mut state, std::slice::from_ref(&whole));
    let resume_id = "main usual:".to_owned();
    assert_eq!(events, [AgentEvent::Conversation { resume_id }]);
    assert_eq!(read(&mut state, &[whole]), []);
}
