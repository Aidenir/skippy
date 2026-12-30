//! How much of the user's plans is used up.

use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use rusqlite::params;
use skipper_protocol::{AgentId, AutomaticWork, Change, PlanLimit, PlanLimits, Timestamp};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tracing::{debug, error};

use crate::driver::{Driver, Launch};
use crate::runner::Server;
use crate::store::{Tx, now, to_json};

impl Tx<'_> {
    pub fn plan_limits(&self) -> Result<Vec<PlanLimits>> {
        self.many("SELECT value FROM plan_limits ORDER BY agent_id", [])
    }

    pub fn plan_limits_of(&self, agent: &AgentId) -> Result<Option<PlanLimits>> {
        self.one(
            "SELECT value FROM plan_limits WHERE agent_id = ?1",
            [&agent.0],
        )
    }

    pub fn put_plan_limits(&self, limits: &PlanLimits) -> Result<()> {
        self.run(
            "INSERT INTO plan_limits (agent_id, value) VALUES (?1, ?2)
             ON CONFLICT (agent_id) DO UPDATE SET value = excluded.value",
            params![limits.agent_id.0, to_json(limits)?],
        )?;
        self.append(&Change::PlanLimits(limits.clone()), None)
    }
}

/// How often to look while agents work, and otherwise.
const WHILE_WORKING: Duration = Duration::from_secs(2 * 60);
const OTHERWISE: Duration = Duration::from_secs(10 * 60);
const PATIENCE: Duration = Duration::from_secs(30);

/// How to ask an agent for the limits of the user's plan. It starts no turn, so it does
/// not use any of the plan.
pub struct LimitsQuestion {
    pub launch: Launch,
    pub input: String,
}

/// What an agent said about the user's plan.
#[derive(Debug, Clone, PartialEq)]
pub struct LimitsAnswer {
    pub limits: Vec<PlanLimit>,
    pub uses_paid_extra: bool,
}

/// A limit that covers everything and is reached. One for a single model leaves the others.
pub fn is_used_up(limit: &PlanLimit) -> bool {
    limit.scope.is_none() && limit.used_percent >= 100.0
}

/// Keeps the limits of every agent up to date, and lets work go on when one resets.
pub async fn watch(server: Arc<Server>, reads_limits: bool) {
    let mut last: Option<(Instant, Timestamp)> = None;
    let mut ticks = tokio::time::interval(Duration::from_secs(5));
    loop {
        ticks.tick().await;
        let is_due = last.is_none_or(|(at, time)| {
            let worked = server.store.read(|tx| tx.worked_since(time));
            at.elapsed() >= OTHERWISE || (at.elapsed() >= WHILE_WORKING && worked.unwrap_or(false))
        });
        if is_due && reads_limits {
            last = Some((Instant::now(), now()));
            read_all(&server).await;
        }
        if let Err(error) = resume(&server) {
            error!("could not go on with automatic work: {error:#}");
        }
    }
}

fn resume(server: &Arc<Server>) -> Result<()> {
    if server.store.read(|tx| tx.has_work_to_resume())? {
        let work = |tx: &Tx| tx.resume_work(&server.drivers, &server.dir);
        for chat in server.store.write(work)? {
            server.wake(&chat);
        }
    }
    Ok(())
}

async fn read_all(server: &Server) {
    for agent in server.drivers.agents() {
        let Ok(driver) = server.drivers.get(&agent.id) else {
            continue;
        };
        let Some(question) = driver.limits_question(server.dir.folder()) else {
            continue;
        };
        let saved = match ask(&*driver, question).await {
            Ok(Some(answer)) => server
                .store
                .write(|tx| tx.save_answer(&agent.id, &agent.name, answer)),
            // Not signed in, or not on a plan.
            Ok(None) => Ok(()),
            Err(error) => Err(error),
        };
        if let Err(error) = saved {
            // Usual when the agent is not installed or the machine is offline.
            debug!("could not read the limits of {}: {error:#}", agent.name);
        }
    }
}

/// Starts the agent for this one question.
pub async fn ask(driver: &dyn Driver, question: LimitsQuestion) -> Result<Option<LimitsAnswer>> {
    let launch = question.launch;
    let mut command = tokio::process::Command::new(&launch.program);
    for name in &launch.without {
        command.env_remove(name);
    }
    let mut agent = command
        .args(&launch.arguments)
        .envs(&launch.environment)
        .current_dir(&launch.folder)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    let mut input = agent.stdin.take().context("no input")?;
    let output = agent.stdout.take().context("no output")?;
    let answer = tokio::time::timeout(PATIENCE, async {
        input.write_all(question.input.as_bytes()).await?;
        let mut lines = BufReader::new(output).lines();
        while let Some(line) = lines.next_line().await? {
            if let Some(answer) = driver.read_limits(&line) {
                return anyhow::Ok(answer);
            }
        }
        bail!("it ended without an answer")
    })
    .await;
    // Both agents end by themselves when their input does. That also ends the ones that
    // were started through another program.
    drop(input);
    let _ = tokio::time::timeout(Duration::from_secs(5), agent.wait()).await;
    answer.context("it did not answer")?
}

impl Tx<'_> {
    fn worked_since(&self, time: Timestamp) -> Result<bool> {
        self.exists(
            "SELECT 1 FROM chats
             WHERE value ->> 'status' = 'working' OR value ->> 'updatedAt' >= ?1",
            [i64::try_from(time)?],
        )
    }

    pub fn save_answer(&self, agent: &AgentId, name: &str, answer: LimitsAnswer) -> Result<()> {
        let limits = PlanLimits {
            agent_id: agent.clone(),
            limits: answer.limits,
            uses_paid_extra: answer.uses_paid_extra,
            automatic_work: AutomaticWork::Allowed,
            read_at: self.now,
        };
        self.update_plan_limits(limits, name)
    }
}
