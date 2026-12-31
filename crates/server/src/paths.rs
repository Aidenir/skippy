use std::fs::{DirBuilder, File, Permissions, TryLockError};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use skipper_protocol::{ProjectId, TaskId, TerminalId};

/// Where a server keeps everything it stores. Only the user can read it.
#[derive(Debug, Clone)]
pub struct DataDir(PathBuf);

impl DataDir {
    pub fn folder(&self) -> &Path {
        &self.0
    }

    pub fn open(path: PathBuf) -> Result<Self> {
        create_private_dir(&path)?;
        // Holders run with other working directories.
        let path = path.canonicalize()?;
        create_private_dir(&path.join("agents"))?;
        create_private_dir(&path.join("attachments"))?;
        create_private_dir(&path.join("backups"))?;
        create_private_dir(&path.join("terminals"))?;
        create_private_dir(&path.join("empty"))?;
        create_private_dir(&path.join("work"))?;
        Ok(Self(path))
    }

    /// `~/.skipper`. It is short because socket paths have a low length limit.
    pub fn default_path() -> Result<PathBuf> {
        Ok(std::env::home_dir()
            .context("this user has no home folder")?
            .join(".skipper"))
    }

    pub fn database(&self) -> PathBuf {
        self.0.join("skipper.db")
    }

    pub fn certificate(&self) -> PathBuf {
        self.0.join("certificate.pem")
    }

    pub fn private_key(&self) -> PathBuf {
        self.0.join("private-key.pem")
    }

    pub fn backups(&self) -> PathBuf {
        self.0.join("backups")
    }

    /// Where an agent starts when it is only asked something.
    pub fn empty(&self) -> PathBuf {
        self.0.join("empty")
    }

    /// Files that were sent with messages.
    pub fn attachments(&self) -> PathBuf {
        self.0.join("attachments")
    }

    /// The programs of this version and the one before it.
    pub fn versions(&self) -> PathBuf {
        self.0.join("versions")
    }

    /// Points to the version in use.
    pub fn current(&self) -> PathBuf {
        self.0.join("current")
    }

    /// Exists while it is undecided whether a new version stays.
    pub fn switch(&self) -> PathBuf {
        self.0.join("switch.json")
    }

    /// What a new version says about its start.
    pub fn verdict(&self) -> PathBuf {
        self.0.join("verdict.json")
    }

    /// What the server is started with in the background.
    pub fn service(&self) -> PathBuf {
        self.0.join("service.json")
    }

    /// Where the setup command of a worktree is held.
    pub fn setup(&self, worktree: &str) -> PathBuf {
        self.0.join("agents").join(format!("setup-{worktree}"))
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    /// Who is connected to Linear. It holds no secret.
    pub fn linear_account(&self) -> PathBuf {
        self.0.join("linear-account.json")
    }

    /// The Linear key, or on a Mac only the name it has in the Keychain.
    pub fn linear_key(&self) -> PathBuf {
        self.0.join("linear-key")
    }

    /// Where agents reach Skipper's tools.
    pub fn tools_socket(&self) -> PathBuf {
        self.0.join("tools.sock")
    }

    pub fn agent(&self, session_id: &str) -> PathBuf {
        self.0.join("agents").join(session_id)
    }

    pub fn terminals(&self) -> PathBuf {
        self.0.join("terminals")
    }

    /// Short, because it holds a socket.
    pub fn terminal(&self, id: &TerminalId) -> PathBuf {
        self.terminals().join(short(&id.0))
    }

    /// Where the project's own chat works.
    pub fn project_chat(&self, project: &ProjectId) -> PathBuf {
        self.project(project).join("chat")
    }

    /// Where a task's agents work. Its worktrees are inside.
    pub fn task(&self, project: &ProjectId, task: &TaskId) -> PathBuf {
        self.project(project).join(short(&task.0))
    }

    fn project(&self, project: &ProjectId) -> PathBuf {
        self.work().join(short(&project.0))
    }

    /// Holds the folders of all projects.
    pub fn work(&self) -> PathBuf {
        self.0.join("work")
    }

    /// Makes sure only one server uses this folder. The lock lasts as long as the file.
    pub fn lock(&self) -> Result<File> {
        // An old server can still be shutting down, and `is_locked` holds it for a moment.
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(lock) = lock_file(&self.0.join("lock"))? {
                return Ok(lock);
            }
            if Instant::now() >= deadline {
                bail!("a Skipper server is already running with this data folder");
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    pub fn is_locked(&self) -> Result<bool> {
        let Some(lock) = lock_file(&self.0.join("lock"))? else {
            return Ok(true);
        };
        // Closing the file is not enough while a program is being started: until that runs,
        // it has a copy of the file, which keeps the lock.
        lock.unlock()?;
        Ok(false)
    }
}

/// The random end of an id, because these paths show up in chats and terminals. The end of
/// that is the same, so the name of a folder finds the folder too.
fn short(id: &str) -> &str {
    &id[id.len().saturating_sub(10)..]
}

pub fn create_private_dir(path: &Path) -> Result<()> {
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
        .with_context(|| format!("could not create {}", path.display()))?;
    std::fs::set_permissions(path, Permissions::from_mode(0o700))?;
    Ok(())
}

/// Returns nothing when another process holds the lock.
pub fn lock_file(path: &Path) -> Result<Option<File>> {
    let file = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(error)) => Err(error.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sockets_fit_below_a_macs_folder_for_temporary_files() {
        let folder = format!(
            "/private/var/folders/ab/{}/T/skipper-12345678",
            "x".repeat(30)
        );
        let dir = DataDir(folder.into());
        let id = TerminalId("0123456789abcdef0123456789abcdef".into());
        let folder = dir.terminal(&id);
        // A Mac allows 104 bytes, and one of them ends the text.
        assert!(folder.join("socket").as_os_str().len() < 104);
        let name = folder.file_name().unwrap().to_string_lossy().into_owned();
        assert_eq!(dir.terminal(&TerminalId(name)), folder);
    }
}
