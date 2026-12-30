//! Reads the limits of the user's plans from stand-ins for the agents.

mod common;

use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use common::{App, TestServer};
use skipper_protocol::*;

/// A program that waits for a line with `question` in it and then says `answer`.
fn stand_in(folder: &Path, name: &str, question: &str, answer: &str) {
    let script = format!(
        "#!/bin/sh\nwhile read -r line; do\n  case \"$line\" in *{question}*) echo '{answer}' ;; esac\ndone\n"
    );
    let path = folder.join(name);
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

const CLAUDE: &str = r#"{"type":"control_response","response":{"request_id":"limits","response":{"rate_limits":{"five_hour":{"utilization":100,"resets_at":"2030-01-01T00:00:00Z"},"extra_usage":{"is_enabled":true}}}}}"#;
const CODEX: &str = r#"{"id":"limits","result":{"rateLimits":{"limitId":"codex","primary":{"usedPercent":12,"windowDurationMins":10080,"resetsAt":1893456000}}}}"#;

#[tokio::test]
async fn the_app_gets_the_limits_of_both_agents() {
    let folder = tempfile::tempdir().unwrap();
    stand_in(folder.path(), "claude", "get_usage", CLAUDE);
    stand_in(folder.path(), "codex", "rateLimits/read", CODEX);
    let server = TestServer::start_with_stand_ins(folder.path());
    let device = server.pair().await;
    let mut client = server.connect(&device, App::default()).await;
    client.until(|app| app.plan_limits.len() == 2).await;

    let claude = &client.app.plan_limits[&AgentId("claude".into())];
    assert_eq!(claude.limits[0].used_percent, 100.0);
    assert!(claude.uses_paid_extra);
    assert!(matches!(claude.automatic_work, AutomaticWork::Paused(_)));
    let codex = &client.app.plan_limits[&AgentId("codex".into())];
    assert_eq!(codex.limits[0].kind, PlanLimitKind::Weekly);
    assert!(!codex.uses_paid_extra);
    assert_eq!(codex.automatic_work, AutomaticWork::Allowed);
}

#[tokio::test]
async fn an_agent_that_fails_does_not_stop_the_other() {
    let folder = tempfile::tempdir().unwrap();
    // There is no Claude, as on a machine with only Codex.
    stand_in(folder.path(), "codex", "rateLimits/read", CODEX);
    let server = TestServer::start_with_stand_ins(folder.path());
    let device = server.pair().await;
    let mut client = server.connect(&device, App::default()).await;
    client.until(|app| app.plan_limits.len() == 1).await;
}
