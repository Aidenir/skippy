use serde::{Deserialize, Serialize};
use typeshare::typeshare;

use crate::{TicketId, Timestamp};

/// A ticket in Linear, as Skipper last read it.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Ticket {
    pub id: TicketId,
    /// The name people use, such as `ABC-12`.
    pub key: String,
    pub title: String,
    pub url: String,
    pub state: TicketState,
    pub parent_id: Option<TicketId>,
    pub assignee: Option<String>,
    /// Assigned to the user. Skipper never changes other tickets.
    pub is_mine: bool,
    /// Archived or deleted in Linear.
    pub archived: bool,
    pub updated_at: Timestamp,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TicketState {
    /// What the team calls it.
    pub name: String,
    pub kind: TicketStateKind,
}

#[typeshare]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TicketStateKind {
    Triage,
    Backlog,
    Unstarted,
    Started,
    Completed,
    /// Also for duplicates.
    Canceled,
    /// One that Skipper does not know.
    Other,
}
