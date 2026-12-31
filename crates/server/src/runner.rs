//! Keeps each chat's agent going. One task per chat with something to do.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use anyhow::{Context, Result};
use skipper_protocol::ChatId;
use tokio::process::Child;
use tokio::sync::Notify;
use tracing::{error, info};

use crate::agent_events::Session;
use crate::changes::ReadChanges;
use crate::cloning::Cloning;
use crate::driver::{Driver, Drivers, Phase};
use crate::github;
use crate::holder::{FromHolder, HolderFiles, ToHolder};
use crate::identity::write_private;
use crate::linear_service::LinearService;
use crate::link::{Holders, Link, ending, read_lines};
use crate::options::KnownOptions;
use crate::paths::{DataDir, create_private_dir};
use crate::store::Store;
use crate::updater::Updater;
use crate::versions::AgentVersions;

/// Output that arrives within this time becomes one event per text.
const GATHER: Duration = Duration::from_millis(30);
const RETRY: Duration = Duration::from_secs(5);

/// Everything the parts of a server share.
pub struct Server {
    pub store: Arc<Store>,
    pub dir: DataDir,
    pub drivers: Drivers,
    pub versions: Arc<AgentVersions>,
    pub cloning: Cloning,
    pub holders: Holders,
    pub runners: Runners,
    pub options: KnownOptions,
    pub linear: LinearService,
    pub updater: Updater,
    pub github: github::Settings,
    pub read_changes: ReadChanges,
}

#[derive(Default)]
pub struct Runners(Mutex<HashMap<ChatId, Arc<Notify>>>);

impl Server {
    /// Finds the agents that kept running, and starts those that should be.
    pub fn resume_all(self: &Arc<Self>) -> Result<()> {
        for chat in self.store.read(|tx| tx.chats_with_work())? {
            self.wake(&chat);
        }
        Ok(())
    }

    /// Makes sure someone looks at what this chat needs. What it needs is in the
    /// database, so waking a chat too often does no harm.
    pub fn wake(self: &Arc<Self>, chat: &ChatId) {
        let mut runners = self.runners.lock();
        if let Some(wake) = runners.get(chat) {
            wake.notify_one();
            return;
        }
        let wake = Arc::new(Notify::new());
        runners.insert(chat.clone(), wake.clone());
        let server = self.clone();
        let chat = chat.clone();
        tokio::spawn(async move {
            while !server.retire(&chat) {
                if let Err(error) = server.run_agent(&chat, &wake).await {
                    error!("chat {}: {error:#}", chat.0);
                    tokio::time::sleep(RETRY).await;
                }
            }
        });
    }

    /// Ends the task if there is nothing to do. The check holds the same lock as
    /// `wake`, so a wake either finds the task or starts a new one.
    fn retire(&self, chat: &ChatId) -> bool {
        let mut runners = self.runners.lock();
        let has_work = self
            .store
            .read(|tx| {
                Ok(tx.live_session(chat)?.is_some()
                    || (tx.needs_agent(chat)? && !tx.is_held_back(chat)?))
            })
            // Trying again is safer than dropping work.
            .unwrap_or(true);
        if !has_work {
            runners.remove(chat);
        }
        !has_work
    }

    fn files(&self, session: &Session) -> HolderFiles {
        HolderFiles(self.dir.agent(&session.id))
    }

    /// Follows the chat's agent until its process ends, and starts it first if needed.
    async fn run_agent(&self, chat: &ChatId, wake: &Notify) -> Result<()> {
        let live = self.store.read(|tx| tx.live_session(chat))?;
        let (mut session, started) = match live {
            Some(session) => (session, None),
            None => self.start_agent(chat).await?,
        };
        let driver = self.drivers.get(&session.agent_id)?;
        let files = self.files(&session);

        let mut link = Link::connect(&files, started).await?;
        while let Some(connected) = link {
            self.follow(&mut session, &*driver, &files, connected, wake)
                .await?;
            // Finds nothing once the holder has let go, and then all output is saved.
            link = Link::connect(&files, None).await?;
        }
        while self
            .read_output(&mut session, &*driver, &files, true)
            .await?
        {}
        let detail = ending(&files);
        info!("chat {}: the agent ended: {detail}", chat.0);
        self.store
            .write(|tx| tx.session_ended(&session, &detail, &self.drivers, &self.dir))?;
        let _ = std::fs::remove_dir_all(&files.0);
        Ok(())
    }

    async fn start_agent(&self, chat: &ChatId) -> Result<(Session, Option<Child>)> {
        let chat = self
            .store
            .read(|tx| tx.chat(chat))?
            .context("the chat is missing")?;
        let driver = self.drivers.get(&chat.agent_id)?;
        let about_folder = self.about_start_folder(&chat).await?;
        // Saved first. If the server dies here, the next one sees that nothing started.
        let program = &self.holders.program;
        let (session, start) = self
            .store
            .write(|tx| tx.create_session(&chat, &*driver, program, &self.dir, &about_folder))?;
        let files = self.files(&session);
        if let Some(project) = &start.project {
            create_private_dir(&files.0)?;
            let tools = &project.tools;
            write_private(Path::new(&tools.file), &tools.to_json().to_string())?;
            write_private(&project.instructions_file(), &project.instructions)?;
        }
        let child = self.holders.start(&files, &driver.launch(&start))?;
        Ok((session, Some(child)))
    }

    /// Returns when the holder is gone.
    async fn follow(
        &self,
        session: &mut Session,
        driver: &dyn Driver,
        files: &HolderFiles,
        mut link: Link,
        wake: &Notify,
    ) -> Result<()> {
        let mut sent = 0;
        let mut stopping = false;
        loop {
            while self.read_output(session, driver, files, false).await? {}

            let (inputs, done) = self.store.write(|tx| {
                tx.hand_over_messages(session, driver, &self.dir)?;
                Ok((
                    tx.inputs_after(&session.id, sent)?,
                    driver.phase(&session.driver_state) == Phase::Broken
                        || tx.is_done_with_agent(&session.chat_id)?
                        || tx.can_switch(&session.chat_id)?,
                ))
            })?;
            for input in inputs {
                sent = input.seq;
                let message = ToHolder::Input {
                    seq: input.seq,
                    data: input.data,
                };
                if link.send(&message).await.is_err() {
                    return Ok(());
                }
            }
            if done && !stopping {
                stopping = true;
                if link.send(&ToHolder::Stop { at_once: false }).await.is_err() {
                    return Ok(());
                }
            }

            let settles_after = driver.settles_after(&session.driver_state);
            tokio::select! {
                () = wake.notified() => {}
                () = tokio::time::sleep(settles_after.unwrap_or_default()),
                    if settles_after.is_some() => self.settle(session, driver)?,
                news = link.next() => match news {
                    Some(FromHolder::OutputGrew) => tokio::time::sleep(GATHER).await,
                    Some(FromHolder::InputWritten { seq }) => {
                        self.store.write(|tx| tx.input_arrived(&session.id, seq))?;
                    }
                    None => return Ok(()),
                },
            }
        }
    }

    /// Ends the turn of an agent that went quiet.
    fn settle(&self, session: &mut Session, driver: &dyn Driver) -> Result<()> {
        let mut next = session.clone();
        let events = driver.settle(&mut next.driver_state);
        self.store.write(|tx| tx.apply(&next, events, &self.dir))?;
        *session = next;
        Ok(())
    }

    /// Saves the next batch of output. Returns whether there was any.
    async fn read_output(
        &self,
        session: &mut Session,
        driver: &dyn Driver,
        files: &HolderFiles,
        finished: bool,
    ) -> Result<bool> {
        let (lines, offset) = read_lines(files, session.offset, finished).await?;
        if offset == session.offset {
            return Ok(false);
        }
        let mut next = session.clone();
        next.offset = offset;
        let events = lines
            .iter()
            .flat_map(|line| driver.read(&mut next.driver_state, line))
            .collect::<Vec<_>>();
        self.store.write(|tx| {
            let events = tx.let_through(&next, driver, events)?;
            tx.apply(&next, events, &self.dir)
        })?;
        *session = next;
        Ok(true)
    }
}

impl Runners {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<ChatId, Arc<Notify>>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
