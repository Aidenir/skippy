//! Keeps Skipper's copy of the tickets and Linear the same.

use std::collections::BTreeSet;
use std::time::Duration;

use anyhow::Result;
use serde::{Deserialize, Serialize};
use skipper_protocol::Timestamp;
use tokio::sync::{Mutex, Notify};
use tokio::time::Instant;
use tracing::{error, info, warn};

use super::{Account, Keys, Linear, LinearError, Outcome, OwnState, Stage, Ticket, Written};

/// What the sync needs from the database.
pub trait Tickets: Send + Sync {
    /// Every ticket that belongs to a project.
    fn known(&self) -> Result<Vec<Known>>;

    /// Ids of tickets that a project needs, but that were never saved.
    fn unread(&self) -> Result<Vec<String>>;

    /// How far changes were read, from the last `save`.
    fn read_until(&self) -> Result<Option<Timestamp>>;

    /// Saves all of this in one transaction. A ticket can have been imported meanwhile,
    /// so one that is saved with a later `updated_at` stays as it is.
    fn save(&self, changes: Changes) -> Result<()>;

    /// What still has to be written to Linear, oldest first.
    fn writes(&self) -> Result<Vec<Write>>;

    /// Removes a write from the queue, and saves the ticket it returned with it.
    fn finish(&self, write: &Write, outcome: Outcome, ticket: Option<Known>) -> Result<()>;

    fn connection(&self, connection: Connection) -> Result<()>;
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Known {
    pub ticket: Ticket,
    /// The state Skipper gave it, for as long as it has that state.
    pub set_by_skipper: Option<OwnState>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Changes {
    /// Changed tickets, and new ones below a known ticket.
    pub changed: Vec<Known>,
    /// Ids of tickets that were deleted, or that the user can no longer see.
    pub gone: Vec<String>,
    pub read_until: Option<Timestamp>,
}

/// One thing to write. It stays in the queue until Linear has given a final answer, so
/// it can be sent twice. That does no harm.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Write {
    pub id: u64,
    pub ticket_id: String,
    /// When Skipper decided this. Later changes in Linear win over it.
    pub decided_at: Timestamp,
    pub action: Action,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Action {
    Stage(Stage),
    PullRequest { url: String, title: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Connection {
    NotConnected,
    Connected(Account),
    /// Linear no longer takes this account's key, or it could not be read.
    NeedsKey(Account),
    /// It will be tried again without anyone doing something.
    Waiting {
        account: Account,
        why: LinearError,
    },
}

/// How often things happen. Tests use shorter times.
#[derive(Debug, Clone, Copy)]
pub struct Pace {
    pub read: Duration,
    /// Reads every known ticket, which is the only way to notice deleted ones.
    pub read_all: Duration,
}

impl Default for Pace {
    fn default() -> Self {
        Self {
            read: Duration::from_secs(60),
            read_all: Duration::from_secs(60 * 60),
        }
    }
}

impl Pace {
    /// How long to do nothing after a round.
    fn pause(&self, connection: &Connection, since_read: Option<Duration>) -> Duration {
        match (connection, since_read) {
            (Connection::Connected(_), Some(since)) => self.read.saturating_sub(since),
            (
                Connection::Waiting {
                    why: LinearError::RateLimited(wait),
                    ..
                },
                _,
            ) => *wait,
            // Reading is not what comes next, so it cannot be overdue.
            _ => self.read,
        }
    }
}

/// Changes are read again for this long, in case one was saved in Linear while the last
/// answer was on its way. Tickets that did not change are ignored.
const OVERLAP: Timestamp = 5 * 60 * 1000;

pub struct Syncer<T> {
    pub tickets: T,
    keys: Keys,
    endpoint: String,
    pace: Pace,
    /// Notified when there is something to read or write, or a new key.
    pub wake: Notify,
    link: Mutex<Option<Link>>,
    /// Held while the connection is shown, so that an old one never follows a new one.
    showing: std::sync::Mutex<()>,
}

/// What the loop remembers. Losing it with a restart only costs a few requests.
#[derive(Default)]
struct Memory {
    account: Option<Account>,
    shown: Option<Connection>,
    last_read: Option<Instant>,
    last_read_all: Option<Instant>,
    /// Unread tickets that Linear did not give. They are tried again when all are read.
    refused: BTreeSet<String>,
}

/// The connection to one account.
#[derive(Clone)]
pub struct Link {
    pub account: Account,
    /// Nothing if the key does not work.
    pub client: Option<Linear>,
}

impl<T: Tickets> Syncer<T> {
    pub fn new(tickets: T, keys: Keys, endpoint: String, pace: Pace) -> Self {
        Self {
            tickets,
            keys,
            endpoint,
            pace,
            wake: Notify::new(),
            link: Mutex::new(None),
            showing: std::sync::Mutex::new(()),
        }
    }

    /// The connection to use now. Nothing if there is no account.
    pub async fn link(&self) -> Result<Option<Link>> {
        let mut link = self.link.lock().await;
        let Some(account) = self.keys.account()? else {
            *link = None;
            return Ok(None);
        };
        if link.as_ref().map(|link| &link.account) != Some(&account) {
            *link = Some(Link {
                client: self.open().await?,
                account,
            });
        }
        Ok(link.clone())
    }

    /// Shows another account, or none. The keys have to be changed already.
    pub fn account_changed(&self, connection: Connection) -> Result<()> {
        let _showing = self.showing.lock().unwrap();
        self.tickets.connection(connection)?;
        self.wake.notify_one();
        Ok(())
    }

    /// Runs until it is dropped.
    pub async fn run(&self) {
        let mut memory = Memory::default();
        loop {
            let connection = match self.round(&mut memory).await {
                Ok(connection) => connection,
                Err(error) => {
                    error!("Linear: {error:#}");
                    tokio::time::sleep(self.pace.read).await;
                    continue;
                }
            };
            let since_read = memory.last_read.map(|last| last.elapsed());
            let pause = self.pace.pause(&connection, since_read);
            let is_waiting = matches!(connection, Connection::Waiting { .. });
            match self.show(&mut memory, connection) {
                Ok(true) => {}
                // What was read is about an account that is no longer connected.
                Ok(false) => continue,
                Err(error) => error!("Linear: {error:#}"),
            }
            if is_waiting {
                self.wait_or_change(pause, memory.account.as_ref()).await;
            } else {
                let _ = tokio::time::timeout(pause, self.wake.notified()).await;
            }
        }
    }

    /// Ends early only for another account. Something new to write is no reason to ask
    /// Linear sooner.
    async fn wait_or_change(&self, pause: Duration, account: Option<&Account>) {
        let until = Instant::now() + pause;
        loop {
            let left = until.saturating_duration_since(Instant::now());
            // Another program can change the account too, and wakes nobody.
            let look_again = left.min(self.pace.read);
            let _ = tokio::time::timeout(look_again, self.wake.notified()).await;
            let is_same = match self.keys.account() {
                Ok(now) => now.as_ref() == account,
                Err(_) => true,
            };
            if Instant::now() >= until || !is_same {
                return;
            }
        }
    }

    /// Returns whether this is still the account that is connected.
    fn show(&self, memory: &mut Memory, connection: Connection) -> Result<bool> {
        let _showing = self.showing.lock().unwrap();
        if self.keys.account()? != memory.account {
            return Ok(false);
        }
        if memory.shown.as_ref() == Some(&connection) {
            return Ok(true);
        }
        match &connection {
            Connection::NotConnected => info!("not connected to Linear"),
            Connection::Connected(_) => info!("connected to Linear"),
            Connection::NeedsKey(_) => warn!("Linear needs a new key"),
            Connection::Waiting { why, .. } => warn!("{why}"),
        }
        self.tickets.connection(connection.clone())?;
        memory.shown = Some(connection);
        Ok(true)
    }

    /// Writes and reads what is due. Errors are only those of this machine.
    async fn round(&self, memory: &mut Memory) -> Result<Connection> {
        let link = self.link().await?;
        let account = link.as_ref().map(|link| link.account.clone());
        if memory.account != account {
            *memory = Memory {
                account,
                shown: memory.shown.take(),
                ..Memory::default()
            };
        }
        let Some(Link { account, client }) = link else {
            return Ok(Connection::NotConnected);
        };
        let Some(client) = &client else {
            return Ok(Connection::NeedsKey(account));
        };

        let mut result = self.write_all(client).await?;
        let is_due = |last: Option<Instant>, every| last.is_none_or(|at| at.elapsed() >= every);
        if result.is_ok() {
            if is_due(memory.last_read_all, self.pace.read_all) {
                memory.refused.clear();
            }
            result = self.read_new(client, &mut memory.refused).await?;
        }
        if result.is_ok() && is_due(memory.last_read, self.pace.read) {
            let everything = is_due(memory.last_read_all, self.pace.read_all);
            result = self.read(client, everything).await?;
            if result.is_ok() {
                memory.last_read = Some(Instant::now());
                if everything {
                    memory.last_read_all = memory.last_read;
                }
            }
        }
        Ok(match result {
            Ok(()) => Connection::Connected(account),
            Err(LinearError::BadKey) => {
                let mut link = self.link.lock().await;
                if let Some(link) = link.as_mut().filter(|link| link.account == account) {
                    link.client = None;
                }
                Connection::NeedsKey(account)
            }
            Err(why) => Connection::Waiting { account, why },
        })
    }

    async fn open(&self) -> Result<Option<Linear>> {
        let keys = self.keys.clone();
        // Not tried again until there is a new account, because a Mac may ask the user
        // each time.
        let key = match tokio::task::spawn_blocking(move || keys.key()).await? {
            Ok(key) => key,
            Err(error) => {
                error!("{error:#}");
                return Ok(None);
            }
        };
        Ok(Linear::new(&key, &self.endpoint).ok())
    }

    async fn write_all(&self, linear: &Linear) -> Result<Result<(), LinearError>> {
        let writes = self.tickets.writes()?;
        for (index, write) in writes.iter().enumerate() {
            let later = writes.iter().skip(index + 1);
            if later.clone().any(|later| replaces(later, write)) {
                self.tickets.finish(write, Outcome::Superseded, None)?;
                continue;
            }
            // Read each time, because the write before it can have changed it.
            let known = self.tickets.known()?;
            let known = known
                .iter()
                .find(|known| known.ticket.id == write.ticket_id);
            let before = known.and_then(|known| known.set_by_skipper.as_ref());
            let written = match send(linear, write, before).await {
                Ok(written) => written,
                Err(LinearError::Refused(why)) => {
                    warn!("Linear refused a change: {why}");
                    Written {
                        outcome: Outcome::Refused(why),
                        ticket: None,
                    }
                }
                Err(error) => return Ok(Err(error)),
            };
            let changed_state =
                written.outcome == Outcome::Written && matches!(write.action, Action::Stage(_));
            let ticket = written.ticket.map(|ticket| {
                if changed_state {
                    Known {
                        set_by_skipper: Some(OwnState::of(&ticket)),
                        ticket,
                    }
                } else {
                    seen(ticket, before)
                }
            });
            self.tickets.finish(write, written.outcome, ticket)?;
        }
        Ok(Ok(()))
    }

    /// Reads tickets that a project started to use, with everything below them.
    async fn read_new(
        &self,
        linear: &Linear,
        refused: &mut BTreeSet<String>,
    ) -> Result<Result<(), LinearError>> {
        for id in self.tickets.unread()? {
            if refused.contains(&id) {
                continue;
            }
            let found = match linear.changes(std::slice::from_ref(&id), None).await {
                Ok(found) => found,
                Err(LinearError::Refused(why)) => {
                    warn!("Linear refused a ticket: {why}");
                    Vec::new()
                }
                Err(error) => return Ok(Err(error)),
            };
            if !found.iter().any(|ticket| ticket.id == id) {
                refused.insert(id);
                continue;
            }
            self.tickets.save(Changes {
                changed: found.into_iter().map(|ticket| seen(ticket, None)).collect(),
                gone: Vec::new(),
                // Other tickets may have older changes that were not read yet.
                read_until: self.tickets.read_until()?,
            })?;
        }
        Ok(Ok(()))
    }

    async fn read(&self, linear: &Linear, everything: bool) -> Result<Result<(), LinearError>> {
        let known = self.tickets.known()?;
        if known.is_empty() {
            return Ok(Ok(()));
        }
        let ids: Vec<String> = known.iter().map(|known| known.ticket.id.clone()).collect();
        let read_until = self.tickets.read_until()?;
        let since = read_until
            .filter(|_| !everything)
            .map(|time| time.saturating_sub(OVERLAP));
        let found = match linear.changes(&ids, since).await {
            Ok(found) => found,
            Err(error) => return Ok(Err(error)),
        };

        let mut changes = Changes {
            read_until: found
                .iter()
                .map(|ticket| ticket.updated_at)
                .max()
                .max(read_until),
            ..Changes::default()
        };
        if since.is_none() {
            let is_gone = |id: &&String| !found.iter().any(|ticket| ticket.id == **id);
            changes.gone = ids.iter().filter(is_gone).cloned().collect();
        }
        for ticket in found {
            let old = known.iter().find(|known| known.ticket.id == ticket.id);
            if old.is_none_or(|old| old.ticket != ticket) {
                let before = old.and_then(|old| old.set_by_skipper.as_ref());
                changes.changed.push(seen(ticket, before));
            }
        }
        let is_news = changes.read_until != read_until
            || !changes.changed.is_empty()
            || !changes.gone.is_empty();
        if is_news {
            self.tickets.save(changes)?;
        }
        Ok(Ok(()))
    }
}

async fn send(
    linear: &Linear,
    write: &Write,
    set_by_skipper: Option<&OwnState>,
) -> Result<Written, LinearError> {
    let id = &write.ticket_id;
    match &write.action {
        Action::Stage(stage) => {
            linear
                .set_stage(id, *stage, write.decided_at, set_by_skipper)
                .await
        }
        Action::PullRequest { url, title } => linear.link_pull_request(id, url, title).await,
    }
}

/// Only the last stage of a ticket matters.
fn replaces(later: &Write, write: &Write) -> bool {
    let are_stages =
        matches!(later.action, Action::Stage(_)) && matches!(write.action, Action::Stage(_));
    are_stages && later.ticket_id == write.ticket_id
}

/// A ticket that came from Linear. If it left the state Skipper gave it, someone moved it.
fn seen(ticket: Ticket, set_by_skipper: Option<&OwnState>) -> Known {
    let state = set_by_skipper.filter(|state| **state == OwnState::of(&ticket));
    Known {
        set_by_skipper: state.cloned(),
        ticket,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn there_is_always_a_pause_when_nothing_can_be_read() {
        let pace = Pace::default();
        let account = Account {
            workspace: "Acme".into(),
            user: "Kim".into(),
            connected_at: 1,
        };
        let why = LinearError::BadKey;
        let long_ago = Some(pace.read * 10);
        for connection in [
            Connection::NotConnected,
            Connection::NeedsKey(account.clone()),
            Connection::Waiting {
                account: account.clone(),
                why,
            },
        ] {
            assert_eq!(pace.pause(&connection, long_ago), pace.read);
        }
        let connected = Connection::Connected(account);
        assert_eq!(pace.pause(&connected, long_ago), Duration::ZERO);
        assert_eq!(
            pace.pause(&connected, Some(pace.read / 4)),
            pace.read * 3 / 4
        );
    }
}
