//! Connects Skipper's projects to Linear.

use std::sync::Arc;

use anyhow::{Result, bail};
use skipper_protocol::{
    Command, CommandCall, CommandOutcome, DeviceId, Failure, FailureReason, FindTicketsQuery,
    LimitReached, QueryOutcome, Secret, Service, ServiceId, ServiceState, Ticket,
    Tickets as FoundTickets, Timestamp,
};
use tokio::sync::Mutex;
use tracing::error;

use crate::chats::failed;
use crate::linear::sync::{Changes, Connection, Known, Pace, Syncer, Tickets, Write};
use crate::linear::{Account, Key, Keys, Linear, LinearError, Outcome};
use crate::store::{Store, now};

/// The tickets in the database.
pub struct SavedTickets(Arc<Store>);

impl Tickets for SavedTickets {
    fn known(&self) -> Result<Vec<Known>> {
        self.0.read(|tx| tx.known_tickets())
    }

    fn unread(&self) -> Result<Vec<String>> {
        self.0.read(|tx| tx.unread_tickets())
    }

    fn read_until(&self) -> Result<Option<Timestamp>> {
        self.0.read(|tx| tx.tickets_read_until())
    }

    fn save(&self, changes: Changes) -> Result<()> {
        self.0.write(|tx| tx.save_tickets(&changes))
    }

    fn writes(&self) -> Result<Vec<Write>> {
        self.0.read(|tx| tx.ticket_writes())
    }

    fn finish(&self, write: &Write, _outcome: Outcome, ticket: Option<Known>) -> Result<()> {
        self.0
            .write(|tx| tx.finish_ticket_write(write, ticket.as_ref()))
    }

    fn connection(&self, connection: Connection) -> Result<()> {
        let (state, account) = match connection {
            Connection::NotConnected => (ServiceState::SignedOut, None),
            Connection::Connected(account) => (ServiceState::Connected, Some(account)),
            Connection::NeedsKey(account) => (ServiceState::SignInRejected, Some(account)),
            Connection::Waiting { account, why } => {
                let state = match why {
                    LinearError::RateLimited(wait) => ServiceState::LimitReached(LimitReached {
                        until: Some(now() + wait.as_millis() as Timestamp),
                    }),
                    _ => ServiceState::Unreachable,
                };
                (state, Some(account))
            }
        };
        self.show(state, account.as_ref())
    }
}

impl SavedTickets {
    fn show(&self, state: ServiceState, account: Option<&Account>) -> Result<()> {
        let service = Service {
            id: ServiceId::Linear,
            state,
            account: account.map(|account| format!("{} ({})", account.user, account.workspace)),
        };
        self.0.write(|tx| {
            if tx.services()?.contains(&service) {
                return Ok(());
            }
            tx.put_service(&service)
        })
    }
}

pub struct LinearService {
    store: Arc<Store>,
    keys: Keys,
    endpoint: String,
    syncer: Syncer<SavedTickets>,
    /// Held by the one command that may change the key now.
    changing: Mutex<()>,
}

impl LinearService {
    pub fn new(store: Arc<Store>, keys: Keys, endpoint: String) -> Self {
        let tickets = SavedTickets(store.clone());
        Self {
            syncer: Syncer::new(tickets, keys.clone(), endpoint.clone(), Pace::default()),
            store,
            keys,
            endpoint,
            changing: Mutex::new(()),
        }
    }

    /// Runs until it is dropped.
    pub async fn run(&self) {
        tokio::join!(self.syncer.run(), self.watch());
    }

    /// Wakes the sync when something new is waiting for it.
    async fn watch(&self) {
        let mut changes = self.store.watch();
        let mut last = None;
        loop {
            let waiting = self.store.read(|tx| {
                let newest = tx.ticket_writes()?.last().map(|write| write.id);
                Ok((newest, tx.unread_tickets()?))
            });
            match waiting {
                Ok(waiting) => {
                    let is_empty = waiting.0.is_none() && waiting.1.is_empty();
                    if !is_empty && last.as_ref() != Some(&waiting) {
                        self.syncer.wake.notify_one();
                    }
                    last = Some(waiting);
                }
                Err(error) => error!("Linear: {error:#}"),
            }
            if changes.changed().await.is_err() {
                return;
            }
        }
    }

    /// Connects or disconnects, once for each command. It must not be cancelled halfway,
    /// because what waits for the Keychain goes on anyway.
    pub async fn run_command(
        &self,
        device: &DeviceId,
        call: &CommandCall,
    ) -> Result<CommandOutcome> {
        let _changing = self.changing.lock().await;
        let (is_paired, earlier) = self
            .store
            .read(|tx| Ok((tx.is_paired(device)?, tx.earlier_outcome(device, &call.id)?)))?;
        if !is_paired {
            return Ok(failed(
                FailureReason::WrongState,
                "This device was removed.",
            ));
        }
        if let Some(outcome) = earlier {
            return Ok(outcome);
        }
        let outcome = match &call.command {
            Command::ConnectLinear(connect) => self.connect(&connect.api_key).await?,
            Command::DisconnectLinear => self.disconnect().await?,
            _ => bail!("this command is not about Linear"),
        };
        self.store.write(|tx| {
            if tx.is_paired(device)? {
                tx.remember_outcome(device, &call.id, &outcome)?;
            }
            Ok(())
        })?;
        Ok(outcome)
    }

    pub async fn connect(&self, key: &Secret) -> Result<CommandOutcome> {
        let Some(key) = Key::new(&key.0) else {
            return Ok(failed(FailureReason::Invalid, "That is not a Linear key."));
        };
        let account = match Linear::new(&key, &self.endpoint) {
            Ok(linear) => linear.account().await,
            Err(error) => Err(error),
        };
        let account = match account {
            Ok(account) => account,
            Err(error) => return Ok(CommandOutcome::Failed(failure(&error))),
        };
        let keys = self.keys.clone();
        let saved = account.clone();
        // The Keychain can ask the user first.
        tokio::task::spawn_blocking(move || keys.save(&key, &saved)).await??;
        let tickets = &self.syncer.tickets;
        tickets.show(ServiceState::Connected, Some(&account))?;
        self.syncer.wake.notify_one();
        Ok(CommandOutcome::Done)
    }

    async fn disconnect(&self) -> Result<CommandOutcome> {
        let keys = self.keys.clone();
        tokio::task::spawn_blocking(move || keys.remove()).await??;
        self.syncer.tickets.show(ServiceState::SignedOut, None)?;
        self.syncer.wake.notify_one();
        Ok(CommandOutcome::Done)
    }

    pub async fn find(&self, query: &FindTicketsQuery) -> Result<QueryOutcome> {
        let services = self.store.read(|tx| tx.services())?;
        let is_limited = services.iter().any(|service| {
            service.id == ServiceId::Linear
                && matches!(&service.state, ServiceState::LimitReached(limit)
                    if limit.until.is_some_and(|until| until > now()))
        });
        if is_limited {
            return Ok(not_found(
                "Linear asked Skipper to wait. Try again in a few minutes.",
            ));
        }
        let Some(link) = self.syncer.link().await? else {
            return Ok(not_found("Skipper is not connected to Linear."));
        };
        let Some(linear) = &link.client else {
            return Ok(not_found("Linear needs a new key."));
        };
        Ok(match linear.find(&query.text).await {
            Ok(found) => {
                let found = found.iter().take(query.limit as usize);
                QueryOutcome::Tickets(FoundTickets {
                    tickets: found.map(Ticket::from).collect(),
                })
            }
            Err(error) => QueryOutcome::Failed(failure(&error)),
        })
    }
}

fn not_found(message: &str) -> QueryOutcome {
    QueryOutcome::Failed(Failure {
        reason: FailureReason::WrongState,
        message: message.to_owned(),
    })
}

fn failure(error: &LinearError) -> Failure {
    let (reason, message) = match error {
        LinearError::BadKey => (
            FailureReason::Invalid,
            "Linear did not accept the key.".to_owned(),
        ),
        LinearError::Refused(why) => (FailureReason::Invalid, format!("Linear refused: {why}")),
        LinearError::Unreachable(_) => (
            FailureReason::WrongState,
            "Linear does not answer. Try again soon.".to_owned(),
        ),
        LinearError::RateLimited(_) => (
            FailureReason::WrongState,
            "Linear asked Skipper to wait. Try again in a few minutes.".to_owned(),
        ),
    };
    Failure { reason, message }
}
