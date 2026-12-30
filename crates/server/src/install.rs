//! Puts a version of the server in place, and goes back if it does not start.
//!
//! Agents have holders of their own, so they work on while no server runs.
//!
//! A new version first starts **on trial**: it opens the database, brings it up to
//! date and claims its addresses, but talks to no app and no agent. Going back from
//! there cannot lose anything. `switch.json` exists for as long as that is undecided.

use std::fs::{File, Permissions};
use std::io::ErrorKind;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use semver::{BuildMetadata, Version};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tracing::warn;

use crate::background::Service;
use crate::identity::{hex, write_private};
use crate::paths::{DataDir, create_private_dir, lock_file};
use crate::store;

const PROGRAM: &str = "skipper-server";
const POLL: Duration = Duration::from_millis(50);
const BUSY_PATIENCE: Duration = Duration::from_secs(5);
/// How long an old server gets to stop, or to come back.
const STOP_PATIENCE: Duration = Duration::from_secs(30);
/// How long a server on trial waits for an installer that may be gone. Longer than an
/// installer takes to decide.
const TRIAL_LIMIT: Duration = Duration::from_secs(60);

/// A change of version that is not decided yet.
#[derive(Debug, Serialize, Deserialize)]
struct Switch {
    id: String,
    to: String,
    /// Nothing when there was no version that this program put in place.
    from: Option<String>,
    /// What the service manager was told before.
    old_definition: Option<String>,
    has_backup: bool,
}

/// What a server on trial reports.
#[derive(Debug, Serialize, Deserialize)]
struct Verdict {
    switch_id: String,
    failure: Option<String>,
}

/// A version that did not start here.
#[derive(Debug, Serialize, Deserialize)]
struct Failed {
    version: String,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// This exact version already runs.
    AlreadyRunning,
    /// A newer version is in place.
    KeptNewer(Version),
    /// This version failed here before, and `skip_failed` was set.
    SkippedFailed,
    Installed(Version),
    WentBack {
        version: Version,
        reason: String,
    },
}

pub struct Installer<'a> {
    pub dir: &'a DataDir,
    pub service: &'a dyn Service,
    /// How long a new version gets to start.
    pub patience: Duration,
    /// The service has new options, so the running version has to start again with them.
    pub new_options: bool,
    /// From `wait_for_other_installer`, which comes before reading the old options.
    pub only_one: File,
}

/// Keeps other installers waiting until the result is dropped.
pub fn wait_for_other_installer(dir: &DataDir) -> Result<File> {
    create_private_dir(&dir.versions())?;
    let path = dir.versions().join("lock");
    let deadline = Instant::now() + 2 * TRIAL_LIMIT;
    loop {
        if let Some(lock) = lock_file(&path)? {
            return Ok(lock);
        }
        if Instant::now() >= deadline {
            bail!("another update is still running");
        }
        std::thread::sleep(POLL);
    }
}

impl Installer<'_> {
    /// Copies `program` into the data folder and runs it as the service from now on.
    pub fn install(&self, program: &Path, skip_failed: bool) -> Result<Outcome> {
        self.recover()?;

        let version = version_of(program)?;
        let name = version_name(&version, program)?;
        let current = self.current();
        if let Some(current) = &current {
            if *current == name
                && !self.new_options
                && self.service.definition()?.is_some()
                && self.dir.is_locked()?
            {
                return Ok(Outcome::AlreadyRunning);
            }
            let current = Version::parse(current)?;
            if current.cmp_precedence(&version).is_gt() {
                return Ok(Outcome::KeptNewer(current));
            }
        }
        let failed: Option<Failed> = read_json(&self.failed_file())?;
        if skip_failed && failed.is_some_and(|failed| failed.version == name) {
            return Ok(Outcome::SkippedFailed);
        }

        self.copy_program(program, &name)?;
        // Also shows that it runs on this machine at all, before anything is stopped.
        version_of(&self.version_dir(&name).join(PROGRAM))?;
        // Asking for this can take a while, so it happens while the old server still runs.
        let definition = self.service.describe(&self.program())?;
        match self.switch(&name, current, &definition)? {
            None => {
                let _ = std::fs::remove_file(self.failed_file());
                Ok(Outcome::Installed(version))
            }
            Some(reason) => {
                // New options can be the reason just as well as the version.
                if !self.new_options {
                    let failed = Failed { version: name };
                    write_json(&self.failed_file(), &failed)?;
                }
                Ok(Outcome::WentBack { version, reason })
            }
        }
    }

    /// The version in place, if this program put one there.
    pub fn current_version(&self) -> Result<Option<Version>> {
        Ok(self.current().map(|name| name.parse()).transpose()?)
    }

    /// The path that the service runs. It stays the same from version to version.
    pub fn program(&self) -> PathBuf {
        self.dir.current().join(PROGRAM)
    }

    fn current(&self) -> Option<String> {
        let target = std::fs::read_link(self.dir.current()).ok()?;
        Some(target.file_name()?.to_str()?.to_owned())
    }

    fn version_dir(&self, name: &str) -> PathBuf {
        self.dir.versions().join(name)
    }

    fn failed_file(&self) -> PathBuf {
        self.dir.versions().join("failed.json")
    }

    fn backup(&self) -> PathBuf {
        self.dir.backups().join("before-update.db")
    }

    fn copy_program(&self, program: &Path, name: &str) -> Result<()> {
        let target = self.version_dir(name);
        if target.join(PROGRAM).exists() {
            return Ok(());
        }
        // The folder gets its name only once it is complete.
        let unfinished = self.dir.versions().join("unfinished");
        remove_dir(&unfinished)?;
        create_private_dir(&unfinished)?;
        let copy = unfinished.join(PROGRAM);
        std::fs::copy(program, &copy).context("could not copy the new server")?;
        std::fs::set_permissions(&copy, Permissions::from_mode(0o700))?;
        File::open(&copy)?.sync_all()?;
        remove_dir(&target)?;
        std::fs::rename(&unfinished, &target)?;
        sync_dir(&self.dir.versions())
    }

    /// Returns why it had to go back, if it did.
    fn switch(&self, to: &str, from: Option<String>, definition: &str) -> Result<Option<String>> {
        let old_definition = self.service.definition()?;
        if let Err(error) = self.stop() {
            // Nothing has changed yet.
            if let Some(old) = &old_definition {
                self.service.start(old)?;
            }
            return Err(error);
        }
        let prepared = (|| {
            let has_backup = self.dir.database().exists();
            if has_backup {
                store::copy_database(&self.dir.database(), &self.backup())?;
            }
            let switch = Switch {
                id: store::new_id(),
                to: to.to_owned(),
                from,
                old_definition: old_definition.clone(),
                has_backup,
            };
            write_json(&self.dir.switch(), &switch)?;
            anyhow::Ok(switch)
        })();
        let switch = match prepared {
            Ok(switch) => switch,
            Err(error) => {
                if let Some(old) = &old_definition {
                    self.service.start(old)?;
                }
                return Err(error);
            }
        };

        let started = self
            .point_to(to)
            .and_then(|()| self.service.start(definition))
            .and_then(|()| self.wait_for_verdict(&switch));
        let reason = match started {
            Ok(()) => {
                remove_file(&self.dir.switch())?;
                self.tidy_up(&switch);
                return Ok(None);
            }
            Err(error) => format!("{error:#}"),
        };
        if self.go_back(&switch)? {
            Ok(Some(reason))
        } else {
            Ok(None)
        }
    }

    fn wait_for_verdict(&self, switch: &Switch) -> Result<()> {
        let deadline = Instant::now() + self.patience;
        loop {
            match read_json::<Verdict>(&self.dir.verdict())? {
                Some(verdict) if verdict.switch_id == switch.id => {
                    return verdict
                        .failure
                        .map_or(Ok(()), |reason| Err(anyhow!(reason)));
                }
                _ => {}
            }
            if Instant::now() >= deadline {
                bail!(
                    "it did not start within {} seconds",
                    self.patience.as_secs()
                );
            }
            std::thread::sleep(POLL);
        }
    }

    /// Puts everything back as it was. Can be repeated if it is cut off halfway.
    /// Returns false when the new version was accepted in the meantime.
    fn go_back(&self, switch: &Switch) -> Result<bool> {
        self.stop()?;
        // A server on trial that waited too long decides by itself. It is stopped now,
        // so from here on nobody else does.
        if !self.dir.switch().exists() {
            let definition = self.service.describe(&self.program())?;
            self.service.start(&definition)?;
            return Ok(false);
        }
        let database = self.dir.database();
        for suffix in ["-wal", "-shm"] {
            let mut path = database.clone().into_os_string();
            path.push(suffix);
            remove_file(Path::new(&path))?;
        }
        if switch.has_backup {
            // A copy first, because this may have to run again.
            let unfinished = database.with_extension("tmp");
            std::fs::copy(self.backup(), &unfinished)?;
            File::open(&unfinished)?.sync_all()?;
            std::fs::rename(&unfinished, &database)?;
        } else {
            remove_file(&database)?;
        }
        match &switch.from {
            Some(from) => self.point_to(from)?,
            None => remove_file(&self.dir.current())?,
        }
        remove_file(&self.dir.switch())?;
        match &switch.old_definition {
            Some(definition) => {
                self.service.start(definition)?;
                let deadline = Instant::now() + STOP_PATIENCE;
                while !self.dir.is_locked()? && Instant::now() < deadline {
                    std::thread::sleep(POLL);
                }
            }
            None => self.service.remove()?,
        }
        Ok(true)
    }

    /// Finishes what an installer left behind that was cut off, such as by a power cut.
    fn recover(&self) -> Result<()> {
        let Some(switch) = read_json::<Switch>(&self.dir.switch())? else {
            return Ok(());
        };
        warn!("the last update was cut off");
        let verdict = read_json::<Verdict>(&self.dir.verdict())?;
        let passed = verdict
            .is_some_and(|verdict| verdict.switch_id == switch.id && verdict.failure.is_none());
        if passed && self.current().as_ref() == Some(&switch.to) {
            remove_file(&self.dir.switch())
        } else {
            self.go_back(&switch).map(|_| ())
        }
    }

    fn stop(&self) -> Result<()> {
        self.service.stop()?;
        let deadline = Instant::now() + STOP_PATIENCE;
        while self.dir.is_locked()? {
            if Instant::now() >= deadline {
                bail!(
                    "a Skipper server that was started by hand uses the same data folder. \
                     Stop it and try again"
                );
            }
            std::thread::sleep(POLL);
        }
        Ok(())
    }

    fn point_to(&self, name: &str) -> Result<()> {
        let unfinished = self.dir.versions().join("current.tmp");
        remove_file(&unfinished)?;
        symlink(Path::new("versions").join(name), &unfinished)?;
        std::fs::rename(&unfinished, self.dir.current())?;
        sync_dir(&self.dir.versions())
    }

    /// Keeps the version before this one and its database, in case someone wants to go
    /// back by hand.
    fn tidy_up(&self, switch: &Switch) {
        if switch.has_backup
            && let Err(error) = store::start_new_log(&self.backup())
        {
            warn!("could not finish the copy of the database: {error:#}");
        }
        let Ok(entries) = std::fs::read_dir(self.dir.versions()) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name = name.to_str();
            let is_kept = name == Some(&switch.to) || name == switch.from.as_deref();
            if !is_kept
                && entry.path().is_dir()
                && let Err(error) = std::fs::remove_dir_all(entry.path())
            {
                warn!("could not remove an old version: {error}");
            }
        }
    }
}

/// The part of a trial that the new server plays.
pub struct Trial {
    dir: DataDir,
    switch_id: String,
}

impl Trial {
    /// Returns nothing when this is an ordinary start.
    pub fn begin(dir: &DataDir) -> Result<Option<Self>> {
        let switch = read_json::<Switch>(&dir.switch())?;
        Ok(switch.map(|switch| Self {
            dir: dir.clone(),
            switch_id: switch.id,
        }))
    }

    pub fn fail(&self, error: &anyhow::Error) {
        if let Err(error) = self.report(Some(format!("{error:#}"))) {
            warn!("could not report that the start failed: {error:#}");
        }
    }

    /// Returns once this server is the one that stays.
    pub async fn pass(self) -> Result<()> {
        self.report(None)?;
        let deadline = Instant::now() + TRIAL_LIMIT;
        while self.dir.switch().exists() {
            if Instant::now() >= deadline {
                warn!("the installer is gone, so this version stays");
                return remove_file(&self.dir.switch());
            }
            tokio::time::sleep(POLL).await;
        }
        Ok(())
    }

    fn report(&self, failure: Option<String>) -> Result<()> {
        let verdict = Verdict {
            switch_id: self.switch_id.clone(),
            failure,
        };
        write_json(&self.dir.verdict(), &verdict)
    }
}

/// Runs the program to ask for its version.
pub fn version_of(program: &Path) -> Result<Version> {
    let deadline = Instant::now() + BUSY_PATIENCE;
    let output = loop {
        match Command::new(program).arg("--version").output() {
            // A process that another thread started while the file was being written can
            // keep it open for a moment.
            Err(error)
                if error.kind() == ErrorKind::ExecutableFileBusy && Instant::now() < deadline =>
            {
                std::thread::sleep(POLL);
            }
            result => break result,
        }
    };
    let output = output.with_context(|| format!("could not run {}", program.display()))?;
    let text = String::from_utf8_lossy(&output.stdout);
    text.trim()
        .strip_prefix(PROGRAM)
        .and_then(|version| version.trim().parse().ok())
        .with_context(|| format!("{} is not a Skipper server", program.display()))
}

/// Tells builds with the same version number apart, such as `0.2.0+1f3a90c2`.
fn version_name(version: &Version, program: &Path) -> Result<String> {
    let hash = hex(&Sha256::digest(std::fs::read(program)?));
    let version = Version {
        build: BuildMetadata::new(&hash[..8])?,
        ..version.clone()
    };
    Ok(version.to_string())
}

pub fn read_json<T: DeserializeOwned>(path: &Path) -> Result<Option<T>> {
    match std::fs::read(path) {
        Ok(json) => serde_json::from_slice(&json)
            .map(Some)
            .with_context(|| format!("could not read {}", path.display())),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

pub fn write_json(path: &Path, value: &impl Serialize) -> Result<()> {
    write_private(path, &serde_json::to_string(value)?)
}

fn remove_file(path: &Path) -> Result<()> {
    match std::fs::remove_file(path) {
        Err(error) if error.kind() != ErrorKind::NotFound => {
            Err(error).with_context(|| format!("could not remove {}", path.display()))
        }
        _ => Ok(()),
    }
}

fn remove_dir(path: &Path) -> Result<()> {
    match std::fs::remove_dir_all(path) {
        Err(error) if error.kind() != ErrorKind::NotFound => {
            Err(error).with_context(|| format!("could not remove {}", path.display()))
        }
        _ => Ok(()),
    }
}

fn sync_dir(path: &Path) -> Result<()> {
    Ok(File::open(path)?.sync_all()?)
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    #[test]
    fn it_waits_until_nobody_writes_to_the_program() {
        let folder = tempfile::tempdir().unwrap();
        let program = folder.path().join("server");
        let mut file = File::create(&program).unwrap();
        file.write_all(b"#!/bin/sh\necho skipper-server 1.2.3\n")
            .unwrap();
        file.set_permissions(Permissions::from_mode(0o700)).unwrap();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            drop(file);
        });
        assert_eq!(version_of(&program).unwrap(), Version::new(1, 2, 3));
    }
}
