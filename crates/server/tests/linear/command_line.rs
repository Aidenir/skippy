use std::io::Write;
use std::process::{Command, Stdio};

use crate::stand_in::{KEY, StandIn};

#[tokio::test(flavor = "multi_thread")]
async fn a_key_is_checked_before_it_is_saved_and_never_shown() {
    let stand_in = StandIn::start().await;
    let folder = tempfile::tempdir().unwrap();
    let run = |arguments: &[&str], input: &str| {
        let mut process = Command::new(env!("CARGO_BIN_EXE_skipper-server"))
            .arg("--data-dir")
            .arg(folder.path().join("data"))
            .arg("linear")
            .args(arguments)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdin = process.stdin.take().unwrap();
        // It may not read it.
        let _ = writeln!(stdin, "{input}");
        drop(stdin);
        let output = process.wait_with_output().unwrap();
        let mut text = String::from_utf8(output.stdout).unwrap();
        text += std::str::from_utf8(&output.stderr).unwrap();
        assert!(!text.contains(KEY) && !text.contains("wrong-key"), "{text}");
        (output.status.success(), text)
    };
    let connect = ["connect", "--url", &stand_in.url];

    let (worked, text) = run(&connect, "wrong-key");
    assert!(!worked && text.contains("did not accept the key"), "{text}");
    assert_eq!(run(&["status"], "").1, "Not connected\n");

    let (worked, text) = run(&connect, KEY);
    assert!(
        worked && text.contains("Connected to Acme as Kim"),
        "{text}"
    );
    assert_eq!(run(&["status"], "").1, "Connected to Acme as Kim\n");
    assert!(run(&["disconnect"], "").0);
    assert_eq!(run(&["status"], "").1, "Not connected\n");
}
