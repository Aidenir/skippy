//! Makes a copy of a repository from its address, with the user's own git and logins.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError, Weak};

use anyhow::{Context, Result};
use skipper_protocol::{
    CloneRepository, CommandId, CommandOutcome, DeviceId, FailureReason, RepositoryCloned,
};

use crate::chats::failed;
use crate::folders::expand;
use crate::git;
use crate::runner::Server;

/// The address for git, and the name of the new folder.
fn read_address(text: &str) -> Option<(String, String)> {
    let text = text.trim().trim_end_matches('/');
    if text.starts_with('-') || text.contains(|c: char| c.is_whitespace() || c.is_control()) {
        return None;
    }
    let is_plain = |part: &str| {
        let is_fine = |c: char| c.is_ascii_alphanumeric() || "-_.".contains(c);
        !part.is_empty() && !part.starts_with(['.', '-']) && part.chars().all(is_fine)
    };
    let address = if let Some((scheme, rest)) = text.split_once("://") {
        // A password in there would stay in the repository's settings.
        let host = rest.split('/').next()?;
        let has_password = host
            .rsplit_once('@')
            .is_some_and(|(user, _)| user.contains(':'));
        if !matches!(scheme, "https" | "ssh") || has_password || host.is_empty() {
            return None;
        }
        text.to_owned()
    } else if let Some((host, path)) = text.split_once(':') {
        // git@github.com:owner/name.git
        if host.contains('/') || !host.contains('@') || path.starts_with(':') {
            return None;
        }
        text.to_owned()
    } else {
        let (owner, name) = text.split_once('/')?;
        if !is_plain(owner) || !is_plain(name) {
            return None;
        }
        format!("https://github.com/{owner}/{name}")
    };
    let name = address.rsplit(['/', ':']).next()?;
    let name = name.strip_suffix(".git").unwrap_or(name).to_owned();
    is_plain(&name).then_some((address, name))
}

/// The commands that are being carried out. A repeated one waits for the first one's outcome.
#[derive(Default)]
pub struct Cloning(Mutex<HashMap<(DeviceId, CommandId), Weak<Turn>>>);

type Turn = tokio::sync::Mutex<()>;

impl Cloning {
    fn of(&self, device: &DeviceId, id: &CommandId) -> Arc<Turn> {
        let mut running = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        running.retain(|_, one| one.strong_count() > 0);
        let key = (device.clone(), id.clone());
        if let Some(one) = running.get(&key).and_then(Weak::upgrade) {
            return one;
        }
        let one = Arc::default();
        running.insert(key, Arc::downgrade(&one));
        one
    }
}

impl Server {
    /// Finishes even if the app hangs up. If the server is killed, the app sends the command
    /// again, and nothing half done is in its way.
    pub(crate) async fn clone_repository(
        &self,
        device: &DeviceId,
        id: &CommandId,
        command: &CloneRepository,
    ) -> Result<CommandOutcome> {
        // The app sends the command again after a lost connection, while the first one runs.
        let running = self.cloning.of(device, id);
        let _turn = running.lock().await;
        let (is_paired, earlier) = self
            .store
            .read(|tx| Ok((tx.is_paired(device)?, tx.earlier_outcome(device, id)?)))?;
        if let Some(earlier) = earlier {
            return Ok(earlier);
        }
        if !is_paired {
            let message = "This device was removed.";
            return Ok(failed(FailureReason::WrongState, message));
        }
        let outcome = self.make_clone(command).await?;
        self.store.write(|tx| {
            if tx.is_paired(device)? {
                tx.save_outcome(device, id, &outcome)?;
            }
            Ok(())
        })?;
        Ok(outcome)
    }

    async fn make_clone(&self, command: &CloneRepository) -> Result<CommandOutcome> {
        let invalid = |message: &str| Ok(failed(FailureReason::Invalid, message));
        let Some((address, name)) = read_address(&command.address) else {
            return invalid(
                "Give an address that starts with https://, ssh:// or git@, or a name on \
                 GitHub such as owner/repository. Leave passwords out.",
            );
        };
        let parent = match &command.parent {
            Some(parent) => Some(parent.clone()),
            None => self.store.read(|tx| Ok(tx.settings()?.start_folder))?,
        };
        let parent = PathBuf::from(expand(parent.as_deref().unwrap_or("~")));
        if !parent.is_absolute() || !parent.is_dir() {
            return invalid("The folder to clone into does not exist on the server.");
        }
        let target = parent.join(&name);
        let taken = format!("There already is something in {}.", target.display());
        if target.symlink_metadata().is_ok() {
            return invalid(&taken);
        }
        // Under another name until it is complete. The folder goes away if this fails.
        let place = tempfile::Builder::new()
            .prefix(".skipper-clone-")
            .tempdir_in(&parent);
        let Ok(place) = place else {
            return invalid("Skipper may not write in that folder.");
        };
        let unfinished = place.path().join(&name);
        if let Err(error) = git::clone(&address, &unfinished).await {
            let message = format!("Git could not clone it: {error:#}");
            return Ok(failed(FailureReason::Invalid, &message));
        }
        // Never replaces anything, except an empty folder that was made in the meantime.
        if target.symlink_metadata().is_ok() || std::fs::rename(&unfinished, &target).is_err() {
            return invalid(&taken);
        }
        Ok(CommandOutcome::RepositoryCloned(RepositoryCloned {
            folder: text_of(&target)?,
        }))
    }
}

fn text_of(path: &Path) -> Result<String> {
    let path = path.canonicalize()?;
    Ok(path
        .to_str()
        .context("the path is not valid text")?
        .to_owned())
}

#[cfg(test)]
mod tests {
    use super::read_address;

    #[test]
    fn only_takes_addresses_that_git_fetches_from() {
        for (text, address, name) in [
            ("acme/app", "https://github.com/acme/app", "app"),
            (
                " https://github.com/acme/app.git/ ",
                "https://github.com/acme/app.git",
                "app",
            ),
            (
                "git@github.com:acme/my.app.git",
                "git@github.com:acme/my.app.git",
                "my.app",
            ),
            (
                "ssh://git@example.com:22/app",
                "ssh://git@example.com:22/app",
                "app",
            ),
        ] {
            let read = read_address(text);
            assert_eq!(read, Some((address.to_owned(), name.to_owned())), "{text}");
        }
        for text in [
            "",
            "app",
            "--upload-pack=touch /tmp/x",
            "-u/x",
            "ext::sh -c x",
            "ext::sh/app",
            "git@host::x/app",
            "file:///tmp/app",
            "/tmp/app",
            "../app",
            "http://example.com/app",
            "https://user:secret@example.com/app",
            "https://example.com/..",
            "https://example.com/.git",
            "https:///app",
            "a/b/c",
        ] {
            assert_eq!(read_address(text), None, "{text}");
        }
    }
}
