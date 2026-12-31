//! Setup commands of worktrees, and the ports of what a holder started.

use std::path::{Path, PathBuf};
use std::time::Duration;

use skipper_protocol::SetupFailure;
use skipper_server::holder::HolderFiles;
use skipper_server::link::Holders;
use skipper_server::ports::ports_of;
use skipper_server::setup::{Setup, set_up};
use tempfile::TempDir;

struct Setting {
    folder: TempDir,
    holders: Holders,
    files: HolderFiles,
}

fn setting() -> Setting {
    // Short enough for a socket, also on a Mac.
    let folder = tempfile::Builder::new()
        .prefix("skipper-")
        .tempdir_in("/tmp")
        .unwrap();
    std::fs::create_dir(folder.path().join("worktree")).unwrap();
    Setting {
        files: HolderFiles(folder.path().join("setup")),
        holders: Holders {
            program: PathBuf::from(env!("CARGO_BIN_EXE_skipper-server")),
        },
        folder,
    }
}

impl Setting {
    fn worktree(&self) -> PathBuf {
        self.folder.path().join("worktree")
    }

    async fn run(&self, command: &str) -> Result<(), SetupFailure> {
        self.run_until(command, std::future::pending()).await
    }

    async fn run_until(
        &self,
        command: &str,
        unwanted: impl Future<Output = ()>,
    ) -> Result<(), SetupFailure> {
        let setup = Setup {
            command,
            folder: &self.worktree(),
            repository: self.folder.path(),
        };
        let run = set_up(&self.holders, &self.files, &setup, unwanted);
        let result = tokio::time::timeout(Duration::from_secs(30), run).await;
        result.expect("it took too long").unwrap()
    }
}

async fn until(is_so: impl Fn() -> bool) {
    for _ in 0..1000 {
        if is_so() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("it did not happen");
}

#[tokio::test]
async fn a_command_runs_in_the_worktree() {
    let set = setting();
    // Quotes and several lines arrive as they were typed, and there is nobody to ask.
    let command = "echo \"it's $CI\" > made\nls \"$SKIPPER_REPOSITORY\" | grep work >> made\nread answer || echo nobody >> made";
    assert_eq!(set.run(command).await, Ok(()));
    let made = std::fs::read_to_string(set.worktree().join("made")).unwrap();
    assert_eq!(made, "it's true\nworktree\nnobody\n");

    // The server can stop before it saved the result. Then the result is still there.
    std::fs::remove_file(set.worktree().join("made")).unwrap();
    assert_eq!(set.run(command).await, Ok(()));
    assert!(!set.worktree().join("made").exists());
}

#[tokio::test]
async fn a_failure_says_what_was_printed() {
    let set = setting();
    let failure = set.run("echo one; echo two >&2; exit 3").await.unwrap_err();
    assert_eq!(failure.message, "exit status: 3");
    assert_eq!(failure.output, "one\ntwo");
}

#[tokio::test]
async fn a_command_that_is_not_needed_any_more_is_stopped() {
    // Many at the same time, because going on with the next step was a matter of luck.
    let mut stopping = tokio::task::JoinSet::new();
    for _ in 0..40 {
        stopping.spawn(async {
            let set = setting();
            let started = set.worktree().join("started");
            let command = "touch started; sleep 60; echo > ended";
            let failure = set
                .run_until(command, until(|| started.exists()))
                .await
                .unwrap_err();
            assert_eq!(failure.message, "it was not needed any more");
            assert!(!set.worktree().join("ended").exists());
        });
    }
    while let Some(stopped) = stopping.join_next().await {
        stopped.unwrap();
    }
}

#[tokio::test]
async fn a_restarted_server_waits_instead_of_running_it_again() {
    let set = setting();
    let command = "echo run >> runs; while [ ! -e go ]; do sleep 0.05; done; exit 4";
    let runs = set.worktree().join("runs");
    tokio::select! {
        _ = set.run(command) => panic!("it ended too early"),
        // From here on it is as if the server was killed.
        () = until(|| runs.exists()) => {}
    }
    let (failure, ()) = tokio::join!(set.run(command), async {
        tokio::time::sleep(Duration::from_millis(200)).await;
        std::fs::write(set.worktree().join("go"), "").unwrap();
    });
    assert_eq!(failure.unwrap_err().message, "exit status: 4");
    assert_eq!(std::fs::read_to_string(&runs).unwrap(), "run\n");
}

#[tokio::test]
async fn finds_what_a_holder_started() {
    let set = setting();
    // Skipper's own server is a program that listens and is always here.
    let command = format!(
        "{} --data-dir ../data run --listen 127.0.0.1:0 & wait",
        env!("CARGO_BIN_EXE_skipper-server")
    );
    let found = || {
        let ports = ports_of(&[Path::new("/nowhere"), &set.files.0]);
        assert!(!ports.contains_key(&0));
        ports.get(&1).is_some_and(|ports| {
            let ports: Vec<_> = ports.iter().collect();
            matches!(ports[..], [port] if port.only_local)
        })
    };
    tokio::select! {
        result = set.run(&command) => panic!("{result:?}"),
        () = until(found) => {}
    }
    let link = skipper_server::link::Link::connect(&set.files, None).await;
    let mut link = link.unwrap().unwrap();
    link.send(&skipper_server::holder::ToHolder::Stop { at_once: false })
        .await
        .unwrap();
    while link.next().await.is_some() {}
}
