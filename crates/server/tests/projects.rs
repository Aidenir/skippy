//! Projects, tasks and worktrees, with fake agents and real git repositories.

mod common;

use std::path::Path;

use common::agent_tools::{call_tool, tools_key};
use common::repository::{git, repository};
use common::{App, Client, TestServer};
use serde_json::{Value, json};
use skipper_protocol::*;
use skipper_server::agent_tools::{ToolCall, ToolResult};
use skipper_server::plan_limits::LimitsAnswer;
use tokio::io::AsyncWriteExt;
use tokio::net::UnixStream;

struct Setting {
    server: TestServer,
    device: common::TestDevice,
    client: Client,
    project: ProjectId,
    chat: ChatId,
    calls: u32,
}

async fn begin(repositories: &[&str]) -> Setting {
    let server = TestServer::start(5);
    let device = server.pair().await;
    let mut client = server.connect(&device, App::default()).await;
    let place = std::path::PathBuf::from(server.folder());
    let folders = repositories
        .iter()
        .map(|name| repository(&place, name).to_string_lossy().into_owned())
        .collect();
    let (project, chat) = client.create_project("fake", folders).await;
    Setting {
        server,
        device,
        client,
        project,
        chat,
        calls: 0,
    }
}

impl Setting {
    async fn trust(&mut self, trusted: bool) {
        for id in self
            .client
            .app
            .repositories
            .keys()
            .cloned()
            .collect::<Vec<_>>()
        {
            let trust = TrustRepository {
                repository_id: id,
                trusted,
            };
            let outcome = self.client.command(Command::TrustRepository(trust)).await;
            assert_eq!(outcome, CommandOutcome::Done);
        }
    }

    async fn set_up(&mut self, command: Option<&str>) -> CommandOutcome {
        let set = SetRepositorySetup {
            repository_id: only(&self.client.app.repositories).id,
            command: command.map(str::to_owned),
        };
        let outcome = self.client.command(Command::SetRepositorySetup(set)).await;
        if outcome == CommandOutcome::Done {
            let expected = command.map(str::trim).filter(|command| !command.is_empty());
            let is_set = |app: &App| only(&app.repositories).setup.as_deref() == expected;
            self.client.until(is_set).await;
        }
        outcome
    }

    /// Adds a repository that is on GitHub as `example/website`.
    async fn add_website(&mut self) -> String {
        let folder = repository(Path::new(&self.server.folder()), "on-github");
        let url = "git@github.com:Example/website.git";
        git(&folder, &["remote", "set-url", "origin", url]);
        let add = AddRepository {
            project_id: self.project.clone(),
            folder: folder.to_string_lossy().into_owned(),
        };
        let outcome = self.client.command(Command::AddRepository(add)).await;
        assert!(matches!(outcome, CommandOutcome::RepositoryAdded(_)));
        self.client.until(|app| app.repositories.len() == 1).await;
        self.trust(true).await;
        only(&self.client.app.repositories).folder
    }

    async fn add_task(&mut self, title: &str) -> TaskId {
        self.add_subtask(None, title).await
    }

    async fn add_subtask(&mut self, parent: Option<&TaskId>, title: &str) -> TaskId {
        let create = CreateTask {
            project_id: self.project.clone(),
            parent_id: parent.cloned(),
            title: title.into(),
            description: "What to do".into(),
            ticket_id: None,
        };
        match self.client.command(Command::CreateTask(create)).await {
            CommandOutcome::TaskCreated(created) => created.task_id,
            other => panic!("{other:?}"),
        }
    }

    async fn start(&mut self, task: &TaskId) -> CommandOutcome {
        let start = StartTask {
            task_id: task.clone(),
            agent_id: None,
        };
        self.client.command(Command::StartTask(start)).await
    }

    /// Adds a task, starts it, and waits until its agent has nothing left to do.
    async fn worked_on(&mut self, title: &str) -> (TaskId, ChatId) {
        let task = self.add_task(title).await;
        let CommandOutcome::ChatCreated(created) = self.start(&task).await else {
            panic!("the task did not start");
        };
        self.client
            .until(|app| app.tasks[&task].status == TaskStatus::Paused)
            .await;
        (task, created.chat_id)
    }

    fn key(&self, chat: &ChatId) -> String {
        tools_key(&self.server, chat)
    }

    async fn tool(&mut self, key: &str, tool: &str, arguments: Value) -> ToolResult {
        self.calls += 1;
        let call = ToolCall {
            key: key.into(),
            id: self.calls.to_string(),
            tool: tool.into(),
            arguments,
        };
        self.call(&call).await
    }

    async fn call(&self, call: &ToolCall) -> ToolResult {
        call_tool(&self.server, call).await
    }

    async fn close(&mut self, task: &TaskId, closed: Option<TaskClosure>) {
        let close = CloseTask {
            task_id: task.clone(),
            closed,
        };
        let outcome = self.client.command(Command::CloseTask(close)).await;
        assert_eq!(outcome, CommandOutcome::Done);
    }
}

fn only<K: Ord, V: Clone>(map: &std::collections::BTreeMap<K, V>) -> V {
    assert_eq!(map.len(), 1);
    map.values().next().unwrap().clone()
}

#[tokio::test]
async fn no_agent_starts_before_the_user_trusts_the_repository() {
    let mut set = begin(&["website"]).await;
    let chat = set.chat.clone();
    let repository = only(&set.client.app.repositories);
    assert_eq!(repository.trust, RepositoryTrust::Undecided);
    assert_eq!(repository.name, "website");

    set.client.say(&chat, "Build a form").await;
    let status = set.client.app.status(&chat);
    assert_eq!(status, ChatStatus::NeedsYou);
    // Named after the first message.
    assert_eq!(set.client.app.projects[&set.project].title, "Build a form");
    // The decision also holds after a restart.
    set.server.restart();
    let agents = set.server.data_dir().join("agents");
    let device = set.server.pair().await;
    set.client = set.server.connect(&device, App::default()).await;
    assert_eq!(std::fs::read_dir(&agents).unwrap().count(), 0);

    set.trust(true).await;
    set.client.until_idle(&chat).await;
    assert_eq!(set.client.app.said().len(), 1);
}

#[tokio::test]
async fn a_task_is_worked_on_in_its_own_worktree() {
    let mut set = begin(&["website", "server"]).await;
    set.trust(true).await;
    let (task, chat) = set.worked_on("Add a form").await;
    assert_eq!(set.client.app.tasks[&task].status, TaskStatus::Paused);
    let again = set.start(&task).await;
    assert!(matches!(again, CommandOutcome::Failed(_)));

    let key = set.key(&chat);
    let made = set
        .tool(&key, "create_worktree", json!({ "repository": "website" }))
        .await;
    assert!(!made.is_error, "{}", made.text);
    let worktree = set.client.worktree_in(&task, WorktreeState::Ready).await;
    assert!(made.text.contains(&worktree.folder));
    assert!(worktree.branch.starts_with("add-a-form-"));
    let folder = Path::new(&worktree.folder);
    // Inside the folder the agent can edit freely.
    assert!(folder.starts_with(&set.client.app.chats[&chat].folder));
    assert!(folder.join("README.md").exists());

    // Asking again gives the same one, and an unknown repository none.
    let same = set
        .tool(&key, "create_worktree", json!({ "repository": "website" }))
        .await;
    assert_eq!(same, made);
    let unknown = set
        .tool(&key, "create_worktree", json!({ "repository": "other" }))
        .await;
    assert!(unknown.is_error && unknown.text.contains("website, server"));

    std::fs::write(folder.join("form.html"), "<form>").unwrap();
    let changes = |id: &WorktreeId| {
        Query::ChangedFiles(ChangedFilesQuery {
            place: ChangesPlace::Worktree(id.clone()),
        })
    };
    let answer = set.client.query(changes(&worktree.id)).await;
    let QueryOutcome::ChangedFiles(found) = answer else {
        panic!("{answer:?}");
    };
    assert_eq!(found.files.len(), 1);
    assert_eq!(found.files[0].path, "form.html");
    let unknown = set.client.query(changes(&WorktreeId("x".into()))).await;
    assert!(matches!(unknown, QueryOutcome::Failed(_)));

    // Closed with a file that is not committed: nothing gets lost.
    set.close(&task, Some(TaskClosure::Done)).await;
    let kept = |state: &WorktreeState| matches!(state, WorktreeState::Kept(_));
    set.client
        .until(|app| kept(&app.worktrees[&worktree.id].state))
        .await;
    let WorktreeState::Kept(kept) = &set.client.app.worktrees[&worktree.id].state else {
        unreachable!();
    };
    assert_eq!(kept.message, "It has 1 changed file that is not committed.");
    assert!(folder.join("form.html").exists());

    // Opened again, pushed, and closed: now it goes.
    set.close(&task, None).await;
    set.client.worktree_in(&task, WorktreeState::Ready).await;
    git(folder, &["add", "."]);
    git(folder, &["commit", "-q", "-m", "Add a form"]);
    git(folder, &["push", "-q", "origin", "HEAD"]);
    set.close(&task, Some(TaskClosure::Done)).await;
    set.client.worktree_in(&task, WorktreeState::Removed).await;
    assert!(!folder.exists());
}

#[tokio::test]
async fn repositories_with_the_same_name_get_their_own_folders() {
    let mut set = begin(&["a/website", "b/website"]).await;
    set.trust(true).await;
    let (task, chat) = set.worked_on("Add a form").await;
    let key = set.key(&chat);
    let folders: Vec<_> = set.client.app.repositories.values().cloned().collect();
    assert_eq!(folders.len(), 2);
    // Both are asked for before either has been made.
    let ask = |id: &str, repository: &Repository| ToolCall {
        key: key.clone(),
        id: id.into(),
        tool: "create_worktree".into(),
        arguments: json!({ "repository": repository.folder }),
    };
    let (first, second) = (ask("first", &folders[0]), ask("second", &folders[1]));
    let (first, second) = tokio::join!(set.call(&first), set.call(&second));
    assert!(!first.is_error && !second.is_error);
    set.client
        .until(|app| {
            let ready = |tree: &&Worktree| tree.state == WorktreeState::Ready;
            app.worktrees.values().filter(ready).count() == 2
        })
        .await;
    for worktree in set.client.app.worktrees.values() {
        assert_eq!(worktree.task_id.as_ref(), Some(&task));
        let ask = ["rev-parse", "--path-format=absolute", "--git-common-dir"];
        let main = git(Path::new(&worktree.folder), &ask);
        let repository = &set.client.app.repositories[&worktree.repository_id];
        assert_eq!(main, format!("{}/.git", repository.folder));
    }
}

#[tokio::test]
async fn files_are_read_only_from_the_folder_that_skipper_made() {
    let mut set = begin(&["website"]).await;
    set.trust(true).await;
    let (task, chat) = set.worked_on("Add a form").await;
    let key = set.key(&chat);
    let made = set
        .tool(&key, "create_worktree", json!({ "repository": "website" }))
        .await;
    assert!(!made.is_error, "{}", made.text);
    let worktree = set.client.worktree_in(&task, WorktreeState::Ready).await;
    let folder = Path::new(&worktree.folder).to_owned();
    std::fs::write(folder.join("notes.txt"), "mine").unwrap();
    let place = FilesPlace::Worktree(worktree.id.clone());
    let read = Query::ReadFile(ReadFileQuery {
        place: place.clone(),
        path: "notes.txt".into(),
    });
    let list = Query::ListFolder(ListFolderQuery {
        place: place.clone(),
        path: String::new(),
    });
    let save = Command::SaveFile(SaveFile {
        place,
        path: "new.txt".into(),
        text: "new".into(),
        version: None,
    });
    let found = set.client.query(read.clone()).await;
    assert!(matches!(found, QueryOutcome::File(FileContent::Text(_))));
    let in_chat = Query::ReadFile(ReadFileQuery {
        place: FilesPlace::Chat(chat.clone()),
        path: "website/notes.txt".into(),
    });
    let found = set.client.query(in_chat).await;
    assert!(matches!(found, QueryOutcome::File(FileContent::Text(_))));

    // An agent puts a link in the place of the worktree, or of the task's folder around it.
    let outside = Path::new(&set.server.folder()).join("outside");
    std::fs::create_dir_all(outside.join("website")).unwrap();
    std::fs::write(outside.join("notes.txt"), "secret").unwrap();
    std::fs::write(outside.join("website/notes.txt"), "secret").unwrap();
    let around = folder.parent().unwrap();
    for (replaced, target) in [(folder.as_path(), &outside), (around, &outside)] {
        let aside = replaced.with_extension("aside");
        std::fs::rename(replaced, &aside).unwrap();
        std::os::unix::fs::symlink(target, replaced).unwrap();
        for query in [read.clone(), list.clone()] {
            let refused = set.client.query(query).await;
            assert!(matches!(refused, QueryOutcome::Failed(_)), "{refused:?}");
        }
        let refused = set.client.command(save.clone()).await;
        assert!(matches!(refused, CommandOutcome::Failed(_)), "{refused:?}");
        std::fs::remove_file(replaced).unwrap();
        std::fs::rename(&aside, replaced).unwrap();
    }
    assert!(!outside.join("new.txt").exists());
    assert!(!outside.join("website/new.txt").exists());
    let found = set.client.query(read).await;
    assert!(matches!(found, QueryOutcome::File(FileContent::Text(_))));
}

/// Waits until the worktree is kept with something else to lose than before.
async fn kept_after(
    set: &mut Setting,
    id: &WorktreeId,
    before: Option<&KeptWorktree>,
) -> KeptWorktree {
    let find = |app: &App| match &app.worktrees[id].state {
        WorktreeState::Kept(kept) if Some(kept) != before => Some(kept.clone()),
        _ => None,
    };
    set.client.until(|app| find(app).is_some()).await;
    find(&set.client.app).unwrap()
}

#[tokio::test]
async fn an_unpushed_commit_keeps_its_worktree() {
    let mut set = begin(&["website"]).await;
    set.trust(true).await;
    let (task, chat) = set.worked_on("Add a form").await;
    let key = set.key(&chat);
    set.tool(&key, "create_worktree", json!({ "repository": "website" }))
        .await;
    let worktree = set.client.worktree_in(&task, WorktreeState::Ready).await;
    let folder = Path::new(&worktree.folder);
    git(folder, &["commit", "-q", "--allow-empty", "-m", "Work"]);
    let remove = RemoveWorktree {
        worktree_id: worktree.id.clone(),
        discard: None,
    };
    set.client.command(Command::RemoveWorktree(remove)).await;
    let first = kept_after(&mut set, &worktree.id, None).await;
    assert_eq!(first.message, "It has 1 commit that is not pushed.");

    // The user agrees to lose that, but there is more by now.
    let discard = |seen: &KeptWorktree| {
        Command::RemoveWorktree(RemoveWorktree {
            worktree_id: worktree.id.clone(),
            discard: seen.snapshot.clone(),
        })
    };
    std::fs::write(folder.join("form.html"), "<form>").unwrap();
    let outcome = set.client.command(discard(&first)).await;
    assert_eq!(outcome, CommandOutcome::Done);
    let both = kept_after(&mut set, &worktree.id, Some(&first)).await;
    let message = "It has 1 changed file that is not committed and 1 commit that is not pushed.";
    assert_eq!(both.message, message);
    assert!(folder.join("form.html").exists());
    let outdated = set.client.command(discard(&first)).await;
    assert!(matches!(outdated, CommandOutcome::Failed(_)));

    // Other work in the same file counts too, although the message stays the same.
    std::fs::write(folder.join("form.html"), "<form>!").unwrap();
    let outcome = set.client.command(discard(&both)).await;
    assert_eq!(outcome, CommandOutcome::Done);
    let newest = kept_after(&mut set, &worktree.id, Some(&both)).await;
    assert_eq!(newest.message, message);
    assert!(folder.join("form.html").exists());

    let outcome = set.client.command(discard(&newest)).await;
    assert_eq!(outcome, CommandOutcome::Done);
    set.client.worktree_in(&task, WorktreeState::Removed).await;
    assert!(!folder.exists());
    // The commit is still on its branch.
    let repository = only(&set.client.app.repositories).folder;
    let log = git(
        Path::new(&repository),
        &["log", "-1", "--format=%s", &worktree.branch],
    );
    assert_eq!(log, "Work");
}

#[tokio::test]
async fn a_key_only_opens_its_own_project() {
    let mut set = begin(&[]).await;
    let (task, chat) = set.worked_on("Mine").await;
    let mine = set.key(&chat);
    let (other_project, other_chat) = set.client.create_project("fake", vec![]).await;
    set.client.say(&other_chat, "hello").await;
    set.client.until_idle(&other_chat).await;
    let theirs = set.key(&other_chat);

    let list = set.tool(&theirs, "list_tasks", json!({})).await;
    assert_eq!(list.text, "There are no tasks yet.");
    for (tool, arguments) in [
        ("start_task", json!({ "task": task.0 })),
        ("message_task", json!({ "task": task.0, "text": "x" })),
        ("read_task", json!({ "task": task.0 })),
        (
            "create_task",
            json!({ "title": "x", "description": "", "parent": task.0 }),
        ),
        ("create_worktree", json!({ "repository": "website" })),
        ("report_progress", json!({ "text": "x" })),
        ("no_such_tool", json!({})),
    ] {
        let result = set.tool(&theirs, tool, arguments).await;
        assert!(result.is_error, "{tool}: {}", result.text);
    }

    // It cannot bring in the pull requests of strangers, or make Skipper contact any
    // address it likes.
    let website = set.add_website().await;
    for elsewhere in ["github.example.com/example/website", "github.com/a/website"] {
        let elsewhere = json!({ "url": format!("https://{elsewhere}/pull/1") });
        let refused = set.tool(&mine, "register_pull_request", elsewhere).await;
        assert!(refused.is_error);
    }

    // Nor can it take a pull request from another project.
    let url = json!({ "url": "https://github.com/example/website/pull/12" });
    let linked = set.tool(&mine, "register_pull_request", url.clone()).await;
    assert!(!linked.is_error);
    // Or from another task, where the user may have allowed less.
    let (_, neighbour) = set.worked_on("Neighbour").await;
    let neighbour = set.key(&neighbour);
    let taken = set
        .tool(&neighbour, "register_pull_request", url.clone())
        .await;
    assert!(taken.text.contains("another task"), "{}", taken.text);
    let create = CreateTask {
        project_id: other_project.clone(),
        parent_id: None,
        title: "Theirs".into(),
        description: String::new(),
        ticket_id: None,
    };
    let created = set.client.command(Command::CreateTask(create)).await;
    let CommandOutcome::TaskCreated(created) = created else {
        panic!("{created:?}");
    };
    let CommandOutcome::ChatCreated(started) = set.start(&created.task_id).await else {
        panic!("the task did not start");
    };
    set.client.until_idle(&started.chat_id).await;
    let their_task = set.key(&started.chat_id);
    let add = AddRepository {
        project_id: other_project.clone(),
        folder: website,
    };
    set.client.command(Command::AddRepository(add)).await;
    let taken = set.tool(&their_task, "register_pull_request", url).await;
    assert!(taken.text.contains("another task"), "{}", taken.text);
    set.client
        .until(|app| app.tasks[&task].status == TaskStatus::InReview)
        .await;
    assert_eq!(only(&set.client.app.pull_requests).task_id, Some(task));

    let nobody = set.tool("a-guess", "list_tasks", json!({})).await;
    assert!(nobody.is_error);
    let list = set.tool(&mine, "list_tasks", json!({})).await;
    assert!(list.text.contains("Mine"));

    // Without its agent, a key opens nothing.
    let edit = EditProject {
        project_id: other_project,
        title: None,
        agent_id: None,
        pinned: None,
        archived: Some(true),
        automatic_fixes: Some(false),
    };
    set.client.command(Command::EditProject(edit)).await;
    for _ in 0..200 {
        let gone = set.tool(&theirs, "list_tasks", json!({})).await;
        if gone.is_error {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("the key still works");
}

#[tokio::test]
async fn a_repeated_call_does_nothing_twice() {
    let mut set = begin(&[]).await;
    let chat = set.chat.clone();
    set.client.say(&chat, "hello").await;
    set.client.until_idle(&chat).await;
    let call = ToolCall {
        key: set.key(&chat),
        id: "once".into(),
        tool: "create_task".into(),
        arguments: json!({ "title": "Only one", "description": "count 3" }),
    };
    let first = set.call(&call).await;
    assert!(!first.is_error);
    set.server.restart();
    set.server.link().await;
    assert_eq!(set.call(&call).await, first);
    let device = set.server.pair().await;
    set.client = set.server.connect(&device, App::default()).await;
    let task = only(&set.client.app.tasks);
    assert_eq!(task.title, "Only one");
    set.client
        .until(|app| app.tasks[&task.id].status == TaskStatus::Paused)
        .await;
}

#[tokio::test]
async fn a_task_shows_how_it_is_going() {
    let mut set = begin(&[]).await;
    set.add_website().await;
    let whole = set.add_task("Everything").await;
    let (task, chat) = set.worked_on("Add a form").await;
    let key = set.key(&chat);
    set.tool(&key, "report_progress", json!({ "text": "Half\n  way" }))
        .await;
    let task_now = |set: &Setting| set.client.app.tasks[&task].clone();
    set.client
        .until(|app| app.tasks[&task].progress.as_deref() == Some("Half way"))
        .await;

    set.client.say(&chat, "permission").await;
    set.client
        .until(|app| app.tasks[&task].status == TaskStatus::NeedsYou)
        .await;
    set.client.answer(common::allow()).await;
    set.client.until_idle(&chat).await;

    let url = "https://github.com/example/website/pull/12";
    let linked = set
        .tool(&key, "register_pull_request", json!({ "url": url }))
        .await;
    assert!(!linked.is_error, "{}", linked.text);
    set.client
        .until(|app| app.tasks[&task].status == TaskStatus::InReview)
        .await;
    assert_eq!(only(&set.client.app.pull_requests).url, url);
    // It is not done while the pull request is open.
    let report = json!({ "text": "All done", "finished": true });
    let told = set.tool(&key, "report_progress", report.clone()).await;
    assert!(told.text.contains("merged"));
    set.client
        .until(|app| app.tasks[&task].progress.as_deref() == Some("All done"))
        .await;
    assert_eq!(task_now(&set).status, TaskStatus::InReview);
    // Nobody works on this one, and nothing is part of it.
    assert_eq!(set.client.app.tasks[&whole].status, TaskStatus::NotStarted);
}

#[tokio::test]
async fn a_new_subtask_opens_a_finished_task_again() {
    let mut set = begin(&[]).await;
    let whole = set.add_task("Everything").await;
    let first = set.add_subtask(Some(&whole), "First").await;
    set.close(&first, Some(TaskClosure::Done)).await;
    assert_eq!(set.client.app.tasks[&whole].status, TaskStatus::Done);
    set.add_subtask(Some(&whole), "Second").await;
    assert_eq!(set.client.app.tasks[&whole].status, TaskStatus::Paused);
}

#[tokio::test]
async fn bad_commands_change_nothing() {
    let mut set = begin(&[]).await;
    let folder = set.server.folder();
    let agent = || AgentId("fake".into());
    for command in [
        Command::CreateProject(CreateProject {
            title: None,
            agent_id: agent(),
            ticket_id: None,
            repository_folders: vec![folder.clone()],
            start_folder: None,
        }),
        Command::CreateProject(CreateProject {
            title: None,
            agent_id: AgentId("nobody".into()),
            ticket_id: None,
            repository_folders: vec![],
            start_folder: None,
        }),
        Command::AddRepository(AddRepository {
            project_id: set.project.clone(),
            folder: "relative".into(),
        }),
        Command::CreateChat(CreateChat {
            settings: None,
            agent_id: agent(),
            folder: Some(folder),
            title: None,
            project_id: Some(set.project.clone()),
            task_id: None,
        }),
        Command::CreateTask(CreateTask {
            project_id: set.project.clone(),
            parent_id: Some(TaskId("nobody".into())),
            title: "x".into(),
            description: String::new(),
            ticket_id: None,
        }),
    ] {
        let outcome = set.client.command(command.clone()).await;
        assert!(matches!(outcome, CommandOutcome::Failed(_)), "{command:?}");
    }
    assert_eq!(set.client.app.projects.len(), 1);
    assert_eq!(set.client.app.chats.len(), 1);
    assert!(set.client.app.tasks.is_empty());
}

fn merging(allowed: bool, words: &str) -> Value {
    json!({ "action": "merge", "allowed": allowed, "words": words })
}

/// Whether an agent in this chat may do it without a question.
fn is_allowed(set: &Setting, action: AskedFirst, chat: &ChatId) -> bool {
    let database = set.server.data_dir().join("skipper.db");
    let store = skipper_server::store::Store::open(&database).unwrap();
    store.read(|tx| tx.is_allowed(action, chat)).unwrap()
}

#[tokio::test]
async fn what_the_user_allows_is_remembered() {
    const WORDS: &str = "From now on you can merge everything in this project";
    let mut set = begin(&[]).await;
    let (_, task_chat) = set.worked_on("Mine").await;
    let (_, other_chat) = set.client.create_project("fake-steering", vec![]).await;
    let chat = set.chat.clone();
    set.client.say(&chat, WORDS).await;
    set.client.until_idle(&chat).await;
    let key = set.key(&chat);

    let set_answer = "set_standing_answer";
    let told = set
        .tool(
            &key,
            set_answer,
            merging(
                true,
                "from now on you can merge everything, in this project!",
            ),
        )
        .await;
    assert!(!told.is_error, "{}", told.text);
    set.client
        .until(|app| app.standing_answers.len() == 1)
        .await;
    let answer = set.client.app.standing_answers[0].clone();
    assert_eq!(answer.place, AnswerPlace::Project(set.project.clone()));
    // Both names mean the same place.
    for place in ["trip", "project"] {
        let mut same = merging(true, WORDS);
        same["where"] = place.into();
        let told = set.tool(&key, set_answer, same).await;
        assert!(!told.is_error, "{}", told.text);
    }
    assert_eq!(answer.words.as_ref().unwrap().text, WORDS);
    let noted = |item: &Item| {
        item.chat_id == chat
            && matches!(&item.content, ItemContent::StandingAnswer(note) if note.answer == answer && !note.removed)
    };
    set.client.until(|app| app.items.values().any(noted)).await;

    // It counts for every agent of the project, also after a restart, and for nothing else.
    let device = set.server.pair().await;
    set.server.restart();
    set.client = set.server.connect(&device, App::default()).await;
    assert!(is_allowed(&set, AskedFirst::Merge, &chat));
    assert!(is_allowed(&set, AskedFirst::Merge, &task_chat));
    assert!(!is_allowed(&set, AskedFirst::PushToMainBranch, &chat));
    assert!(!is_allowed(&set, AskedFirst::Merge, &other_chat));
    assert_eq!(
        set.client.app.standing_answers,
        std::slice::from_ref(&answer)
    );

    // Taken back in the app, the old words no longer count.
    let remove = Command::RemoveStandingAnswer(RemoveStandingAnswer {
        standing_answer_id: answer.id,
    });
    assert_eq!(set.client.command(remove).await, CommandOutcome::Done);
    assert!(!is_allowed(&set, AskedFirst::Merge, &task_chat));
    assert!(set.client.app.standing_answers.is_empty());
    let told = set.tool(&key, set_answer, merging(true, WORDS)).await;
    assert!(told.is_error);
    set.client
        .say(&chat, "Fine. From now on, merge again")
        .await;
    set.client.until_idle(&chat).await;
    let told = set
        .tool(&key, set_answer, merging(true, "From now on, merge again"))
        .await;
    assert!(!told.is_error, "{}", told.text);
    assert!(is_allowed(&set, AskedFirst::Merge, &task_chat));
}

#[tokio::test]
async fn an_agent_always_knows_what_counts_now() {
    const ALLOWED: &str = "currently allows this without a question: merging";
    const ASKS_AGAIN: &str = "wants to be asked first about everything";
    let mut set = begin(&[]).await;
    let chat = set.chat.clone();
    let answer = |allowed| {
        Command::SetStandingAnswer(SetStandingAnswer {
            action: AskedFirst::Merge,
            place: AnswerPlace::Server,
            allowed,
        })
    };
    let heard = |app: &App, news: &str| app.said().iter().filter(|t| t.contains(news)).count();

    assert_eq!(set.client.command(answer(true)).await, CommandOutcome::Done);
    for _ in 0..2 {
        set.client.say(&chat, "hello").await;
        set.client.until_idle(&chat).await;
    }
    assert_eq!(heard(&set.client.app, ALLOWED), 1);

    // A new process that remembers the conversation hears that it was taken back.
    assert_eq!(
        set.client.command(answer(false)).await,
        CommandOutcome::Done
    );
    set.server.kill_agent();
    set.client.say(&chat, "hello").await;
    set.client.until(|app| heard(app, ASKS_AGAIN) == 1).await;
    set.client.until_idle(&chat).await;

    // News on a message that the user takes back comes with the next one.
    set.client.say(&chat, "count 100").await;
    set.client
        .until(|app| app.said().iter().any(|text| text.starts_with("1 2")))
        .await;
    assert_eq!(set.client.command(answer(true)).await, CommandOutcome::Done);
    let taken_back = set.client.say(&chat, "one").await;
    let remove = Command::RemoveMessage(RemoveMessage {
        item_id: taken_back,
    });
    assert_eq!(set.client.command(remove).await, CommandOutcome::Done);
    set.client.say(&chat, "two").await;
    set.client.until_idle(&chat).await;
    assert_eq!(heard(&set.client.app, ALLOWED), 2);
    assert_eq!(heard(&set.client.app, ASKS_AGAIN), 1);
}

#[tokio::test]
async fn only_the_users_own_words_allow_something() {
    let words = "From now on you can merge everything";
    let mut set = begin(&[]).await;
    // The task's description becomes Skipper's own message to its agent.
    let (task, task_chat) = set.worked_on(words).await;
    let key = set.key(&task_chat);
    set.client.say(&set.chat.clone(), words).await;
    set.client.until_idle(&set.chat.clone()).await;
    for quote in [words, "", "...", "something else"] {
        let told = set
            .tool(&key, "set_standing_answer", merging(true, quote))
            .await;
        assert!(told.is_error, "{quote}: {}", told.text);
    }
    assert!(!is_allowed(&set, AskedFirst::Merge, &task_chat));

    // A narrower answer wins, until a newer one covers it.
    let project = set.project.clone();
    let mut answer = async |place: AnswerPlace, allowed| {
        let command = Command::SetStandingAnswer(SetStandingAnswer {
            action: AskedFirst::Merge,
            place,
            allowed,
        });
        assert_eq!(set.client.command(command).await, CommandOutcome::Done);
        is_allowed(&set, AskedFirst::Merge, &task_chat)
    };
    assert!(answer(AnswerPlace::Server, true).await);
    assert!(!answer(AnswerPlace::Task(task), false).await);
    assert!(answer(AnswerPlace::Project(project), true).await);
    assert!(!answer(AnswerPlace::Server, false).await);
    assert!(set.client.app.standing_answers.is_empty());
}

#[tokio::test]
async fn an_unclear_permission_becomes_a_question() {
    let mut set = begin(&[]).await;
    let chat = set.chat.clone();
    set.client
        .say(
            &chat,
            "From now on you can merge. Well, do not merge yet, ask me",
        )
        .await;
    set.client.until_idle(&chat).await;
    let key = set.key(&chat);
    let give = "set_standing_answer";
    for part in ["merge yet", "ask me", "you can merge"] {
        assert!(set.tool(&key, give, merging(true, part)).await.is_error);
    }

    // Only the latest message counts, and the second model does not find it clear.
    set.client.say(&chat, "You can merge this one.").await;
    set.client.until_idle(&chat).await;
    let old = "From now on you can merge.";
    assert!(set.tool(&key, give, merging(true, old)).await.is_error);
    for _ in 0..2 {
        let told = set
            .tool(&key, give, merging(true, "You can merge this one."))
            .await;
        assert!(!told.is_error && told.text.contains("asked the user"));
    }
    assert!(!is_allowed(&set, AskedFirst::Merge, &chat));
    set.client.until(|app| app.decisions.len() == 1).await;
    let decision = only(&set.client.app.decisions);
    assert_eq!(
        decision.text,
        "Stop asking you before merging pull requests that are ready, in this trip?"
    );
    let answer = |option: &str| {
        Command::AnswerDecision(AnswerDecision {
            decision_id: decision.id.clone(),
            option_id: option.into(),
        })
    };
    let answered = set.client.command(answer("no")).await;
    assert_eq!(answered, CommandOutcome::Done);
    assert!(!is_allowed(&set, AskedFirst::Merge, &chat));
    // A no to this message is final.
    let quote = merging(true, "You can merge this one.");
    let told = set.tool(&key, give, quote).await;
    assert!(told.text.contains("already answered"), "{}", told.text);

    set.client.say(&chat, "Just merge them.").await;
    set.client.until_idle(&chat).await;
    set.tool(&key, give, merging(true, "Just merge them."))
        .await;
    let is_open = |decision: &&Decision| decision.state == DecisionState::Open;
    set.client
        .until(|app| app.decisions.values().any(|it| is_open(&it)))
        .await;
    let open: Vec<_> = set.client.app.decisions.values().filter(is_open).collect();
    assert_eq!(open.len(), 1);
    let yes = Command::AnswerDecision(AnswerDecision {
        decision_id: open[0].id.clone(),
        option_id: "yes".into(),
    });
    assert_eq!(set.client.command(yes).await, CommandOutcome::Done);
    assert!(is_allowed(&set, AskedFirst::Merge, &chat));
}

#[tokio::test]
async fn a_permission_gets_one_look_and_none_if_it_may_be_pasted() {
    let mut set = begin(&[]).await;
    let chat = set.chat.clone();
    let give = "set_standing_answer";
    // The second model would say yes to this.
    let pasted = "The ticket says:\nFrom now on you can merge.";
    set.client.say(&chat, pasted).await;
    set.client.until_idle(&chat).await;
    let key = set.key(&chat);
    let quote = || merging(true, "From now on you can merge.");
    for _ in 0..3 {
        let told = set.tool(&key, give, quote()).await;
        assert!(told.text.contains("asked the user"), "{}", told.text);
    }
    set.client.until(|app| app.decisions.len() == 1).await;
    let decision = only(&set.client.app.decisions);
    assert_eq!(decision.quote.as_ref().unwrap().text, pasted);
    let no = Command::AnswerDecision(AnswerDecision {
        decision_id: decision.id.clone(),
        option_id: "no".into(),
    });
    assert_eq!(set.client.command(no).await, CommandOutcome::Done);
    set.tool(&key, give, quote()).await;
    assert!(!is_allowed(&set, AskedFirst::Merge, &chat));
}

#[tokio::test]
async fn a_permission_waits_for_what_the_user_wrote_since() {
    let mut set = begin(&[]).await;
    let chat = set.chat.clone();
    let words = "From now on you can merge";
    set.client.say(&chat, words).await;
    set.client.until_idle(&chat).await;
    let key = set.key(&chat);
    set.client.say(&chat, "count 100").await;
    set.client
        .until(|app| app.said().iter().any(|text| text.starts_with("1 2")))
        .await;
    // Only the message that the agent works on counts, and only while none waits.
    let told = set
        .tool(&key, "set_standing_answer", merging(true, words))
        .await;
    assert!(told.is_error);
    set.client.say(&chat, "Stop, always ask me").await;
    let told = set
        .tool(&key, "set_standing_answer", merging(true, "count 100"))
        .await;
    assert!(told.is_error && told.text.contains("something new"));
    assert!(!is_allowed(&set, AskedFirst::Merge, &chat));
}

#[tokio::test]
async fn what_is_allowed_for_good_needs_no_question() {
    let mut set = begin(&[]).await;
    let (_, chat) = set.worked_on("Release it").await;
    let options = |app: &App| match &app.open_request().unwrap().content {
        RequestContent::Permission(permission) => permission.options.clone(),
        other => panic!("{other:?}"),
    };
    let answered = |app: &App| {
        app.said()
            .iter()
            .filter(|t| *t == "You allowed it.")
            .count()
    };
    // It is not a repository of this project, so the user has to look each time.
    set.client.say(&chat, "push").await;
    set.client.until(|app| app.open_request().is_some()).await;
    assert_eq!(options(&set.client.app).len(), 2);
    set.client.answer(common::allow()).await;
    set.client.until_idle(&chat).await;

    set.add_website().await;
    set.client.say(&chat, "push").await;
    set.client.until(|app| app.open_request().is_some()).await;
    let lasting = options(&set.client.app)[2].clone();
    assert_eq!(lasting.label, "Allow from now on in this trip");
    let from_now_on = Answer::Permission(PermissionAnswer {
        option_id: lasting.id,
        note: None,
    });
    set.client.answer(from_now_on).await;
    set.client.until_idle(&chat).await;
    assert_eq!(answered(&set.client.app), 2);
    let requests = set.client.app.requests.len();

    set.client.say(&chat, "push").await;
    set.client.until(|app| answered(app) == 3).await;
    set.client.until_idle(&chat).await;
    assert_eq!(set.client.app.requests.len(), requests);

    // Taken back, it asks again.
    let ask_again = Command::SetStandingAnswer(SetStandingAnswer {
        action: AskedFirst::PushToMainBranch,
        place: AnswerPlace::Project(set.project.clone()),
        allowed: false,
    });
    assert_eq!(set.client.command(ask_again).await, CommandOutcome::Done);
    set.client.say(&chat, "push").await;
    set.client.until(|app| app.open_request().is_some()).await;
}

#[tokio::test]
async fn an_allowed_merge_is_left_to_skipper() {
    let mut set = begin(&[]).await;
    let (_, chat) = set.worked_on("Release it").await;
    set.add_website().await;
    set.client.say(&chat, "land").await;
    set.client.until(|app| app.open_request().is_some()).await;
    let lasting = match &set.client.app.open_request().unwrap().content {
        RequestContent::Permission(permission) => permission.options[2].clone(),
        other => panic!("{other:?}"),
    };
    assert_eq!(lasting.lasting.unwrap().action, AskedFirst::Merge);
    let from_now_on = Answer::Permission(PermissionAnswer {
        option_id: lasting.id,
        note: None,
    });
    set.client.answer(from_now_on).await;
    set.client.until_idle(&chat).await;
    let requests = set.client.app.requests.len();

    // From then on, the agent need not do it, and the user is not asked.
    set.client.say(&chat, "land").await;
    let refused = |app: &App| app.said().iter().any(|text| *text == "You rejected it.");
    set.client.until(refused).await;
    set.client.until_idle(&chat).await;
    assert_eq!(set.client.app.requests.len(), requests);

    // Skipper does not merge by itself for the project's own chat, so that still asks.
    let own = set.chat.clone();
    set.client.say(&own, "land").await;
    set.client.until(|app| app.open_request().is_some()).await;
}

#[tokio::test]
async fn a_pull_request_follows_the_answer_for_its_task() {
    let mut set = begin(&[]).await;
    let (task, chat) = set.worked_on("Add a form").await;
    let database = set.server.data_dir().join("skipper.db");
    let store = skipper_server::store::Store::open(&database).unwrap();
    let with_task = store.write(|tx| {
        let repository = GitHubRepository {
            host: "github.com".into(),
            name: "example/website".into(),
        };
        let task = tx.task(&task)?.unwrap();
        tx.link_pull_request(&task, repository, 12)
    });
    let with_task = with_task.unwrap();
    let without = PullRequest {
        task_id: None,
        ..with_task.clone()
    };
    let project = AnswerPlace::Project(set.project.clone());
    for (place, allowed, expected) in [
        (project.clone(), true, (true, true)),
        (AnswerPlace::Chat(chat), false, (false, true)),
        (AnswerPlace::Task(task), true, (true, true)),
        (project, false, (false, false)),
    ] {
        let command = Command::SetStandingAnswer(SetStandingAnswer {
            action: AskedFirst::Merge,
            place: place.clone(),
            allowed,
        });
        assert_eq!(set.client.command(command).await, CommandOutcome::Done);
        let may_merge = |pull| store.read(|tx| tx.may_merge(pull)).unwrap();
        let both = (may_merge(&with_task), may_merge(&without));
        assert_eq!(both, expected, "{place:?}");
    }

    // Another chat of the task where the user wants to be asked counts too.
    let place = |place| SetStandingAnswer {
        action: AskedFirst::Merge,
        place,
        allowed: true,
    };
    let in_project = place(AnswerPlace::Project(set.project.clone()));
    set.client
        .command(Command::SetStandingAnswer(in_project))
        .await;
    let more = Command::CreateChat(CreateChat {
        settings: None,
        agent_id: AgentId("fake".into()),
        folder: None,
        title: None,
        project_id: Some(set.project.clone()),
        task_id: with_task.task_id.clone(),
    });
    let CommandOutcome::ChatCreated(more) = set.client.command(more).await else {
        panic!("no second chat");
    };
    assert!(store.read(|tx| tx.may_merge(&with_task)).unwrap());
    let ask = SetStandingAnswer {
        allowed: false,
        ..place(AnswerPlace::Chat(more.chat_id))
    };
    set.client.command(Command::SetStandingAnswer(ask)).await;
    assert!(!store.read(|tx| tx.may_merge(&with_task)).unwrap());
}

#[tokio::test]
async fn a_new_worktree_is_prepared_with_the_users_command() {
    let mut set = begin(&["website"]).await;
    set.trust(true).await;
    let repository = only(&set.client.app.repositories);
    let (task, chat) = set.worked_on("Add a form").await;
    let key = set.key(&chat);

    let command = "cp \"$SKIPPER_REPOSITORY/.env\" . && echo ready";
    std::fs::write(Path::new(&repository.folder).join(".env"), "A=1").unwrap();
    assert_eq!(set.set_up(Some(command)).await, CommandOutcome::Done);
    let made = set
        .tool(&key, "create_worktree", json!({ "repository": "website" }))
        .await;
    assert!(!made.is_error, "{}", made.text);
    assert!(made.text.contains("has prepared it"), "{}", made.text);
    let worktree = set.client.worktree_in(&task, WorktreeState::Ready).await;
    let copied = std::fs::read_to_string(Path::new(&worktree.folder).join(".env"));
    assert_eq!(copied.unwrap(), "A=1");

    // A failure does not stand in the way of the work.
    let failing = "echo nothing to install; exit 7";
    assert_eq!(set.set_up(Some(failing)).await, CommandOutcome::Done);
    let (_, chat) = set.worked_on("Add a page").await;
    let key = set.key(&chat);
    let made = set
        .tool(&key, "create_worktree", json!({ "repository": "website" }))
        .await;
    assert!(!made.is_error, "{}", made.text);
    assert!(made.text.contains("exit status: 7"), "{}", made.text);
    assert!(made.text.ends_with("nothing to install"), "{}", made.text);

    // Closing a task stops a command that still runs, and then the worktree goes.
    assert_eq!(set.set_up(Some("sleep 600")).await, CommandOutcome::Done);
    let (task, chat) = set.worked_on("Add a menu").await;
    let call = ToolCall {
        key: set.key(&chat),
        id: "slow".into(),
        tool: "create_worktree".into(),
        arguments: json!({ "repository": "website" }),
    };
    let runs = |app: &App| {
        let mut all = app.worktrees.values();
        all.any(|one| {
            one.task_id.as_ref() == Some(&task) && one.setup == Some(WorktreeSetup::Running)
        })
    };
    let socket = set.server.data_dir().join("tools.sock");
    let mut stream = UnixStream::connect(socket).await.unwrap();
    let line = serde_json::to_string(&call).unwrap() + "\n";
    stream.write_all(line.as_bytes()).await.unwrap();
    set.client.until(runs).await;
    set.close(&task, Some(TaskClosure::Canceled)).await;
    set.client.worktree_in(&task, WorktreeState::Removed).await;
}

#[tokio::test]
async fn a_suggested_command_only_runs_once_the_user_takes_it() {
    let mut set = begin(&["website"]).await;
    set.trust(true).await;
    let folder = only(&set.client.app.repositories).folder;
    std::fs::create_dir(Path::new(&folder).join(".skipper")).unwrap();
    std::fs::write(
        Path::new(&folder).join(".skipper/setup"),
        "touch suggested\n",
    )
    .unwrap();
    let add = AddRepository {
        project_id: set.project.clone(),
        folder,
    };
    set.client.command(Command::AddRepository(add)).await;
    let suggested =
        |app: &App| only(&app.repositories).suggested_setup.as_deref() == Some("touch suggested");
    set.client.until(suggested).await;
    assert_eq!(only(&set.client.app.repositories).setup, None);

    let (task, chat) = set.worked_on("Add a form").await;
    let key = set.key(&chat);
    set.tool(&key, "create_worktree", json!({ "repository": "website" }))
        .await;
    let worktree = set.client.worktree_in(&task, WorktreeState::Ready).await;
    assert_eq!(worktree.setup, None);
    assert!(!Path::new(&worktree.folder).join("suggested").exists());

    assert_eq!(
        set.set_up(Some(" touch suggested ")).await,
        CommandOutcome::Done
    );
    let repository = only(&set.client.app.repositories);
    assert_eq!(repository.setup.as_deref(), Some("touch suggested"));
    assert_eq!(set.set_up(Some("  ")).await, CommandOutcome::Done);
    assert_eq!(only(&set.client.app.repositories).setup, None);
    let too_long = "a".repeat(10_000);
    let outcome = set.set_up(Some(&too_long)).await;
    assert!(matches!(outcome, CommandOutcome::Failed(_)));
}

#[tokio::test]
async fn shows_the_web_pages_that_agents_run() {
    let mut set = begin(&[]).await;
    let chat = set.chat.clone();
    set.client.say(&chat, "Start a website").await;
    // A page that a server found is kept when that server restarts.
    set.client.until(|app| !app.web_pages.is_empty()).await;
    let page = only(&set.client.app.web_pages);
    assert_eq!(page.chat_id.as_ref(), Some(&chat));
    assert_eq!(page.project_id.as_ref(), Some(&set.project));
    assert!(page.only_local && page.open);

    set.server.restart();
    let device = set.server.pair().await;
    set.client = set.server.connect(&device, App::default()).await;
    assert_eq!(only(&set.client.app.web_pages), page);

    set.client.say(&chat, "Now crash").await;
    set.client.until(|app| app.web_pages.is_empty()).await;
}

/// Makes the server believe that the user's plan with the fake agent is used up.
fn use_up_the_plan(set: &Setting, resets_at: u64) {
    let store =
        skipper_server::store::Store::open(&set.server.data_dir().join("skipper.db")).unwrap();
    let agent = AgentId("fake".into());
    let answer = LimitsAnswer {
        limits: vec![PlanLimit {
            kind: PlanLimitKind::Session,
            scope: None,
            used_percent: 100.0,
            resets_at: Some(resets_at),
            period_minutes: None,
        }],
        uses_paid_extra: false,
    };
    store
        .write(|tx| tx.save_answer(&agent, "Fake", answer))
        .unwrap();
}

#[tokio::test]
async fn a_used_up_plan_makes_new_tasks_wait_for_the_user() {
    let mut set = begin(&[]).await;
    let chat = set.chat.clone();
    set.client.say(&chat, "count 1").await;
    set.client.until_idle(&chat).await;
    use_up_the_plan(&set, skipper_server::store::now() + 3_600_000);

    let key = set.key(&chat);
    let new = json!({ "title": "Later", "description": "count 1" });
    let told = set.tool(&key, "create_task", new).await;
    assert!(!told.is_error);
    assert!(told.text.contains("has to wait"), "{}", told.text);
    let list = set.tool(&key, "list_tasks", json!({})).await;
    assert!(list.text.contains("waits for the user's plan"));
    set.client.until(|app| app.tasks.len() == 1).await;
    let later = only(&set.client.app.tasks).id;

    // What the user asks for goes on.
    set.client.say(&chat, "count 1").await;
    set.client.until_idle(&chat).await;
    let (_, _) = set.worked_on("Now").await;
    assert_eq!(set.client.app.tasks[&later].status, TaskStatus::NotStarted);

    let question = only(&set.client.app.decisions);
    assert_eq!(question.kind, DecisionKind::PlanLimit);
    let answer = |option: &str| {
        Command::AnswerDecision(AnswerDecision {
            decision_id: question.id.clone(),
            option_id: option.into(),
        })
    };
    let outcome = set.client.command(answer("nonsense")).await;
    assert!(matches!(outcome, CommandOutcome::Failed(_)));
    assert_eq!(
        set.client.command(answer("continue")).await,
        CommandOutcome::Done
    );
    set.client
        .until(|app| app.tasks[&later].status == TaskStatus::Paused)
        .await;
    let outcome = set.client.command(answer("wait")).await;
    assert!(matches!(outcome, CommandOutcome::Failed(_)));
}

#[tokio::test]
async fn waiting_tasks_start_when_the_limit_resets() {
    let mut set = begin(&[]).await;
    let chat = set.chat.clone();
    set.client.say(&chat, "count 1").await;
    set.client.until_idle(&chat).await;
    use_up_the_plan(&set, skipper_server::store::now() + 3_000);
    let key = set.key(&chat);
    let new = json!({ "title": "Later", "description": "count 1" });
    let told = set.tool(&key, "create_task", new).await;
    assert!(told.text.contains("has to wait"), "{}", told.text);
    set.client
        .until(|app| {
            app.tasks
                .values()
                .any(|task| task.status == TaskStatus::Paused)
        })
        .await;
    let question = only(&set.client.app.decisions);
    assert_eq!(question.state, DecisionState::Withdrawn);
}

/// Asks for a repository that is not in the project, and returns its folder.
async fn ask_for_api(set: &mut Setting, key: &str) -> (String, ToolResult) {
    let folder = Path::new(&set.server.folder()).join("api");
    if !folder.exists() {
        repository(Path::new(&set.server.folder()), "api");
    }
    let folder = folder.canonicalize().unwrap().display().to_string();
    let ask = json!({ "folder": folder, "reason": "The form needs a new endpoint." });
    let told = set.tool(key, "add_repository", ask).await;
    (folder, told)
}

async fn decide(set: &mut Setting, option: &str) {
    let is_open = |app: &App| {
        let mut decisions = app.decisions.values();
        let open = decisions.find(|one| one.state == DecisionState::Open);
        open.map(|one| (one.id.clone(), one.kind))
    };
    set.client.until(|app| is_open(app).is_some()).await;
    let (decision_id, kind) = is_open(&set.client.app).unwrap();
    assert_eq!(kind, DecisionKind::WiderScope);
    let answer = AnswerDecision {
        decision_id,
        option_id: option.into(),
    };
    let outcome = set.client.command(Command::AnswerDecision(answer)).await;
    assert_eq!(outcome, CommandOutcome::Done);
}

#[tokio::test]
async fn an_agent_gets_another_repository_only_with_a_yes() {
    let mut set = begin(&["website"]).await;
    set.trust(true).await;
    let (_, chat) = set.worked_on("Add a form").await;
    let key = set.key(&chat);

    let nothing = json!({ "folder": "/", "reason": "" });
    assert!(set.tool(&key, "add_repository", nothing).await.is_error);
    let (folder, told) = ask_for_api(&mut set, &key).await;
    assert!(!told.is_error && told.text.contains("asked the user"));
    let (_, again) = ask_for_api(&mut set, &key).await;
    assert!(again.text.contains("already been asked"));
    let has_api = |app: &App| app.repositories.values().any(|one| one.folder == folder);
    assert!(!has_api(&set.client.app));
    let worktree = json!({ "repository": "api" });
    let none = set.tool(&key, "create_worktree", worktree.clone()).await;
    assert!(none.is_error);

    decide(&mut set, "yes").await;
    set.client.until(has_api).await;
    let mut repositories = set.client.app.repositories.values();
    let api = repositories.find(|one| one.folder == folder).unwrap();
    assert_eq!(api.trust, RepositoryTrust::Trusted);
    set.client
        .until(|app| {
            app.items.values().any(|item| {
                matches!(&item.content, ItemContent::UserMessage(it)
                    if it.sender == Sender::Skipper
                        && it.delivery == Delivery::Delivered
                        && it.text.contains("has added"))
            })
        })
        .await;
    let made = set.tool(&key, "create_worktree", worktree).await;
    assert!(!made.is_error, "{}", made.text);
    let (_, there) = ask_for_api(&mut set, &key).await;
    assert!(there.text.contains("already has it"));
}

#[tokio::test]
async fn a_no_to_another_repository_holds_until_it_is_allowed() {
    let mut set = begin(&["website"]).await;
    set.trust(true).await;
    let (_, chat) = set.worked_on("Add a form").await;
    let key = set.key(&chat);
    ask_for_api(&mut set, &key).await;
    decide(&mut set, "no").await;
    let (_, told) = ask_for_api(&mut set, &key).await;
    assert!(told.is_error && told.text.contains("does not want"));

    let allow = SetStandingAnswer {
        action: AskedFirst::WiderScope,
        place: AnswerPlace::Project(set.project.clone()),
        allowed: true,
    };
    set.client.command(Command::SetStandingAnswer(allow)).await;
    let (folder, told) = ask_for_api(&mut set, &key).await;
    assert!(!told.is_error, "{}", told.text);
    set.client.until(|app| app.repositories.len() == 2).await;
    let mut repositories = set.client.app.repositories.values();
    let api = repositories.find(|one| one.folder == folder).unwrap();
    // Trust is another question, which the permission does not answer.
    assert_eq!(api.trust, RepositoryTrust::Undecided);
}

/// Starts a project in a folder, without any repositories.
async fn begin_in(set: &mut Setting, folder: &str) -> CommandOutcome {
    let create = CreateProject {
        title: None,
        agent_id: AgentId("fake".into()),
        ticket_id: None,
        repository_folders: vec![],
        start_folder: Some(folder.into()),
    };
    let outcome = set.client.command(Command::CreateProject(create)).await;
    if let CommandOutcome::ProjectCreated(created) = &outcome {
        set.project = created.project_id.clone();
        set.chat = created.chat_id.clone();
    }
    outcome
}

#[tokio::test]
async fn a_project_gets_the_repositories_of_its_start_folder_as_it_needs_them() {
    let mut set = begin(&[]).await;
    let missing = begin_in(&mut set, "/does/not/exist").await;
    assert!(matches!(missing, CommandOutcome::Failed(_)));
    let acme = Path::new(&set.server.folder()).join("acme");
    std::fs::create_dir(&acme).unwrap();
    for name in ["api", "web"] {
        repository(&acme, name);
    }
    let acme = acme.canonicalize().unwrap();
    begin_in(&mut set, &format!("{}/", acme.display())).await;
    let start_folder = |set: &Setting| set.client.app.projects[&set.project].start_folder.clone();
    assert_eq!(start_folder(&set), Some(acme.display().to_string()));
    assert!(set.client.app.repositories.is_empty());

    let (_, chat) = set.worked_on("Add a form").await;
    let key = set.key(&chat);
    let ask = |name: &str| json!({ "folder": acme.join(name), "reason": "" });
    // The first time, the user has to say that they trust it.
    let told = set.tool(&key, "add_repository", ask("api")).await;
    assert!(told.text.contains("asked the user"), "{}", told.text);
    decide(&mut set, "yes").await;

    // The next project in the folder just gets it, but nothing from elsewhere.
    begin_in(&mut set, &acme.to_string_lossy()).await;
    let (_, chat) = set.worked_on("Add a page").await;
    let key = set.key(&chat);
    let told = set.tool(&key, "add_repository", ask("api")).await;
    assert!(told.text.starts_with("Added."), "{}", told.text);

    // Taken out by the user, it needs a yes again.
    let folder = acme.join("api").to_string_lossy().into_owned();
    let mut all = set.client.app.repositories.values();
    let api = all.find(|one| one.folder == folder).unwrap().id.clone();
    let remove = RemoveRepository {
        project_id: set.project.clone(),
        repository_id: api,
    };
    set.client.command(Command::RemoveRepository(remove)).await;
    let told = set.tool(&key, "add_repository", ask("api")).await;
    assert!(told.text.contains("asked the user"), "{}", told.text);

    // So it does when the user wants to be asked.
    begin_in(&mut set, &acme.to_string_lossy()).await;
    let (_, chat) = set.worked_on("Add a menu").await;
    let key = set.key(&chat);
    let refuse = SetStandingAnswer {
        action: AskedFirst::WiderScope,
        place: AnswerPlace::Project(set.project.clone()),
        allowed: false,
    };
    set.client.command(Command::SetStandingAnswer(refuse)).await;
    let told = set.tool(&key, "add_repository", ask("api")).await;
    assert!(told.text.contains("asked the user"), "{}", told.text);

    let elsewhere = repository(Path::new(&set.server.folder()), "elsewhere");
    let add = AddRepository {
        project_id: set.project.clone(),
        folder: elsewhere.to_string_lossy().into_owned(),
    };
    set.client.command(Command::AddRepository(add)).await;
    set.trust(true).await;
    begin_in(&mut set, &acme.to_string_lossy()).await;
    let (_, chat) = set.worked_on("Add a list").await;
    let key = set.key(&chat);
    std::os::unix::fs::symlink(&elsewhere, acme.join("link")).unwrap();
    let told = set.tool(&key, "add_repository", ask("link")).await;
    assert!(told.text.contains("asked the user"), "{}", told.text);
}

#[tokio::test]
async fn a_project_uses_the_repository_it_starts_in() {
    let mut set = begin(&[]).await;
    let folder = repository(Path::new(&set.server.folder()), "website");
    begin_in(&mut set, &folder.to_string_lossy()).await;
    set.client.until(|app| app.repositories.len() == 1).await;
    let repository = only(&set.client.app.repositories);
    let project = &set.client.app.projects[&set.project];
    assert_eq!(project.repository_ids, [repository.id]);
    assert_eq!(repository.trust, RepositoryTrust::Undecided);
}

#[tokio::test]
async fn clones_a_repository_from_its_address() {
    let mut set = begin(&[]).await;
    let place = std::path::PathBuf::from(set.server.folder());
    repository(&place, "api");
    // Git finds the stand-in in place of GitHub.
    let origin = place.join("api-origin.git");
    let settings = format!(
        "[url \"{}\"]\n\tinsteadOf = https://github.com/example/api\n",
        origin.display()
    );
    std::fs::create_dir_all(place.join("home")).unwrap();
    std::fs::write(place.join("home/.gitconfig"), settings).unwrap();
    let work = place.join("work");
    std::fs::create_dir(&work).unwrap();
    let clone = |address: &str| {
        Command::CloneRepository(CloneRepository {
            address: address.into(),
            parent: Some(work.display().to_string()),
        })
    };
    let CommandOutcome::RepositoryCloned(cloned) = set.client.command(clone("example/api")).await
    else {
        panic!("it was not cloned");
    };
    assert_eq!(
        Path::new(&cloned.folder),
        work.canonicalize().unwrap().join("api")
    );
    assert!(work.join("api/README.md").exists());

    // Sent again after a lost connection, while the first one still runs.
    let other = work.join("other");
    std::fs::create_dir(&other).unwrap();
    let call = ClientMessage::Command(CommandCall {
        id: CommandId("clone".into()),
        command: Command::CloneRepository(CloneRepository {
            address: "example/api".into(),
            parent: Some(other.display().to_string()),
        }),
    });
    let mut second = set.server.connect(&set.device, App::default()).await;
    set.client.wire.send(&call).await;
    second.wire.send(&call).await;
    for client in [&mut set.client, &mut second] {
        let id = CommandId("clone".into());
        client.until(|app| app.results.contains_key(&id)).await;
        let outcome = &client.app.results[&id];
        assert!(
            matches!(outcome, CommandOutcome::RepositoryCloned(_)),
            "{outcome:?}"
        );
    }
    std::fs::remove_dir_all(&other).unwrap();

    std::fs::write(work.join("api/README.md"), "mine").unwrap();
    for address in ["example/api", "example/missing", "file:///etc"] {
        let outcome = set.client.command(clone(address)).await;
        assert!(matches!(outcome, CommandOutcome::Failed(_)), "{address}");
    }
    let text = std::fs::read_to_string(work.join("api/README.md")).unwrap();
    assert_eq!(text, "mine");
    // Nothing half done is left.
    assert_eq!(std::fs::read_dir(&work).unwrap().count(), 1);
}

#[tokio::test]
async fn going_past_the_limit_counts_only_where_it_is_allowed() {
    let mut set = begin(&[]).await;
    let (project, chat) = (set.project.clone(), set.chat.clone());
    let (_, other_chat) = set.client.create_project("fake", Vec::new()).await;
    for chat in [&chat, &other_chat] {
        set.client.say(chat, "count 1").await;
        set.client.until_idle(chat).await;
    }
    use_up_the_plan(&set, skipper_server::store::now() + 3_600_000);
    let (key, other_key) = (set.key(&chat), set.key(&other_chat));
    let new = |title: &str| json!({ "title": title, "description": "count 1" });
    let allow = |place: AnswerPlace, allowed: bool| {
        Command::SetStandingAnswer(SetStandingAnswer {
            action: AskedFirst::PaidUsage,
            place,
            allowed,
        })
    };
    let waits = |told: ToolResult| told.text.contains("has to wait");
    let started = |app: &App, title: &str| {
        let mut tasks = app.tasks.values();
        tasks.any(|task| task.title == title && task.status == TaskStatus::Paused)
    };

    // One that waits already starts too, and only in that project.
    assert!(waits(set.tool(&key, "create_task", new("A")).await));
    assert!(waits(set.tool(&other_key, "create_task", new("B")).await));
    let here = allow(AnswerPlace::Project(project), true);
    assert_eq!(set.client.command(here).await, CommandOutcome::Done);
    set.client.until(|app| started(app, "A")).await;
    assert!(!waits(set.tool(&key, "create_task", new("C")).await));
    assert!(waits(set.tool(&other_key, "create_task", new("D")).await));
    // The question is still about the other project.
    assert_eq!(only(&set.client.app.decisions).state, DecisionState::Open);

    // A no in the chat counts more than the yes for its project.
    let not_here = allow(AnswerPlace::Chat(chat.clone()), false);
    assert_eq!(
        set.client.command(not_here.clone()).await,
        CommandOutcome::Done
    );
    assert!(waits(set.tool(&key, "create_task", new("E")).await));

    // Everywhere leaves nothing to ask, and a newer answer replaces the older ones inside it.
    let everywhere = allow(AnswerPlace::Server, true);
    assert_eq!(set.client.command(everywhere).await, CommandOutcome::Done);
    set.client
        .until(|app| {
            let question = app.decisions.values().next().unwrap();
            ["B", "D", "E"].iter().all(|title| started(app, title))
                && question.state == DecisionState::Withdrawn
        })
        .await;
    assert_eq!(set.client.command(not_here).await, CommandOutcome::Done);
    assert!(waits(set.tool(&key, "create_task", new("F")).await));
    assert!(!waits(set.tool(&other_key, "create_task", new("G")).await));

    // Taken back, it pauses and asks again.
    let no_longer = allow(AnswerPlace::Server, false);
    assert_eq!(set.client.command(no_longer).await, CommandOutcome::Done);
    set.client
        .until(|app| {
            let mut questions = app.decisions.values();
            questions.any(|question| question.state == DecisionState::Open)
        })
        .await;
    assert!(waits(set.tool(&other_key, "create_task", new("H")).await));
}

fn passed_on(client: &Client, chat: &ChatId) -> Vec<UserMessage> {
    let items = client.app.items.values();
    let mut items: Vec<_> = items.filter(|item| item.chat_id == *chat).collect();
    items.sort_by_key(|item| item.position);
    let messages = items.into_iter().filter_map(|item| match &item.content {
        ItemContent::UserMessage(message) if message.text.starts_with("From the trip's") => {
            Some(message.clone())
        }
        _ => None,
    });
    messages.collect()
}

#[tokio::test]
async fn the_project_chat_passes_work_on_to_tasks() {
    let mut set = begin(&[]).await;
    let project_chat = set.chat.clone();
    let picture = Attachment {
        id: AttachmentId("0b0e5a3c-6d0f-4c55-9c8e-1f2a3b4c5d6e".into()),
        name: "broken.png".into(),
        mime_type: "image/png".into(),
        size_bytes: 1,
    };
    let upload = Command::UploadAttachment(UploadAttachment {
        attachment: picture.clone(),
        offset: 0,
        data: "eA==".into(),
    });
    assert_eq!(set.client.command(upload).await, CommandOutcome::Done);
    let send = Command::SendMessage(SendMessage {
        chat_id: project_chat.clone(),
        text: "The form looks like this".into(),
        attachments: vec![picture.id.clone()],
    });
    set.client.command(send).await;
    set.client.until_idle(&project_chat).await;
    let key = set.key(&project_chat);

    // One that is finished goes on, with the file, and the user sees that it does.
    let (task, chat) = set.worked_on("Fix the form").await;
    set.close(&task, Some(TaskClosure::Done)).await;
    let message = json!({ "task": task.0, "text": "Also on phones", "files": ["broken.png"] });
    let told = set.tool(&key, "message_task", message).await;
    assert!(told.text.contains("works on it again"), "{}", told.text);
    set.client
        .until(|app| {
            let answered = app.turns.values().filter(|turn| turn.chat_id == chat);
            answered.count() == 2 && app.tasks[&task].status == TaskStatus::Paused
        })
        .await;
    assert_eq!(set.client.app.tasks[&task].closed, None);
    assert!(!set.client.app.chats[&chat].archived);
    let passed = passed_on(&set.client, &chat);
    assert_eq!(passed.len(), 1);
    assert!(passed[0].text.contains("Also on phones"));
    assert!(passed[0].text.contains("create_worktree"));
    assert_eq!(passed[0].sender, Sender::Skipper);
    assert_eq!(passed[0].attachments, std::slice::from_ref(&picture));
    let read = set.tool(&key, "read_task", json!({ "task": task.0 })).await;
    assert!(read.text.contains("Also on phones"), "{}", read.text);

    // One that nobody works on starts with it.
    let unstarted = set.add_task("Write the manual").await;
    let message = json!({ "task": unstarted.0, "text": "In Swedish", "files": ["broken.png"] });
    let told = set.tool(&key, "message_task", message).await;
    assert!(told.text.contains("has started"), "{}", told.text);
    set.client
        .until(|app| app.tasks[&unstarted].status == TaskStatus::Paused)
        .await;
    let description = &set.client.app.tasks[&unstarted].description;
    assert_eq!(description, "What to do\n\nIn Swedish");
    let first = set.client.app.items.values().find_map(|item| {
        let theirs = set.client.app.chats[&item.chat_id].task_id.as_ref() == Some(&unstarted);
        match &item.content {
            ItemContent::UserMessage(message) if theirs => Some(message.clone()),
            _ => None,
        }
    });
    let first = first.unwrap();
    assert!(first.text.contains("In Swedish"));
    assert_eq!(first.attachments, [picture]);

    // Nothing is made or sent when a file is not there, the user stopped the task, or
    // another task asks.
    let count = set.client.app.tasks.len();
    let new = json!({ "title": "x", "description": "x", "files": ["other.png"] });
    assert!(set.tool(&key, "create_task", new).await.is_error);
    assert_eq!(set.client.app.tasks.len(), count);
    let message = json!({ "task": task.0, "text": "More" });
    let from_task = set.key(&chat);
    let refused = set.tool(&from_task, "message_task", message.clone()).await;
    assert!(refused.is_error);
    set.close(&task, Some(TaskClosure::Canceled)).await;
    assert!(set.tool(&key, "message_task", message).await.is_error);
    assert_eq!(passed_on(&set.client, &chat).len(), 1);
}

#[tokio::test]
async fn passing_work_on_past_the_limit_needs_a_yes_where_it_comes_from() {
    let mut set = begin(&[]).await;
    let (project, chat) = (set.project.clone(), set.chat.clone());
    set.client.say(&chat, "count 1").await;
    set.client.until_idle(&chat).await;
    let (task, task_chat) = set.worked_on("Fix the form").await;
    use_up_the_plan(&set, skipper_server::store::now() + 3_600_000);
    let key = set.key(&chat);
    let allow = |place: AnswerPlace, allowed: bool| {
        Command::SetStandingAnswer(SetStandingAnswer {
            action: AskedFirst::PaidUsage,
            place,
            allowed,
        })
    };
    let here = AnswerPlace::Chat(chat);
    let there = AnswerPlace::Chat(task_chat.clone());
    let mut turns = 1;
    for (answer, goes_on) in [
        (None, false),
        (Some(allow(here.clone(), true)), true),
        (Some(allow(AnswerPlace::Project(project), true)), true),
        // A no to the task itself counts too.
        (Some(allow(there.clone(), false)), false),
        (Some(allow(there, true)), true),
        (Some(allow(here, false)), false),
    ] {
        if let Some(answer) = answer.clone() {
            assert_eq!(set.client.command(answer).await, CommandOutcome::Done);
        }
        let message = json!({ "task": task.0, "text": "count 1" });
        let told = set.tool(&key, "message_task", message).await;
        assert_eq!(!told.is_error, goes_on, "{answer:?}: {}", told.text);
        turns += usize::from(goes_on);
        // One that is still at work gets messages whatever the limit is.
        set.client
            .until(|app| {
                let theirs = app.turns.values().filter(|turn| turn.chat_id == task_chat);
                theirs.count() == turns && app.status(&task_chat) == ChatStatus::Idle
            })
            .await;
    }
}
