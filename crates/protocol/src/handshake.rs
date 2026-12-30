use serde::{Deserialize, Serialize};
use typeshare::typeshare;

use crate::{Agent, DeviceId, LogId};

/// The first message on every connection. It is all that an unpaired device
/// learns about the server.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Hello {
    pub oldest_protocol: u32,
    pub newest_protocol: u32,
    /// Random, and new for each connection. The device signs it to sign in.
    pub challenge: String,
}

/// Registers a new device with a pairing code.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Pair {
    /// The secret from the pairing link.
    pub code: String,
    /// Shown in the device list.
    pub device_name: String,
    /// P-256 public key, uncompressed (65 bytes), in standard base64.
    pub public_key: String,
}

/// The device is registered. It still has to sign in.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Paired {
    pub device_id: DeviceId,
}

/// Proves which device this is.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SignIn {
    pub device_id: DeviceId,
    /// The version the client picked from the range in `Hello`.
    pub protocol: u32,
    /// ECDSA with SHA-256 over the sign-in text, DER encoded, in standard base64.
    pub signature: String,
}

/// The device is signed in.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Welcome {
    pub server_name: String,
    pub server_version: String,
    pub log_id: LogId,
    pub agents: Vec<Agent>,
}

/// The server closes the connection after this.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Refused {
    pub reason: RefusedReason,
}

#[typeshare]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RefusedReason {
    /// The code is wrong, used or expired.
    PairingFailed,
    /// The device is unknown, was removed, or its signature is wrong.
    SignInFailed,
    /// The device was removed while it was connected.
    DeviceRemoved,
    UnsupportedProtocol,
    /// The message could not be read, or is not allowed at this point.
    BadMessage,
}
