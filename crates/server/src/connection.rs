//! One client's connection.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use futures_util::{SinkExt, StreamExt};
use skipper_protocol::{
    ClientMessage, Command, CommandCall, CommandOutcome, CommandResult, Cursor, DeviceId, Failure,
    FailureReason, FilesPlace, Folders, FoundFiles, Hello, ListFolderQuery,
    OLDEST_PROTOCOL_VERSION, PROTOCOL_VERSION, Paired, Query, QueryCall, QueryOutcome, QueryResult,
    ReadFileQuery, Refused, RefusedReason, ServerMessage, SignIn, TerminalFrame, Welcome,
};
use tokio::sync::{OwnedSemaphorePermit, oneshot};
use tokio::task::JoinSet;
use tokio_tungstenite::tungstenite::{Bytes, Message};
use tracing::{error, info};

use crate::access::random_text;
use crate::changes;
use crate::listener::Socket;
use crate::runner::Server;
use crate::store::Tx;
use crate::terminals::attachments::{Attachments, TerminalNews};
use crate::waiting_messages::Step;
use crate::{attachments, file_search, files, folders};

const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(30);
const SEND_TIMEOUT: Duration = Duration::from_secs(30);
const CHECK_EVERY: Duration = Duration::from_secs(1);
const PING_AFTER: Duration = Duration::from_secs(20);
const GONE_AFTER: Duration = Duration::from_secs(60);
/// How many slow results one client can wait for. Its next message waits too.
const MAX_SLOW: usize = 8;
const EVENT_BATCH: u32 = 500;
/// With more than this to catch up on, starting over is quicker.
const MAX_MISSED: u64 = 10_000;

pub struct Connection {
    server: Arc<Server>,
    socket: Socket,
    fingerprint: String,
}

impl Connection {
    pub fn new(server: Arc<Server>, socket: Socket, fingerprint: String) -> Self {
        Self {
            server,
            socket,
            fingerprint,
        }
    }

    pub async fn run(mut self, stranger: OwnedSemaphorePermit) -> Result<()> {
        let device = match tokio::time::timeout(SIGN_IN_TIMEOUT, self.sign_in()).await?? {
            Ok(device) => device,
            Err(reason) => return self.refuse(reason).await,
        };
        drop(stranger);
        info!("device {} signed in", device.0);
        let result = SignedIn {
            connection: self,
            device: device.clone(),
            seen: None,
            subscribed: false,
            terminals: Attachments::new(),
            slow: JoinSet::new(),
            slow_done: None,
        }
        .run()
        .await;
        info!("device {} left", device.0);
        result
    }

    async fn send(&mut self, message: &ServerMessage) -> Result<()> {
        self.send_raw(Message::text(serde_json::to_string(message)?))
            .await
    }

    async fn send_raw(&mut self, message: Message) -> Result<()> {
        // A client that stops reading gets cut off. It can come back where it was.
        tokio::time::timeout(SEND_TIMEOUT, self.socket.send(message)).await??;
        Ok(())
    }

    async fn refuse(mut self, reason: RefusedReason) -> Result<()> {
        self.send(&ServerMessage::Refused(Refused { reason }))
            .await?;
        self.socket.close(None).await?;
        Ok(())
    }

    /// The next message, or a refusal if it is not one the client may send.
    async fn receive(&mut self) -> Result<Result<ClientMessage, RefusedReason>> {
        loop {
            let Some(message) = self.socket.next().await else {
                bail!("the client left");
            };
            match message? {
                Message::Text(text) => {
                    return Ok(serde_json::from_str(&text).map_err(|_| RefusedReason::BadMessage));
                }
                Message::Ping(_) | Message::Pong(_) => {}
                Message::Close(_) => bail!("the client left"),
                Message::Binary(_) | Message::Frame(_) => {
                    return Ok(Err(RefusedReason::BadMessage));
                }
            }
        }
    }

    /// Until this returns a device, the client learns nothing but the versions the
    /// server speaks, and whether its own pairing or sign-in worked.
    async fn sign_in(&mut self) -> Result<Result<DeviceId, RefusedReason>> {
        let challenge = random_text()?;
        self.send(&ServerMessage::Hello(Hello {
            oldest_protocol: OLDEST_PROTOCOL_VERSION,
            newest_protocol: PROTOCOL_VERSION,
            challenge: challenge.clone(),
        }))
        .await?;
        let mut message = self.receive().await?;
        if let Ok(ClientMessage::Pair(pair)) = &message {
            let Some(device_id) = self.server.store.write(|tx| tx.pair(pair))? else {
                return Ok(Err(RefusedReason::PairingFailed));
            };
            info!("device {} was paired", device_id.0);
            self.send(&ServerMessage::Paired(Paired { device_id }))
                .await?;
            message = self.receive().await?;
        }
        match message {
            Ok(ClientMessage::SignIn(sign_in)) => self.check_sign_in(&sign_in, &challenge),
            Ok(_) => Ok(Err(RefusedReason::BadMessage)),
            Err(reason) => Ok(Err(reason)),
        }
    }

    fn check_sign_in(
        &self,
        sign_in: &SignIn,
        challenge: &str,
    ) -> Result<Result<DeviceId, RefusedReason>> {
        if !(OLDEST_PROTOCOL_VERSION..=PROTOCOL_VERSION).contains(&sign_in.protocol) {
            return Ok(Err(RefusedReason::UnsupportedProtocol));
        }
        let signed_in = self
            .server
            .store
            .write(|tx| tx.sign_in(sign_in, challenge, &self.fingerprint))?;
        Ok(if signed_in {
            Ok(sign_in.device_id.clone())
        } else {
            Err(RefusedReason::SignInFailed)
        })
    }
}

struct SignedIn {
    connection: Connection,
    device: DeviceId,
    /// The last event sent. Missing until the client has subscribed.
    seen: Option<u64>,
    subscribed: bool,
    terminals: Attachments,
    /// Results that take a while.
    slow: JoinSet<ServerMessage>,
    /// Closes when the last command that takes a while is done. The next one waits for it.
    slow_done: Option<oneshot::Receiver<()>>,
}

impl SignedIn {
    async fn run(mut self) -> Result<()> {
        let server = self.connection.server.clone();
        let mut changes = server.store.watch();
        let mut checks = tokio::time::interval(CHECK_EVERY);
        let mut heard = Instant::now();
        let mut pinged = Instant::now();
        self.welcome().await?;

        let refusal = loop {
            tokio::select! {
                message = self.connection.socket.next(), if self.slow.len() < MAX_SLOW => {
                    heard = Instant::now();
                    let message = match message {
                        Some(Ok(Message::Text(text))) => serde_json::from_str(&text).ok(),
                        Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
                        Some(Ok(Message::Binary(frame))) => match TerminalFrame::decode(&frame) {
                            Some(TerminalFrame::Input { channel, bytes }) => {
                                if !server.store.read(|tx| tx.is_paired(&self.device))? {
                                    break Some(RefusedReason::DeviceRemoved);
                                }
                                self.terminals.input(channel, bytes);
                                continue;
                            }
                            _ => None,
                        },
                        Some(Ok(Message::Frame(_))) => None,
                        Some(Ok(Message::Close(_)) | Err(_)) | None => break None,
                    };
                    let Some(message) = message else {
                        break Some(RefusedReason::BadMessage);
                    };
                    if let Err(reason) = self.handle(message).await? {
                        break Some(reason);
                    }
                }
                Some(result) = self.slow.join_next() => {
                    // The device may have been removed since it asked.
                    if !server.store.read(|tx| tx.is_paired(&self.device))? {
                        break Some(RefusedReason::DeviceRemoved);
                    }
                    // The client sees what changed before it sees the result.
                    if self.seen.is_some() && !self.send_new_events().await? {
                        break Some(RefusedReason::DeviceRemoved);
                    }
                    self.connection.send(&result?).await?;
                }
                changed = changes.changed(), if self.seen.is_some() => {
                    changed?;
                    if !self.send_new_events().await? {
                        break Some(RefusedReason::DeviceRemoved);
                    }
                }
                news = self.terminals.next() => match news {
                    TerminalNews::Output(frame) => {
                        self.connection
                            .send_raw(Message::binary(TerminalFrame::Output(frame).encode()))
                            .await?;
                    }
                    TerminalNews::Detached(detached) => {
                        self.connection
                            .send(&ServerMessage::TerminalDetached(detached))
                            .await?;
                    }
                },
                _ = checks.tick() => {
                    // Devices can also be removed by the command line program.
                    if !server.store.read(|tx| tx.is_paired(&self.device))? {
                        break Some(RefusedReason::DeviceRemoved);
                    }
                    if heard.elapsed() > GONE_AFTER {
                        break None;
                    }
                    if pinged.elapsed() > PING_AFTER {
                        pinged = Instant::now();
                        self.connection.send_raw(Message::Ping(Bytes::new())).await?;
                    }
                }
            }
        };
        server.store.write(|tx| tx.touch_device(&self.device))?;
        match refusal {
            Some(reason) => self.connection.refuse(reason).await,
            None => Ok(()),
        }
    }

    async fn welcome(&mut self) -> Result<()> {
        let server = &self.connection.server;
        let (log_id, name) = server
            .store
            .read(|tx| Ok((tx.cursor()?.log_id, tx.meta("server_name")?)))?;
        let welcome = ServerMessage::Welcome(Welcome {
            server_name: name.unwrap_or_default(),
            server_version: env!("CARGO_PKG_VERSION").to_owned(),
            log_id,
            agents: server.versions.fill_in(server.drivers.agents()),
        });
        self.connection.send(&welcome).await
    }

    async fn handle(&mut self, message: ClientMessage) -> Result<Result<(), RefusedReason>> {
        match message {
            ClientMessage::Subscribe(subscribe) if !self.subscribed => {
                self.subscribed = true;
                self.subscribe(subscribe.after).await
            }
            ClientMessage::Command(call) => self.command(call).await,
            ClientMessage::Query(call) => self.query(call).await,
            ClientMessage::AttachTerminal(attach) => {
                let server = &self.connection.server;
                if !server.store.read(|tx| tx.is_paired(&self.device))? {
                    return Ok(Err(RefusedReason::DeviceRemoved));
                }
                self.terminals.attach(server, attach)?;
                Ok(Ok(()))
            }
            ClientMessage::DetachTerminal(detach) => {
                self.terminals.detach(detach.channel);
                Ok(Ok(()))
            }
            ClientMessage::Subscribe(_) | ClientMessage::Pair(_) | ClientMessage::SignIn(_) => {
                Ok(Err(RefusedReason::BadMessage))
            }
        }
    }

    async fn subscribe(&mut self, after: Option<Cursor>) -> Result<Result<(), RefusedReason>> {
        let snapshot = self.connection.server.store.read(|tx| {
            let now = tx.cursor()?;
            let can_continue = after.as_ref().is_some_and(|after| {
                after.log_id == now.log_id
                    && after.seq <= now.seq
                    && now.seq - after.seq <= MAX_MISSED
            });
            Ok(if can_continue {
                None
            } else {
                Some(tx.snapshot()?)
            })
        })?;
        self.seen = match &snapshot {
            Some(snapshot) => Some(snapshot.cursor.seq),
            None => after.map(|after| after.seq),
        };
        if let Some(snapshot) = snapshot {
            self.connection
                .send(&ServerMessage::Snapshot(snapshot))
                .await?;
        }
        if !self.send_new_events().await? {
            return Ok(Err(RefusedReason::DeviceRemoved));
        }
        self.connection.send(&ServerMessage::CaughtUp).await?;
        Ok(Ok(()))
    }

    async fn command(&mut self, call: CommandCall) -> Result<Result<(), RefusedReason>> {
        let server = self.connection.server.clone();
        if let Command::EditMessage(_) | Command::RemoveMessage(_) = call.command {
            if !server.store.read(|tx| tx.is_paired(&self.device))? {
                return Ok(Err(RefusedReason::DeviceRemoved));
            }
            let device = self.device.clone();
            let id = call.id.clone();
            // Saved right here, so that several changes count in the order in which they came.
            let step = server.change_waiting(&device, &call);
            self.slow.spawn(async move {
                let outcome = match step {
                    Ok(Some(Step::Answered(outcome))) => Ok(Some(outcome)),
                    Ok(Some(Step::Asked(_))) => server.waiting_changed(&device, &id).await,
                    Ok(None) => Ok(None),
                    Err(error) => Err(error),
                };
                let outcome = match outcome {
                    Ok(Some(outcome)) => outcome,
                    // The connection notices by itself when its device was removed.
                    Ok(None) => CommandOutcome::Failed(internal_failure()),
                    Err(error) => {
                        error!("a command failed: {error:#}");
                        CommandOutcome::Failed(internal_failure())
                    }
                };
                ServerMessage::CommandResult(CommandResult { id, outcome })
            });
            return Ok(Ok(()));
        }
        if let Command::CloneRepository(clone) = call.command {
            let device = self.device.clone();
            let id = call.id;
            let result = id.clone();
            // Finished even if the app hangs up.
            let running =
                tokio::spawn(async move { server.clone_repository(&device, &id, &clone).await });
            self.slow.spawn(async move {
                let outcome = running.await.map_err(Into::into).flatten();
                let outcome = outcome.unwrap_or_else(|error| {
                    error!("a command failed: {error:#}");
                    CommandOutcome::Failed(internal_failure())
                });
                ServerMessage::CommandResult(CommandResult {
                    id: result,
                    outcome,
                })
            });
            return Ok(Ok(()));
        }
        if matches!(
            call.command,
            Command::ConnectLinear(_) | Command::DisconnectLinear | Command::UpdateServer
        ) {
            let device = self.device.clone();
            let (done, slow_done) = oneshot::channel::<()>();
            let earlier = self.slow_done.replace(slow_done);
            let id = call.id.clone();
            // Like other commands, it is finished even if the app hangs up.
            let running = tokio::spawn(async move {
                let _done = done;
                if let Some(earlier) = earlier {
                    let _ = earlier.await;
                }
                match call.command {
                    Command::UpdateServer => server.updater.run_command(&device, &call.id).await,
                    _ => server.linear.run_command(&device, &call).await,
                }
            });
            self.slow.spawn(async move {
                let outcome = running.await.map_err(Into::into).flatten();
                let outcome = outcome.unwrap_or_else(|error| {
                    error!("a command failed: {error:#}");
                    CommandOutcome::Failed(internal_failure())
                });
                ServerMessage::CommandResult(CommandResult { id, outcome })
            });
            return Ok(Ok(()));
        }
        let result = server.store.write(|tx| {
            if !tx.is_paired(&self.device)? {
                return Ok(None);
            }
            tx.run_command(&self.device, &call, &server.drivers, &server.dir)
                .map(Some)
        });
        let outcome = match result {
            Ok(None) => return Ok(Err(RefusedReason::DeviceRemoved)),
            Ok(Some((outcome, affected))) => {
                for chat in affected {
                    server.wake(&chat);
                }
                outcome
            }
            Err(error) => {
                error!("a command failed: {error:#}");
                CommandOutcome::Failed(internal_failure())
            }
        };
        if !matches!(outcome, CommandOutcome::Failed(_)) {
            server.after_terminal_command(&call.command, &outcome).await;
            if let Command::EditSettings(edit) = &call.command {
                server.describe_start_folders(edit);
            }
        }
        // The client sees what a command changed before it sees the result.
        if self.seen.is_some() && !self.send_new_events().await? {
            return Ok(Err(RefusedReason::DeviceRemoved));
        }
        let result = CommandResult {
            id: call.id,
            outcome,
        };
        self.connection
            .send(&ServerMessage::CommandResult(result))
            .await?;
        Ok(Ok(()))
    }

    /// Events sent before the result are in it, and events sent after it are not.
    async fn query(&mut self, call: QueryCall) -> Result<Result<(), RefusedReason>> {
        if let Query::AgentOptions(query) = call.query {
            let server = self.connection.server.clone();
            if !server.store.read(|tx| tx.is_paired(&self.device))? {
                return Ok(Err(RefusedReason::DeviceRemoved));
            }
            self.slow.spawn(async move {
                let outcome = server.agent_options(&query).await.unwrap_or_else(|error| {
                    error!("a query failed: {error:#}");
                    QueryOutcome::Failed(internal_failure())
                });
                ServerMessage::QueryResult(QueryResult {
                    id: call.id,
                    outcome,
                })
            });
            return Ok(Ok(()));
        }
        if let Query::FindFolders(_) | Query::FindFiles(_) | Query::Attachment(_) = call.query {
            let server = self.connection.server.clone();
            if !server.store.read(|tx| tx.is_paired(&self.device))? {
                return Ok(Err(RefusedReason::DeviceRemoved));
            }
            self.slow.spawn_blocking(move || {
                let outcome = look_on_disk(&server, &call.query).unwrap_or_else(|error| {
                    error!("a query failed: {error:#}");
                    QueryOutcome::Failed(internal_failure())
                });
                ServerMessage::QueryResult(QueryResult {
                    id: call.id,
                    outcome,
                })
            });
            return Ok(Ok(()));
        }
        if let Query::ListFolder(ListFolderQuery { place, .. })
        | Query::ReadFile(ReadFileQuery { place, .. }) = &call.query
        {
            let place = place.clone();
            return self.file_query(call, &place);
        }
        if let Query::FindTickets(query) = call.query {
            let server = self.connection.server.clone();
            self.slow.spawn(async move {
                let outcome = server.linear.find(&query).await;
                ServerMessage::QueryResult(QueryResult {
                    id: call.id,
                    outcome: outcome.unwrap_or_else(|error| {
                        error!("a query failed: {error:#}");
                        QueryOutcome::Failed(internal_failure())
                    }),
                })
            });
            return Ok(Ok(()));
        }
        if matches!(call.query, Query::ChangedFiles(_) | Query::FileChange(_)) {
            let server = self.connection.server.clone();
            if !server.store.read(|tx| tx.is_paired(&self.device))? {
                return Ok(Err(RefusedReason::DeviceRemoved));
            }
            self.slow.spawn(async move {
                let outcome = changes::answer(&server, &call.query).await;
                let outcome = outcome.unwrap_or_else(|error| {
                    error!("the changes could not be read: {error:#}");
                    QueryOutcome::Failed(internal_failure())
                });
                ServerMessage::QueryResult(QueryResult {
                    id: call.id,
                    outcome,
                })
            });
            return Ok(Ok(()));
        }
        let device = self.device.clone();
        let sent = self
            .send_events_and(|tx| {
                Ok(tx.run_query(&device, &call.query).unwrap_or_else(|error| {
                    error!("a query failed: {error:#}");
                    QueryOutcome::Failed(internal_failure())
                }))
            })
            .await?;
        let Some(outcome) = sent else {
            return Ok(Err(RefusedReason::DeviceRemoved));
        };
        let result = QueryResult {
            id: call.id,
            outcome,
        };
        self.connection
            .send(&ServerMessage::QueryResult(result))
            .await?;
        Ok(Ok(()))
    }

    /// A disk can be slow, so this does not hold up the other messages.
    fn file_query(
        &mut self,
        call: QueryCall,
        place: &FilesPlace,
    ) -> Result<Result<(), RefusedReason>> {
        let server = &self.connection.server;
        let found = server.store.read(|tx| {
            let is_paired = tx.is_paired(&self.device)?;
            is_paired
                .then(|| tx.files_folder(place, &server.dir))
                .transpose()
        })?;
        let Some(folder) = found else {
            return Ok(Err(RefusedReason::DeviceRemoved));
        };
        self.slow.spawn_blocking(move || {
            let outcome = match (folder, &call.query) {
                (Some(folder), Query::ListFolder(query)) => files::list(&folder, &query.path),
                (Some(folder), Query::ReadFile(query)) => files::read(&folder, &query.path),
                _ => QueryOutcome::Failed(files::no_place()),
            };
            ServerMessage::QueryResult(QueryResult {
                id: call.id,
                outcome,
            })
        });
        Ok(Ok(()))
    }

    /// Returns false when the device is no longer paired.
    async fn send_new_events(&mut self) -> Result<bool> {
        Ok(self.send_events_and(|_| Ok(())).await?.is_some())
    }

    /// Sends all new events, and returns what `work` read at the moment of the last.
    /// Returns nothing when the device is no longer paired.
    async fn send_events_and<T>(&mut self, work: impl Fn(&Tx) -> Result<T>) -> Result<Option<T>> {
        loop {
            let read = self.connection.server.store.read(|tx| {
                if !tx.is_paired(&self.device)? {
                    return Ok(None);
                }
                let events = match self.seen {
                    Some(seen) => tx.events_after(seen, EVENT_BATCH)?,
                    None => Vec::new(),
                };
                let is_last = events.len() < EVENT_BATCH as usize;
                Ok(Some((events, is_last.then(|| work(tx)).transpose()?)))
            })?;
            let Some((events, result)) = read else {
                return Ok(None);
            };
            for event in events {
                self.seen = Some(event.seq);
                self.connection.send(&ServerMessage::Event(event)).await?;
            }
            if let Some(result) = result {
                return Ok(Some(result));
            }
        }
    }
}

fn internal_failure() -> Failure {
    Failure {
        reason: FailureReason::Internal,
        message: "Something went wrong in the server.".into(),
    }
}

/// Answers a query for which the disk is read, without holding up the database.
fn look_on_disk(server: &Server, query: &Query) -> Result<QueryOutcome> {
    Ok(match query {
        Query::FindFolders(query) => {
            let settings = server.store.read(|tx| tx.settings())?;
            let folders = folders::find(query, &settings);
            QueryOutcome::Folders(Folders { folders })
        }
        Query::FindFiles(query) => {
            let Some(chat) = server.store.read(|tx| tx.chat(&query.chat_id))? else {
                return Ok(QueryOutcome::Failed(Failure {
                    reason: FailureReason::NotFound,
                    message: "That chat does not exist.".into(),
                }));
            };
            let files = file_search::find(query, Path::new(&chat.folder));
            QueryOutcome::Files(FoundFiles { files })
        }
        Query::Attachment(query) => {
            let id = &query.attachment_id;
            let attachment = server.store.read(|tx| tx.whole_attachment(id))?;
            attachments::read_part(query, attachment.as_ref(), &server.dir)?
        }
        _ => bail!("this query is answered from the database"),
    })
}
