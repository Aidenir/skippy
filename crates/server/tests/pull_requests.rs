//! Pull requests of tasks, from the stand-in for GitHub all the way to an app.

mod common;
#[path = "common/github.rs"]
mod stand_in;

use std::path::Path;
use std::time::Duration;

use common::repository::{git, repository};
use common::{App, Client, TestServer};
use skipper_protocol::*;
use skipper_server::store::Store;
use stand_in::{CheckRun, Failure, HOST, Pull, StandIn};

struct Setting {
    github: StandIn,
    server: TestServer,
    client: Client,
    project: ProjectId,
    task: TaskId,
}

async fn begin() -> Setting {
    let github = StandIn::start();
    let server = TestServer::start_with_github(github.config());
    let device = server.pair().await;
    let mut client = server.connect(&device, App::default()).await;
    let folder = repository(Path::new(&server.folder()), "app");
    let url = format!("git@{HOST}:acme/app.git");
    git(&folder, &["remote", "set-url", "origin", &url]);
    let folder = folder.to_string_lossy().into_owned();
    let (project, _) = client.create_project("fake", vec![folder]).await;
    let mut set = Setting {
        github,
        server,
        client,
        project,
        task: TaskId(String::new()),
    };
    set.task = set.add_task("Add a form").await;
    set
}

impl Setting {
    async fn add_task(&mut self, title: &str) -> TaskId {
        let create = CreateTask {
            project_id: self.project.clone(),
            parent_id: None,
            title: title.into(),
            description: String::new(),
            ticket_id: None,
        };
        match self.client.command(Command::CreateTask(create)).await {
            CommandOutcome::TaskCreated(created) => created.task_id,
            other => panic!("{other:?}"),
        }
    }

    async fn add(&mut self, number: u32) -> PullRequestId {
        let add = AddPullRequest {
            task_id: self.task.clone(),
            url: format!("https://{HOST}/acme/app/pull/{number}"),
        };
        match self.client.command(Command::AddPullRequest(add)).await {
            CommandOutcome::PullRequestAdded(added) => added.pull_request_id,
            other => panic!("{other:?}"),
        }
    }

    async fn until(&mut self, id: &PullRequestId, is_so: impl Fn(&PullRequest) -> bool) {
        let find = |app: &App| app.pull_requests.get(id).is_some_and(&is_so);
        self.client.until(find).await;
    }

    async fn until_status(&mut self, status: TaskStatus) {
        let task = self.task.clone();
        let is_so = |app: &App| app.tasks[&task].status == status;
        self.client.until(is_so).await;
    }

    async fn merge(&mut self, id: &PullRequestId, commit: &str) -> CommandOutcome {
        let merge = MergePullRequest {
            pull_request_id: id.clone(),
            commit: commit.into(),
            method: MergeMethod::Squash,
        };
        self.client.command(Command::MergePullRequest(merge)).await
    }

    /// As if an agent had made the branch of the stand-in's pull requests for this task.
    fn has_worktree(&self, task: &TaskId) {
        let repository = self.client.app.repositories.values().next().unwrap();
        let worktree = Worktree {
            setup: None,
            id: WorktreeId("one".into()),
            project_id: self.project.clone(),
            task_id: Some(task.clone()),
            repository_id: repository.id.clone(),
            folder: format!("{}/topic", self.server.folder()),
            branch: "topic".into(),
            state: WorktreeState::Ready,
            // After the pull requests, so that they have to be added.
            created_at: self.client.app.tasks[&self.task].created_at,
        };
        let store = Store::open(&self.server.data_dir().join("skipper.db")).unwrap();
        store.write(|tx| tx.put_worktree(&worktree)).unwrap();
    }

    async fn allow_merging(&mut self, allowed: bool) {
        let answer = SetStandingAnswer {
            action: AskedFirst::Merge,
            place: AnswerPlace::Project(self.project.clone()),
            allowed,
        };
        let answered = self
            .client
            .command(Command::SetStandingAnswer(answer))
            .await;
        assert_eq!(answered, CommandOutcome::Done);
    }

    /// Long enough for Skipper to look at everything again.
    async fn has_merged_nothing(&mut self) {
        tokio::time::sleep(Duration::from_millis(2500)).await;
        assert!(self.github.state().merges.is_empty());
    }
}

fn is_merged(pull: &PullRequest) -> bool {
    let details = pull.details.as_ref();
    details.is_some_and(|details| details.state == PullRequestState::Merged)
}

fn blockers(pull: &PullRequest) -> Option<&[MergeBlocker]> {
    Some(&pull.details.as_ref()?.blockers)
}

fn failure(pull: &PullRequest) -> Option<&str> {
    match &pull.merge {
        Some(MergeProgress::Failed(failure)) => Some(&failure.message),
        _ => None,
    }
}

#[tokio::test]
async fn a_task_follows_its_pull_request_until_the_user_merges_it() {
    let mut set = begin().await;
    set.client
        .until(|app| {
            let github = app.service(ServiceId::GitHub).unwrap();
            github.state == ServiceState::Connected && github.account.as_deref() == Some("someone")
        })
        .await;
    set.github
        .change(1, |it| it.checks = vec![CheckRun::running("test")]);
    let id = set.add(1).await;
    set.until(&id, |pull| {
        blockers(pull) == Some(&[MergeBlocker::ChecksRunning])
    })
    .await;
    set.until_status(TaskStatus::InReview).await;

    // Nothing is merged on GitHub before the user says so, or while something is in
    // the way.
    set.github
        .change(1, |it| it.checks = vec![CheckRun::done("test", "FAILURE")]);
    assert_eq!(set.merge(&id, "commit-1").await, CommandOutcome::Done);
    set.until(&id, |pull| {
        failure(pull) == Some("It cannot be merged yet: a check failed.")
    })
    .await;
    set.github.change(1, |it| *it = Pull::default());
    set.until_status(TaskStatus::ReadyToMerge).await;
    assert!(set.github.state().merges.is_empty());

    let old = set.merge(&id, "commit-0").await;
    assert!(matches!(old, CommandOutcome::Failed(_)));
    assert_eq!(set.merge(&id, "commit-1").await, CommandOutcome::Done);
    set.until(&id, |pull| {
        let state = pull.details.as_ref().unwrap().state;
        state == PullRequestState::Merged && pull.merge.is_none()
    })
    .await;
    set.until_status(TaskStatus::Done).await;
    assert_eq!(set.github.state().merges.len(), 1);
}

#[tokio::test]
async fn finds_what_an_agent_opened_from_its_worktree() {
    let mut set = begin().await;
    // One that was opened by hand, for the same task.
    set.github.change(1, |it| it.branch = "by-hand".into());
    let registered = set.add(1).await;
    let folder = set.server.folder();
    let task = set.task.clone();
    let repository = set.client.app.repositories.values().next().unwrap().clone();
    let worktree = Worktree {
        setup: None,
        id: WorktreeId("one".into()),
        project_id: set.project.clone(),
        task_id: Some(task.clone()),
        repository_id: repository.id,
        folder,
        branch: "topic".into(),
        state: WorktreeState::Ready,
        // Before the stand-in's pull requests are opened.
        created_at: 0,
    };
    let store = Store::open(&set.server.data_dir().join("skipper.db")).unwrap();
    // Another task wanted the same branch before, and did not get it.
    let create = Command::CreateTask(CreateTask {
        project_id: set.project.clone(),
        parent_id: None,
        title: "Unlucky".into(),
        description: String::new(),
        ticket_id: None,
    });
    let CommandOutcome::TaskCreated(other) = set.client.command(create).await else {
        panic!("the task was not created");
    };
    let failed = Worktree {
        id: WorktreeId("before-one".into()),
        task_id: Some(other.task_id),
        folder: format!("{}/failed", worktree.folder),
        state: WorktreeState::Failed(WorktreeFailure {
            message: "It did not work.".into(),
        }),
        ..worktree.clone()
    };
    store.write(|tx| tx.put_worktree(&failed)).unwrap();
    store.write(|tx| tx.put_worktree(&worktree)).unwrap();

    set.github.change(2, |_| {});
    set.client
        .until(|app| {
            let mut pulls = app.pull_requests.values();
            pulls.any(|it| it.number == 2 && it.details.is_some())
        })
        .await;
    assert_eq!(set.client.app.pull_requests.len(), 2);
    for pull in set.client.app.pull_requests.values() {
        assert_eq!(pull.task_id.as_ref(), Some(&task));
    }
    assert!(set.client.app.pull_requests.contains_key(&registered));
}

#[tokio::test]
async fn a_merge_outside_skipper_does_not_go_unnoticed() {
    let mut set = begin().await;
    set.github.change(1, |_| {});
    let id = set.add(1).await;
    set.until(&id, |pull| blockers(pull) == Some(&[])).await;
    set.github.change(1, |it| {
        it.state = "MERGED";
        it.merged = Some(("other", "2026-12-30T12:00:00Z"));
    });
    set.until(&id, |pull| pull.outside_merge.is_some()).await;
    let outside = set.client.app.pull_requests[&id].outside_merge.clone();
    let expected = OutsideMerge {
        account: Some("other".into()),
        at: 1_798_632_000_000,
    };
    assert_eq!(outside, Some(expected));
    set.until_status(TaskStatus::Done).await;

    let seen = Command::DismissOutsideMerge(DismissOutsideMerge {
        pull_request_id: id.clone(),
    });
    assert_eq!(set.client.command(seen).await, CommandOutcome::Done);
    set.until(&id, |pull| pull.outside_merge.is_none()).await;

    // An agent can also be faster than Skipper, but one from before the task is no news.
    let created = set.client.app.tasks[&set.task].created_at;
    assert!(created > 1_798_632_000_000);
    for (number, at, is_news) in [
        (2, "2100-01-01T00:00:00Z", true),
        (3, "2026-12-30T10:00:00Z", false),
    ] {
        set.github.change(number, |it| {
            it.commit = format!("commit-of-{number}");
            it.state = "MERGED";
            it.merged = Some(("someone", at));
        });
        let id = set.add(number as u32).await;
        set.until(&id, |pull| pull.details.is_some()).await;
        let pull = &set.client.app.pull_requests[&id];
        assert_eq!(pull.outside_merge.is_some(), is_news, "{number}");
    }
}

#[tokio::test]
async fn a_lost_answer_does_not_make_a_merge_look_foreign() {
    let mut set = begin().await;
    set.github.change(1, |_| {});
    let id = set.add(1).await;
    set.until(&id, |pull| blockers(pull) == Some(&[])).await;
    // GitHub merges, and then Skipper hears nothing more for a while.
    set.github.state().breaks_after_merge = true;
    assert_eq!(set.merge(&id, "commit-1").await, CommandOutcome::Done);
    set.until(&id, |pull| {
        matches!(pull.merge, Some(MergeProgress::Failed(_)))
    })
    .await;
    set.github.state().failures.clear();
    set.until(&id, |pull| {
        let state = pull.details.as_ref().unwrap().state;
        state == PullRequestState::Merged
    })
    .await;
    assert_eq!(set.client.app.pull_requests[&id].outside_merge, None);
}

#[tokio::test]
async fn a_merge_that_never_reached_github_hides_nothing() {
    let mut set = begin().await;
    set.github.change(1, |_| {});
    let id = set.add(1).await;
    set.until(&id, |pull| blockers(pull) == Some(&[])).await;
    let broken = Failure {
        status: 502,
        headers: "",
        message: "Bad gateway",
    };
    set.github.state().failures = vec![("/", broken)];
    assert_eq!(set.merge(&id, "commit-1").await, CommandOutcome::Done);
    set.until(&id, |pull| failure(pull).is_some()).await;
    let pull = &set.client.app.pull_requests[&id];
    assert!(failure(pull).unwrap().contains("cannot be reached"));
    assert!(set.github.state().merges.is_empty());

    // Someone else merges the same commit.
    set.github.change(1, |it| {
        it.state = "MERGED";
        it.merged = Some(("other", "2026-12-30T12:00:00Z"));
    });
    set.github.state().failures.clear();
    set.until(&id, |pull| pull.outside_merge.is_some()).await;
}

#[tokio::test]
async fn merges_by_itself_once_the_user_has_allowed_it() {
    let mut set = begin().await;
    set.has_worktree(&set.task);
    set.github.change(1, |_| {});
    let id = set.add(1).await;
    set.until_status(TaskStatus::ReadyToMerge).await;
    set.has_merged_nothing().await;

    // Allowed, but something is still in the way.
    set.github
        .change(1, |it| it.checks = vec![CheckRun::running("test")]);
    set.until(&id, |pull| {
        blockers(pull) == Some(&[MergeBlocker::ChecksRunning])
    })
    .await;
    set.allow_merging(true).await;
    set.has_merged_nothing().await;
    assert_eq!(set.client.app.pull_requests[&id].merge, None);

    // Taken back before it was ready.
    set.allow_merging(false).await;
    set.github.change(1, |it| *it = Pull::default());
    set.until_status(TaskStatus::ReadyToMerge).await;
    set.has_merged_nothing().await;

    set.allow_merging(true).await;
    set.until(&id, is_merged).await;
    set.until_status(TaskStatus::Done).await;
    let pull = &set.client.app.pull_requests[&id];
    assert_eq!((&pull.merge, &pull.outside_merge), (&None, &None));
    assert_eq!(set.github.state().merges.len(), 1);
}

#[tokio::test]
async fn does_not_merge_by_itself_while_the_agent_is_not_done() {
    let mut set = begin().await;
    set.has_worktree(&set.task);
    let start = Command::StartTask(StartTask {
        task_id: set.task.clone(),
        agent_id: None,
    });
    let CommandOutcome::ChatCreated(created) = set.client.command(start).await else {
        panic!("the task did not start");
    };
    let chat = created.chat_id;
    // It waits until the user trusts the repository.
    let asks = |app: &App| app.chats[&chat].status == ChatStatus::NeedsYou;
    set.client.until(asks).await;
    set.allow_merging(true).await;
    set.github.change(1, |_| {});
    let id = set.add(1).await;
    set.until(&id, |pull| blockers(pull) == Some(&[])).await;
    set.has_merged_nothing().await;
    // Archiving the chat does not end the agent's work.
    let archive = Command::ArchiveChat(ArchiveChat {
        chat_id: chat.clone(),
        archived: true,
    });
    assert_eq!(set.client.command(archive).await, CommandOutcome::Done);
    set.has_merged_nothing().await;

    let repository = set.client.app.repositories.keys().next().unwrap().clone();
    let trust = Command::TrustRepository(TrustRepository {
        repository_id: repository,
        trusted: true,
    });
    assert_eq!(set.client.command(trust).await, CommandOutcome::Done);
    set.until(&id, is_merged).await;
}

#[tokio::test]
async fn leaves_pull_requests_from_outside_to_the_user() {
    let mut set = begin().await;
    set.has_worktree(&set.task);
    set.allow_merging(true).await;
    set.github
        .change(1, |it| it.copy = Some((false, Some("READ"))));
    let id = set.add(1).await;
    set.until(&id, |pull| {
        blockers(pull) == Some(&[MergeBlocker::FromOutside])
    })
    .await;
    set.has_merged_nothing().await;
}

#[tokio::test]
async fn only_merges_by_itself_what_was_made_for_the_task() {
    let mut set = begin().await;
    set.allow_merging(true).await;
    // A colleague opened one of them.
    set.github.change(1, |it| it.by_teammate = true);
    set.github.change(2, |_| {});
    let theirs = set.add(1).await;
    let own = set.add(2).await;
    for id in [&theirs, &own] {
        set.until(id, |pull| blockers(pull) == Some(&[])).await;
    }
    // Neither the user's own branches nor those of other tasks count.
    set.has_merged_nothing().await;
    let other = set.add_task("Something else").await;
    set.has_worktree(&other);
    set.has_merged_nothing().await;

    set.has_worktree(&set.task);
    set.until(&own, is_merged).await;
    tokio::time::sleep(Duration::from_millis(2500)).await;
    assert_eq!(set.github.state().merges.len(), 1);
    assert!(!is_merged(&set.client.app.pull_requests[&theirs]));
}

#[tokio::test]
async fn a_merge_that_github_refuses_is_tried_by_itself_once() {
    let mut set = begin().await;
    set.has_worktree(&set.task);
    set.github.change(1, |_| {});
    let refused = Failure {
        status: 405,
        headers: "",
        message: "Merging is not allowed",
    };
    set.github.state().failures = vec![("/repos/acme/app/pulls/1/merge", refused)];
    set.allow_merging(true).await;
    let id = set.add(1).await;
    set.until(&id, |pull| failure(pull).is_some()).await;
    set.github.state().failures.clear();
    set.has_merged_nothing().await;
    assert!(failure(&set.client.app.pull_requests[&id]).is_some());

    // New commits are worth another try, once all of their checks could start.
    set.github.change(1, |it| it.commit = "commit-2".into());
    set.until(&id, |pull| {
        let details = pull.details.as_ref().unwrap();
        details.commit == "commit-2" && details.blockers.is_empty()
    })
    .await;
    assert!(set.github.state().merges.is_empty());
    set.until(&id, is_merged).await;
}

#[tokio::test]
async fn waits_when_github_cannot_be_reached() {
    let mut set = begin().await;
    set.has_worktree(&set.task);
    set.github.change(1, |_| {});
    let id = set.add(1).await;
    set.until(&id, |pull| blockers(pull) == Some(&[])).await;
    let broken = Failure {
        status: 502,
        headers: "",
        message: "Bad gateway",
    };
    set.github.state().failures = vec![("/", broken)];
    set.allow_merging(true).await;
    set.has_merged_nothing().await;
    assert_eq!(failure(&set.client.app.pull_requests[&id]), None);
    set.github.state().failures.clear();
    set.until(&id, is_merged).await;
}

#[tokio::test]
async fn shows_whether_the_main_branch_is_protected() {
    let mut set = begin().await;
    let rule = |app: &App| app.repositories.values().next().unwrap().main_branch;
    set.client.until(|app| rule(app).is_some()).await;
    assert_eq!(rule(&set.client.app), Some(MainBranchRule::Unprotected));
}

#[tokio::test]
async fn says_what_is_wrong_with_the_connection() {
    let mut set = begin().await;
    let id = set.add(7).await;
    set.until(&id, |pull| pull.problem.is_some()).await;
    set.github.change(7, |_| {});
    set.until(&id, |pull| pull.problem.is_none() && pull.details.is_some())
        .await;

    let rejected = Failure {
        status: 401,
        headers: "",
        message: "Bad credentials",
    };
    set.github.state().failures = vec![("/", rejected)];
    let state = |app: &App| app.service(ServiceId::GitHub).unwrap().state.clone();
    set.client
        .until(|app| state(app) == ServiceState::SignInRejected)
        .await;
    // What was known stays.
    assert!(set.client.app.pull_requests[&id].details.is_some());
    set.github.state().failures.clear();
    set.client
        .until(|app| state(app) == ServiceState::Connected)
        .await;
}

#[tokio::test]
async fn an_old_wish_to_merge_is_not_carried_out() {
    let mut set = begin().await;
    set.github.change(1, |_| {});
    let id = set.add(1).await;
    set.until(&id, |pull| blockers(pull) == Some(&[])).await;
    set.server.kill();
    // As if the server had been killed right after the user's command, an hour ago.
    let store = Store::open(&set.server.data_dir().join("skipper.db")).unwrap();
    let merge = MergePullRequest {
        pull_request_id: id.clone(),
        commit: "commit-1".into(),
        method: MergeMethod::Squash,
    };
    let hour_ago = skipper_server::store::now() - 60 * 60 * 1000;
    let outcome = store.write_at(hour_ago, |tx| tx.merge_pull_request(&merge));
    assert_eq!(outcome.unwrap(), CommandOutcome::Done);
    drop(store);

    set.server.restart();
    let device = set.server.pair().await;
    set.client = set.server.connect(&device, App::default()).await;
    set.until(&id, |pull| failure(pull).is_some()).await;
    assert!(set.github.state().merges.is_empty());
}

// The stand-in has to answer while the test waits for the command line.
#[tokio::test(flavor = "multi_thread")]
async fn stays_with_one_account_until_the_user_changes_it() {
    let mut set = begin().await;
    let account = |app: &App| app.service(ServiceId::GitHub).unwrap().account.clone();
    set.client
        .until(|app| account(app).as_deref() == Some("someone"))
        .await;

    // The other account could see it, but may be for things that do not belong here.
    set.github.switch_account("other");
    set.github.state().only_for = Some("other");
    set.github.change(1, |_| {});
    let id = set.add(1).await;
    let hidden = "GitHub does not show it to someone, the account that this server uses.";
    set.until(&id, |pull| pull.problem.as_deref() == Some(hidden))
        .await;
    set.server.restart();
    let device = set.server.pair().await;
    set.client = set.server.connect(&device, App::default()).await;
    set.github.state().requests.clear();
    while set.github.state().requests.len() < 5 {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    let only = |name: &str| std::collections::BTreeSet::from([name.to_owned()]);
    assert_eq!(set.github.state().accounts, only("someone"));

    let choose = |name| {
        let arguments = ["github-account", "--github-host", HOST, name];
        set.server.command_line(&arguments)
    };
    assert_eq!(choose("nobody"), None);
    assert_eq!(choose("other").as_deref(), Some("other"));
    set.until(&id, |pull| pull.problem.is_none() && pull.details.is_some())
        .await;
    set.client
        .until(|app| account(app).as_deref() == Some("other"))
        .await;
    // Merging uses it too.
    set.github.state().accounts.clear();
    assert_eq!(set.merge(&id, "commit-1").await, CommandOutcome::Done);
    set.until_status(TaskStatus::Done).await;
    assert_eq!(set.github.state().accounts, only("other"));
}

/// Follows a real pull request until it is merged, and says what it sees. It merges it
/// as soon as nothing stands in the way, so use a repository that is only for tests.
#[tokio::test]
#[ignore = "merges a real pull request"]
async fn follows_and_merges_a_real_pull_request() {
    let variable = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("set {name}"));
    let name = variable("SKIPPER_TEST_REPOSITORY");
    let branch = variable("SKIPPER_TEST_BRANCH");
    // "command", "itself" once it is allowed, or "nobody" to merge it on GitHub by hand.
    let merges = std::env::var("SKIPPER_TEST_MERGES").unwrap_or_else(|_| "command".into());
    let server = TestServer::start_with_real_github();
    let device = server.pair().await;
    if let Ok(account) = std::env::var("SKIPPER_TEST_ACCOUNT") {
        let used = server.command_line(&["github-account", &account]);
        println!("account: {}", used.expect("gh is not signed in to it"));
    }
    let mut client = server.connect(&device, App::default()).await;
    let folder = repository(Path::new(&server.folder()), "app");
    let url = format!("git@github.com:{name}.git");
    git(&folder, &["remote", "set-url", "origin", &url]);
    let folder = folder.to_string_lossy().into_owned();
    let (project, chat) = client.create_project("fake", vec![folder.clone()]).await;
    let create = Command::CreateTask(CreateTask {
        project_id: project.clone(),
        parent_id: None,
        title: "Try it on GitHub".into(),
        description: String::new(),
        ticket_id: None,
    });
    let CommandOutcome::TaskCreated(TaskCreated { task_id }) = client.command(create).await else {
        panic!("there is no task");
    };
    if merges == "itself" {
        let answer = Command::SetStandingAnswer(SetStandingAnswer {
            action: AskedFirst::Merge,
            place: AnswerPlace::Project(project.clone()),
            allowed: true,
        });
        assert_eq!(client.command(answer).await, CommandOutcome::Done);
    }
    let store = Store::open(&server.data_dir().join("skipper.db")).unwrap();
    let worktree = Worktree {
        setup: None,
        id: WorktreeId("one".into()),
        project_id: project,
        task_id: Some(task_id.clone()),
        repository_id: client.app.repositories.keys().next().unwrap().clone(),
        folder,
        branch,
        state: WorktreeState::Ready,
        created_at: 0,
    };
    store.write(|tx| tx.put_worktree(&worktree)).unwrap();
    if merges == "itself" {
        // With an agent, so that automatic fixes have someone to turn to. It is a fake one,
        // so whoever runs this has to push what it is asked for.
        for repository_id in client.app.repositories.keys().cloned().collect::<Vec<_>>() {
            let trust = Command::TrustRepository(TrustRepository {
                repository_id,
                trusted: true,
            });
            assert_eq!(client.command(trust).await, CommandOutcome::Done);
        }
        let start = Command::StartTask(StartTask {
            task_id: task_id.clone(),
            agent_id: None,
        });
        let started = client.command(start).await;
        assert!(matches!(started, CommandOutcome::ChatCreated(_)));
    }

    let start = std::time::Instant::now();
    let mut told = std::collections::HashSet::new();
    let mut last = String::new();
    let mut asked = false;
    while client.app.tasks[&task_id].status != TaskStatus::Done {
        assert!(start.elapsed().as_secs() < 30 * 60, "it took too long");
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        // The answer brings the news with it.
        client.stored(&chat).await;
        // The fake agent takes some words in a message as an order to ask for something.
        if client.app.open_request().is_some() {
            client.answer(common::allow()).await;
        }
        for item in client.app.items.values() {
            if let ItemContent::UserMessage(message) = &item.content
                && told.insert(item.id.clone())
            {
                let at = start.elapsed().as_secs();
                println!("{at:4} s: an agent was told: {}", message.text);
            }
        }
        let status = client.app.tasks[&task_id].status;
        let Some(pull) = client.app.pull_requests.values().next().cloned() else {
            continue;
        };
        let details = pull.details.as_ref();
        let seen = format!(
            "{status:?}, {:?} {:?}, blockers {:?}, merge {:?}, problem {:?}, outside {:?}, fix {:?}",
            details.map(|details| details.commit.get(..7)),
            details.map(|details| details.state),
            details.map(|details| &details.blockers),
            pull.merge,
            pull.problem,
            pull.outside_merge,
            pull.fix,
        );
        if details.is_some() && last.is_empty() {
            let place = ChangesPlace::PullRequest(pull.id.clone());
            let list = Query::ChangedFiles(ChangedFilesQuery {
                place: place.clone(),
            });
            let QueryOutcome::ChangedFiles(found) = client.query(list).await else {
                panic!("no changes");
            };
            for file in found.files {
                let path = file.path;
                let one = Query::FileChange(FileChangeQuery {
                    place: place.clone(),
                    path: path.clone(),
                });
                println!("{path}: {:?}", client.query(one).await);
            }
        }
        if seen != last {
            println!("{:4} s: {seen}", start.elapsed().as_secs());
            last = seen;
        }
        if let Some(details) = details
            && details.blockers.is_empty()
            && details.state == PullRequestState::Open
            && !asked
            && merges == "command"
        {
            asked = true;
            let merge = Command::MergePullRequest(MergePullRequest {
                pull_request_id: pull.id.clone(),
                commit: details.commit.clone(),
                method: details.merge_methods[0],
            });
            assert_eq!(client.command(merge).await, CommandOutcome::Done);
        }
    }
    println!("{:4} s: the task is done", start.elapsed().as_secs());
    for pull in client.app.pull_requests.values() {
        println!("merged outside Skipper: {:?}", pull.outside_merge);
    }
    for repository in client.app.repositories.values() {
        println!("main branch: {:?}", repository.main_branch);
    }
}

#[tokio::test]
async fn an_app_reads_what_changed_in_a_pull_request() {
    let mut set = begin().await;
    let empty = "e69de29bb2d1d6434b8b29ae775ad8c2e48c5391";
    let file = |name: &str, status: &str, sha: &str, lines: (u32, u32), patch: Option<&str>| {
        let mut file = serde_json::json!({
            "sha": sha, "filename": name, "status": status,
            "additions": lines.0, "deletions": lines.1, "changes": lines.0 + lines.1,
        });
        if let Some(patch) = patch {
            file["patch"] = patch.into();
        }
        if status == "renamed" {
            file["previous_filename"] = "old.txt".into();
        }
        file
    };
    let long = format!("@@ -0,0 +1,60000 @@\n{}", "+123456789\n".repeat(60_000));
    set.github.change(1, |it| {
        it.files = vec![
            file(
                "text.txt",
                "modified",
                "1",
                (1, 1),
                Some("@@ -1 +1 @@\n-a\n+b"),
            ),
            file("large.txt", "added", "2", (90_000, 0), None),
            file("long.txt", "added", "6", (60_000, 0), Some(&long)),
            file("image.png", "added", "3", (0, 0), None),
            file("empty.txt", "added", empty, (0, 0), None),
            file("new.txt", "renamed", "4", (0, 0), None),
        ];
        for number in 0..100 {
            it.files.push(file(
                &format!("x/{number:03}"),
                "removed",
                "5",
                (0, 1),
                None,
            ));
        }
    });
    let id = set.add(1).await;
    set.until(&id, |pull| pull.details.is_some()).await;
    let place = ChangesPlace::PullRequest(id.clone());
    let list = Query::ChangedFiles(ChangedFilesQuery {
        place: place.clone(),
    });
    let QueryOutcome::ChangedFiles(found) = set.client.query(list.clone()).await else {
        panic!("no files");
    };
    assert_eq!((found.files.len(), found.has_more), (106, false));
    assert_eq!(found.files[0].path, "empty.txt");
    let image = &found.files[1];
    assert_eq!(
        (image.path.as_str(), image.added_lines),
        ("image.png", None)
    );
    let renamed = &found.files[4];
    assert_eq!(renamed.old_path.as_deref(), Some("old.txt"));
    assert_eq!(renamed.kind, FileChangeKind::Renamed);

    // Reading one file after the other asks GitHub nothing more.
    set.github.take_requests();
    let nothing = FileChangeContent::Text(TextChange { hunks: Vec::new() });
    for (path, expected) in [
        ("large.txt", Some(FileChangeContent::TooLarge)),
        ("long.txt", Some(FileChangeContent::TooLarge)),
        ("image.png", Some(FileChangeContent::Binary)),
        ("empty.txt", Some(nothing.clone())),
        ("new.txt", Some(nothing)),
        ("text.txt", None),
    ] {
        let query = Query::FileChange(FileChangeQuery {
            place: place.clone(),
            path: path.into(),
        });
        let QueryOutcome::FileChange(change) = set.client.query(query).await else {
            panic!("{path} is missing");
        };
        match (expected, change.content) {
            (Some(expected), content) => assert_eq!(content, expected, "{path}"),
            (None, FileChangeContent::Text(change)) => assert_eq!(change.hunks[0].lines.len(), 2),
            (None, other) => panic!("{other:?}"),
        }
    }
    let (requests, _) = set.github.take_requests();
    assert!(!requests.iter().any(|request| request.contains("/files")));

    // Others can merge a part of it, and then it shrinks without a new commit.
    set.github.change(1, |it| it.files.truncate(2));
    let QueryOutcome::ChangedFiles(found) = set.client.query(list.clone()).await else {
        panic!("no files");
    };
    assert_eq!(found.files.len(), 2);

    // A new commit is read again.
    set.github.change(1, |it| {
        it.commit = "commit-2".into();
        it.files.truncate(1);
    });
    set.until(&id, |pull| {
        pull.details.as_ref().unwrap().commit == "commit-2"
    })
    .await;
    let QueryOutcome::ChangedFiles(found) = set.client.query(list.clone()).await else {
        panic!("no files");
    };
    assert_eq!(found.files.len(), 1);
}
