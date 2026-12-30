//! Skipper's server. `docs/server.md` explains how the parts fit together.

pub mod access;
pub mod agent_events;
pub mod chats;
pub mod claude_driver;
mod claude_output;
mod claude_tools;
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
pub mod plan_limits;
pub mod projects;
pub mod pull_requests;
pub mod runner;
pub mod services;
pub mod store;
pub mod tasks;
pub mod terminals;
pub mod tickets;
pub mod worktrees;
