//! The holder by itself, with small shell scripts as agents.

use std::path::{Path, PathBuf};
use std::time::Duration;

use skipper_server::driver::Launch;
use skipper_server::holder::{FromHolder, HolderFiles, ToHolder};
use skipper_server::link::{Holders, Link};

async fn start(folder: &Path, script: &str) -> (HolderFiles, Link) {
    let files = HolderFiles(folder.join("agent"));
    let holders = Holders {
        program: PathBuf::from(env!("CARGO_BIN_EXE_skipper-server")),
    };
    let launch = Launch {
        program: "/bin/sh".into(),
        arguments: vec!["-c".into(), script.into()],
        environment: Default::default(),
        without: Vec::new(),
        folder: "/".into(),
    };
    let started = holders.start(&files, &launch).unwrap();
    let link = Link::connect(&files, Some(started)).await.unwrap().unwrap();
    (files, link)
}

fn folder() -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix("skipper-")
        .tempdir_in("/tmp")
        .unwrap()
}

async fn output_with(files: &HolderFiles, text: &str) -> String {
    let wait = async {
        loop {
            let output = std::fs::read_to_string(files.output()).unwrap_or_default();
            if output.contains(text) {
                return output;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(10), wait)
        .await
        .unwrap_or_else(|_| panic!("the agent never said {text:?}"))
}

/// Output can arrive between the server's last look and the holder noticing it.
#[tokio::test]
async fn a_new_connection_is_told_to_look_at_the_output() {
    let folder = folder();
    let (files, first) = start(folder.path(), "echo hello; cat > /dev/null").await;
    output_with(&files, "hello").await;
    drop(first);

    let mut link = Link::connect(&files, None).await.unwrap().unwrap();
    let news = tokio::time::timeout(Duration::from_secs(5), link.next()).await;
    assert!(matches!(news, Ok(Some(FromHolder::OutputGrew))));
    link.send(&ToHolder::Stop { at_once: false }).await.unwrap();
    while link.next().await.is_some() {}
}

/// The message is larger than a pipe holds, and the agent does not read it until
/// after the server is gone and the holder has noticed that.
#[tokio::test]
async fn a_long_message_arrives_whole_when_the_server_leaves() {
    let folder = folder();
    let script = "sleep 0.5; echo a; sleep 0.2; echo b; sleep 0.2; echo c; sleep 0.2
                  head -n 1 | wc -c";
    let (files, mut link) = start(folder.path(), script).await;
    let message = || ToHolder::Input {
        seq: 1,
        data: "x".repeat(999_999) + "\n",
    };
    link.send(&message()).await.unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    drop(link);

    output_with(&files, "c\n").await;
    let mut link = Link::connect(&files, None).await.unwrap().unwrap();
    link.send(&message()).await.unwrap();
    output_with(&files, "1000000").await;
    // It is only confirmed once all of it was written.
    while let Some(news) = link.next().await {
        if matches!(news, FromHolder::InputWritten { seq: 1 }) {
            return;
        }
    }
    panic!("the message was never confirmed");
}

#[tokio::test]
async fn nothing_the_agent_started_outlives_it() {
    let folder = folder();
    // The command ignores the polite signal, like the shell that starts it.
    let script = "trap '' TERM; sleep 60 & echo $!; exit 0";
    let (files, mut link) = start(folder.path(), script).await;
    let pid = output_with(&files, "\n").await;
    while link.next().await.is_some() {}
    assert!(Link::connect(&files, None).await.unwrap().is_none());

    let state = std::process::Command::new("ps")
        .args(["-o", "stat=", "-p", pid.trim()])
        .output()
        .unwrap();
    let state = String::from_utf8(state.stdout).unwrap();
    // A process that ended can be listed as Z until the system has cleaned it up.
    assert!(state.trim().is_empty() || state.starts_with('Z'), "{state}");
}
