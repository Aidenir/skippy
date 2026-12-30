//! Lets an app update the server it is connected to.

use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;

use anyhow::Result;
use skipper_protocol::{CommandId, CommandOutcome, DeviceId, FailureReason};
use tokio::sync::Mutex;
use tracing::{error, info};

use crate::chats::failed;
use crate::download::Releases;
use crate::paths::{DataDir, create_private_dir};
use crate::store::Store;

pub struct Updater {
    store: Arc<Store>,
    dir: DataDir,
    releases: Releases,
    /// Two apps can ask at the same time.
    updating: Mutex<()>,
}

impl Updater {
    pub fn new(store: Arc<Store>, dir: DataDir, releases: Releases) -> Self {
        Self {
            store,
            dir,
            releases,
            updating: Mutex::new(()),
        }
    }

    /// Downloads the newest version and lets it take over, once for each command.
    pub async fn run_command(
        &self,
        device: &DeviceId,
        command: &CommandId,
    ) -> Result<CommandOutcome> {
        let _updating = self.updating.lock().await;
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
        // Saved first, because the app can lose the connection before it hears of it. It
        // then sends the command again, to the new version.
        self.store
            .write(|tx| tx.remember_outcome(device, command, &CommandOutcome::Done))?;
        self.install(&program)?;
        Ok(CommandOutcome::Done)
    }

    /// Whether the program in `current` is this one.
    fn is_installed(&self) -> bool {
        let installed = self.dir.current().canonicalize();
        let own = std::env::current_exe().and_then(|own| own.canonicalize());
        matches!((installed, own), (Ok(installed), Ok(own)) if own.parent() == Some(&installed))
    }

    /// The new version stops this server and takes its place, so nobody waits for the end.
    /// If it cannot start, it puts this version back.
    fn install(&self, program: &Path) -> Result<()> {
        info!("installing an update");
        let mut installer = tokio::process::Command::new(program)
            .arg("--data-dir")
            .arg(self.dir.path())
            .arg("install")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .spawn()?;
        tokio::spawn(async move {
            match installer.wait().await {
                Ok(status) if status.success() => {}
                Ok(status) => error!("the update was not installed: {status}"),
                Err(error) => error!("lost sight of the update: {error}"),
            }
        });
        Ok(())
    }
}
