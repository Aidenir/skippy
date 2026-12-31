//! The terminals that one client looks at.

use std::collections::HashMap;

use anyhow::Result;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use skipper_protocol::{
    AttachTerminal, DetachReason, TerminalDetached, TerminalOutput, TerminalState,
};
use tokio::sync::mpsc;
use tracing::error;

use super::holder::{FromTerminal, LastScreen, ToTerminal};
use super::link::TerminalLink;
use crate::holder::HolderFiles;
use crate::runner::Server;

/// With this many pieces on their way, a terminal waits for the client.
const WAITING_PIECES: usize = 4;

pub enum TerminalNews {
    Output(TerminalOutput),
    Detached(TerminalDetached),
}

pub struct Attachments {
    channels: HashMap<u32, Attachment>,
    next_id: u64,
    sender: mpsc::Sender<(u64, u32, FromAttachment)>,
    receiver: mpsc::Receiver<(u64, u32, FromAttachment)>,
    /// Answers that need no attachment.
    refused: mpsc::UnboundedSender<TerminalDetached>,
    refusals: mpsc::UnboundedReceiver<TerminalDetached>,
}

struct Attachment {
    /// Tells this one from an earlier one on the same channel.
    id: u64,
    /// Dropping it ends the attachment, once all input was passed on.
    input: mpsc::UnboundedSender<Vec<u8>>,
}

enum FromAttachment {
    Output {
        position: u64,
        reset: bool,
        bytes: Vec<u8>,
    },
    Ended,
}

impl Attachments {
    #[expect(clippy::new_without_default)]
    pub fn new() -> Self {
        let (sender, receiver) = mpsc::channel(WAITING_PIECES);
        let (refused, refusals) = mpsc::unbounded_channel();
        Self {
            channels: HashMap::new(),
            next_id: 0,
            sender,
            receiver,
            refused,
            refusals,
        }
    }

    pub fn attach(&mut self, server: &Server, attach: AttachTerminal) -> Result<()> {
        let channel = attach.channel;
        if self.channels.contains_key(&channel) {
            self.say_detached(channel, DetachReason::Unsupported);
            return Ok(());
        }
        let terminal = server.store.read(|tx| tx.terminal(&attach.terminal_id))?;
        let Some(terminal) = terminal.filter(|one| one.state != TerminalState::Closed) else {
            self.say_detached(channel, DetachReason::NotFound);
            return Ok(());
        };
        let files = server.terminal_files(&terminal.id);
        self.next_id += 1;
        let id = self.next_id;
        let (input, inputs) = mpsc::unbounded_channel();
        let sender = self.sender.clone();
        tokio::spawn(async move {
            if let Err(error) = pass_on(&files, attach.after, inputs, &sender, (id, channel)).await
            {
                error!("terminal {}: {error:#}", terminal.id.0);
            }
            let _ = sender.send((id, channel, FromAttachment::Ended)).await;
        });
        self.channels.insert(channel, Attachment { id, input });
        Ok(())
    }

    /// Input for a terminal that has ended, or that nobody attached, is dropped.
    pub fn input(&self, channel: u32, bytes: Vec<u8>) {
        if let Some(attachment) = self.channels.get(&channel) {
            let _ = attachment.input.send(bytes);
        }
    }

    pub fn detach(&mut self, channel: u32) {
        // What is still on its way for this channel is dropped, because of its old id.
        self.channels.remove(&channel);
        self.say_detached(channel, DetachReason::Requested);
    }

    fn say_detached(&self, channel: u32, reason: DetachReason) {
        let _ = self.refused.send(TerminalDetached { channel, reason });
    }

    /// Waits for something to send. Can be cancelled without losing anything.
    pub async fn next(&mut self) -> TerminalNews {
        loop {
            let (id, channel, news) = tokio::select! {
                // First, so that a channel is free before it can be used again.
                biased;
                Some(detached) = self.refusals.recv() => return TerminalNews::Detached(detached),
                Some(news) = self.receiver.recv() => news,
                else => std::future::pending().await,
            };
            if self.channels.get(&channel).is_none_or(|one| one.id != id) {
                continue;
            }
            return match news {
                FromAttachment::Output {
                    position,
                    reset,
                    bytes,
                } => TerminalNews::Output(TerminalOutput {
                    channel,
                    position,
                    reset,
                    bytes,
                }),
                FromAttachment::Ended => {
                    self.channels.remove(&channel);
                    TerminalNews::Detached(TerminalDetached {
                        channel,
                        reason: DetachReason::Ended,
                    })
                }
            };
        }
    }
}

/// Passes output and input on until the shell has ended and all output is passed on.
async fn pass_on(
    files: &HolderFiles,
    after: Option<u64>,
    mut inputs: mpsc::UnboundedReceiver<Vec<u8>>,
    sender: &mpsc::Sender<(u64, u32, FromAttachment)>,
    (id, channel): (u64, u32),
) -> Result<()> {
    if let Some(mut link) = TerminalLink::connect(files, None).await? {
        link.send(&ToTerminal::Attach { after }).await?;
        loop {
            tokio::select! {
                news = link.next() => match news {
                    Some(FromTerminal::Output { position, reset, bytes }) => {
                        let bytes = STANDARD.decode(bytes)?;
                        let news = FromAttachment::Output { position, reset, bytes };
                        if sender.send((id, channel, news)).await.is_err() {
                            return Ok(());
                        }
                    }
                    Some(FromTerminal::Ended) => return Ok(()),
                    Some(_) => {}
                    // It ended before it could say so.
                    None => break,
                },
                bytes = inputs.recv() => {
                    let Some(bytes) = bytes else {
                        return Ok(());
                    };
                    let bytes = STANDARD.encode(bytes);
                    if link.send(&ToTerminal::Input { bytes }).await.is_err() {
                        break;
                    }
                }
            }
        }
    }
    // Missing when the machine was restarted.
    if let Ok(json) = std::fs::read(files.last_screen()) {
        let last: LastScreen = serde_json::from_slice(&json)?;
        let news = FromAttachment::Output {
            position: last.position,
            reset: true,
            bytes: STANDARD.decode(last.bytes)?,
        };
        sender.send((id, channel, news)).await?;
    }
    Ok(())
}
