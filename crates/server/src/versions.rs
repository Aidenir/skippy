//! Which versions of the agents are installed here. They update themselves, and the way
//! they are driven can change with it.

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use anyhow::Result;
use skipper_protocol::{Agent, AgentId, AgentVersion};
use tracing::{info, warn};

pub const LOOK_EVERY: Duration = Duration::from_secs(60 * 60);

#[derive(Default)]
pub struct AgentVersions(Mutex<BTreeMap<AgentId, AgentVersion>>);

impl AgentVersions {
    /// Adds what is known to the agents that apps are shown.
    pub fn fill_in(&self, mut agents: Vec<Agent>) -> Vec<Agent> {
        let known = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        for agent in &mut agents {
            agent.version = known.get(&agent.id).cloned();
        }
        agents
    }

    pub fn found(&self, id: &str, name: &str, installed: Result<String>, tested: &str) {
        let id = AgentId(id.to_owned());
        let mut known = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let installed = match installed {
            Ok(installed) => installed,
            Err(error) => {
                warn!("{name} could not be started: {error:#}");
                known.remove(&id);
                return;
            }
        };
        let version = AgentVersion {
            installed,
            tested: tested.to_owned(),
        };
        if known.get(&id) == Some(&version) {
            return;
        }
        let installed = &version.installed;
        if installed == tested {
            info!("found {name} {installed}");
        } else {
            warn!(
                "found {name} {installed}, but Skipper was tested with {tested}. \
                 Most versions work, but look here first if something is odd."
            );
        }
        known.insert(id, version);
    }
}
