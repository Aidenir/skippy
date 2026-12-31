//! Follows the pull requests of tasks on GitHub, and merges one when the user says so
//! or has allowed it for good.
//!
//! `connect` takes what to follow from the database and saves what is found. The other
//! parts know nothing about projects or tasks.

mod automatic;
mod connect;
mod files;
mod follow;
mod gh;
mod main_branch;
mod merge;
mod read;

pub(crate) use connect::with_account;
pub use connect::{Settings, choose_account, connect};
pub(crate) use files::changes_in;
pub use follow::{Address, Followed, Follower, Found, Round, Seen};
pub use gh::{Gh, Login, Problem};
pub use main_branch::main_branch_rule;
pub use merge::{Merge, merge, merge_if};
