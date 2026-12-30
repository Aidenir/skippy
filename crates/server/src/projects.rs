//! Projects and the repositories they use.

use anyhow::Result;
use rusqlite::params;
use skipper_protocol::{
    AddRepository, Change, CommandOutcome, CreateProject, EditProject, Project, ProjectId,
    RemoveRepository, Repository, RepositoryId, TrustRepository,
};

use crate::chats::not_yet;
use crate::store::{Tx, to_json};

impl Tx<'_> {
    pub fn project(&self, id: &ProjectId) -> Result<Option<Project>> {
        self.one("SELECT value FROM projects WHERE id = ?1", [&id.0])
    }

    pub fn projects(&self) -> Result<Vec<Project>> {
        self.many("SELECT value FROM projects ORDER BY id", [])
    }

    pub fn put_project(&self, project: &Project) -> Result<()> {
        self.run(
            "INSERT INTO projects (id, value) VALUES (?1, ?2)
             ON CONFLICT (id) DO UPDATE SET value = excluded.value",
            params![project.id.0, to_json(project)?],
        )?;
        self.append(&Change::Project(project.clone()), None)
    }

    pub fn repository(&self, id: &RepositoryId) -> Result<Option<Repository>> {
        self.one("SELECT value FROM repositories WHERE id = ?1", [&id.0])
    }

    pub fn repositories(&self) -> Result<Vec<Repository>> {
        self.many("SELECT value FROM repositories ORDER BY id", [])
    }

    pub fn put_repository(&self, repository: &Repository) -> Result<()> {
        self.run(
            "INSERT INTO repositories (id, folder, value) VALUES (?1, ?2, ?3)
             ON CONFLICT (id) DO UPDATE SET folder = excluded.folder, value = excluded.value",
            params![repository.id.0, repository.folder, to_json(repository)?],
        )?;
        self.append(&Change::Repository(repository.clone()), None)
    }

    pub(crate) fn create_project(&self, _command: &CreateProject) -> Result<CommandOutcome> {
        Ok(not_yet())
    }

    pub(crate) fn edit_project(&self, _command: &EditProject) -> Result<CommandOutcome> {
        Ok(not_yet())
    }

    pub(crate) fn add_repository(&self, _command: &AddRepository) -> Result<CommandOutcome> {
        Ok(not_yet())
    }

    pub(crate) fn remove_repository(&self, _command: &RemoveRepository) -> Result<CommandOutcome> {
        Ok(not_yet())
    }

    pub(crate) fn trust_repository(&self, _command: &TrustRepository) -> Result<CommandOutcome> {
        Ok(not_yet())
    }
}
