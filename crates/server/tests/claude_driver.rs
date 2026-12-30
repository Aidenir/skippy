//! What the Claude driver makes of lines that are hard to get from a real Claude Code.

use serde_json::{Value, json};
use skipper_protocol::*;
use skipper_server::claude_driver::ClaudeDriver;
use skipper_server::driver::{AgentEvent, Driver, Start};
use skipper_server::plan_limits::LimitsAnswer;

const DRIVER: ClaudeDriver = ClaudeDriver { program: None };

fn read(state: &mut Value, lines: &[Value]) -> Vec<AgentEvent> {
    lines
        .iter()
        .flat_map(|line| DRIVER.read(state, &line.to_string()))
        .collect()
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

fn init() -> Value {
    json!({ "type": "system", "subtype": "init", "cwd": "/work" })
}

fn delta(text: &str) -> Value {
    json!({ "type": "stream_event", "event": {
        "type": "content_block_delta", "index": 0,
        "delta": { "type": "text_delta", "text": text },
    }})
}

fn message_start() -> Value {
    json!({ "type": "stream_event", "session_id": "s", "event": {
        "type": "message_start", "message": { "id": "m", "model": "x", "usage": {} },
    }})
}

#[test]
fn paid_extra_usage_is_told_once() {
    let limits = |paid: bool| json!({ "type": "rate_limit_event", "rate_limit_info": { "isUsingOverage": paid } });
    let mut state = Value::Null;
    assert!(read(&mut state, &[limits(false)]).is_empty());
    let events = read(&mut state, &[limits(true), limits(true)]);
    assert_eq!(notices(&events).len(), 1);
    assert_eq!(notices(&events)[0].level, NoticeLevel::Warning);
    let events = read(&mut state, &[limits(false), limits(true)]);
    assert_eq!(notices(&events).len(), 1);
}

#[test]
fn an_error_ends_the_turn_with_its_reason() {
    let mut state = Value::Null;
    let result = json!({
        "type": "result", "subtype": "success", "is_error": true,
        "result": "Not logged in · Please run /login",
    });
    let events = read(&mut state, &[init(), result]);
    let expected = AgentEvent::TurnEnded {
        reason: TurnEndReason::Failed,
        message: Some("Not logged in · Please run /login".into()),
    };
    assert_eq!(events.last(), Some(&expected));
}

#[test]
fn gaps_in_a_streamed_text_are_filled() {
    let whole = |text: &str| {
        json!({ "type": "assistant", "uuid": "u", "session_id": "s", "message": {
            "id": "m", "content": [{ "type": "text", "text": text }],
        }})
    };
    let mut state = Value::Null;
    read(
        &mut state,
        &[init(), message_start(), delta("Hel"), delta("lo")],
    );
    let mut other = state.clone();
    assert_eq!(read(&mut state, &[whole("Hello")]), []);
    let events = read(&mut other, &[whole("Hello there")]);
    let content = ItemContent::AgentMessage(AgentText {
        text: "Hello there".into(),
        attachments: Vec::new(),
        complete: true,
    });
    let expected = AgentEvent::Item {
        key: "m/0".into(),
        parent: None,
        content,
    };
    assert_eq!(events, [expected]);
}

#[test]
fn unknown_lines_do_no_harm() {
    let mut state = Value::Null;
    assert!(
        read(
            &mut state,
            &[json!({ "type": "from the future" }), json!(7)]
        )
        .is_empty()
    );
    let events = DRIVER.read(&mut state, "not JSON");
    assert_eq!(notices(&events).len(), 1);
    let odd =
        json!({ "type": "control_request", "request_id": "1", "request": { "subtype": "new" } });
    assert_eq!(notices(&read(&mut state, &[odd])).len(), 1);
}

#[test]
fn claude_code_runs_unchanged_on_the_users_plan() {
    let launch = DRIVER.launch(&Start {
        folder: "/work".into(),
        resume: Some("earlier".into()),
        project: None,
        attachments: "/data/attachments".into(),
        settings: ChatSettings::default(),
    });
    assert!(launch.arguments.contains(&"--resume=earlier".to_owned()));
    let forbidden = ["--bare", "--dangerously-skip-permissions"];
    for argument in &launch.arguments {
        assert!(!forbidden.contains(&argument.as_str()));
    }
    for key in ["ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN"] {
        assert!(launch.without.contains(&key.to_owned()));
        assert!(!launch.environment.contains_key(key));
    }
}

fn asked_title(command: &str) -> String {
    let request = json!({ "type": "control_request", "request_id": "1", "request": {
        "subtype": "can_use_tool", "tool_name": "Bash", "tool_use_id": "t",
        "input": { "command": command },
    }});
    let events = read(&mut Value::Null, &[request]);
    match events.last() {
        Some(AgentEvent::Asked {
            content: RequestContent::Permission(permission),
            ..
        }) => permission.title.clone(),
        other => panic!("expected a permission, got {other:?}"),
    }
}

#[test]
fn a_permission_shows_the_command_as_it_will_run() {
    // On one plain line, the second command would look like a part of the comment.
    assert_eq!(
        asked_title("echo fine # note\ngh pr merge 1"),
        "echo fine # note ↵ gh pr merge 1"
    );
    let merge = "gh pr merge 1 -t 'a   b'";
    assert_eq!(asked_title(merge), merge);
    // Characters that hide or reorder text are spelled out.
    assert_eq!(
        asked_title("gh pr merge a\u{202e}b\u{1b}[2K\rc"),
        "gh pr merge a\\u{202e}b\\u{1b}[2K\\rc"
    );
}

/// What Skipper answers by itself.
fn decided(command: &str) -> Value {
    let request = json!({ "type": "control_request", "request_id": "1", "request": {
        "subtype": "can_use_tool", "tool_name": "Bash", "tool_use_id": "t",
        "input": { "command": command },
    }});
    let events = read(&mut Value::Null, &[request]);
    let [AgentEvent::Send { input }] = events.as_slice() else {
        panic!("expected only an answer, got {events:?}");
    };
    serde_json::from_str::<Value>(input).unwrap()["response"]["response"].clone()
}

#[test]
fn most_commands_are_decided_without_the_user() {
    assert_eq!(decided("cargo test")["behavior"], "allow");
    assert_eq!(
        decided("cargo test")["updatedInput"]["command"],
        "cargo test"
    );
    let refused = decided("rm -rf /");
    assert_eq!(refused["behavior"], "deny");
    assert!(refused["message"].as_str().unwrap().contains("delete"));
}

#[test]
fn a_relative_program_is_found_from_every_folder() {
    let driver = ClaudeDriver {
        program: Some("./bin/claude".into()),
    };
    let expected = std::env::current_dir().unwrap().join("bin/claude");
    let program = driver.launch(&Start::default()).program;
    assert_eq!(std::path::Path::new(&program), expected);
}

fn answered(rate_limits: Value) -> Option<LimitsAnswer> {
    let answer = json!({ "type": "control_response", "response": {
        "subtype": "success", "request_id": "limits",
        "response": { "rate_limits_available": true, "rate_limits": rate_limits },
    }});
    DRIVER.read_limits(&answer.to_string()).unwrap()
}

#[test]
fn the_limits_of_the_plan_are_read() {
    let window = |used: f64| json!({ "utilization": used, "resets_at": "2030-01-01T00:00:00Z" });
    let answer = answered(json!({
        "five_hour": window(42.0), "seven_day": window(7.5), "seven_day_opus": null,
        "model_scoped": [{ "display_name": "Fable", "utilization": 100, "resets_at": null }],
        "extra_usage": { "is_enabled": true },
    }));
    let limit = |kind, scope: Option<&str>, used_percent, resets_at, period| PlanLimit {
        kind,
        scope: scope.map(str::to_owned),
        used_percent,
        resets_at,
        period_minutes: Some(period),
    };
    let time = Some(1_893_456_000_000);
    let expected = LimitsAnswer {
        limits: vec![
            limit(PlanLimitKind::Session, None, 42.0, time, 300),
            limit(PlanLimitKind::Weekly, None, 7.5, time, 10_080),
            limit(PlanLimitKind::Weekly, Some("Fable"), 100.0, None, 10_080),
        ],
        // One model that is used up does not make the others cost extra.
        uses_paid_extra: false,
    };
    assert_eq!(answer, Some(expected));

    let used_up = |extra: bool| {
        let answer = json!({ "five_hour": window(100.0), "extra_usage": { "is_enabled": extra } });
        answered(answer).unwrap().uses_paid_extra
    };
    assert!(used_up(true));
    assert!(!used_up(false));
}

#[test]
fn without_a_plan_there_are_no_limits() {
    assert_eq!(answered(Value::Null), None);
    assert_eq!(DRIVER.read_limits(&init().to_string()), None);
}
