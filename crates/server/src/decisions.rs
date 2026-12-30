//! What Skipper itself asks the user.

use anyhow::Result;
use rusqlite::params;
use skipper_protocol::{
    AnswerDecision, Change, CommandOutcome, Decision, DecisionId, DecisionState,
};

use crate::chats::not_yet;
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
        self.append(&Change::Decision(decision.clone()), None)
    }

    pub(crate) fn answer_decision(&self, _command: &AnswerDecision) -> Result<CommandOutcome> {
        Ok(not_yet())
    }
}
