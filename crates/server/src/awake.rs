//! Keeps the Mac from falling asleep by itself while an agent works.

use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;

use anyhow::Result;
use tokio::process::{Child, Command};
use tracing::error;

use crate::store::Store;

/// Comes with every Mac. Other machines do not get this, because a server there is not
/// expected to sleep.
pub const PROGRAM: &str = "/usr/bin/caffeinate";

/// Runs `program` for exactly as long as an agent works. Agents that wait for the user
/// do not count. It never keeps the screen on, and closing the lid still works.
pub async fn keep_awake(store: Arc<Store>, program: &Path) {
    let mut changes = store.watch();
    let mut running: Option<Child> = None;
    loop {
        changes.mark_unchanged();
        if let Err(error) = keep_once(&store, program, &mut running).await {
            error!("could not keep the machine awake: {error:#}");
        }
        if changes.changed().await.is_err() {
            return;
        }
    }
}

async fn keep_once(store: &Store, program: &Path, running: &mut Option<Child>) -> Result<()> {
    let works = store.read(|tx| tx.is_any_agent_working())?;
    if let Some(child) = running
        && child.try_wait()?.is_some()
    {
        *running = None;
    }
    if works && running.is_none() {
        // Also ends by itself when this server is gone.
        let own = std::process::id().to_string();
        let child = Command::new(program)
            .args(["-i", "-w", &own])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()?;
        *running = Some(child);
    } else if !works && let Some(mut child) = running.take() {
        child.kill().await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;
    use std::time::Duration;

    use skipper_protocol::{AgentId, ChatStatus};

    use super::*;

    async fn wait_for(is_so: impl Fn() -> bool) {
        for _ in 0..500 {
            if is_so() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("it did not happen");
    }

    #[tokio::test]
    async fn only_runs_while_an_agent_works() {
        let folder = tempfile::tempdir().unwrap();
        let program: PathBuf = folder.path().join("stand-in");
        let log = folder.path().join("log");
        // Says that it began, and holds on to a file that shows whether it still runs.
        let script = format!(
            "#!/bin/sh\necho \"$$ $*\" >> {}\nexec sleep 100\n",
            log.display()
        );
        std::fs::write(&program, script).unwrap();
        std::fs::set_permissions(&program, PermissionsExt::from_mode(0o700)).unwrap();
        let store = Arc::new(Store::open(&folder.path().join("skipper.db")).unwrap());
        let mut chat = store
            .write(|tx| tx.new_chat("Work", &AgentId("fake".into()), "/"))
            .unwrap();
        let mut set = |status| {
            chat.status = status;
            store.write(|tx| tx.put_chat(&chat)).unwrap();
        };
        let begun = || {
            let log = std::fs::read_to_string(&log).unwrap_or_default();
            log.lines().map(str::to_owned).collect::<Vec<_>>()
        };
        let runs = |line: &str| {
            let id: i32 = line.split(' ').next().unwrap().parse().unwrap();
            nix::sys::signal::kill(nix::unistd::Pid::from_raw(id), None).is_ok()
        };

        set(ChatStatus::Idle);
        let watched = store.clone();
        let task = tokio::spawn(async move { keep_awake(watched, &program).await });
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(begun().is_empty());

        set(ChatStatus::Working);
        wait_for(|| begun().len() == 1).await;
        let first = begun().remove(0);
        assert!(first.ends_with(&format!("-i -w {}", std::process::id())));
        set(ChatStatus::Working);
        set(ChatStatus::NeedsYou);
        wait_for(|| !runs(&first)).await;

        set(ChatStatus::Working);
        wait_for(|| begun().len() == 2).await;
        let second = begun().remove(1);
        assert!(runs(&second));
        task.abort();
        wait_for(|| !runs(&second)).await;
    }
}
