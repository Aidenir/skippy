//! What the Claude driver makes of lines that are hard to get from a real Claude Code.

use serde_json::{Value, json};
use skipper_protocol::*;
use skipper_server::claude_driver::ClaudeDriver;
use skipper_server::driver::{AgentEvent, Driver, Start};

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
        asked_title("echo fine # note\nrm notes.txt"),
        "echo fine # note ↵ rm notes.txt"
    );
    assert_eq!(asked_title("echo 'a   b'"), "echo 'a   b'");
    // Characters that hide or reorder text are spelled out.
    assert_eq!(
        asked_title("echo a\u{202e}b\u{1b}[2K\rc"),
        "echo a\\u{202e}b\\u{1b}[2K\\rc"
    );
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
