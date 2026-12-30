use skipper_server::linear::{ENDPOINT, Key, Linear, Outcome, OwnState, Reference, Stage};
use skipper_server::store::now;

fn setting(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("{name} is missing"))
}

/// Changes the real ticket it is given, and everything below it. The key is read from a
/// file, so that it shows up in no command.
///
/// `LINEAR_KEY_FILE=… LINEAR_TICKET=… LINEAR_LINK=… cargo test --test linear -- --ignored`
#[tokio::test]
#[ignore = "changes a ticket in the real Linear"]
async fn a_real_ticket_goes_from_import_to_done() {
    let key = std::fs::read_to_string(setting("LINEAR_KEY_FILE")).unwrap();
    let linear = Linear::new(&Key::new(&key).unwrap(), ENDPOINT).unwrap();
    linear.account().await.unwrap();
    let reference = Reference::parse(&setting("LINEAR_TICKET")).unwrap();
    let link = setting("LINEAR_LINK");

    let tickets = linear.import(&reference).await.unwrap();
    println!("{} tickets", tickets.len());
    let ids: Vec<String> = tickets.iter().map(|ticket| ticket.id.clone()).collect();
    let start = tickets.iter().map(|ticket| ticket.updated_at).max();
    for ticket in tickets.iter().filter(|ticket| ticket.mine) {
        println!("{} is {:?}", ticket.identifier, ticket.state);
        let id = &ticket.id;
        for (stage, set_by_skipper) in [(Stage::Started, None), (Stage::Done, Some(()))] {
            let before = linear.changes(&ids, None).await.unwrap();
            let before = before.iter().find(|other| other.id == *id).unwrap();
            let mine = set_by_skipper.map(|()| OwnState::of(before));
            let written = linear
                .set_stage(id, stage, now(), mine.as_ref())
                .await
                .unwrap();
            println!("{stage:?}: {written:?}");
            assert_ne!(written.outcome, Outcome::Superseded);
            // Skipper relies on this to tell whose change came last.
            assert!(written.ticket.unwrap().state_since.is_some());
            let again = linear
                .set_stage(id, stage, now(), mine.as_ref())
                .await
                .unwrap();
            assert_eq!(again.outcome, Outcome::NothingToDo);
        }
        let title = "Skipper's test link";
        for _ in 0..2 {
            linear.link_pull_request(id, &link, title).await.unwrap();
        }
        let written = linear.link_pull_request(id, &link, title).await.unwrap();
        assert_eq!(written.outcome, Outcome::NothingToDo);
    }
    let changed = linear.changes(&ids, start).await.unwrap();
    for ticket in tickets.iter().filter(|ticket| ticket.mine) {
        let ticket = changed.iter().find(|other| other.id == ticket.id).unwrap();
        assert!(ticket.state.kind.is_closed());
    }
}
