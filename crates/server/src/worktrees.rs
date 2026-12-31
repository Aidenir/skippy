//! The worktrees agents work in. They are made when an agent asks, and removed when the
//! work is over and nothing would get lost.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use rusqlite::params;
use skipper_protocol::{
    Change, ChatStatus, CommandOutcome, FailureReason, GitHubRepository, KeptWorktree, ProjectTask,
    RemoveWorktree, Repository, RepositoryTrust, TaskStatus, Worktree, WorktreeFailure, WorktreeId,
    WorktreeSetup, WorktreeState,
};
use tracing::error;

use crate::chats::failed;
use crate::git;
use crate::paths::DataDir;
use crate::runner::Server;
use crate::store::{Tx, new_id, to_json};

/// How often to look again at a worktree that had to be kept.
const LOOK_AGAIN: Duration = Duration::from_secs(5 * 60);

impl Tx<'_> {
    pub fn worktree(&self, id: &WorktreeId) -> Result<Option<Worktree>> {
        self.one("SELECT value FROM worktrees WHERE id = ?1", [&id.0])
    }

    pub fn worktrees(&self) -> Result<Vec<Worktree>> {
        self.many(
            "SELECT value FROM worktrees WHERE NOT removed ORDER BY id",
            [],
        )
    }

    /// The task that works on a branch.
    pub fn task_of_branch(
        &self,
        repository: &GitHubRepository,
        branch: &str,
    ) -> Result<Option<ProjectTask>> {
        for worktree in self.worktrees()? {
            let here = self.repository(&worktree.repository_id)?;
            let github = here.and_then(|here| here.github);
            // One that could not be made may have wanted the same branch.
            let is_there = matches!(
                worktree.state,
                WorktreeState::Ready | WorktreeState::Kept(_)
            );
            if is_there && worktree.branch == branch && github.as_ref() == Some(repository) {
                return worktree.task_id.map_or(Ok(None), |id| self.task(&id));
            }
        }
        Ok(None)
    }

    pub fn put_worktree(&self, worktree: &Worktree) -> Result<()> {
        self.run(
            "INSERT INTO worktrees (id, project_id, task_id, repository_id, removed, value)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT (id) DO UPDATE SET project_id = excluded.project_id,
                 task_id = excluded.task_id, repository_id = excluded.repository_id,
                 removed = excluded.removed, value = excluded.value",
            params![
                worktree.id.0,
                worktree.project_id.0,
                worktree.task_id.as_ref().map(|id| &id.0),
                worktree.repository_id.0,
                worktree.state == WorktreeState::Removed,
                to_json(worktree)?
            ],
        )?;
        self.append(&Change::Worktree(worktree.clone()), None)
    }

    /// Asks for a worktree in a task. One task has at most one for each repository, so
    /// asking again gives the same one. The error is in words for the agent.
    pub fn request_worktree(
        &self,
        task: &ProjectTask,
        repository: &Repository,
        branch: Option<&str>,
        dir: &DataDir,
    ) -> Result<Result<Worktree, String>> {
        match repository.trust {
            RepositoryTrust::Trusted => {}
            RepositoryTrust::Undecided => {
                return Ok(Err(format!(
                    "The user has not decided yet whether agents may work in {}. \
                     Ask them to, and try again after that.",
                    repository.name
                )));
            }
            RepositoryTrust::Refused => {
                return Ok(Err(format!(
                    "The user does not allow agents to work in {}.",
                    repository.name
                )));
            }
        }
        let old: Option<Worktree> = self.one(
            "SELECT value FROM worktrees WHERE task_id = ?1 AND repository_id = ?2
                 AND NOT removed AND value ->> '$.state.type' <> 'failed'",
            [&task.id.0, &repository.id.0],
        )?;
        if let Some(old) = old {
            return Ok(Ok(old));
        }
        let branch = match branch {
            Some(branch) if git::is_branch_name(branch) => branch.to_owned(),
            Some(branch) => return Ok(Err(format!("{branch} cannot be the name of a branch."))),
            None => match &task.ticket_id {
                // Its title can be anyone's words, and agents get to see the branch.
                Some(ticket) => branch_name(&self.ticket_key(ticket)?, &task.id.0),
                None => branch_name(&task.title, &task.id.0),
            },
        };
        // Two repositories can have the same name, and the folder of the other one may
        // not have been made yet.
        let id = new_id();
        let mut folder = dir.task(&task.project_id, &task.id).join(&repository.name);
        let is_taken = self.exists(
            "SELECT 1 FROM worktrees WHERE task_id = ?1 AND NOT removed
                 AND value ->> '$.folder' = ?2",
            [task.id.0.as_str(), &folder.to_string_lossy()],
        )?;
        if is_taken || folder.exists() {
            folder.set_file_name(format!("{}-{}", repository.name, &id[id.len() - 4..]));
        }
        let worktree = Worktree {
            setup: None,
            id: WorktreeId(id),
            project_id: task.project_id.clone(),
            task_id: Some(task.id.clone()),
            repository_id: repository.id.clone(),
            folder: folder.to_string_lossy().into_owned(),
            branch,
            state: WorktreeState::Creating,
            created_at: self.now,
        };
        self.put_worktree(&worktree)?;
        Ok(Ok(worktree))
    }

    pub(crate) fn remove_worktree(&self, command: &RemoveWorktree) -> Result<CommandOutcome> {
        let Some(worktree) = self.worktree(&command.worktree_id)? else {
            let message = "That worktree does not exist.";
            return Ok(failed(FailureReason::NotFound, message));
        };
        if let Some(seen) = &command.discard {
            let is_same = matches!(&worktree.state, WorktreeState::Kept(kept)
                if kept.snapshot.as_ref() == Some(seen));
            if !is_same {
                let message = "The worktree has changed since. Look at it again.";
                return Ok(failed(FailureReason::WrongState, message));
            }
        }
        self.run(
            "UPDATE worktrees SET unwanted = 1, look_now = 1, discard = ?2 WHERE id = ?1",
            params![worktree.id.0, command.discard],
        )?;
        // The change wakes the one who removes worktrees.
        self.put_worktree(&worktree)?;
        Ok(CommandOutcome::Done)
    }

    /// What the user agreed to lose, and whether to look at the worktree right away.
    fn wish_for(&self, worktree: &WorktreeId) -> Result<(Option<String>, bool)> {
        let wish = self.sql.query_row(
            "SELECT discard, look_now FROM worktrees WHERE id = ?1",
            [&worktree.0],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        Ok(wish)
    }

    /// The wish counts once, for what was there when the user had it.
    fn forget_wish(&self, worktree: &WorktreeId) -> Result<()> {
        self.run(
            "UPDATE worktrees SET discard = NULL, look_now = 0 WHERE id = ?1",
            [&worktree.0],
        )?;
        Ok(())
    }

    /// Whether nobody needs the worktree any more.
    pub(crate) fn is_over(&self, worktree: &Worktree) -> Result<bool> {
        let Some(task_id) = &worktree.task_id else {
            return Ok(false);
        };
        let busy = self
            .task_chats(task_id)?
            .into_iter()
            .any(|chat| matches!(chat.status, ChatStatus::Working | ChatStatus::NeedsYou))
            || self.has_running_terminal_in(&worktree.folder)?;
        let unwanted = self.exists(
            "SELECT 1 FROM worktrees WHERE id = ?1 AND unwanted",
            [&worktree.id.0],
        )?;
        let finished = self
            .task(task_id)?
            .is_none_or(|task| matches!(task.status, TaskStatus::Done | TaskStatus::Canceled));
        Ok(!busy && (unwanted || finished))
    }

    /// Saves a new state, unless the worktree was changed or removed in the meantime.
    fn set_worktree_state(&self, old: &Worktree, state: WorktreeState) -> Result<()> {
        if self.worktree(&old.id)?.as_ref() == Some(old) && old.state != state {
            let mut worktree = Worktree {
                state,
                ..old.clone()
            };
            let is_new = old.state == WorktreeState::Creating;
            if is_new && worktree.state == WorktreeState::Ready {
                let repository = self.repository(&old.repository_id)?;
                let setup = repository.and_then(|repository| repository.setup);
                worktree.setup = setup.map(|_| WorktreeSetup::Running);
            }
            self.put_worktree(&worktree)?;
        }
        Ok(())
    }
}

/// Makes and removes worktrees for as long as the server runs. What has to be done is in
/// the database, so nothing is forgotten when the server is killed.
pub async fn look_after_worktrees(server: Arc<Server>) {
    let mut changes = server.store.watch();
    let mut looked: HashMap<WorktreeId, Instant> = HashMap::new();
    loop {
        changes.mark_unchanged();
        if let Err(error) = look_once(&server, &mut looked).await {
            error!("worktrees: {error:#}");
        }
        let _ = tokio::time::timeout(LOOK_AGAIN, changes.changed()).await;
    }
}

async fn look_once(server: &Server, looked: &mut HashMap<WorktreeId, Instant>) -> Result<()> {
    let worktrees = server.store.read(|tx| tx.worktrees())?;
    for worktree in worktrees {
        let repository = server
            .store
            .read(|tx| tx.repository(&worktree.repository_id))?
            .context("the repository is missing")?;
        let folder = Path::new(&worktree.folder);
        let main = Path::new(&repository.folder);
        let next = match &worktree.state {
            WorktreeState::Creating => {
                match git::add_worktree(main, folder, &worktree.branch).await {
                    Ok(()) => WorktreeState::Ready,
                    Err(error) => WorktreeState::Failed(WorktreeFailure {
                        message: format!("{error:#}"),
                    }),
                }
            }
            WorktreeState::Ready | WorktreeState::Kept(_) => {
                if !server.store.read(|tx| tx.is_over(&worktree))? {
                    looked.remove(&worktree.id);
                    let message = matches!(worktree.state, WorktreeState::Kept(_));
                    if message {
                        // The work goes on after all.
                        server
                            .store
                            .write(|tx| tx.set_worktree_state(&worktree, WorktreeState::Ready))?;
                    }
                    continue;
                }
                let (discard, look_now) = server.store.read(|tx| tx.wish_for(&worktree.id))?;
                let waits = !look_now
                    && looked
                        .get(&worktree.id)
                        .is_some_and(|last| last.elapsed() < LOOK_AGAIN);
                if waits {
                    continue;
                }
                if worktree.setup == Some(WorktreeSetup::Running) {
                    // It is being stopped. That change comes back here.
                    continue;
                }
                looked.insert(worktree.id.clone(), Instant::now());
                if look_now {
                    server.store.write(|tx| tx.forget_wish(&worktree.id))?;
                }
                clean_up(main, folder, discard.as_deref()).await
            }
            WorktreeState::Failed(_) if server.store.read(|tx| tx.is_over(&worktree))? => {
                WorktreeState::Removed
            }
            WorktreeState::Failed(_) | WorktreeState::Removed => continue,
        };
        server
            .store
            .write(|tx| tx.set_worktree_state(&worktree, next))?;
    }
    Ok(())
}

/// Keeps whatever would get lost, unless it is exactly what the user agreed to lose.
async fn clean_up(main: &Path, folder: &Path, discard: Option<&str>) -> WorktreeState {
    let kept = |message| {
        WorktreeState::Kept(KeptWorktree {
            message,
            snapshot: None,
        })
    };
    let mut force = false;
    if folder.exists() {
        match git::unpushed(main, folder).await {
            Ok(None) => {}
            Ok(Some(lost)) if discard.is_some() && lost.snapshot.as_deref() == discard => {
                force = true;
            }
            Ok(Some(lost)) => return WorktreeState::Kept(lost),
            Err(error) => return kept(format!("It could not be checked: {error:#}")),
        }
    }
    match git::remove_worktree(main, folder, force).await {
        Ok(()) => WorktreeState::Removed,
        Err(error) => kept(format!("It could not be removed: {error:#}")),
    }
}

/// Such as `add-a-form-3f9c`. The end keeps it apart from others with the same title.
fn branch_name(title: &str, id: &str) -> String {
    let words: String = title
        .to_lowercase()
        .chars()
        .map(|letter| {
            if letter.is_ascii_alphanumeric() {
                letter
            } else {
                ' '
            }
        })
        .collect();
    let mut name = String::new();
    for word in words.split_whitespace() {
        if name.len() + word.len() > 40 {
            break;
        }
        name.push_str(word);
        name.push('-');
    }
    if name.is_empty() {
        name.push_str("task-");
    }
    name + &id[id.len().saturating_sub(4)..]
}
