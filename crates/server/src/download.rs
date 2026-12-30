//! Gets a newer server from Skipper's releases on GitHub.
//!
//! A release has a list of its programs, signed with Skipper's own key. Nothing that
//! was downloaded runs, or is even marked as a program, before it matches that list.

use std::collections::BTreeMap;
use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use aws_lc_rs::signature::{ED25519, UnparsedPublicKey};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio_rustls::rustls;
use ureq::Agent;
use ureq::tls::TlsConfig;

use crate::identity::hex;

/// GitHub sends this on to the newest release that is not a trial release.
pub const RELEASES: &str = "https://github.com/Aidenir/skippy/releases/latest/download";
/// The same key that the Mac app's updates are signed with.
const PUBLIC_KEY: &str = include_str!("../../../release/public-key.txt");
/// The name this build has in the list.
const TARGET: &str = env!("SKIPPER_TARGET");

const MAX_LIST_BYTES: u64 = 64 * 1024;
const MAX_PROGRAM_BYTES: u64 = 256 * 1024 * 1024;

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
    pub fn download_newer(&self, own: &Version, folder: &Path) -> Result<Option<PathBuf>> {
        let agent = agent()?;
        let list = self.get(&agent, "server.json", MAX_LIST_BYTES)?;
        let signature = self.get(&agent, "server.json.sig", MAX_LIST_BYTES)?;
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
        let bytes = self.get(&agent, &program.file, MAX_PROGRAM_BYTES)?;
        if hex(&Sha256::digest(&bytes)) != program.sha256 {
            bail!("the download is not what Skipper released, so it was not used");
        }
        let path = folder.join("skipper-server");
        std::fs::write(&path, bytes)?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700))?;
        Ok(Some(path))
    }

    fn get(&self, agent: &Agent, file: &str, limit: u64) -> Result<Vec<u8>> {
        let address = format!("{}/{file}", self.address);
        let mut bytes = Vec::new();
        agent
            .get(&address)
            .call()
            .with_context(|| format!("could not download {address}"))?
            .into_body()
            .into_with_config()
            .limit(limit)
            .reader()
            .read_to_end(&mut bytes)
            .with_context(|| format!("could not download {address}"))?;
        Ok(bytes)
    }
}

fn agent() -> Result<Agent> {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let tls = TlsConfig::builder()
        .unversioned_rustls_crypto_provider(provider)
        .build();
    Ok(Agent::config_builder()
        .tls_config(tls)
        .timeout_connect(Some(Duration::from_secs(30)))
        .timeout_global(Some(Duration::from_secs(15 * 60)))
        .build()
        .into())
}
