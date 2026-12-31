//! From a ticket to merged pull requests, with everything at once: the real server, Claude
//! Code, git and `gh`, and stand-ins for Claude's model, GitHub and Linear.

#[path = "../common/github.rs"]
mod github;
#[allow(dead_code, reason = "this uses only some of it")]
#[path = "../linear/stand_in.rs"]
mod linear;

use std::path::{Path, PathBuf};
use std::time::Duration;

use self::github::{CheckRun, HOST, Pull, Thread};
use crate::common::model::Model;
use crate::common::repository::{git, repository};
use crate::common::{App, Client, TestDevice, TestServer};
use serde_json::{Value, json};
use skipper_protocol::*;

struct World {
    model: Model,
    github: github::StandIn,
    linear: linear::StandIn,
    server: TestServer,
    device: TestDevice,
    client: Client,
    origin: PathBuf,
}

/// Lets git reach the folder that stands in for the repository on GitHub.
fn connect_git(home: &Path, origin: &Path) {
    let ssh = home.join("ssh.sh");
    let script = format!(
        "#!/bin/sh\nfor last; do :; done\nexec sh -c \"${{last%% *}} '{}'\"\n",
        origin.display()
    );
    std::fs::create_dir_all(home).unwrap();
    std::fs::write(&ssh, script).unwrap();
    let settings = format!(
        "[core]\n\tsshCommand = sh {}\n[ssh]\n\tvariant = simple\n",
        ssh.display()
    );
    std::fs::write(home.join(".gitconfig"), settings).unwrap();
}

async fn begin() -> (World, ProjectId) {
    let model = Model::start(0).await;
    let github = github::StandIn::start();
    let linear = linear::StandIn::start().await;
    linear.add("ONE-1", None);
    linear.add("ONE-2", Some("ONE-1"));
    linear.add("ONE-3", Some("ONE-1"));
    let server = TestServer::start_with_everything(&model.url, github.config(), &linear.url);
    let place = PathBuf::from(server.folder());
    let folder = repository(&place, "app");
    let origin = place.join("app-origin.git");
    connect_git(&place.join("home"), &origin);
    let url = format!("git@{HOST}:acme/app.git");
    git(&folder, &["remote", "set-url", "origin", &url]);

    let device = server.pair().await;
    let mut client = server.connect(&device, App::default()).await;
    let connect = ConnectLinear {
        api_key: Secret(linear::KEY.into()),
    };
    let connected = client.command(Command::ConnectLinear(connect)).await;
    assert_eq!(connected, CommandOutcome::Done);
    let create = CreateProject {
        title: None,
        agent_id: AgentId("claude".into()),
        ticket_id: Some(TicketId("ONE-1".into())),
        repository_folders: vec![folder.to_string_lossy().into_owned()],
        start_folder: None,
    };
    let CommandOutcome::ProjectCreated(created) =
        client.command(Command::CreateProject(create)).await
    else {
        panic!("no project");
    };
    // The agents wait for this.
    client.until(|app| !app.repositories.is_empty()).await;
    let trust = TrustRepository {
        repository_id: client.app.repositories.keys().next().unwrap().clone(),
        trusted: true,
    };
    let trusted = client.command(Command::TrustRepository(trust)).await;
    assert_eq!(trusted, CommandOutcome::Done);
    let world = World {
        model,
        github,
        linear,
        server,
        device,
        client,
        origin,
    };
    (world, created.project_id)
}

fn bash(command: &str) -> Value {
    json!({ "name": "Bash", "input": { "command": command, "description": "Works" } })
}

/// Changes a file, commits and pushes. Claude Code stays in the folder it changed to.
fn pushes(file: &str) -> Value {
    bash(&format!(
        "echo more >> {file} && git add . && git commit -qm 'Change {file}' && git push -q -u origin HEAD"
    ))
}

impl World {
    /// What an agent does when a message has this text.
    fn plan(&self, text: &str, calls: Value) {
        let mut plans = self.model.plans.lock().unwrap();
        plans.insert(0, (text.to_owned(), calls));
    }

    async fn start(&mut self, ticket: &str) -> TaskId {
        let ticket = Some(TicketId(ticket.into()));
        let find = |app: &App| {
            let mut tasks = app.tasks.values();
            tasks.find(|task| task.ticket_id == ticket).cloned()
        };
        self.client.until(|app| find(app).is_some()).await;
        let task = find(&self.client.app).unwrap().id;
        let start = StartTask {
            task_id: task.clone(),
            agent_id: None,
        };
        let started = self.client.command(Command::StartTask(start)).await;
        assert!(matches!(started, CommandOutcome::ChatCreated(_)));
        task
    }

    /// The commit at the end of a branch on GitHub, once it is not `old` any more.
    async fn pushed(&self, branch: &str, old: &str) -> String {
        for _ in 0..1000 {
            let name = format!("refs/heads/{branch}");
            let commit = git(
                &self.origin,
                &["for-each-ref", "--format=%(objectname)", &name],
            );
            if !commit.is_empty() && commit != old {
                return commit;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("nothing new was pushed to {branch}");
    }

    async fn pull_is(&mut self, task: &TaskId, is_so: impl Fn(&PullRequest) -> bool) {
        let find = |app: &App| {
            let mut pulls = app.pull_requests.values();
            pulls.any(|pull| pull.task_id.as_ref() == Some(task) && is_so(pull))
        };
        self.client.until(find).await;
    }

    async fn is_ticket_in(&self, ticket: &str, state: &str) {
        for _ in 0..1000 {
            if self.linear.state(ticket) == state {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("{ticket} is in {}", self.linear.state(ticket));
    }

    async fn restart(&mut self) {
        self.server.restart();
        self.client = self.server.connect(&self.device, App::default()).await;
    }
}

#[tokio::test]
#[ignore = "needs Claude Code"]
async fn a_project_goes_from_its_ticket_to_merged_pull_requests() {
    let (mut world, project) = begin().await;
    let worktree = |branch: &str| {
        json!({ "name": "mcp__skipper__create_worktree",
                "input": { "repository": "app", "branch": branch } })
    };
    world.plan(
        "ONE-2",
        json!([worktree("form"), bash("cd app"), pushes("form.txt")]),
    );
    world.plan(
        "ONE-3",
        json!([worktree("list"), bash("cd app"), pushes("list.txt")]),
    );
    let form = world.start("ONE-2").await;
    let list = world.start("ONE-3").await;
    let first = world.pushed("form", "").await;
    let second = world.pushed("list", "").await;
    assert_eq!(world.client.app.open_request(), None);

    // Skipper finds what was opened from the branches.
    let opened = |branch: &str, commit: &str, checks: Vec<CheckRun>| Pull {
        branch: branch.into(),
        commit: commit.into(),
        checks,
        created_at: "2099-12-30T10:00:00Z",
        ..Pull::default()
    };
    let failed = || vec![CheckRun::done("test", "FAILURE")];
    let passed = || vec![CheckRun::done("test", "SUCCESS")];
    let comment = Thread {
        author: Some("writer"),
        text: "Please sort the list.",
        is_resolved: false,
    };
    world.plan("Please sort the list", json!([pushes("sorted.txt")]));
    world.plan(
        "These checks failed",
        json!([bash("sleep 1"), pushes("fixed.txt")]),
    );
    world
        .github
        .change(1, |it| *it = opened("form", &first, failed()));
    world.github.change(2, |it| {
        *it = opened("list", &second, passed());
        it.threads = vec![comment.clone()];
    });
    world.pull_is(&form, |pull| pull.fix.is_some()).await;

    // The server goes down while the agent works on the fix.
    world.restart().await;
    let fixed = world.pushed("form", &first).await;
    let sorted = world.pushed("list", &second).await;
    world.github.change(1, |it| {
        it.commit = fixed.clone();
        it.checks = passed();
    });
    world.github.change(2, |it| {
        it.commit = sorted.clone();
        it.threads[0].is_resolved = true;
    });
    // The user allows it in the project's own chat, by hand.
    let words = "From now on you may merge.";
    let answer = json!({ "action": "merge", "allowed": true, "words": words });
    let remember = json!({ "name": "mcp__skipper__set_standing_answer", "input": answer });
    world.plan(words, json!([remember]));
    let chats = world.client.app.chats.values();
    let mut chats = chats.filter(|chat| chat.task_id.is_none());
    let chat = chats.next().unwrap().id.clone();
    world.client.say(&chat, words).await;
    let is_allowed = |app: &App| !app.standing_answers.is_empty();
    world.client.until(is_allowed).await;
    let place = AnswerPlace::Project(project);
    assert_eq!(world.client.app.standing_answers[0].place, place);

    // It also goes on by itself after another restart, up to the clean-up.
    world.restart().await;
    let is_over = |app: &App| {
        let is_done = |task| app.tasks[task].status == TaskStatus::Done;
        let mut worktrees = app.worktrees.values();
        let is_clean = worktrees.all(|it| it.state == WorktreeState::Removed);
        is_done(&form) && is_done(&list) && is_clean
    };
    world.client.until(is_over).await;
    let merges = world.github.state().merges.clone();
    assert_eq!(merges.len(), 2);
    for commit in [&fixed, &sorted] {
        assert!(merges.iter().any(|merge| merge["sha"] == **commit));
    }
    // Each problem was fixed once.
    for branch in ["form", "list"] {
        let work = format!("main..{branch}");
        let commits = git(&world.origin, &["rev-list", "--count", &work]);
        assert_eq!(commits, "2");
    }
    for ticket in ["ONE-2", "ONE-3"] {
        world.is_ticket_in(ticket, "done").await;
    }
    assert_eq!(world.client.app.open_request(), None);
    assert!(world.client.app.decisions.is_empty());
}
