//! The settings that all devices share, and suggestions for folders.

mod common;

use common::{App, Client, TestServer};
use skipper_protocol::{
    AgentDefaults, AgentId, AgentOptionsQuery, ChatId, ChatSettings, Command, CommandOutcome,
    CreateChat, EditSettings, FailureReason, FindFoldersQuery, Folder, Query, QueryOutcome,
    ServerSettings,
};

async fn chat_in(client: &mut Client, folder: Option<&str>) -> CommandOutcome {
    let create = Command::CreateChat(CreateChat {
        settings: None,
        agent_id: AgentId("fake".into()),
        folder: folder.map(Into::into),
        title: None,
        project_id: None,
        task_id: None,
    });
    client.command(create).await
}

async fn edit(client: &mut Client, folder: Option<&str>, agent: Option<&str>) -> CommandOutcome {
    let edit = Command::EditSettings(EditSettings {
        start_folder: folder.map(Into::into),
        add_start_folder: None,
        remove_start_folder: None,
        default_agent_id: agent.map(|agent| AgentId(agent.into())),
        agent_defaults: None,
    });
    client.command(edit).await
}

fn folder_of(client: &Client, created: CommandOutcome) -> String {
    let CommandOutcome::ChatCreated(created) = created else {
        panic!("{created:?}");
    };
    let id: ChatId = created.chat_id;
    client.app.chats[&id].folder.clone()
}

fn is_invalid(outcome: &CommandOutcome) -> bool {
    matches!(outcome, CommandOutcome::Failed(failure) if failure.reason == FailureReason::Invalid)
}

#[tokio::test]
async fn new_chats_start_in_the_start_folder() {
    let mut server = TestServer::start(5);
    let device = server.pair().await;
    let mut client = server.connect(&device, App::default()).await;
    assert_eq!(client.app.settings, ServerSettings::default());
    assert!(is_invalid(&chat_in(&mut client, None).await));

    for wrong in ["/does/not/exist", "relative", "", "~nobody"] {
        assert!(is_invalid(&edit(&mut client, Some(wrong), None).await));
    }
    let unknown = edit(&mut client, None, Some("nobody")).await;
    assert!(matches!(unknown, CommandOutcome::Failed(_)));
    assert_eq!(client.app.settings, ServerSettings::default());

    // The home folder of the test server.
    let home = format!("{}/home", server.folder());
    std::fs::create_dir_all(format!("{home}/code/website")).unwrap();
    let edited = edit(&mut client, Some("~/code"), None).await;
    assert_eq!(edited, CommandOutcome::Done);
    let edited = edit(&mut client, None, Some("fake")).await;
    assert_eq!(edited, CommandOutcome::Done);
    let expected = ServerSettings {
        start_folder: Some(format!("{home}/code")),
        start_folders: vec![format!("{home}/code")],
        default_agent_id: Some(AgentId("fake".into())),
        agent_defaults: vec![],
    };
    assert_eq!(client.app.settings, expected);

    // A device that connects later gets them too, also after a restart.
    server.kill();
    server.restart();
    let mut client = server.connect(&device, App::default()).await;
    assert_eq!(client.app.settings, expected);
    let created = chat_in(&mut client, None).await;
    assert_eq!(folder_of(&client, created), format!("{home}/code"));
    let created = chat_in(&mut client, Some("~/code/website")).await;
    assert_eq!(folder_of(&client, created), format!("{home}/code/website"));

    std::fs::remove_dir_all(format!("{home}/code")).unwrap();
    assert!(is_invalid(&chat_in(&mut client, None).await));
}

#[tokio::test]
async fn folders_are_suggested() {
    let server = TestServer::start(5);
    let device = server.pair().await;
    let mut client = server.connect(&device, App::default()).await;
    let home = format!("{}/home", server.folder());
    std::fs::create_dir_all(format!("{home}/code/website/.git")).unwrap();
    std::fs::create_dir_all(format!("{home}/code/web")).unwrap();
    let edited = edit(&mut client, Some("~/code"), None).await;
    assert_eq!(edited, CommandOutcome::Done);

    let folder = |name: &str, is_repository| Folder {
        path: format!("{home}/code/{name}"),
        is_repository,
    };
    let both = vec![folder("web", false), folder("website", true)];
    for (text, repositories_only, limit, expected) in [
        ("", false, 20, both.clone()),
        ("~/code/we", false, 20, both.clone()),
        ("web", false, 1, both[..1].to_vec()),
        ("web", true, 20, both[1..].to_vec()),
        ("nothing", false, 20, vec![]),
    ] {
        let query = Query::FindFolders(FindFoldersQuery {
            text: text.into(),
            repositories_only,
            limit,
        });
        let QueryOutcome::Folders(found) = client.query(query).await else {
            panic!("no folders for {text}");
        };
        assert_eq!(found.folders, expected, "{text}");
    }
}

#[tokio::test]
async fn a_new_chat_begins_with_the_agents_defaults() {
    let server = TestServer::start(5);
    let device = server.pair().await;
    let mut client = server.connect(&device, App::default()).await;
    let defaults = |agent: &str, plan_first| {
        Command::EditSettings(EditSettings {
            start_folder: None,
            add_start_folder: None,
            remove_start_folder: None,
            default_agent_id: None,
            agent_defaults: Some(AgentDefaults {
                agent_id: AgentId(agent.into()),
                settings: ChatSettings {
                    model: Some("large".into()),
                    effort: None,
                    plan_first,
                    fast: true,
                },
            }),
        })
    };
    let outcome = client.command(defaults("fake", false)).await;
    assert_eq!(outcome, CommandOutcome::Done);
    let chat = client.create_chat(&server, "fake").await;
    let settings = &client.app.chats[&chat].settings;
    assert_eq!(settings.model.as_deref(), Some("large"));
    assert!(settings.fast);
    // An agent that cannot do it, and one that does not exist.
    let failed = |outcome| matches!(outcome, CommandOutcome::Failed(_));
    assert!(failed(client.command(defaults("fake", true)).await));
    assert!(failed(client.command(defaults("nobody", false)).await));
}

#[tokio::test]
async fn an_agent_says_what_it_offers() {
    let server = TestServer::start(5);
    let device = server.pair().await;
    let mut client = server.connect(&device, App::default()).await;
    let query = Query::AgentOptions(AgentOptionsQuery {
        agent_id: AgentId("fake".into()),
        chat_id: None,
    });
    let QueryOutcome::AgentOptions(options) = client.query(query).await else {
        panic!("expected the options");
    };
    assert_eq!(options.models.len(), 2);
    assert_eq!(options.commands[0].name, "count");
}

#[tokio::test]
async fn there_can_be_several_start_folders() {
    let server = TestServer::start(5);
    let device = server.pair().await;
    let mut client = server.connect(&device, App::default()).await;
    let home = format!("{}/home", server.folder());
    let place = |name: &str| format!("{home}/{name}");
    for name in ["acme/api/.git", "tool", "other"] {
        std::fs::create_dir_all(place(name)).unwrap();
    }
    let change = |add: Option<&str>, remove: Option<&str>| {
        Command::EditSettings(EditSettings {
            start_folder: None,
            add_start_folder: add.map(Into::into),
            remove_start_folder: remove.map(Into::into),
            default_agent_id: None,
            agent_defaults: None,
        })
    };
    // The first one is where new chats start, until the user picks another.
    for name in ["~/acme/", "~/tool", "~/acme"] {
        let added = client.command(change(Some(name), None)).await;
        assert_eq!(added, CommandOutcome::Done);
    }
    assert!(is_invalid(
        &client.command(change(Some("~/missing"), None)).await
    ));
    let settings = &client.app.settings;
    assert_eq!(settings.start_folders, [place("acme"), place("tool")]);
    assert_eq!(settings.start_folder, Some(place("acme")));
    edit(&mut client, Some("~/other"), None).await;
    let settings = &client.app.settings;
    assert_eq!(settings.start_folders.len(), 3);
    assert_eq!(settings.start_folder, Some(place("other")));

    // Each gets a file about it, and an agent that starts there reads that.
    let notes = |name: &str| std::path::PathBuf::from(place(name)).join("SKIPPER.md");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !["acme", "tool", "other"]
        .iter()
        .all(|name| notes(name).exists())
    {
        assert!(
            std::time::Instant::now() < deadline,
            "the files are missing"
        );
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    std::fs::write(notes("tool"), "Counts the beans.").unwrap();
    let created = chat_in(&mut client, Some("~/tool")).await;
    let CommandOutcome::ChatCreated(created) = created else {
        panic!("{created:?}");
    };
    client.say(&created.chat_id, "count 1").await;
    client.until_idle(&created.chat_id).await;
    let told = instructions(&server);
    assert!(told.contains("Counts the beans."), "{told}");

    let removed = client.command(change(None, Some(&place("other")))).await;
    assert_eq!(removed, CommandOutcome::Done);
    let settings = &client.app.settings;
    assert_eq!(settings.start_folders, [place("acme"), place("tool")]);
    assert_eq!(settings.start_folder, Some(place("acme")));
    // Only the user deletes files.
    assert!(notes("other").exists());
}

/// What the only agent was told beside its own instructions.
fn instructions(server: &TestServer) -> String {
    let agents = std::fs::read_dir(server.data_dir().join("agents")).unwrap();
    let mut files = agents.map(|agent| agent.unwrap().path().join("instructions.md"));
    std::fs::read_to_string(files.next().unwrap()).unwrap()
}
