//! Stops work that nobody asked for just then while the plan with an agent is used up.

use anyhow::{Context, Result};
use rusqlite::params;
use skipper_protocol::{
    AgentId, AnswerPlace, AskedFirst, AutomaticWork, ChatId, CommandOutcome, ContinuedWork,
    Decision, DecisionAnswer, DecisionId, DecisionKind, DecisionState, FailureReason, PausedWork,
    PlanLimit, PlanLimits, QuestionOption, StartTask, TaskId, Timestamp,
};

use crate::chats::{Affected, failed};
use crate::driver::Drivers;
use crate::paths::DataDir;
use crate::plan_limits::is_used_up;
use crate::store::Tx;

const WAIT: &str = "wait";
const GO_ON: &str = "continue";

/// What the limits mean at this moment, given what was decided before.
fn work_under(before: &AutomaticWork, limits: &[PlanLimit], now: Timestamp) -> AutomaticWork {
    let is_ahead = |time: Option<Timestamp>| time.is_none_or(|time| time > now);
    let reached = |limit: &&PlanLimit| is_used_up(limit) && is_ahead(limit.resets_at);
    let resets: Vec<_> = limits
        .iter()
        .filter(reached)
        .map(|it| it.resets_at)
        .collect();
    if resets.is_empty() {
        return AutomaticWork::Allowed;
    }
    // All of them have to reset, and one may not say when it does.
    let all: Option<Vec<Timestamp>> = resets.into_iter().collect();
    let until = all.and_then(|all| all.into_iter().max());
    match before {
        AutomaticWork::Continued(work) if is_ahead(work.until) => before.clone(),
        AutomaticWork::Paused(work) => AutomaticWork::Paused(PausedWork {
            since: work.since,
            until,
        }),
        _ => AutomaticWork::Paused(PausedWork { since: now, until }),
    }
}

/// One pause has one question, so the question can be found again.
fn question_id(agent: &AgentId, pause: &PausedWork) -> DecisionId {
    DecisionId(format!("plan-limit-{}-{}", agent.0, pause.since))
}

fn question(limits: &PlanLimits, pause: &PausedWork, name: &str, now: Timestamp) -> Decision {
    let option = |id: &str, label: &str, description: String| QuestionOption {
        id: id.into(),
        label: label.into(),
        description: Some(description),
    };
    let cost = if limits.uses_paid_extra {
        "This costs extra until the limit resets.".into()
    } else {
        format!("{name} may refuse to work, or cost extra, until the limit resets.")
    };
    let wait = "Tasks that wait start by themselves then.".into();
    Decision {
        id: question_id(&limits.agent_id, pause),
        kind: DecisionKind::PlanLimit,
        text: format!("Your {name} plan is used up. Go on with automatic work?"),
        details: Some(format!(
            "Skipper starts no new tasks or fixes with {name} until the limit resets. Work that \
             is already running and your own messages go on, and so does work where you have \
             allowed going past the limit."
        )),
        quote: None,
        quotes: Vec::new(),
        options: vec![
            option(WAIT, "Wait until the limit resets", wait),
            option(GO_ON, "Go on now", cost),
        ],
        project_id: None,
        task_id: None,
        pull_request_id: None,
        created_at: now,
        state: DecisionState::Open,
    }
}

impl Tx<'_> {
    /// Ask this before starting anything with an agent that the user did not just ask for.
    /// `place` is where the work comes from.
    pub fn may_start_automatic_work(&self, agent: &AgentId, place: &AnswerPlace) -> Result<bool> {
        let Some(saved) = self.plan_limits_of(agent)? else {
            return Ok(true);
        };
        match work_under(&saved.automatic_work, &saved.limits, self.now) {
            AutomaticWork::Paused(_) => self.is_allowed_at(AskedFirst::PaidUsage, place),
            _ => Ok(true),
        }
    }

    /// What the limits mean, given what the user allows everywhere. Permission for less than
    /// that leaves the pause in place for the rest.
    fn work_now(&self, before: &AutomaticWork, limits: &[PlanLimit]) -> Result<AutomaticWork> {
        let work = work_under(before, limits, self.now);
        let is_allowed = matches!(work, AutomaticWork::Paused(_))
            && self.is_allowed_at(AskedFirst::PaidUsage, &AnswerPlace::Server)?;
        // Not `Continued`, which would go on after the user has taken the permission back.
        Ok(if is_allowed {
            AutomaticWork::Allowed
        } else {
            work
        })
    }

    /// Saves new limits, and pauses or resumes automatic work to match. `name` is what the
    /// user calls the agent.
    pub(crate) fn update_plan_limits(&self, mut limits: PlanLimits, name: &str) -> Result<()> {
        let before = match self.plan_limits_of(&limits.agent_id)? {
            Some(saved) => saved.automatic_work,
            None => AutomaticWork::Allowed,
        };
        limits.automatic_work = self.work_now(&before, &limits.limits)?;
        self.put_plan_limits(&limits)?;
        match (&before, &limits.automatic_work) {
            (AutomaticWork::Paused(_), AutomaticWork::Paused(_)) => Ok(()),
            (AutomaticWork::Paused(pause), _) => {
                self.close_question(&limits.agent_id, pause, DecisionState::Withdrawn)
            }
            (_, AutomaticWork::Paused(pause)) => {
                self.put_decision(&question(&limits, pause, name, self.now))
            }
            _ => Ok(()),
        }
    }

    fn close_question(
        &self,
        agent: &AgentId,
        pause: &PausedWork,
        state: DecisionState,
    ) -> Result<()> {
        match self.decision(&question_id(agent, pause))? {
            Some(question) if question.state == DecisionState::Open => {
                self.put_decision(&Decision { state, ..question })
            }
            _ => Ok(()),
        }
    }

    /// Limits also reset between two readings.
    fn is_plan_outdated(&self) -> Result<bool> {
        for saved in self.plan_limits()? {
            if self.work_now(&saved.automatic_work, &saved.limits)? != saved.automatic_work {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Whether `resume_work` has something to do.
    pub(crate) fn has_work_to_resume(&self) -> Result<bool> {
        Ok(self.is_plan_outdated()? || self.exists("SELECT 1 FROM waiting_tasks", [])?)
    }

    /// Lets work go on where a limit has reset, and starts the tasks that waited for it.
    pub(crate) fn resume_work(&self, drivers: &Drivers, dir: &DataDir) -> Result<Affected> {
        if self.is_plan_outdated()? {
            for saved in self.plan_limits()? {
                let driver = drivers.find(&saved.agent_id);
                let name = driver.map_or(saved.agent_id.0.clone(), |driver| driver.agent().name);
                self.update_plan_limits(saved, &name)?;
            }
        }
        self.start_waiting_tasks(drivers, dir)
    }

    pub(crate) fn continue_automatic_work(
        &self,
        agent: &AgentId,
        drivers: &Drivers,
        dir: &DataDir,
    ) -> Result<(CommandOutcome, Affected)> {
        let Some(mut limits) = self.plan_limits_of(agent)? else {
            let message = "Skipper knows no limits for that agent.";
            return Ok((failed(FailureReason::NotFound, message), Vec::new()));
        };
        if let AutomaticWork::Paused(pause) = limits.automatic_work.clone() {
            limits.automatic_work = AutomaticWork::Continued(ContinuedWork { until: pause.until });
            self.put_plan_limits(&limits)?;
            let answer = DecisionAnswer {
                option_id: GO_ON.into(),
            };
            self.close_question(agent, &pause, DecisionState::Answered(answer))?;
        }
        Ok((
            CommandOutcome::Done,
            self.start_waiting_tasks(drivers, dir)?,
        ))
    }

    /// The answer to the question that a pause asked.
    pub(crate) fn answer_plan_limit(
        &self,
        decision: &Decision,
        option: &str,
        drivers: &Drivers,
        dir: &DataDir,
    ) -> Result<(CommandOutcome, Affected)> {
        let asked = self.plan_limits()?.into_iter().find_map(|limits| {
            let AutomaticWork::Paused(pause) = limits.automatic_work else {
                return None;
            };
            (question_id(&limits.agent_id, &pause) == decision.id)
                .then_some((limits.agent_id, pause))
        });
        let (agent, pause) = asked.context("the question belongs to no pause")?;
        if option == GO_ON {
            return self.continue_automatic_work(&agent, drivers, dir);
        }
        let answer = DecisionAnswer {
            option_id: option.into(),
        };
        self.close_question(&agent, &pause, DecisionState::Answered(answer))?;
        Ok((CommandOutcome::Done, Vec::new()))
    }

    /// Starts the task by itself once automatic work goes on.
    pub(crate) fn let_task_wait(&self, task: &TaskId, asked_by: &ChatId) -> Result<()> {
        self.run(
            "INSERT INTO waiting_tasks (task_id, at, chat_id) VALUES (?1, ?2, ?3)
             ON CONFLICT DO NOTHING",
            params![task.0, i64::try_from(self.now)?, asked_by.0],
        )?;
        Ok(())
    }

    pub(crate) fn is_task_waiting(&self, task: &TaskId) -> Result<bool> {
        self.exists("SELECT 1 FROM waiting_tasks WHERE task_id = ?1", [&task.0])
    }

    pub(crate) fn stop_waiting(&self, task: &TaskId) -> Result<()> {
        self.run("DELETE FROM waiting_tasks WHERE task_id = ?1", [&task.0])?;
        Ok(())
    }

    fn start_waiting_tasks(&self, drivers: &Drivers, dir: &DataDir) -> Result<Vec<ChatId>> {
        let waiting: Vec<skipper_protocol::ProjectTask> = self.many(
            "SELECT tasks.value FROM waiting_tasks JOIN tasks ON tasks.id = task_id
             ORDER BY at, task_id",
            [],
        )?;
        let mut started = Vec::new();
        for task in waiting {
            let project = self.project(&task.project_id)?;
            let project = project.context("the project is missing")?;
            let asked_by: Option<String> = self.sql.query_row(
                "SELECT chat_id FROM waiting_tasks WHERE task_id = ?1",
                [&task.id.0],
                |row| row.get(0),
            )?;
            let asked_by = asked_by.map_or_else(|| project.chat_id.clone(), ChatId);
            let place = AnswerPlace::Chat(asked_by.clone());
            if drivers.find(&project.agent_id).is_none()
                || !self.may_start_automatic_work(&project.agent_id, &place)?
                || self.has_enough_work(&project.id)?
            {
                continue;
            }
            // The user may have changed their mind while the task waited.
            if self.must_wait_for_yes(&task, &asked_by)?.is_some() {
                self.stop_waiting(&task.id)?;
                continue;
            }
            let command = StartTask {
                task_id: task.id.clone(),
                agent_id: None,
            };
            // It fails when the task was closed meanwhile. Then there is nothing to wait for.
            started.extend(self.start_task(&command, drivers, dir)?.1);
            self.stop_waiting(&task.id)?;
        }
        Ok(started)
    }
}

#[cfg(test)]
mod tests {
    use skipper_protocol::PlanLimitKind;

    use super::*;
    use crate::store::Store;

    fn limit(used_percent: f64, resets_at: Option<Timestamp>) -> PlanLimit {
        PlanLimit {
            kind: PlanLimitKind::Session,
            scope: None,
            used_percent,
            resets_at,
            period_minutes: None,
        }
    }

    fn paused(since: Timestamp, until: Option<Timestamp>) -> AutomaticWork {
        AutomaticWork::Paused(PausedWork { since, until })
    }

    fn continued(until: Option<Timestamp>) -> AutomaticWork {
        AutomaticWork::Continued(ContinuedWork { until })
    }

    #[test]
    fn a_pause_ends_when_every_reached_limit_has_reset() {
        let allowed = AutomaticWork::Allowed;
        let both = [limit(100.0, Some(50)), limit(104.0, Some(90))];
        assert_eq!(work_under(&allowed, &both, 10), paused(10, Some(90)));
        assert_eq!(
            work_under(&paused(10, Some(90)), &both, 60),
            paused(10, Some(90))
        );
        assert_eq!(work_under(&paused(10, Some(90)), &both, 90), allowed);

        let unknown = [limit(100.0, Some(50)), limit(100.0, None)];
        assert_eq!(work_under(&allowed, &unknown, 10), paused(10, None));

        let one_model = PlanLimit {
            scope: Some("Opus".into()),
            ..limit(100.0, Some(50))
        };
        assert_eq!(
            work_under(&allowed, &[one_model, limit(99.0, None)], 10),
            allowed
        );
    }

    #[test]
    fn going_on_counts_until_the_limit_resets() {
        let session = [limit(100.0, Some(50))];
        let both = [limit(100.0, Some(50)), limit(100.0, Some(90))];
        let before = continued(Some(50));
        assert_eq!(work_under(&before, &session, 49), before);
        assert_eq!(work_under(&before, &session, 50), AutomaticWork::Allowed);
        assert_eq!(work_under(&before, &both, 49), before);
        assert_eq!(work_under(&before, &both, 50), paused(50, Some(90)));
        // Without a time, it counts until the agent reports less.
        let before = continued(None);
        assert_eq!(work_under(&before, &[limit(100.0, None)], 500), before);
        assert_eq!(
            work_under(&before, &[limit(3.0, None)], 500),
            AutomaticWork::Allowed
        );
    }

    #[test]
    fn a_pause_asks_once_and_takes_the_question_back() {
        let folder = tempfile::tempdir().unwrap();
        let store = Store::open(&folder.path().join("test.db")).unwrap();
        let agent = AgentId("claude".into());
        let read = |at, used| {
            let limits = PlanLimits {
                agent_id: agent.clone(),
                limits: vec![limit(used, Some(1_000))],
                uses_paid_extra: false,
                automatic_work: AutomaticWork::Allowed,
                read_at: at,
            };
            store
                .write_at(at, |tx| tx.update_plan_limits(limits, "Claude"))
                .unwrap();
            store.read(|tx| tx.open_decisions()).unwrap()
        };
        assert!(read(10, 99.0).is_empty());
        let asked = read(20, 100.0);
        assert_eq!(asked.len(), 1);
        assert_eq!(asked[0].kind, DecisionKind::PlanLimit);
        assert_eq!(asked[0].options[0].id, WAIT);
        assert_eq!(read(30, 101.0), asked);
        assert!(read(40, 0.0).is_empty());
        let question = store.read(|tx| tx.decision(&asked[0].id)).unwrap();
        assert_eq!(question.unwrap().state, DecisionState::Withdrawn);
        // The next time is a new question.
        assert_ne!(read(50, 100.0)[0].id, asked[0].id);
    }
}
