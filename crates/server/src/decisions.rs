//! What Skipper itself asks the user.

use anyhow::Result;
use rusqlite::params;
use skipper_protocol::{
    AnswerDecision, Change, CommandOutcome, Decision, DecisionAnswer, DecisionId, DecisionKind,
    DecisionState, FailureReason,
};

use crate::chats::{Affected, failed};
use crate::driver::Drivers;
use crate::paths::DataDir;
use crate::store::{Tx, to_json};

impl Tx<'_> {
    pub fn decision(&self, id: &DecisionId) -> Result<Option<Decision>> {
        self.one("SELECT value FROM decisions WHERE id = ?1", [&id.0])
    }

    pub fn open_decisions(&self) -> Result<Vec<Decision>> {
        self.many("SELECT value FROM decisions WHERE open ORDER BY id", [])
    }

    pub fn put_decision(&self, decision: &Decision) -> Result<()> {
        self.run(
            "INSERT INTO decisions (id, open, project_id, task_id, pull_request_id, value)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT (id) DO UPDATE SET open = excluded.open,
                 project_id = excluded.project_id, task_id = excluded.task_id,
                 pull_request_id = excluded.pull_request_id, value = excluded.value",
            params![
                decision.id.0,
                decision.state == DecisionState::Open,
                decision.project_id.as_ref().map(|id| &id.0),
                decision.task_id.as_ref().map(|id| &id.0),
                decision.pull_request_id.as_ref().map(|id| &id.0),
                to_json(decision)?
            ],
        )?;
        self.append(&Change::Decision(decision.clone()), None)?;
        match &decision.task_id {
            Some(task) => self.refresh_task(task),
            None => Ok(()),
        }
    }

    pub(crate) fn withdraw_decision(&self, id: &DecisionId) -> Result<()> {
        let Some(mut decision) = self.decision(id)? else {
            return Ok(());
        };
        if decision.state == DecisionState::Open {
            decision.state = DecisionState::Withdrawn;
            self.put_decision(&decision)?;
        }
        Ok(())
    }

    pub(crate) fn answer_decision(
        &self,
        command: &AnswerDecision,
        drivers: &Drivers,
        dir: &DataDir,
    ) -> Result<(CommandOutcome, Affected)> {
        let fail = |reason, message| Ok((failed(reason, message), Vec::new()));
        let Some(mut decision) = self.decision(&command.decision_id)? else {
            return fail(FailureReason::NotFound, "That question does not exist.");
        };
        if decision.state != DecisionState::Open {
            return fail(FailureReason::WrongState, "That question is closed.");
        }
        let option = &command.option_id;
        if !decision.options.iter().any(|it| it.id == *option) {
            return fail(FailureReason::Invalid, "That is not one of the answers.");
        }
        if decision.kind == DecisionKind::PlanLimit {
            return self.answer_plan_limit(&decision, option, drivers, dir);
        }
        let started = match self.answer_about_later_task(&decision, option, drivers, dir)? {
            None => self.answer_about_repository(&decision, option)?,
            started => started,
        };
        if let Some((outcome @ CommandOutcome::Failed(_), affected)) = started {
            return Ok((outcome, affected));
        }
        decision.state = DecisionState::Answered(DecisionAnswer {
            option_id: option.clone(),
        });
        self.put_decision(&decision)?;
        if self.answer_about_claim(&decision.id, option)? {
            return Ok((CommandOutcome::Done, Vec::new()));
        }
        let affected = match started {
            Some((_, affected)) => affected,
            None => self
                .answer_about_fix(&decision, option)?
                .unwrap_or_default(),
        };
        Ok((CommandOutcome::Done, affected))
    }
}
