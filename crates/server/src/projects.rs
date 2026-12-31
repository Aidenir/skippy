//! Projects and the repositories they use.

use std::path::{Path, PathBuf};

use anyhow::Result;
use rusqlite::params;
use skipper_protocol::{
    AddRepository, Change, Chat, ChatId, CommandOutcome, CreateProject, EditProject, FailureReason,
    Project, ProjectCreated, ProjectId, RemoveRepository, Repository, RepositoryAdded,
    RepositoryId, RepositoryTrust, SetRepositorySetup, TrustRepository,
};

use crate::chats::{Affected, failed, short_title};
use crate::driver::Drivers;
use crate::folders::{expand, is_folder, is_repository};
use crate::git::find_checkout;
use crate::paths::{DataDir, create_private_dir};
use crate::settings::no_folder;
use crate::setup::{MAX_COMMAND, suggestion};
use crate::start_folders::clean;
use crate::store::{Tx, new_id, to_json};

pub(crate) fn no_project() -> CommandOutcome {
    failed(FailureReason::NotFound, "That project does not exist.")
}

fn no_repository() -> CommandOutcome {
    failed(FailureReason::NotFound, "That repository does not exist.")
}

pub(crate) fn no_agent() -> CommandOutcome {
    failed(
        FailureReason::NotFound,
        "This server does not have that agent.",
    )
}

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

    /// Those that a project uses, in its own order.
    pub fn project_repositories(&self, project: &Project) -> Result<Vec<Repository>> {
        let ids = project.repository_ids.iter();
        ids.filter_map(|id| self.repository(id).transpose())
            .collect()
    }

    /// The project's own chat and the chats of its tasks.
    pub fn project_chats(&self, project: &ProjectId) -> Result<Vec<Chat>> {
        self.many(
            "SELECT value FROM chats WHERE project_id = ?1 ORDER BY id",
            [&project.0],
        )
    }

    /// Marks that something happened in a project.
    pub(crate) fn touch_project(&self, id: &ProjectId) -> Result<()> {
        if let Some(mut project) = self.project(id)? {
            project.updated_at = self.now;
            self.put_project(&project)?;
        }
        Ok(())
    }

    pub(crate) fn create_project(
        &self,
        command: &CreateProject,
        drivers: &Drivers,
        dir: &DataDir,
    ) -> Result<CommandOutcome> {
        if drivers.find(&command.agent_id).is_none() {
            return Ok(no_agent());
        }
        // All are checked first, because nothing is undone when a command fails.
        let mut folders = Vec::new();
        for folder in &command.repository_folders {
            let Some(checkout) = checkout(folder) else {
                return Ok(no_checkout(folder));
            };
            folders.push(checkout);
        }
        let start_folder = command.start_folder.as_deref().map(clean);
        if let Some(folder) = &start_folder {
            if !is_folder(folder) {
                return Ok(no_folder());
            }
            if is_repository(Path::new(folder))
                && let Some(checkout) = checkout(folder)
            {
                folders.insert(0, checkout);
            }
        }
        let title = command.title.as_deref().map(short_title);
        let title = title.unwrap_or_default();
        let id = ProjectId(new_id());
        let chat_id = ChatId(new_id());
        let mut project = Project {
            id: id.clone(),
            title: title.clone(),
            chat_id: chat_id.clone(),
            agent_id: command.agent_id.clone(),
            repository_ids: Vec::new(),
            start_folder,
            ticket_id: command.ticket_id.clone(),
            pinned: false,
            archived: false,
            automatic_fixes: true,
            created_at: self.now,
            updated_at: self.now,
        };
        for checkout in folders {
            let id = self.save_repository(checkout)?;
            if !project.repository_ids.contains(&id) {
                project.repository_ids.push(id);
            }
        }
        self.put_project(&project)?;
        let folder = dir.project_chat(&id);
        create_private_dir(&folder)?;
        let mut chat = self.new_chat(&title, &command.agent_id, &folder.to_string_lossy())?;
        chat.id = chat_id.clone();
        chat.project_id = Some(id.clone());
        self.put_chat(&chat)?;
        // If the ticket has not been read yet, its tasks come when it has.
        self.add_ticket_tasks(&project)?;
        Ok(CommandOutcome::ProjectCreated(ProjectCreated {
            project_id: id,
            chat_id,
        }))
    }

    pub(crate) fn edit_project(
        &self,
        command: &EditProject,
        drivers: &Drivers,
    ) -> Result<(CommandOutcome, Affected)> {
        let Some(mut project) = self.project(&command.project_id)? else {
            return Ok((no_project(), Vec::new()));
        };
        if let Some(title) = &command.title {
            let title = short_title(title);
            if title.is_empty() {
                let outcome = failed(FailureReason::Invalid, "A title cannot be empty.");
                return Ok((outcome, Vec::new()));
            }
            project.title = title;
        }
        if let Some(agent_id) = &command.agent_id {
            if drivers.find(agent_id).is_none() {
                return Ok((no_agent(), Vec::new()));
            }
            project.agent_id = agent_id.clone();
        }
        project.pinned = command.pinned.unwrap_or(project.pinned);
        project.automatic_fixes = command.automatic_fixes.unwrap_or(project.automatic_fixes);
        let mut affected = Vec::new();
        if let Some(archived) = command.archived
            && archived != project.archived
        {
            project.archived = archived;
            // An archived chat lets go of its agent once that has nothing left to do.
            for mut chat in self.project_chats(&project.id)? {
                chat.archived = archived;
                self.put_chat(&chat)?;
                affected.push(chat.id);
            }
        }
        self.put_project(&project)?;
        // Its ticket may have been read or changed while it was archived.
        self.add_ticket_tasks(&project)?;
        Ok((CommandOutcome::Done, affected))
    }

    pub(crate) fn add_repository(&self, command: &AddRepository) -> Result<CommandOutcome> {
        let Some(mut project) = self.project(&command.project_id)? else {
            return Ok(no_project());
        };
        let Some(checkout) = checkout(&command.folder) else {
            return Ok(no_checkout(&command.folder));
        };
        let id = self.save_repository(checkout)?;
        if !project.repository_ids.contains(&id) {
            project.repository_ids.push(id.clone());
            self.put_project(&project)?;
        }
        Ok(CommandOutcome::RepositoryAdded(RepositoryAdded {
            repository_id: id,
        }))
    }

    pub(crate) fn remove_repository(
        &self,
        command: &RemoveRepository,
    ) -> Result<(CommandOutcome, Affected)> {
        let Some(mut project) = self.project(&command.project_id)? else {
            return Ok((no_project(), Vec::new()));
        };
        if project.repository_ids.contains(&command.repository_id)
            && let Some(repository) = self.repository(&command.repository_id)?
        {
            self.remember_taken_out(&project.id, &repository.folder)?;
        }
        project
            .repository_ids
            .retain(|id| *id != command.repository_id);
        self.put_project(&project)?;
        // Its chats may have been waiting for a decision on this one.
        let affected = self.refresh_chats(&project.id)?;
        Ok((CommandOutcome::Done, affected))
    }

    pub(crate) fn set_repository_setup(
        &self,
        command: &SetRepositorySetup,
    ) -> Result<CommandOutcome> {
        let Some(mut repository) = self.repository(&command.repository_id)? else {
            return Ok(no_repository());
        };
        let setup = command.command.as_deref().map(str::trim);
        let setup = setup.filter(|setup| !setup.is_empty());
        if setup.is_some_and(|setup| setup.len() > MAX_COMMAND || setup.contains('\0')) {
            let message = "That command is too long or cannot be run.";
            return Ok(failed(FailureReason::Invalid, message));
        }
        repository.setup = setup.map(str::to_owned);
        self.put_repository(&repository)?;
        Ok(CommandOutcome::Done)
    }

    pub(crate) fn trust_repository(
        &self,
        command: &TrustRepository,
    ) -> Result<(CommandOutcome, Affected)> {
        let Some(mut repository) = self.repository(&command.repository_id)? else {
            return Ok((no_repository(), Vec::new()));
        };
        repository.trust = if command.trusted {
            RepositoryTrust::Trusted
        } else {
            RepositoryTrust::Refused
        };
        self.put_repository(&repository)?;
        let mut affected = Vec::new();
        for project in self.projects()? {
            if project.repository_ids.contains(&repository.id) {
                affected.extend(self.refresh_chats(&project.id)?);
            }
        }
        Ok((CommandOutcome::Done, affected))
    }

    fn refresh_chats(&self, project: &ProjectId) -> Result<Affected> {
        let chats = self.project_chats(project)?;
        chats
            .into_iter()
            .map(|chat| {
                self.refresh_status(&chat.id)?;
                Ok(chat.id)
            })
            .collect()
    }

    fn save_repository(&self, checkout: crate::git::Checkout) -> Result<RepositoryId> {
        let folder = checkout.folder.to_string_lossy().into_owned();
        let known: Option<Repository> = self.one(
            "SELECT value FROM repositories WHERE folder = ?1",
            [&folder],
        )?;
        let name = checkout.folder.file_name().unwrap_or_default();
        let repository = Repository {
            id: match &known {
                Some(known) => known.id.clone(),
                None => RepositoryId(new_id()),
            },
            name: name.to_string_lossy().into_owned(),
            folder,
            github: checkout.github,
            trust: known
                .as_ref()
                .map_or(RepositoryTrust::Undecided, |known| known.trust),
            setup: known.as_ref().and_then(|known| known.setup.clone()),
            main_branch: known.as_ref().and_then(|known| known.main_branch),
            suggested_setup: suggestion(&checkout.folder),
        };
        if known.as_ref() != Some(&repository) {
            self.put_repository(&repository)?;
        }
        Ok(repository.id)
    }
}

pub(crate) fn checkout(folder: &str) -> Option<crate::git::Checkout> {
    let folder = expand(folder);
    let folder = Path::new(&folder);
    if !folder.is_absolute() {
        return None;
    }
    let mut checkout = find_checkout(folder)?;
    checkout.folder = canonical(checkout.folder);
    Some(checkout)
}

fn canonical(path: PathBuf) -> PathBuf {
    path.canonicalize().unwrap_or(path)
}

fn no_checkout(folder: &str) -> CommandOutcome {
    failed(
        FailureReason::Invalid,
        &format!("There is no git repository in {folder} on the server."),
    )
}
