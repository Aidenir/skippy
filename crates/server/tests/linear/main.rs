//! Runs the connection to Linear against a stand-in.

mod command_line;
mod projects;
mod real;
mod sync;
mod tickets;

#[path = "../common/mod.rs"]
mod common;
#[path = "stand_in.rs"]
mod stand_in;
