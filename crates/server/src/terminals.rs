//! Terminals, whose shells run in holders.

use anyhow::Result;
use rusqlite::params;
use skipper_protocol::{
    Change, CloseTerminal, CommandOutcome, OpenTerminal, ResizeTerminal, Terminal, TerminalId,
    TerminalState,
};

use crate::chats::not_yet;
use crate::store::{Tx, to_json};

impl Tx<'_> {
    pub fn terminal(&self, id: &TerminalId) -> Result<Option<Terminal>> {
        self.one("SELECT value FROM terminals WHERE id = ?1", [&id.0])
    }

    pub fn terminals(&self) -> Result<Vec<Terminal>> {
        self.many(
            "SELECT value FROM terminals WHERE NOT closed ORDER BY id",
            [],
        )
    }

    pub fn put_terminal(&self, terminal: &Terminal) -> Result<()> {
        self.run(
            "INSERT INTO terminals (id, closed, value) VALUES (?1, ?2, ?3)
             ON CONFLICT (id) DO UPDATE SET closed = excluded.closed, value = excluded.value",
            params![
                terminal.id.0,
                terminal.state == TerminalState::Closed,
                to_json(terminal)?
            ],
        )?;
        self.append(&Change::Terminal(terminal.clone()), None)
    }

    pub(crate) fn open_terminal(&self, _command: &OpenTerminal) -> Result<CommandOutcome> {
        Ok(not_yet())
    }

    pub(crate) fn resize_terminal(&self, _command: &ResizeTerminal) -> Result<CommandOutcome> {
        Ok(not_yet())
    }

    pub(crate) fn close_terminal(&self, _command: &CloseTerminal) -> Result<CommandOutcome> {
        Ok(not_yet())
    }
}
