//! The server's side of a holder.

use std::io::{ErrorKind, SeekFrom};
use std::path::PathBuf;
use std::process::Stdio;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncSeekExt, AsyncWriteExt, BufReader, Lines};
use tokio::net::UnixStream;
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::process::{Child, Command};

use crate::driver::Launch;
use crate::holder::{Exit, FromHolder, HolderFiles, ToHolder};
use crate::identity::write_private;
use crate::paths::{create_private_dir, lock_file};

const START_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_BATCH: u64 = 1024 * 1024;

/// Starts holders with this same program.
#[derive(Debug, Clone)]
pub struct Holders {
    pub program: PathBuf,
}

impl Holders {
    pub fn start(&self, files: &HolderFiles, launch: &Launch) -> Result<Child> {
        create_private_dir(&files.0)?;
        write_private(&files.launch(), &serde_json::to_string(launch)?)?;
        Command::new(&self.program)
            .arg("hold")
            .arg(&files.0)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .context("could not start the holder")
    }
}

/// A connection to a running holder.
pub struct Link {
    lines: Lines<BufReader<OwnedReadHalf>>,
    writer: OwnedWriteHalf,
}

impl Link {
    /// Connects to a holder. Returns nothing when it is gone, or never came up.
    /// From then on it can no longer start either.
    pub async fn connect(files: &HolderFiles, mut started: Option<Child>) -> Result<Option<Self>> {
        let deadline = Instant::now() + START_TIMEOUT;
        loop {
            if let Ok(stream) = UnixStream::connect(files.socket()).await {
                let (reader, writer) = stream.into_split();
                let lines = BufReader::new(reader).lines();
                return Ok(Some(Self { lines, writer }));
            }
            let still_starting = match &mut started {
                Some(child) => child.try_wait()?.is_none() && Instant::now() < deadline,
                None => false,
            };
            if !still_starting
                && (!files.0.exists() || {
                    // Holding the lock while removing the file rules out a late start.
                    let lock = lock_file(&files.lock())?;
                    if lock.is_some() {
                        let _ = std::fs::remove_file(files.launch());
                    }
                    lock.is_some()
                })
            {
                return Ok(None);
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    pub async fn send(&mut self, message: &ToHolder) -> Result<()> {
        let line = serde_json::to_string(message)? + "\n";
        Ok(self.writer.write_all(line.as_bytes()).await?)
    }

    /// Returns nothing when the holder is gone. Can be cancelled without losing a line.
    pub async fn next(&mut self) -> Option<FromHolder> {
        let line = self.lines.next_line().await.ok()??;
        serde_json::from_str(&line).ok()
    }
}

/// Reads whole lines of output from `offset`. Returns them with the new offset.
///
/// At the end, `finished` also returns a last line that has no line break.
pub async fn read_lines(
    files: &HolderFiles,
    offset: u64,
    finished: bool,
) -> Result<(Vec<String>, u64)> {
    let mut file = match tokio::fs::File::open(files.output()).await {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok((Vec::new(), offset)),
        Err(error) => return Err(error.into()),
    };
    file.seek(SeekFrom::Start(offset)).await?;
    let mut bytes = Vec::new();
    let mut limit = MAX_BATCH;
    let end = loop {
        let count = (&mut file).take(limit).read_to_end(&mut bytes).await? as u64;
        if let Some(end) = bytes.iter().rposition(|byte| *byte == b'\n') {
            break end + 1;
        }
        // A single line can be longer than one batch.
        if count < limit {
            break if finished { bytes.len() } else { 0 };
        }
        limit *= 2;
    };
    bytes.truncate(end);
    let lines = bytes
        .split(|byte| *byte == b'\n')
        .filter(|line| !line.is_empty())
        .map(|line| String::from_utf8_lossy(line).into_owned())
        .collect();
    Ok((lines, offset + end as u64))
}

/// Why the agent ended, for the user.
pub fn ending(files: &HolderFiles) -> String {
    let status = std::fs::read(files.exit())
        .ok()
        .and_then(|json| serde_json::from_slice::<Exit>(&json).ok())
        .map(|exit| exit.status)
        .unwrap_or_default();
    let errors = std::fs::read(files.errors()).unwrap_or_default();
    let errors = String::from_utf8_lossy(&errors[errors.len().saturating_sub(2000)..]).into_owned();
    format!("{status}\n{}", errors.trim()).trim().to_owned()
}
