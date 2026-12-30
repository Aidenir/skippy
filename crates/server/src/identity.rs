use std::fs::{File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result};
use sha2::{Digest, Sha256};
use tokio_rustls::rustls;
use tokio_rustls::rustls::pki_types::pem::PemObject;
use tokio_rustls::rustls::pki_types::{CertificateDer, PrivateKeyDer};

use crate::paths::DataDir;

/// The certificate that devices recognise this server by.
pub struct Identity {
    certificate: CertificateDer<'static>,
    private_key: PrivateKeyDer<'static>,
}

impl Identity {
    pub fn load(dir: &DataDir) -> Result<Self> {
        let certificate = CertificateDer::from_pem_file(dir.certificate())
            .context("could not read the server's certificate")?;
        let private_key = PrivateKeyDer::from_pem_file(dir.private_key())
            .context("could not read the server's private key")?;
        Ok(Self {
            certificate,
            private_key,
        })
    }

    pub fn load_or_create(dir: &DataDir) -> Result<Self> {
        // The certificate is written last, so its presence means both are complete.
        if !dir.certificate().exists() {
            let made = rcgen::generate_simple_self_signed(vec!["skipper".to_owned()])?;
            write_private(&dir.private_key(), &made.signing_key.serialize_pem())?;
            write_private(&dir.certificate(), &made.cert.pem())?;
        }
        Self::load(dir)
    }

    pub fn fingerprint(&self) -> String {
        fingerprint(&self.certificate)
    }

    pub fn tls_config(&self) -> Result<Arc<rustls::ServerConfig>> {
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let config = rustls::ServerConfig::builder_with_provider(provider)
            .with_protocol_versions(&[&rustls::version::TLS13])?
            .with_no_client_auth()
            .with_single_cert(vec![self.certificate.clone()], self.private_key.clone_key())?;
        Ok(Arc::new(config))
    }
}

pub fn fingerprint(certificate: &CertificateDer<'_>) -> String {
    hex(&Sha256::digest(certificate))
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Writes a file only the user can read, and never leaves half of one behind.
pub fn write_private(path: &Path, text: &str) -> Result<()> {
    let temporary = path.with_extension("tmp");
    let _ = std::fs::remove_file(&temporary);
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temporary)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    std::fs::rename(&temporary, path)?;
    if let Some(parent) = path.parent() {
        File::open(parent)?.sync_all()?;
    }
    Ok(())
}
