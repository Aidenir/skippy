//! Skipper's server. `docs/server.md` explains how the parts fit together.

pub mod access;
pub mod agent_events;
pub mod chats;
pub mod claude_driver;
mod claude_output;
mod claude_tools;
pub mod codex_driver;
mod codex_output;
mod codex_tools;
pub mod connection;
pub mod driver;
pub mod fake_driver;
pub mod github;
pub mod holder;
pub mod identity;
pub mod linear;
pub mod link;
pub mod listener;
pub mod paths;
mod programs;
pub mod runner;
pub mod store;
