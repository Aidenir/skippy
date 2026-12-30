//! Uses a server on another machine over the network.
//!
//! Only for `scripts/test-home-server.sh`, which sets that machine up.

mod common;

use common::{App, TestServer};

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs another machine"]
async fn a_paired_device_comes_back_after_the_machine_restarts() {
    let pair = std::env::var("SKIPPER_PAIR_COMMAND").unwrap();
    let restart = std::env::var("SKIPPER_RESTART_COMMAND").unwrap();
    let server = TestServer::elsewhere(pair);
    let link = server.link().await;
    assert!(!link.address.starts_with("127."), "{}", link.address);
    let device = server.pair().await;
    let app = server.connect(&device, App::default()).await.leave();

    let status = std::process::Command::new("sh")
        .args(["-c", &restart])
        .status()
        .unwrap();
    assert!(status.success(), "the restart failed");

    // Nobody signs in there. The server has to start by itself.
    let client = server.connect(&device, app).await;
    assert_eq!(client.app.snapshots, 1);
}
