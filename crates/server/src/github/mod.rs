//! Follows the pull requests of tasks on GitHub, and merges one when the user says so.
//!
//! `connect` takes what to follow from the database and saves what is found. The other
//! parts know nothing about projects or tasks.

mod connect;
mod follow;
mod gh;
mod merge;
mod read;

pub use connect::{Settings, choose_account, connect};
pub use follow::{Address, Followed, Follower, Found, Round, Seen};
pub use gh::{Gh, Login, Problem};
pub use merge::{Merge, merge};
