use serde::{Deserialize, Serialize};
use typeshare::typeshare;

use crate::{AgentId, Timestamp};

/// How much of the user's plan with an agent is used up.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanLimits {
    pub agent_id: AgentId,
    /// The ones the agent reports. Some plans have no session limit.
    pub limits: Vec<PlanLimit>,
    /// The plan is used up, and the agent now costs extra.
    pub uses_paid_extra: bool,
    pub automatic_work: AutomaticWork,
    pub read_at: Timestamp,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanLimit {
    pub kind: PlanLimitKind,
    /// What the limit covers, such as one model. Missing when it covers everything.
    pub scope: Option<String>,
    /// From 0 to 100, or more when it is passed.
    pub used_percent: f64,
    pub resets_at: Option<Timestamp>,
    /// How long the whole period is. With `resets_at` it tells how much has passed.
    pub period_minutes: Option<u32>,
}

#[typeshare]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PlanLimitKind {
    Session,
    Weekly,
    Other,
}

/// Whether Skipper starts work with the agent that the user did not ask for just then.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "camelCase")]
pub enum AutomaticWork {
    Allowed,
    /// The plan is used up. The user's own messages still go through.
    Paused(PausedWork),
    /// The user chose to go on past the limit.
    Continued(ContinuedWork),
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PausedWork {
    pub since: Timestamp,
    /// When the limit resets and work goes on by itself, if the agent says so.
    pub until: Option<Timestamp>,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContinuedWork {
    /// When the limit resets. After that, the next limit pauses again.
    pub until: Option<Timestamp>,
}
