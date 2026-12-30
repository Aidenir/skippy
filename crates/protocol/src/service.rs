use serde::{Deserialize, Serialize};
use typeshare::typeshare;

use crate::Timestamp;

/// Something outside Skipper that the server connects to. No key is ever
/// sent to a client.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Service {
    pub id: ServiceId,
    pub state: ServiceState,
    /// Whose account it is.
    pub account: Option<String>,
}

#[typeshare]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ServiceId {
    Linear,
    GitHub,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "camelCase")]
pub enum ServiceState {
    /// It has not been checked since the server was installed.
    Unknown,
    Connected,
    /// The program that is needed is missing, such as `gh`.
    NotInstalled,
    SignedOut,
    /// The key or sign-in no longer works.
    SignInRejected,
    LimitReached(LimitReached),
    /// It does not answer. The server keeps trying.
    Unreachable,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LimitReached {
    pub until: Option<Timestamp>,
}
