//! Searching in everything that a server has.

mod common;

use common::{App, Client, TestServer};
use skipper_protocol::*;

async fn search(client: &mut Client, text: &str) -> Vec<SearchResult> {
    let query = SearchQuery {
        text: text.into(),
        limit: 20,
    };
    match client.query(Query::Search(query)).await {
        QueryOutcome::SearchResults(found) => found.results,
        other => panic!("{other:?}"),
    }
}

/// What matches is between brackets.
fn show(pieces: &[SearchText]) -> String {
    let show = |piece: &SearchText| match piece.matches {
        true => format!("[{}]", piece.text),
        false => piece.text.clone(),
    };
    pieces.iter().map(show).collect()
}

fn excerpts(results: &[SearchResult]) -> Vec<String> {
    let excerpts = results.iter().filter_map(|result| result.excerpt.as_ref());
    excerpts.map(|excerpt| show(excerpt)).collect()
}

#[tokio::test]
async fn messages_are_found_by_their_words() {
    let mut server = TestServer::start(5);
    let device = server.pair().await;
    let mut client = server.connect(&device, App::default()).await;
    let chat = client.create_chat(&server, "fake").await;
    client
        .say(&chat, "Why is the Överblick\npage so slow?")
        .await;
    client.until_idle(&chat).await;
    client.say(&chat, "count 3").await;
    client.until_idle(&chat).await;

    // Upper case, accents and unfinished words don't matter, and neither does the order.
    for text in ["overblick", "SLOW pag", "över", "\"slow\"", "slow?"] {
        let found = search(&mut client, text).await;
        let is_there = excerpts(&found).iter().any(|text| text.contains("Why is"));
        assert!(is_there, "{text}: {found:?}");
    }
    let found = search(&mut client, "overblick").await;
    let said = found
        .iter()
        .find(|result| result.excerpt.is_some())
        .unwrap();
    assert!(show(said.excerpt.as_ref().unwrap()).contains("[Överblick] page"));
    let items = client.stored_items(&chat).await;
    let target = MessageTarget {
        chat_id: chat.clone(),
        item_id: items[0].id.clone(),
        position: items[0].position,
    };
    assert_eq!(said.target, SearchTarget::Message(target));
    // What the agent says is found too, once it is complete.
    let count = excerpts(&search(&mut client, "1 2 3").await);
    assert!(
        count.iter().any(|text| text.starts_with("[1] [2] [3]")),
        "{count:?}"
    );

    for nothing in [
        "",
        "  ",
        "- * ( \" ?",
        "slow page elephant",
        "NOT",
        "text:slow",
    ] {
        assert_eq!(search(&mut client, nothing).await, [], "{nothing}");
    }

    server.restart();
    let mut client = server.connect(&device, App::default()).await;
    assert!(!search(&mut client, "overblick").await.is_empty());
}

#[tokio::test]
async fn titles_come_before_messages() {
    let server = TestServer::start(5);
    let device = server.pair().await;
    let mut client = server.connect(&device, App::default()).await;
    let create = Command::CreateProject(CreateProject {
        title: Some("Faster search".into()),
        agent_id: AgentId("fake".into()),
        ticket_id: None,
        repository_folders: vec![],
        start_folder: None,
    });
    let CommandOutcome::ProjectCreated(project) = client.command(create).await else {
        panic!("no project");
    };
    let create = Command::CreateTask(CreateTask {
        project_id: project.project_id.clone(),
        parent_id: None,
        title: "Index the search".into(),
        description: String::new(),
        ticket_id: None,
    });
    client.command(create).await;
    client.say(&project.chat_id, "Is search done?").await;
    client.until_idle(&project.chat_id).await;

    let found = search(&mut client, "sear").await;
    let targets: Vec<&SearchTarget> = found.iter().map(|result| &result.target).collect();
    let titles: Vec<String> = found.iter().map(|result| show(&result.title)).collect();
    // The project's own chat has its title, so it is not listed a second time.
    assert!(matches!(
        targets[..],
        [
            SearchTarget::Project(_) | SearchTarget::Task(_),
            SearchTarget::Project(_) | SearchTarget::Task(_),
            SearchTarget::Message(_),
            ..
        ]
    ));
    assert!(titles.contains(&"Faster [sear]ch".to_owned()), "{titles:?}");
    assert!(
        titles.contains(&"Index the [sear]ch".to_owned()),
        "{titles:?}"
    );
}
