use std::fmt;
use std::str::FromStr;

use crate::DeviceId;

/// What the server shows when a device should be paired. It carries everything
/// the device needs, including which certificate to expect.
///
/// Written as `skipper://pair?address=HOST:PORT&fingerprint=HEX&code=CODE`.
#[derive(Clone, PartialEq, Eq)]
pub struct PairingLink {
    /// Host and port, such as `127.0.0.1:7420` or `[::1]:7420`.
    pub address: String,
    /// SHA-256 of the server's certificate in DER form, as lowercase hex.
    pub fingerprint: String,
    /// Works once, for five minutes.
    pub code: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvalidPairingLink;

const PREFIX: &str = "skipper://pair?";

impl fmt::Display for PairingLink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{PREFIX}address={}&fingerprint={}&code={}",
            self.address, self.fingerprint, self.code
        )
    }
}

/// Leaves out the code, so that it cannot end up in a log.
impl fmt::Debug for PairingLink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PairingLink")
            .field("address", &self.address)
            .field("fingerprint", &self.fingerprint)
            .finish_non_exhaustive()
    }
}

impl fmt::Display for InvalidPairingLink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("not a valid Skipper pairing link")
    }
}

impl std::error::Error for InvalidPairingLink {}

impl FromStr for PairingLink {
    type Err = InvalidPairingLink;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let query = text.trim().strip_prefix(PREFIX).ok_or(InvalidPairingLink)?;
        let mut address = None;
        let mut fingerprint = None;
        let mut code = None;
        for pair in query.split('&') {
            let (key, value) = pair.split_once('=').ok_or(InvalidPairingLink)?;
            let slot = match key {
                "address" => &mut address,
                "fingerprint" => &mut fingerprint,
                "code" => &mut code,
                _ => continue,
            };
            if value.is_empty() || slot.replace(value.to_owned()).is_some() {
                return Err(InvalidPairingLink);
            }
        }
        let fingerprint = fingerprint.ok_or(InvalidPairingLink)?;
        let is_hex = |b: u8| b.is_ascii_digit() || (b'a'..=b'f').contains(&b);
        if fingerprint.len() != 64 || !fingerprint.bytes().all(is_hex) {
            return Err(InvalidPairingLink);
        }
        Ok(Self {
            address: address.ok_or(InvalidPairingLink)?,
            fingerprint,
            code: code.ok_or(InvalidPairingLink)?,
        })
    }
}

/// The text a device signs to sign in.
///
/// It contains the fingerprint of the certificate the device actually sees, so
/// a signature given to one server is worthless at another.
pub fn sign_in_text(
    challenge: &str,
    fingerprint: &str,
    device_id: &DeviceId,
    protocol: u32,
) -> String {
    format!(
        "skipper-sign-in\n{challenge}\n{fingerprint}\n{}\n{protocol}",
        device_id.0
    )
}
