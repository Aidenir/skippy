//! Asks an agent which models and commands it offers.

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use skipper_protocol::{
    AgentId, AgentOptions, AgentOptionsQuery, Failure, FailureReason, QueryOutcome,
};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;

use crate::driver::Driver;
use crate::runner::Server;

/// The first start after an agent was installed can take most of a minute.
const MAX_WAIT: Duration = Duration::from_secs(90);
/// Clients ask every time the user opens a list.
const KEPT: Duration = Duration::from_secs(5 * 60);
/// An agent that needed this long can have left something out.
const SLOW: Duration = Duration::from_secs(8);
const KEPT_IF_SLOW: Duration = Duration::from_secs(20);

/// The latest answers and until when they count, by agent and folder.
#[derive(Default)]
pub struct KnownOptions(Mutex<HashMap<(AgentId, PathBuf), (Instant, AgentOptions)>>);

impl KnownOptions {
    fn get(&self, key: &(AgentId, PathBuf)) -> Option<AgentOptions> {
        let mut known = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        known.retain(|_, (end, _)| Instant::now() < *end);
        known.get(key).map(|(_, options)| options.clone())
    }

    fn put(&self, key: (AgentId, PathBuf), options: AgentOptions, took: Duration) {
        let kept = if took < SLOW { KEPT } else { KEPT_IF_SLOW };
        let mut known = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        known.insert(key, (Instant::now() + kept, options));
    }
}

fn failure(reason: FailureReason, message: &str) -> QueryOutcome {
    QueryOutcome::Failed(Failure {
        reason,
        message: message.to_owned(),
    })
}

impl Server {
    pub async fn agent_options(&self, query: &AgentOptionsQuery) -> Result<QueryOutcome> {
        let Some(driver) = self.drivers.find(&query.agent_id) else {
            return Ok(failure(
                FailureReason::NotFound,
                "This server does not have that agent.",
            ));
        };
        if driver.ask_options().is_none() {
            return Ok(failure(
                FailureReason::Unsupported,
                "This agent does not say what it offers.",
            ));
        }
        let folder = self.store.read(|tx| {
            let Some(id) = &query.chat_id else {
                return Ok(tx.settings()?.start_folder);
            };
            let Some(chat) = tx.chat(id)? else {
                return Ok(None);
            };
            // Starting an agent in a repository can run what is in it.
            let is_held_back = match &chat.project_id {
                Some(project) => tx.waits_for_trust(project)?,
                None => false,
            };
            Ok((!is_held_back).then_some(chat.folder))
        })?;
        let folder = folder
            .map(PathBuf::from)
            .filter(|folder| folder.is_dir())
            .unwrap_or_else(|| self.dir.empty());
        let key = (query.agent_id.clone(), folder);
        if let Some(options) = self.options.get(&key) {
            return Ok(QueryOutcome::AgentOptions(options));
        }
        let began = Instant::now();
        let asked = tokio::time::timeout(MAX_WAIT, ask(&*driver, &key.1)).await;
        let options = asked.context("the agent did not say what it offers")??;
        self.options.put(key, options.clone(), began.elapsed());
        Ok(QueryOutcome::AgentOptions(options))
    }
}

async fn ask(driver: &dyn Driver, folder: &std::path::Path) -> Result<AgentOptions> {
    let ask = driver
        .ask_options()
        .context("the agent cannot be asked for this")?;
    let mut command = Command::new(&ask.launch.program);
    command
        .args(&ask.launch.arguments)
        .envs(&ask.launch.environment)
        .current_dir(folder)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    for name in &ask.launch.without {
        command.env_remove(name);
    }
    let mut agent = command
        .spawn()
        .with_context(|| format!("{} could not be started", ask.launch.program))?;
    let mut input = agent.stdin.take().context("the agent has no input")?;
    input.write_all(ask.input.as_bytes()).await?;
    let output = agent.stdout.take().context("the agent has no output")?;
    let mut lines = BufReader::new(output).lines();
    let mut heard = serde_json::Value::Null;
    while let Some(line) = lines.next_line().await? {
        if let Some(options) = driver.read_options(&mut heard, &line) {
            // It ends by itself when its input does.
            drop(input);
            let _ = tokio::time::timeout(Duration::from_secs(2), agent.wait()).await;
            return Ok(options);
        }
        if let Some(more) = driver.ask_more(&mut heard, &folder.to_string_lossy()) {
            input.write_all(more.as_bytes()).await?;
        }
    }
    anyhow::bail!("the agent ended without saying what it offers")
}
