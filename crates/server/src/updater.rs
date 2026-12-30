//! Lets an app update the server it is connected to.

use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;

use anyhow::Result;
use skipper_protocol::{CommandId, CommandOutcome, DeviceId, FailureReason};
use tokio::sync::{Mutex, OwnedMutexGuard};
use tracing::{error, info};

use crate::chats::failed;
use crate::download::Releases;
use crate::paths::{DataDir, create_private_dir};
use crate::store::Store;

pub struct Updater {
    store: Arc<Store>,
    dir: DataDir,
    releases: Releases,
    /// Two apps can ask at the same time. Held until the installer has ended, because it
    /// still reads the download.
    updating: Arc<Mutex<()>>,
}

impl Updater {
    pub fn new(store: Arc<Store>, dir: DataDir, releases: Releases) -> Self {
        Self {
            store,
            dir,
            releases,
            updating: Arc::default(),
        }
    }

    /// Downloads the newest version and lets it take over, once for each command.
    pub async fn run_command(
        &self,
        device: &DeviceId,
        command: &CommandId,
    ) -> Result<CommandOutcome> {
        let updating = self.updating.clone().lock_owned().await;
        let (is_paired, earlier) = self
            .store
            .read(|tx| Ok((tx.is_paired(device)?, tx.earlier_outcome(device, command)?)))?;
        if !is_paired {
            return Ok(failed(
                FailureReason::WrongState,
                "This device was removed.",
            ));
        }
        if let Some(outcome) = earlier {
            return Ok(outcome);
        }
        if cfg!(target_os = "macos") {
            return Ok(failed(
                FailureReason::Unsupported,
                "On a Mac the server comes with the app. Update the app there.",
            ));
        }
        if !self.is_installed() {
            return Ok(failed(
                FailureReason::Unsupported,
                "This server was not set up to run in the background, so it cannot update itself.",
            ));
        }
        let folder = self.dir.versions().join("download");
        let _ = std::fs::remove_dir_all(&folder);
        create_private_dir(&folder)?;
        let own = env!("CARGO_PKG_VERSION").parse()?;
        let program = match self.releases.download_newer(&own, &folder).await {
            Ok(Some(program)) => program,
            Ok(None) => {
                let message = format!("There is nothing newer than {own}.");
                return Ok(failed(FailureReason::WrongState, &message));
            }
            Err(error) => {
                error!("could not get an update: {error:#}");
                return Ok(failed(FailureReason::Internal, &format!("{error:#}")));
            }
        };
        self.hand_over(device, command, &program, updating)?;
        Ok(CommandOutcome::Done)
    }

    fn hand_over(
        &self,
        device: &DeviceId,
        command: &CommandId,
        program: &Path,
        updating: OwnedMutexGuard<()>,
    ) -> Result<()> {
        // Saved first, because the app can lose the connection before it hears of it. It
        // then sends the command again, to the new version.
        self.store
            .write(|tx| tx.remember_outcome(device, command, &CommandOutcome::Done))?;
        let started = self.install(program, updating);
        if started.is_err() {
            self.store.write(|tx| tx.forget_outcome(device, command))?;
        }
        started
    }

    /// Whether the program in `current` is this one.
    fn is_installed(&self) -> bool {
        let installed = self.dir.current().canonicalize();
        let own = std::env::current_exe().and_then(|own| own.canonicalize());
        matches!((installed, own), (Ok(installed), Ok(own)) if own.parent() == Some(&installed))
    }

    /// The new version stops this server and takes its place, so nobody waits for the end.
    /// If it cannot start, it puts this version back.
    fn install(&self, program: &Path, updating: OwnedMutexGuard<()>) -> Result<()> {
        info!("installing an update");
        let mut installer = tokio::process::Command::new(program)
            .arg("--data-dir")
            .arg(self.dir.path())
            .arg("install")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .spawn()?;
        tokio::spawn(async move {
            let _updating = updating;
            match installer.wait().await {
                Ok(status) if status.success() => {}
                Ok(status) => error!("the update was not installed: {status}"),
                Err(error) => error!("lost sight of the update: {error}"),
            }
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    fn updater(folder: &Path) -> (Updater, DeviceId, CommandId) {
        let dir = DataDir::open(folder.join("data")).unwrap();
        let store = Arc::new(Store::open(&dir.database()).unwrap());
        store
            .write(|tx| {
                tx.run(
                    "INSERT INTO devices (id, name, public_key, paired_at) VALUES ('d', '', x'00', 0)",
                    [],
                )
            })
            .unwrap();
        let releases = Releases {
            address: String::new(),
            public_key: Vec::new(),
        };
        let updater = Updater::new(store, dir, releases);
        (updater, DeviceId("d".into()), CommandId("c".into()))
    }

    #[tokio::test]
    async fn an_installer_that_does_not_start_is_not_remembered_as_done() {
        let folder = tempfile::tempdir().unwrap();
        let (updater, device, command) = updater(folder.path());
        let updating = updater.updating.clone().lock_owned().await;
        let missing = folder.path().join("missing");
        assert!(
            updater
                .hand_over(&device, &command, &missing, updating)
                .is_err()
        );
        let earlier = updater
            .store
            .read(|tx| tx.earlier_outcome(&device, &command));
        assert_eq!(earlier.unwrap(), None);
        assert!(updater.updating.try_lock().is_ok());
    }

    #[tokio::test]
    async fn the_next_update_waits_for_the_installer() {
        let folder = tempfile::tempdir().unwrap();
        let (updater, device, command) = updater(folder.path());
        let program = folder.path().join("installer");
        let go_on = folder.path().join("go-on");
        let script = format!(
            "#!/bin/sh\nwhile [ ! -e '{}' ]; do sleep 0.05; done\n",
            go_on.display()
        );
        std::fs::write(&program, script).unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700)).unwrap();
        let updating = updater.updating.clone().lock_owned().await;
        updater
            .hand_over(&device, &command, &program, updating)
            .unwrap();
        let earlier = updater
            .store
            .read(|tx| tx.earlier_outcome(&device, &command));
        assert_eq!(earlier.unwrap(), Some(CommandOutcome::Done));
        assert!(updater.updating.try_lock().is_err());
        std::fs::write(&go_on, "").unwrap();
        let next = updater.updating.lock();
        let _updating = tokio::time::timeout(std::time::Duration::from_secs(10), next)
            .await
            .unwrap();
    }
}
