//! The state of the connections to Linear and GitHub.

use anyhow::Result;
use rusqlite::params;
use skipper_protocol::{Change, Service, ServiceId, ServiceState};

use crate::store::{Tx, to_json};

impl Tx<'_> {
    /// Every service, also those that were never checked.
    pub fn services(&self) -> Result<Vec<Service>> {
        [ServiceId::Linear, ServiceId::GitHub]
            .into_iter()
            .map(|id| self.service(id))
            .collect()
    }

    pub fn service(&self, id: ServiceId) -> Result<Service> {
        let saved = self.one("SELECT value FROM services WHERE id = ?1", [to_json(&id)?])?;
        Ok(saved.unwrap_or(Service {
            id,
            state: ServiceState::Unknown,
            account: None,
        }))
    }

    pub fn put_service(&self, service: &Service) -> Result<()> {
        self.run(
            "INSERT INTO services (id, value) VALUES (?1, ?2)
             ON CONFLICT (id) DO UPDATE SET value = excluded.value",
            params![to_json(&service.id)?, to_json(service)?],
        )?;
        self.append(&Change::Service(service.clone()), None)
    }
}
