use std::time::Duration;

use skipper_server::linear::{Key, Linear, LinearError, Outcome, Reference, Stage, StateKind};
use skipper_server::store::now;

use crate::stand_in::{StandIn, Trouble};

const HOUR: u64 = 60 * 60 * 1000;

async fn start() -> (StandIn, Linear) {
    let stand_in = StandIn::start().await;
    let linear = Linear::new(&StandIn::key(), &stand_in.url).unwrap();
    (stand_in, linear)
}

fn reference(text: &str) -> Reference {
    Reference::parse(text).unwrap()
}

#[tokio::test]
async fn a_ticket_is_imported_with_everything_below_it() {
    let (stand_in, linear) = start().await;
    stand_in.add("top", None);
    stand_in.add("other", None);
    stand_in.add("child", Some("top"));
    stand_in.add("grandchild", Some("child"));
    stand_in.add("archived", Some("top"));
    stand_in.change("archived", now(), |issue| {
        issue["archivedAt"] = issue["updatedAt"].clone();
    });
    stand_in.give_away("grandchild");
    // More than fit on one page.
    for number in 0..120 {
        stand_in.add(&format!("many-{number}"), Some("child"));
    }

    let link = "https://linear.app/acme/issue/ABC-1/title";
    let tickets = linear.import(&reference(link)).await.unwrap();
    assert_eq!(tickets.len(), 123);
    let top = tickets.first().unwrap();
    assert_eq!((top.id.as_str(), top.identifier.as_str()), ("top", "ABC-1"));
    assert_eq!(top.state.kind, StateKind::Unstarted);
    assert_eq!(top.updated_at, 1_700_000_000_001);
    assert_eq!(top.state_since, Some(1_700_000_000_001));
    let find = |id| tickets.iter().find(|ticket| ticket.id == id).unwrap();
    assert_eq!(find("child").parent_id.as_deref(), Some("top"));
    assert!(find("child").mine);
    assert!(!find("grandchild").mine);
    assert_eq!(find("grandchild").assignee.as_deref(), Some("Robin"));

    for missing in ["ABC-999", "https://linear.app/elsewhere/issue/ABC-1"] {
        let error = linear.import(&reference(missing)).await.unwrap_err();
        assert!(matches!(error, LinearError::Refused(_)), "{error}");
    }
}

#[tokio::test]
async fn a_ticket_with_too_much_below_it_is_refused() {
    let (stand_in, linear) = start().await;
    stand_in.add("top", None);
    for number in 0..300 {
        stand_in.add(&format!("child-{number}"), Some("top"));
    }
    // Each batch of them is small enough, but not all together.
    for number in 0..300 {
        stand_in.add(
            &format!("grandchild-{number}"),
            Some(&format!("child-{number}")),
        );
    }
    let error = linear.import(&reference("ABC-1")).await.unwrap_err();
    assert!(error.to_string().contains("more than 500"), "{error}");
}

#[tokio::test]
async fn tickets_can_be_found_to_start_from() {
    let (stand_in, linear) = start().await;
    for id in ["login", "logout", "closed", "theirs"] {
        stand_in.add(id, None);
    }
    stand_in.move_to("closed", "done", now());
    stand_in.give_away("theirs");
    let find = async |text: &str| -> Vec<String> {
        let found = linear.find(text).await.unwrap();
        found.into_iter().map(|ticket| ticket.id).collect()
    };
    assert_eq!(find("").await, ["logout", "login"]);
    assert_eq!(find("OF log").await, ["logout", "login"]);
    assert_eq!(find("abc-4").await, ["theirs"]);
    assert!(find("utf-8").await.is_empty());
}

#[tokio::test]
async fn each_stage_picks_the_right_state() {
    let (stand_in, linear) = start().await;
    let cases = [
        ("todo", Stage::Started, "progress"),
        ("todo", Stage::InReview, "review"),
        ("progress", Stage::InReview, "review"),
        ("review", Stage::Done, "done"),
        ("odd", Stage::Started, "progress"),
        // Never back, and never open again.
        ("review", Stage::Started, "review"),
        ("merged", Stage::InReview, "merged"),
        ("released", Stage::Done, "released"),
        ("canceled", Stage::Done, "canceled"),
        ("done", Stage::Started, "done"),
    ];
    for (index, (from, stage, to)) in cases.into_iter().enumerate() {
        let id = format!("ticket-{index}");
        stand_in.add(&id, None);
        stand_in.move_to(&id, from, now() - HOUR);
        let written = linear.set_stage(&id, stage, now(), None).await.unwrap();
        let expected = if from == to {
            Outcome::NothingToDo
        } else {
            Outcome::Written
        };
        assert_eq!(written.outcome, expected, "{from} {stage:?}");
        assert_eq!(written.ticket.unwrap().state.id, to);
        assert_eq!(stand_in.state(&id), to);
    }
}

#[tokio::test]
async fn a_team_without_a_review_state_keeps_the_ticket_in_progress() {
    let (stand_in, linear) = start().await;
    for (id, from) in [("a", "todo"), ("b", "merged")] {
        stand_in.add(id, None);
        stand_in.move_to(id, from, now() - HOUR);
        stand_in.change(id, now(), |issue| {
            let states = issue["team"]["states"].as_array_mut().unwrap();
            states.retain(|state| state["id"] != "review");
        });
        let stage = Stage::InReview;
        linear.set_stage(id, stage, now(), None).await.unwrap();
    }
    assert_eq!(stand_in.state("a"), "progress");
    assert_eq!(stand_in.state("b"), "merged");
}

#[tokio::test]
async fn other_peoples_tickets_are_never_written_to() {
    let (stand_in, linear) = start().await;
    stand_in.add("theirs", None);
    stand_in.add("nobodys", None);
    stand_in.give_away("theirs");
    stand_in.change("nobodys", now(), |issue| issue["assignee"] = ().into());
    let url = "https://github.com/acme/app/pull/1";
    for id in ["theirs", "nobodys"] {
        let written = linear.set_stage(id, Stage::Started, now(), None).await;
        assert_eq!(written.unwrap().outcome, Outcome::NotYours);
        let written = linear.link_pull_request(id, url, "Fix").await;
        assert_eq!(written.unwrap().outcome, Outcome::NotYours);
    }
    let written = linear.link_pull_request("deleted", url, "Fix").await;
    assert_eq!(written.unwrap().outcome, Outcome::Gone);
    assert_eq!(stand_in.count("SetState") + stand_in.count("Link"), 0);
}

#[tokio::test]
async fn a_link_that_is_there_already_is_left_alone() {
    let (stand_in, linear) = start().await;
    stand_in.add("ticket", None);
    let url = "https://github.com/acme/app/pull/1";
    for expected in [Outcome::Written, Outcome::NothingToDo] {
        let written = linear.link_pull_request("ticket", url, "Fix").await;
        assert_eq!(written.unwrap().outcome, expected);
    }
    assert_eq!(stand_in.links("ticket").len(), 1);
    assert_eq!(stand_in.count("Link"), 1);
}

#[tokio::test]
async fn every_kind_of_failure_is_told_apart() {
    let (stand_in, linear) = start().await;
    let minutes = |minutes: u64| LinearError::RateLimited(Duration::from_secs(minutes * 60));
    for (trouble, expected) in [
        (Trouble::Answer(429, "RATELIMITED", Some(120)), minutes(2)),
        (Trouble::Answer(400, "RATELIMITED", None), minutes(5)),
        (
            Trouble::Answer(429, "RATELIMITED", Some(u64::MAX)),
            minutes(60),
        ),
        (Trouble::Answer(401, "", None), LinearError::BadKey),
        (
            Trouble::Answer(400, "AUTHENTICATION_ERROR", None),
            LinearError::BadKey,
        ),
        (
            Trouble::Answer(200, "INPUT_ERROR", None),
            LinearError::Refused("INPUT_ERROR".into()),
        ),
    ] {
        // A new one each time, because a limit holds for the ones that come after it.
        let linear = Linear::new(&StandIn::key(), &stand_in.url).unwrap();
        stand_in.trouble(&[trouble]);
        assert_eq!(linear.account().await.unwrap_err(), expected);
    }
    for trouble in [
        Trouble::HangUp,
        Trouble::OtherPage,
        Trouble::Answer(502, "", None),
        Trouble::Answer(200, "INTERNAL_SERVER_ERROR", None),
    ] {
        stand_in.trouble(&[trouble]);
        let error = linear.account().await.unwrap_err();
        assert!(matches!(error, LinearError::Unreachable(_)), "{trouble:?}");
    }
    assert_eq!(linear.account().await.unwrap().workspace, "Acme");

    let other = Linear::new(&Key::new("another").unwrap(), &stand_in.url).unwrap();
    assert_eq!(other.account().await.unwrap_err(), LinearError::BadKey);
}

#[tokio::test]
async fn nothing_is_sent_before_linear_allows_it_again() {
    let (stand_in, linear) = start().await;
    let is_limited = |result| matches!(result, Err(LinearError::RateLimited(_)));
    stand_in.trouble(&[Trouble::Answer(429, "RATELIMITED", Some(1))]);
    assert!(is_limited(linear.find("one").await));
    // The next request would work, but it is not sent, whoever asks.
    assert!(is_limited(linear.clone().find("one").await));
    assert_eq!(stand_in.count("Tickets"), 0);
    tokio::time::sleep(Duration::from_millis(1100)).await;
    linear.find("one").await.unwrap();
}
