//! The messages Skipper's server and clients exchange.
//!
//! This crate is the only definition of the connection format. The Swift types
//! are generated from it with `scripts/generate-swift.sh`. How the messages fit
//! together is described in `docs/protocol.md`.

mod agent;
mod chat;
mod command;
mod handshake;
mod ids;
mod item;
mod message;
mod pairing;
mod plan_limits;
mod project;
mod pull_request;
mod request;
mod service;
mod task;
mod terminal;
mod terminal_frame;
mod ticket;
mod worktree;

pub use agent::*;
pub use chat::*;
pub use command::*;
pub use handshake::*;
pub use ids::*;
pub use item::*;
pub use message::*;
pub use pairing::*;
pub use plan_limits::*;
pub use project::*;
pub use pull_request::*;
pub use request::*;
pub use service::*;
pub use task::*;
pub use terminal::*;
pub use terminal_frame::*;
pub use ticket::*;
pub use worktree::*;

/// The newest protocol version this build speaks.
pub const PROTOCOL_VERSION: u32 = 1;

/// The oldest protocol version this build still speaks.
pub const OLDEST_PROTOCOL_VERSION: u32 = 1;
