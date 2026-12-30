//! Gets a newer server from Skipper's releases on GitHub.
//!
//! A release has a list of its programs, signed with Skipper's own key. Nothing that
//! was downloaded runs, or is even marked as a program, before it matches that list.

use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use aws_lc_rs::signature::{ED25519, UnparsedPublicKey};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use reqwest::Client;
use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::identity::hex;

/// GitHub sends this on to the newest release that is not a trial release.
pub const RELEASES: &str = "https://github.com/Aidenir/skippy/releases/latest/download";
/// The same key that the Mac app's updates are signed with.
const PUBLIC_KEY: &str = include_str!("../../../release/public-key.txt");
/// The name this build has in the list.
const TARGET: &str = env!("SKIPPER_TARGET");

const MAX_LIST_BYTES: usize = 64 * 1024;
const MAX_PROGRAM_BYTES: usize = 256 * 1024 * 1024;

/// `server.json` in a release. `server.json.sig` has its signature.
#[derive(Debug, Serialize, Deserialize)]
pub struct ReleaseList {
    pub version: Version,
    /// By target, such as `aarch64-unknown-linux-gnu`.
    pub programs: BTreeMap<String, ReleasedProgram>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ReleasedProgram {
    pub file: String,
    pub sha256: String,
}

pub struct Releases {
    pub address: String,
    pub public_key: Vec<u8>,
}

/// The key this build trusts.
pub fn public_key() -> Result<Vec<u8>> {
    Ok(STANDARD.decode(PUBLIC_KEY.trim())?)
}

impl Releases {
    /// Returns a checked program, or nothing when there is no newer one.
    pub async fn download_newer(&self, own: &Version, folder: &Path) -> Result<Option<PathBuf>> {
        let client = Client::builder()
            .connect_timeout(Duration::from_secs(30))
            .timeout(Duration::from_secs(15 * 60))
            .build()?;
        let list = self.get(&client, "server.json", MAX_LIST_BYTES).await?;
        let signature = self.get(&client, "server.json.sig", MAX_LIST_BYTES).await?;
        let signature = STANDARD
            .decode(signature.trim_ascii())
            .context("the signature of the release cannot be read")?;
        if UnparsedPublicKey::new(&ED25519, &self.public_key)
            .verify(&list, &signature)
            .is_err()
        {
            bail!("the release was not signed by Skipper, so it was not used");
        }
        let list: ReleaseList = serde_json::from_slice(&list)?;
        if list.version.cmp_precedence(own).is_le() {
            return Ok(None);
        }
        let program = list
            .programs
            .get(TARGET)
            .with_context(|| format!("the release has no server for {TARGET}"))?;
        let bytes = self.get(&client, &program.file, MAX_PROGRAM_BYTES).await?;
        if hex(&Sha256::digest(&bytes)) != program.sha256 {
            bail!("the download is not what Skipper released, so it was not used");
        }
        let path = folder.join("skipper-server");
        std::fs::write(&path, bytes)?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700))?;
        Ok(Some(path))
    }

    async fn get(&self, client: &Client, file: &str, limit: usize) -> Result<Vec<u8>> {
        let address = format!("{}/{file}", self.address);
        let failed = || format!("could not download {address}");
        let answer = client.get(&address).send().await.with_context(failed)?;
        let mut answer = answer.error_for_status().with_context(failed)?;
        let mut bytes = Vec::new();
        while let Some(part) = answer.chunk().await.with_context(failed)? {
            bytes.extend_from_slice(&part);
            if bytes.len() > limit {
                bail!("{address} is far larger than it should be");
            }
        }
        Ok(bytes)
    }
}
