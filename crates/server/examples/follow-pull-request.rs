//! Shows what Skipper makes of a real pull request, each time it changes:
//!
//! ```sh
//! cargo run -p skipper-server --example follow-pull-request -- OWNER/NAME NUMBER
//! ```

use std::time::Duration;

use anyhow::{Context, Result};
use skipper_protocol::GitHubRepository;
use skipper_server::github::{Address, Followed, Follower, Gh};
use skipper_server::store::now;

#[tokio::main]
async fn main() -> Result<()> {
    let mut arguments = std::env::args().skip(1);
    let usage = "give a repository, such as owner/name, and a number";
    let repository = arguments.next().context(usage)?;
    let number = arguments.next().context(usage)?.parse()?;
    let followed = [Followed::PullRequest(Address {
        repository: GitHubRepository {
            host: "github.com".into(),
            name: repository,
        },
        number,
    })];
    let mut follower = Follower::new(Gh::default());
    let mut minutes = tokio::time::interval(Duration::from_secs(60));
    let mut last = None;
    loop {
        minutes.tick().await;
        let round = follower.round(&followed, now()).await;
        if last.as_ref() != Some(&round) {
            println!("{} {round:#?}", now());
            last = Some(round);
        }
    }
}
