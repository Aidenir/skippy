//! How much of the user's plans is used up.

use anyhow::Result;
use rusqlite::params;
use skipper_protocol::{Change, PlanLimits};

use crate::store::{Tx, to_json};

impl Tx<'_> {
    pub fn plan_limits(&self) -> Result<Vec<PlanLimits>> {
        self.many("SELECT value FROM plan_limits ORDER BY agent_id", [])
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
