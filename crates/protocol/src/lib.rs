//! The messages Skipper's server and clients exchange.
//!
//! This crate is the only definition of the connection format. The Swift types
//! are generated from it with `scripts/generate-swift.sh`. How the messages fit
//! together is described in `docs/protocol.md`.

mod agent;
mod attachment;
mod changes;
mod chat;
mod command;
mod decision;
mod file;
mod handshake;
mod ids;
mod item;
mod message;
mod pairing;
mod plan_limits;
mod project;
mod pull_request;
mod request;
mod search;
mod service;
mod settings;
mod standing_answer;
mod task;
mod terminal;
mod terminal_frame;
mod ticket;
mod web_page;
mod worktree;

pub use agent::*;
pub use attachment::*;
pub use changes::*;
pub use chat::*;
pub use command::*;
pub use decision::*;
pub use file::*;
pub use handshake::*;
pub use ids::*;
pub use item::*;
pub use message::*;
pub use pairing::*;
pub use plan_limits::*;
pub use project::*;
pub use pull_request::*;
pub use request::*;
pub use search::*;
pub use service::*;
pub use settings::*;
pub use standing_answer::*;
pub use task::*;
pub use terminal::*;
pub use terminal_frame::*;
pub use ticket::*;
pub use web_page::*;
pub use worktree::*;

/// The newest protocol version this build speaks.
pub const PROTOCOL_VERSION: u32 = 3;

/// The oldest protocol version this build still speaks.
pub const OLDEST_PROTOCOL_VERSION: u32 = 3;
