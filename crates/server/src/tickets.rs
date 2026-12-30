//! Tickets from Linear.

use anyhow::Result;
use rusqlite::params;
use skipper_protocol::{
    Change, Failure, FailureReason, FindTicketsQuery, QueryOutcome, Ticket, TicketId,
};

use crate::store::{Tx, to_json};

impl Tx<'_> {
    pub fn ticket(&self, id: &TicketId) -> Result<Option<Ticket>> {
        self.one("SELECT value FROM tickets WHERE id = ?1", [&id.0])
    }

    pub fn tickets(&self) -> Result<Vec<Ticket>> {
        self.many("SELECT value FROM tickets ORDER BY id", [])
    }

    /// `body` is the ticket's description. Only agents get it.
    pub fn put_ticket(&self, ticket: &Ticket, body: &str) -> Result<()> {
        self.run(
            "INSERT INTO tickets (id, value, body) VALUES (?1, ?2, ?3)
             ON CONFLICT (id) DO UPDATE SET value = excluded.value, body = excluded.body",
            params![ticket.id.0, to_json(ticket)?, body],
        )?;
        self.append(&Change::Ticket(ticket.clone()), None)
    }

    pub(crate) fn find_tickets(&self, _query: &FindTicketsQuery) -> Result<QueryOutcome> {
        Ok(QueryOutcome::Failed(Failure {
            reason: FailureReason::Unsupported,
            message: "This server cannot do that yet.".into(),
        }))
    }
}
