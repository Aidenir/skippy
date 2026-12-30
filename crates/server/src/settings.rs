//! What the user chose for this server.

use std::path::Path;

use anyhow::Result;
use skipper_protocol::{
    AgentId, Change, ChatSettings, CommandOutcome, EditSettings, FailureReason, ServerSettings,
};

use crate::chats::{failed, not_yet};
use crate::driver::Drivers;
use crate::folders::expand;
use crate::projects::no_agent;
use crate::store::{Tx, to_json};

/// Why an agent cannot work with these settings.
pub(crate) fn check(
    settings: &ChatSettings,
    agent_id: &AgentId,
    drivers: &Drivers,
) -> Option<CommandOutcome> {
    let Some(driver) = drivers.find(agent_id) else {
        return Some(no_agent());
    };
    let names = [&settings.model, &settings.effort];
    let mut names = names.into_iter().flatten();
    if (settings.fast || names.clone().next().is_some()) && driver.ask_options().is_none()
        || settings.plan_first && !driver.agent().abilities.plan_first
    {
        return Some(not_yet());
    }
    let is_name = |name: &String| {
        !name.is_empty() && name.len() <= 200 && !name.chars().any(char::is_control)
    };
    (!names.all(is_name)).then(|| {
        failed(
            FailureReason::Invalid,
            "That model or effort does not exist.",
        )
    })
}

impl Tx<'_> {
    /// How a new chat with this agent begins.
    pub(crate) fn default_settings(&self, agent_id: &AgentId) -> Result<ChatSettings> {
        let all = self.settings()?.agent_defaults;
        let own = all.into_iter().find(|known| known.agent_id == *agent_id);
        Ok(own.map(|own| own.settings).unwrap_or_default())
    }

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
        if let Some(defaults) = &command.agent_defaults {
            if let Some(refusal) = check(&defaults.settings, &defaults.agent_id, drivers) {
                return Ok(refusal);
            }
            let all = &mut settings.agent_defaults;
            all.retain(|known| known.agent_id != defaults.agent_id);
            all.push(defaults.clone());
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
