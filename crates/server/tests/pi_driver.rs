//! What the driver for Pi makes of lines that are hard to get from the real one.

use serde_json::{Value, json};
use skipper_protocol::*;
use skipper_server::driver::{AgentEvent, Driver, Phase, Start};
use skipper_server::pi_driver::PiDriver;

struct Pi {
    driver: PiDriver,
    state: Value,
    _folder: tempfile::TempDir,
}

impl Pi {
    fn start(resume: Option<&str>) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let driver = PiDriver::new(None, folder.path()).unwrap();
        let start = Start {
            folder: "/work".into(),
            resume: resume.map(str::to_owned),
            ..Start::default()
        };
        Self {
            state: driver.begin(&start).state,
            driver,
            _folder: folder,
        }
    }

    /// Ready for messages.
    fn ready() -> Self {
        let mut pi = Self::start(None);
        assert_eq!(pi.read(&[hello("1.12.0")]), []);
        assert_eq!(pi.phase(), Phase::Starting);
        assert_eq!(pi.read(&[opened(0)]), []);
        assert_eq!(pi.phase(), Phase::Ready);
        pi
    }

    fn working() -> Self {
        let mut pi = Self::ready();
        let events = pi.read(&[said("one", "started"), json!({ "type": "agent_start" })]);
        assert!(events.contains(&taken("one")));
        pi.read(&[user_message()]);
        pi
    }

    fn read(&mut self, lines: &[Value]) -> Vec<AgentEvent> {
        let lines = lines.iter().map(Value::to_string);
        lines
            .flat_map(|line| self.driver.read(&mut self.state, &line))
            .collect()
    }

    fn phase(&self) -> Phase {
        self.driver.phase(&self.state)
    }
}

fn hello(version: &str) -> Value {
    json!({ "type": "extension_ui_request", "id": "1", "method": "notify",
            "message": format!("skipper-hello {version}") })
}

fn opened(messages: u32) -> Value {
    let model = json!({ "provider": "anthropic", "id": "small" });
    json!({ "type": "response", "id": "open", "success": true, "data": {
        "sessionId": "main", "model": model, "thinkingLevel": "medium",
        "messageCount": messages,
    }})
}

fn said(id: &str, disposition: &str) -> Value {
    json!({ "type": "response", "id": format!("prompt-{id}"), "success": true,
            "data": { "disposition": disposition } })
}

fn user_message() -> Value {
    json!({ "type": "message_start", "message": { "role": "user" } })
}

fn word() -> Value {
    json!({ "type": "message_update",
            "assistantMessageEvent": { "type": "text_delta", "delta": "Hi" } })
}

fn settled(aborted: bool) -> Value {
    json!({ "type": "agent_settled", "aborted": aborted })
}

fn asks(key: &str, about: &Value) -> Value {
    json!({ "type": "extension_ui_request", "id": key, "method": "input",
            "title": "skipper-permission", "placeholder": about.to_string() })
}

fn taken(id: &str) -> AgentEvent {
    AgentEvent::MessageTaken {
        id: ItemId(id.into()),
    }
}

fn lost(id: &str) -> AgentEvent {
    AgentEvent::MessageLost {
        id: ItemId(id.into()),
    }
}

fn notices(events: &[AgentEvent]) -> Vec<&str> {
    let notices = events.iter().filter_map(|event| match event {
        AgentEvent::Item {
            content: ItemContent::Notice(notice),
            ..
        } => Some(notice.text.as_str()),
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

/// It would do everything without a question.
#[test]
fn pi_gets_no_message_without_skippers_extension() {
    let mut pi = Pi::start(None);
    let events = pi.read(&[opened(0)]);
    assert_eq!(pi.phase(), Phase::Broken);
    assert!(notices(&events)[0].contains("`pi update`"));
}

#[test]
fn an_old_version_is_told_how_to_update() {
    let mut pi = Pi::start(None);
    let events = pi.read(&[hello("1.0.4"), opened(0)]);
    assert_eq!(pi.phase(), Phase::Broken);
    assert_eq!(notices(&events).len(), 1);
    assert!(notices(&events)[0].contains("this is 1.0.4"));
}

#[test]
fn a_conversation_goes_back_to_what_it_began_with() {
    let mut pi = Pi::start(Some("main anthropic/large high"));
    let events = pi.read(&[hello("1.12.0"), opened(4)]);
    let [model] = sent(&events).try_into().unwrap();
    assert_eq!(model["type"], "set_model");
    assert_eq!(model["modelId"], "large");
    // The effort waits for the model, and messages wait for both.
    assert_eq!(pi.phase(), Phase::Starting);
    let answer = |id: &str| json!({ "type": "response", "id": id, "success": true });
    let [effort] = sent(&pi.read(&[answer("model")])).try_into().unwrap();
    assert_eq!(effort["level"], "high");
    assert_eq!(pi.phase(), Phase::Starting);
    assert_eq!(pi.read(&[answer("effort")]), []);
    assert_eq!(pi.phase(), Phase::Ready);
}

#[test]
fn an_unanswered_message_is_given_again_after_an_interrupt() {
    let mut pi = Pi::working();
    // The model got to the second one, but the interrupt came before its answer.
    let mut events = pi.read(&[said("two", "queued"), said("three", "queued")]);
    events.extend(pi.read(&[user_message(), settled(true)]));
    assert!(!events.contains(&taken("two")));
    assert!(events.ends_with(&[lost("two"), lost("three")]));

    let mut pi = Pi::working();
    let events = pi.read(&[said("two", "queued"), user_message(), word(), settled(true)]);
    assert!(events.contains(&taken("two")) && !events.contains(&lost("two")));
}

#[test]
fn an_interrupt_answers_what_is_open() {
    let mut pi = Pi::working();
    let about = json!({ "id": "t", "tool": "bash", "files": [],
                        "input": { "command": "gh pr merge 7" } });
    let events = pi.read(&[asks("q", &about)]);
    assert!(
        events
            .iter()
            .any(|event| matches!(event, AgentEvent::Asked { key, .. } if key == "q"))
    );
    let input = pi.driver.interrupt(&pi.state);
    let input: Vec<Value> = input
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(input[1]["type"], "abort");
    assert_eq!(input[2]["id"], "q");
    assert_eq!(input[2]["cancelled"], true);
    let events = pi.read(&[settled(true)]);
    assert!(events.contains(&AgentEvent::Withdrawn { key: "q".into() }));
}

/// Scripts call other tools, which are shown and asked about like any other.
#[test]
fn a_script_is_allowed_but_what_it_calls_is_checked() {
    let mut pi = Pi::working();
    let script = json!({ "id": "t", "tool": "codemode", "files": [],
                         "input": { "code": "await tools.bash({ command })" } });
    let [answer] = sent(&pi.read(&[asks("q", &script)])).try_into().unwrap();
    assert_eq!(answer["value"], "yes");
    let nested = json!({ "id": "t/1", "tool": "bash", "files": [],
                         "input": { "command": "gh pr merge 7" } });
    let events = pi.read(&[asks("r", &nested)]);
    assert_eq!(sent(&events), Vec::<Value>::new());
    assert!(matches!(events.last(), Some(AgentEvent::Asked { .. })));
}

#[test]
fn a_yes_that_lasts_also_counts_now() {
    let pi = Pi::working();
    let option = |id: &str, kind| PermissionOption {
        id: id.into(),
        label: String::new(),
        kind,
        lasting: None,
    };
    let content = RequestContent::Permission(Permission {
        title: "gh pr merge 7".into(),
        options: vec![
            option("allow", PermissionKind::AllowOnce),
            option("allow-from-now-on", PermissionKind::AllowAlways),
            option("deny", PermissionKind::RejectOnce),
        ],
    });
    let value = |option: &str| {
        let answer = Answer::Permission(PermissionAnswer {
            option_id: option.into(),
            note: None,
        });
        let input = pi.driver.answer(&pi.state, "q", &content, &answer);
        let answer: Value = serde_json::from_str(input.lines().last().unwrap()).unwrap();
        answer["value"].as_str().unwrap().to_owned()
    };
    assert_eq!(value("allow"), "yes");
    assert_eq!(value("allow-from-now-on"), "yes");
    assert!(value("deny").contains("said no"));
}
