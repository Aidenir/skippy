//! Asks the user before an agent gets another repository into its project.

use std::path::Path;

use anyhow::Result;
use rusqlite::params;
use skipper_protocol::{
    AddRepository, AskedFirst, ChatId, CommandOutcome, Decision, DecisionId, DecisionKind,
    DecisionState, Project, ProjectId, QuestionOption, Quote, RepositoryTrust, Sender, TaskId,
    TrustRepository,
};

use crate::chats::Affected;
use crate::projects::checkout;
use crate::store::{Tx, new_id, to_json};

const YES: &str = "yes";
const NO: &str = "no";
const MAX_REASON_CHARS: usize = 500;

impl Tx<'_> {
    /// Adds a repository if the user has allowed that, or asks. Returns what the agent is told.
    pub(crate) fn repository_for_agent(
        &self,
        project: &Project,
        task: Option<TaskId>,
        chat: &ChatId,
        folder: &str,
        reason: &str,
    ) -> Result<Result<String, String>> {
        let Some(found) = checkout(folder) else {
            let problem = "There is no git repository in that folder. Give its whole path.";
            return Ok(Err(problem.into()));
        };
        let folder = found.folder.to_string_lossy().into_owned();
        let known = self.project_repositories(project)?;
        if let Some(known) = known.iter().find(|known| known.folder == folder) {
            return Ok(Ok(format!(
                "The project already has it, as {}.",
                known.name
            )));
        }
        if self.is_allowed(AskedFirst::WiderScope, chat)? {
            let add = AddRepository {
                project_id: project.id.clone(),
                folder,
            };
            return Ok(match self.add_repository(&add)? {
                CommandOutcome::Failed(failure) => Err(failure.message),
                _ => Ok(
                    "Added. You can ask for a worktree in it. If the user has not used it \
                         with Skipper before, they are asked first whether they trust it."
                        .into(),
                ),
            });
        }
        let asked = self
            .asked_about(&project.id, &folder)?
            .map(|asked| asked.state);
        match asked {
            Some(DecisionState::Open) => {
                return Ok(Ok(
                    "The user has already been asked, and has not answered yet.".into(),
                ));
            }
            Some(DecisionState::Answered(answer)) if answer.option_id == NO => {
                let problem = "The user does not want that repository in this project.";
                return Ok(Err(problem.into()));
            }
            // The user started the project among these repositories, and trusts this one.
            None if self.comes_with_start_folder(project, chat, &folder)? => {
                let add = AddRepository {
                    project_id: project.id.clone(),
                    folder,
                };
                return Ok(match self.add_repository(&add)? {
                    CommandOutcome::Failed(failure) => Err(failure.message),
                    _ => Ok("Added. You can ask for a worktree in it.".into()),
                });
            }
            // Added before and taken out again, or withdrawn.
            _ => {}
        }
        let decision = question(self, project, task, &folder, reason);
        self.put_decision(&decision)?;
        self.run(
            "INSERT OR REPLACE INTO asked_repositories (project_id, folder, chat_id, decision_id)
             VALUES (?1, ?2, ?3, ?4)",
            params![project.id.0, folder, chat.0, decision.id.0],
        )?;
        Ok(Ok(
            "Skipper has asked the user. You get a message when they have answered. Go on \
               with the rest until then."
                .into(),
        ))
    }

    /// Whether a repository lies in the folder the project was started in, is trusted, and the
    /// user has not said or shown that they want to be asked.
    fn comes_with_start_folder(
        &self,
        project: &Project,
        chat: &ChatId,
        folder: &str,
    ) -> Result<bool> {
        if self.wants_to_be_asked(AskedFirst::WiderScope, chat)?
            || self.taken_out(&project.id)?.iter().any(|out| out == folder)
        {
            return Ok(false);
        }
        let start = project.start_folder.as_ref();
        // Repositories are saved without links in their path.
        let start = start.and_then(|start| Path::new(start).canonicalize().ok());
        if !start.is_some_and(|start| Path::new(folder).starts_with(start)) {
            return Ok(false);
        }
        let all = self.repositories()?;
        let known = all.iter().find(|known| known.folder == folder);
        Ok(known.is_some_and(|known| known.trust == RepositoryTrust::Trusted))
    }

    /// The folders of the repositories that the user took out of a project.
    fn taken_out(&self, project: &ProjectId) -> Result<Vec<String>> {
        let folders = self.one(
            "SELECT value FROM meta WHERE key = ?1",
            [taken_out_key(project)],
        )?;
        Ok(folders.unwrap_or_default())
    }

    pub(crate) fn remember_taken_out(&self, project: &ProjectId, folder: &str) -> Result<()> {
        let mut folders = self.taken_out(project)?;
        if !folders.iter().any(|known| known == folder) {
            folders.push(folder.to_owned());
            self.set_meta(&taken_out_key(project), &to_json(&folders)?)?;
        }
        Ok(())
    }

    fn asked_about(&self, project: &ProjectId, folder: &str) -> Result<Option<Decision>> {
        self.one(
            "SELECT decisions.value FROM asked_repositories
             JOIN decisions ON decisions.id = decision_id
             WHERE asked_repositories.project_id = ?1 AND folder = ?2",
            [&project.0, folder],
        )
    }

    /// The outcome, if the decision is about a repository. If it cannot be added, the decision
    /// has to stay open.
    pub(crate) fn answer_about_repository(
        &self,
        decision: &Decision,
        option: &str,
    ) -> Result<Option<(CommandOutcome, Affected)>> {
        let asked = self
            .sql
            .prepare_cached(
                "SELECT folder, chat_id FROM asked_repositories WHERE decision_id = ?1",
            )?
            .query_map([&decision.id.0], |row| {
                Ok((row.get::<_, String>(0)?, ChatId(row.get(1)?)))
            })?
            .next()
            .transpose()?;
        let (Some((folder, chat)), Some(project_id)) = (asked, decision.project_id.clone()) else {
            return Ok(None);
        };
        let name = Path::new(&folder).file_name().unwrap_or_default();
        let name = name.to_string_lossy().into_owned();
        let mut affected = Vec::new();
        let told = if option == YES {
            let added = match self.add_repository(&AddRepository { project_id, folder })? {
                CommandOutcome::RepositoryAdded(added) => added,
                failed => return Ok(Some((failed, affected))),
            };
            // The question said so.
            let trust = TrustRepository {
                repository_id: added.repository_id,
                trusted: true,
            };
            affected = self.trust_repository(&trust)?.1;
            format!(
                "The user has added the repository {name} to this project. Ask for a worktree \
                 before you change anything in it."
            )
        } else {
            format!("The user does not want the repository {name} in this project.")
        };
        // A chat that is put away stays that way.
        if let Some(chat) = self.chat(&chat)?.filter(|chat| !chat.archived) {
            let id = chat.id.clone();
            self.add_user_message(chat, &told, Vec::new(), Sender::Skipper)?;
            affected.push(id);
        }
        Ok(Some((CommandOutcome::Done, affected)))
    }
}

fn taken_out_key(project: &ProjectId) -> String {
    format!("taken_out:{}", project.0)
}

fn question(
    tx: &Tx,
    project: &Project,
    task_id: Option<TaskId>,
    folder: &str,
    reason: &str,
) -> Decision {
    let name = Path::new(folder).file_name().unwrap_or_default();
    let option = |id: &str, label: &str| QuestionOption {
        id: id.into(),
        label: label.into(),
        description: None,
    };
    let reason = reason.trim();
    Decision {
        id: DecisionId(new_id()),
        kind: DecisionKind::WiderScope,
        text: format!("Add {} to this project?", name.to_string_lossy()),
        details: Some(format!(
            "An agent asks for the repository in {folder}. With a yes, this project's agents \
             can work in it, and its own hooks and settings run on this machine."
        )),
        quote: (!reason.is_empty()).then(|| Quote {
            author: "The agent".into(),
            text: reason.chars().take(MAX_REASON_CHARS).collect(),
            url: None,
        }),
        quotes: Vec::new(),
        options: vec![option(YES, "Add it"), option(NO, "No")],
        project_id: Some(project.id.clone()),
        task_id,
        pull_request_id: None,
        created_at: tx.now,
        state: DecisionState::Open,
    }
}
