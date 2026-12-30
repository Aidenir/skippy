use anyhow::Result;
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use p256::ecdsa::signature::Verifier;
use p256::ecdsa::{Signature, VerifyingKey};
use rusqlite::{OptionalExtension, params};
use sha2::{Digest, Sha256};
use skipper_protocol::{Device, DeviceId, Pair, SignIn, sign_in_text};

use crate::identity::hex;
use crate::store::{Tx, new_id};

const CODE_LIFETIME_MS: u64 = 5 * 60 * 1000;
const MAX_NAME_CHARS: usize = 100;

/// 256 random bits, as text.
pub fn random_text() -> Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes)?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

fn code_hash(code: &str) -> String {
    hex(&Sha256::digest(code))
}

impl Tx<'_> {
    /// Only a hash is stored, so the database never holds a usable code.
    pub fn create_pairing_code(&self) -> Result<String> {
        let code = random_text()?;
        self.run(
            "DELETE FROM pairing_codes WHERE expires_at <= ?1",
            [self.now as i64],
        )?;
        self.run(
            "INSERT INTO pairing_codes (hash, expires_at) VALUES (?1, ?2)",
            params![code_hash(&code), (self.now + CODE_LIFETIME_MS) as i64],
        )?;
        Ok(code)
    }

    /// Registers the device and uses up the code. Returns nothing when refused.
    pub fn pair(&self, pair: &Pair) -> Result<Option<DeviceId>> {
        let Some(public_key) = parse_public_key(&pair.public_key) else {
            return Ok(None);
        };
        let used = self.run(
            "DELETE FROM pairing_codes WHERE hash = ?1 AND expires_at > ?2",
            params![code_hash(&pair.code), self.now as i64],
        )?;
        if used == 0 {
            return Ok(None);
        }
        let id = DeviceId(new_id());
        let name: String = pair
            .device_name
            .chars()
            .filter(|c| !c.is_control())
            .take(MAX_NAME_CHARS)
            .collect();
        self.run(
            "INSERT INTO devices (id, name, public_key, paired_at) VALUES (?1, ?2, ?3, ?4)",
            params![id.0, name.trim(), public_key, self.now as i64],
        )?;
        Ok(Some(id))
    }

    /// Whether the device is paired and signed this connection's challenge.
    pub fn sign_in(&self, sign_in: &SignIn, challenge: &str, fingerprint: &str) -> Result<bool> {
        let public_key: Option<Vec<u8>> = self
            .sql
            .query_row(
                "SELECT public_key FROM devices WHERE id = ?1",
                [&sign_in.device_id.0],
                |row| row.get(0),
            )
            .optional()?;
        let Some(public_key) = public_key else {
            return Ok(false);
        };
        let text = sign_in_text(challenge, fingerprint, &sign_in.device_id, sign_in.protocol);
        if !is_signed(&public_key, &text, &sign_in.signature) {
            return Ok(false);
        }
        self.touch_device(&sign_in.device_id)?;
        Ok(true)
    }

    pub fn touch_device(&self, id: &DeviceId) -> Result<()> {
        self.run(
            "UPDATE devices SET last_used_at = ?2 WHERE id = ?1",
            params![id.0, self.now as i64],
        )?;
        Ok(())
    }

    pub fn is_paired(&self, id: &DeviceId) -> Result<bool> {
        self.exists("SELECT 1 FROM devices WHERE id = ?1", [&id.0])
    }

    pub fn remove_device(&self, id: &DeviceId) -> Result<bool> {
        Ok(self.run("DELETE FROM devices WHERE id = ?1", [&id.0])? > 0)
    }

    pub fn devices(&self, asking: Option<&DeviceId>) -> Result<Vec<Device>> {
        let mut statement = self
            .sql
            .prepare_cached("SELECT id, name, paired_at, last_used_at FROM devices ORDER BY id")?;
        let rows = statement.query_map([], |row| {
            let id = DeviceId(row.get(0)?);
            Ok(Device {
                is_this_device: Some(&id) == asking,
                id,
                name: row.get(1)?,
                paired_at: row.get::<_, i64>(2)? as u64,
                last_used_at: row.get::<_, Option<i64>>(3)?.map(|at| at as u64),
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}

fn parse_public_key(text: &str) -> Option<Vec<u8>> {
    let bytes = STANDARD.decode(text).ok()?;
    if bytes.len() != 65 {
        return None;
    }
    VerifyingKey::from_sec1_bytes(&bytes).ok()?;
    Some(bytes)
}

fn is_signed(public_key: &[u8], text: &str, signature: &str) -> bool {
    let check = || {
        let key = VerifyingKey::from_sec1_bytes(public_key).ok()?;
        let signature = Signature::from_der(&STANDARD.decode(signature).ok()?).ok()?;
        key.verify(text.as_bytes(), &signature).ok()
    };
    check().is_some()
}
