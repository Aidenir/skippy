use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::Result;
use skipper_protocol::Timestamp;
use skipper_server::linear::sync::{
    Action, Changes, Connection, Known, Pace, Syncer, Tickets, Write,
};
use skipper_server::linear::{Account, Key, Keys, Linear, LinearError, Outcome, Reference, Stage};
use skipper_server::paths::DataDir;
use skipper_server::store::now;
use tempfile::TempDir;
use tokio::sync::Notify;
use tokio::task::JoinHandle;

use crate::stand_in::{StandIn, Trouble};

const HOUR: u64 = 60 * 60 * 1000;

/// Does what the database will do.
#[derive(Default)]
struct Saved {
    known: BTreeMap<String, Known>,
    read_until: Option<Timestamp>,
    writes: Vec<Write>,
    outcomes: Vec<(u64, Outcome)>,
    connections: Vec<Connection>,
    gone: Vec<String>,
    saves: usize,
}

#[derive(Clone, Default)]
struct Memory(Arc<Mutex<Saved>>);

impl Tickets for Memory {
    fn known(&self) -> Result<Vec<Known>> {
        Ok(self.0.lock().unwrap().known.values().cloned().collect())
    }

    fn read_until(&self) -> Result<Option<Timestamp>> {
        Ok(self.0.lock().unwrap().read_until)
    }

    fn save(&self, changes: Changes) -> Result<()> {
        let mut saved = self.0.lock().unwrap();
        saved.saves += 1;
        for known in changes.changed {
            saved.known.insert(known.ticket.id.clone(), known);
        }
        for id in changes.gone {
            saved.known.remove(&id);
            saved.gone.push(id);
        }
        saved.read_until = changes.read_until;
        Ok(())
    }

    fn writes(&self) -> Result<Vec<Write>> {
        Ok(self.0.lock().unwrap().writes.clone())
    }

    fn finish(&self, write: &Write, outcome: Outcome, ticket: Option<Known>) -> Result<()> {
        let mut saved = self.0.lock().unwrap();
        saved.writes.retain(|other| other.id != write.id);
        saved.outcomes.push((write.id, outcome));
        if let Some(known) = ticket {
            saved.known.insert(known.ticket.id.clone(), known);
        }
        Ok(())
    }

    fn connection(&self, connection: Connection) -> Result<()> {
        self.0.lock().unwrap().connections.push(connection);
        Ok(())
    }
}

struct Setup {
    stand_in: StandIn,
    memory: Memory,
    syncer: Arc<Syncer<Memory>>,
    task: Option<JoinHandle<()>>,
    _folder: TempDir,
}

fn account(connected_at: Timestamp) -> Account {
    Account {
        workspace: "Acme".into(),
        user: "Kim".into(),
        connected_at,
    }
}

impl Setup {
    /// A ticket with two below it, imported but not yet kept in sync.
    async fn new(pace: Pace) -> Self {
        let stand_in = StandIn::start().await;
        stand_in.add("top", None);
        stand_in.add("one", Some("top"));
        stand_in.add("two", Some("top"));
        let folder = tempfile::tempdir().unwrap();
        let keys = Keys::new(&DataDir::open(folder.path().join("data")).unwrap());
        keys.save(&StandIn::key(), &account(1)).unwrap();

        let linear = Linear::new(&StandIn::key(), &stand_in.url).unwrap();
        let reference = Reference::parse("ABC-1").unwrap();
        let memory = Memory::default();
        for ticket in linear.import(&reference).await.unwrap() {
            let known = Known {
                ticket,
                set_by_skipper: None,
            };
            let mut saved = memory.0.lock().unwrap();
            saved.known.insert(known.ticket.id.clone(), known);
        }
        stand_in.world().requests.clear();
        let syncer = Arc::new(Syncer {
            tickets: memory.clone(),
            keys,
            endpoint: stand_in.url.clone(),
            pace,
            wake: Notify::new(),
        });
        Self {
            stand_in,
            memory,
            syncer,
            task: None,
            _folder: folder,
        }
    }

    async fn quick() -> Self {
        let mut setup = Self::new(Pace {
            read: Duration::from_millis(20),
            read_all: Duration::from_secs(60),
        })
        .await;
        setup.start();
        setup
    }

    fn start(&mut self) {
        let syncer = self.syncer.clone();
        self.task = Some(tokio::spawn(async move { syncer.run().await }));
    }

    fn stop(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }

    fn write(&self, id: u64, ticket: &str, decided_at: Timestamp, action: Action) {
        self.saved(|saved| {
            saved.writes.push(Write {
                id,
                ticket_id: ticket.into(),
                decided_at,
                action,
            });
        });
        self.syncer.wake.notify_one();
    }

    fn saved<T>(&self, look: impl FnOnce(&mut Saved) -> T) -> T {
        look(&mut self.memory.0.lock().unwrap())
    }

    async fn until(&self, what: &str, mut check: impl FnMut(&mut Saved) -> bool) {
        for _ in 0..1000 {
            if self.saved(&mut check) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("this did not happen: {what}");
    }

    async fn outcome(&self, id: u64) -> Outcome {
        let find = |saved: &mut Saved| {
            let mut outcomes = saved.outcomes.iter();
            Some(outcomes.find(|(other, _)| *other == id)?.1.clone())
        };
        self.until("a final answer", |saved| find(saved).is_some())
            .await;
        self.saved(find).unwrap()
    }

    /// Waits until everything that is in Linear now has been looked at.
    async fn rounds(&self, count: usize) {
        let start = self.stand_in.count("Tickets");
        self.until("more rounds", |_| {
            self.stand_in.count("Tickets") >= start + count
        })
        .await;
    }
}

impl Drop for Setup {
    fn drop(&mut self) {
        self.stop();
        let _ = self.syncer.keys.remove();
    }
}

fn state(saved: &Saved, id: &str) -> Option<String> {
    Some(saved.known.get(id)?.ticket.state.id.clone())
}

#[tokio::test]
async fn changes_in_linear_arrive_and_nothing_else_is_saved() {
    let setup = Setup::quick().await;
    setup.rounds(3).await;
    let saves = setup.saved(|saved| saved.saves);

    setup.stand_in.move_to("one", "progress", now());
    setup.stand_in.add("late", Some("one"));
    setup.stand_in.change("late", now(), |_| {});
    setup
        .until("the new state and the new ticket", |saved| {
            state(saved, "one").as_deref() == Some("progress") && saved.known.contains_key("late")
        })
        .await;

    // Linear saved this before the last change, but showed it after.
    let earlier = now() - 60_000;
    setup.stand_in.move_to("two", "review", earlier);
    setup
        .until("the late one", |saved| {
            state(saved, "two").as_deref() == Some("review")
        })
        .await;

    // An old ticket is moved here, with one below it that did not change.
    setup.stand_in.add("moved", None);
    setup.stand_in.add("below", Some("moved"));
    let parent = serde_json::json!({ "id": "top" });
    let change = |issue: &mut serde_json::Value| issue["parent"] = parent;
    setup.stand_in.change("moved", now(), change);
    setup
        .until("both", |saved| saved.known.contains_key("below"))
        .await;

    setup.rounds(3).await;
    assert!(setup.saved(|saved| saved.saves) <= saves + 5);
    assert_eq!(setup.saved(|saved| saved.gone.len()), 0);
}

#[tokio::test]
async fn deleted_and_archived_tickets_are_noticed() {
    let mut setup = Setup::new(Pace {
        read: Duration::from_millis(20),
        read_all: Duration::from_millis(20),
    })
    .await;
    setup.start();
    setup.stand_in.change("one", now(), |issue| {
        issue["archivedAt"] = issue["updatedAt"].clone();
    });
    setup.stand_in.delete("two");
    setup
        .until("gone", |saved| {
            saved.gone == ["two"] && saved.known["one"].ticket.archived
        })
        .await;
}

#[tokio::test]
async fn a_write_goes_out_at_once_and_is_not_taken_for_someone_elses() {
    let mut setup = Setup::new(Pace::default()).await;
    setup.start();
    setup
        .until("connected", |saved| !saved.connections.is_empty())
        .await;

    // Decided before the first one arrived, so the ticket's state is newer than it.
    let decided = now();
    tokio::time::sleep(Duration::from_millis(5)).await;
    setup.write(1, "one", decided, Action::Stage(Stage::Started));
    assert_eq!(setup.outcome(1).await, Outcome::Written);
    setup.write(2, "one", decided, Action::Stage(Stage::InReview));
    assert_eq!(setup.outcome(2).await, Outcome::Written);
    assert_eq!(setup.stand_in.state("one"), "review");
    assert_eq!(setup.saved(|saved| state(saved, "one")).unwrap(), "review");
    // Writing does not make it read more often.
    assert_eq!(setup.stand_in.count("Tickets"), 1);
}

#[tokio::test]
async fn the_latest_change_wins() {
    let mut setup = Setup::new(Pace {
        read: Duration::from_millis(20),
        read_all: Duration::from_secs(60),
    })
    .await;
    // Both happened while Skipper was offline.
    setup.stand_in.move_to("one", "odd", now() - HOUR);
    setup.stand_in.move_to("two", "odd", now() - 3 * HOUR);
    let decided = now() - 2 * HOUR;
    setup.write(1, "one", decided, Action::Stage(Stage::Started));
    setup.write(2, "two", decided, Action::Stage(Stage::Started));
    setup.start();
    assert_eq!(setup.outcome(1).await, Outcome::Superseded);
    assert_eq!(setup.outcome(2).await, Outcome::Written);
    assert_eq!(setup.stand_in.state("one"), "odd");
    assert_eq!(setup.stand_in.state("two"), "progress");
    // The losing side learns the winner's state.
    assert_eq!(setup.saved(|saved| state(saved, "one")).unwrap(), "odd");

    // Someone takes back what Skipper did, after Skipper decided on the next step.
    let decided = now();
    setup.stand_in.move_to("two", "todo", decided + 1000);
    setup.write(3, "two", decided, Action::Stage(Stage::InReview));
    assert_eq!(setup.outcome(3).await, Outcome::Superseded);
    assert_eq!(setup.stand_in.state("two"), "todo");
}

#[tokio::test]
async fn a_person_who_moves_a_ticket_away_and_back_also_wins() {
    let mut setup = Setup::new(Pace::default()).await;
    setup.start();
    setup.write(1, "one", now(), Action::Stage(Stage::Started));
    assert_eq!(setup.outcome(1).await, Outcome::Written);
    let decided = now();
    setup.stand_in.move_to("one", "todo", decided + 1000);
    setup.stand_in.move_to("one", "progress", decided + 2000);
    setup.write(2, "one", decided, Action::Stage(Stage::Done));
    assert_eq!(setup.outcome(2).await, Outcome::Superseded);
    assert_eq!(setup.stand_in.state("one"), "progress");
}

#[tokio::test]
async fn only_the_last_of_several_stages_is_sent() {
    let mut setup = Setup::new(Pace::default()).await;
    setup.write(1, "one", now(), Action::Stage(Stage::Started));
    setup.write(2, "one", now(), Action::Stage(Stage::Done));
    setup.start();
    assert_eq!(setup.outcome(2).await, Outcome::Written);
    assert_eq!(setup.outcome(1).await, Outcome::Superseded);
    assert_eq!(setup.stand_in.count("SetState"), 1);
}

#[tokio::test]
async fn a_lost_connection_loses_and_repeats_nothing() {
    let mut setup = Setup::new(Pace {
        read: Duration::from_millis(20),
        read_all: Duration::from_secs(60),
    })
    .await;
    let link = Action::PullRequest {
        url: "https://github.com/acme/app/pull/1".into(),
        title: "Fix".into(),
    };
    setup.write(1, "one", now(), Action::Stage(Stage::Started));
    setup.write(2, "one", now(), link);
    setup.write(3, "missing", now(), Action::Stage(Stage::Started));
    let down = Trouble::Answer(503, "", None);
    setup
        .stand_in
        .trouble(&[Trouble::HangUp, down, Trouble::OtherPage]);
    setup.start();
    setup
        .until("it says that it waits", |saved| {
            let mut connections = saved.connections.iter();
            connections.any(|connection| matches!(connection, Connection::Waiting { .. }))
        })
        .await;
    assert_eq!(setup.outcome(1).await, Outcome::Written);
    assert_eq!(setup.outcome(2).await, Outcome::Written);
    assert_eq!(setup.outcome(3).await, Outcome::Gone);
    assert_eq!(setup.stand_in.links("one").len(), 1);
    setup
        .until("connected again", |saved| {
            matches!(saved.connections.last(), Some(Connection::Connected(_)))
        })
        .await;
}

#[tokio::test]
async fn a_change_whose_answer_was_lost_is_not_made_twice() {
    for (action, request) in [
        (Action::Stage(Stage::Started), "SetState"),
        (
            Action::PullRequest {
                url: "https://github.com/acme/app/pull/1".into(),
                title: "Fix".into(),
            },
            "Link",
        ),
    ] {
        let setup = Setup::quick().await;
        setup.stand_in.world().lose_answer_to = Some(request);
        setup.write(1, "one", now(), action);
        // The second try sees that the first one worked.
        assert_eq!(setup.outcome(1).await, Outcome::NothingToDo);
        assert_eq!(setup.stand_in.count(request), 1);
    }
}

#[tokio::test]
async fn nothing_is_sent_while_linear_asks_to_wait() {
    let mut setup = Setup::new(Pace {
        read: Duration::from_millis(20),
        read_all: Duration::from_secs(60),
    })
    .await;
    let limited = Trouble::Answer(429, "RATELIMITED", Some(1));
    setup.stand_in.trouble(&[limited]);
    setup.start();
    let wait = LinearError::RateLimited(Duration::from_secs(1));
    setup
        .until("it waits", |saved| {
            let account = account(1);
            let why = wait.clone();
            saved.connections == [Connection::Waiting { account, why }]
        })
        .await;
    setup.write(1, "one", now(), Action::Stage(Stage::Started));
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(setup.stand_in.world().requests.len(), 0);
    assert_eq!(setup.outcome(1).await, Outcome::Written);
}

#[tokio::test]
async fn a_removed_key_stops_everything_until_there_is_a_new_one() {
    let setup = Setup::quick().await;
    setup.rounds(1).await;
    setup.stand_in.world().key_removed = true;
    setup
        .until("it needs a key", |saved| {
            saved.connections.last() == Some(&Connection::NeedsKey(account(1)))
        })
        .await;
    let requests = setup.stand_in.world().requests.len();
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(setup.stand_in.world().requests.len(), requests);

    setup.stand_in.world().key_removed = false;
    let key = Key::new(crate::stand_in::KEY).unwrap();
    setup.syncer.keys.save(&key, &account(2)).unwrap();
    setup
        .until("connected", |saved| {
            saved.connections.last() == Some(&Connection::Connected(account(2)))
        })
        .await;
    setup.syncer.keys.remove().unwrap();
    setup
        .until("disconnected", |saved| {
            saved.connections.last() == Some(&Connection::NotConnected)
        })
        .await;
}

#[tokio::test]
async fn work_continues_where_it_was_after_a_restart() {
    let mut setup = Setup::quick().await;
    setup.write(1, "one", now(), Action::Stage(Stage::Started));
    setup.outcome(1).await;
    setup.stop();
    let decided = now() - 1;
    setup.stand_in.move_to("two", "review", now());
    setup.write(2, "one", decided, Action::Stage(Stage::InReview));
    setup.start();
    assert_eq!(setup.outcome(2).await, Outcome::Written);
    setup
        .until("the change that was missed", |saved| {
            state(saved, "two").as_deref() == Some("review")
        })
        .await;
}
