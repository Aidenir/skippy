//! The server's side of a terminal's holder.

use anyhow::Result;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::process::Child;

use super::holder::{FromTerminal, ToTerminal};
use crate::holder::HolderFiles;
use crate::link::open_socket;

pub struct TerminalLink {
    lines: Lines<BufReader<OwnedReadHalf>>,
    writer: OwnedWriteHalf,
}

impl TerminalLink {
    /// Returns nothing when the holder is gone.
    pub async fn connect(files: &HolderFiles, started: Option<Child>) -> Result<Option<Self>> {
        let Some(stream) = open_socket(files, started).await? else {
            return Ok(None);
        };
        let (reader, writer) = stream.into_split();
        let lines = BufReader::new(reader).lines();
        Ok(Some(Self { lines, writer }))
    }

    pub async fn send(&mut self, message: &ToTerminal) -> Result<()> {
        let line = serde_json::to_string(message)? + "\n";
        Ok(self.writer.write_all(line.as_bytes()).await?)
    }

    /// Returns nothing when the holder is gone. Can be cancelled without losing a line.
    pub async fn next(&mut self) -> Option<FromTerminal> {
        loop {
            let line = self.lines.next_line().await.ok()??;
            // A newer holder can say things that this server does not know.
            if let Ok(message) = serde_json::from_str(&line) {
                return Some(message);
            }
        }
    }
}
