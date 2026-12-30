//! What the user chose for this server.

use std::path::Path;

use anyhow::Result;
use skipper_protocol::{Change, CommandOutcome, EditSettings, FailureReason, ServerSettings};

use crate::chats::{failed, not_yet};
use crate::driver::Drivers;
use crate::folders::expand;
use crate::projects::no_agent;
use crate::store::{Tx, to_json};

impl Tx<'_> {
    pub fn settings(&self) -> Result<ServerSettings> {
        let saved = self.one("SELECT value FROM meta WHERE key = 'settings'", [])?;
        Ok(saved.unwrap_or_default())
    }

    pub(crate) fn edit_settings(
        &self,
        command: &EditSettings,
        drivers: &Drivers,
    ) -> Result<CommandOutcome> {
        let mut settings = self.settings()?;
        if let Some(folder) = &command.start_folder {
            let folder = expand(folder);
            let path = Path::new(&folder);
            if !path.is_absolute() || !path.is_dir() {
                return Ok(failed(
                    FailureReason::Invalid,
                    "That folder does not exist on the server.",
                ));
            }
            settings.start_folder = Some(folder);
        }
        if command.agent_defaults.is_some() {
            return Ok(not_yet());
        }
        if let Some(agent_id) = &command.default_agent_id {
            if drivers.find(agent_id).is_none() {
                return Ok(no_agent());
            }
            settings.default_agent_id = Some(agent_id.clone());
        }
        self.set_meta("settings", &to_json(&settings)?)?;
        self.append(&Change::Settings(settings), None)?;
        Ok(CommandOutcome::Done)
    }
}
