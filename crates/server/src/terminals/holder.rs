//! The small process that owns one terminal, so that its shell outlives the server.
//!
//! It keeps what the terminal shows. A server that connects gets that first, and from
//! then on everything the shell writes. Several can be connected at once.

use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;
use std::process::Stdio;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use nix::unistd::Pid;
use rustix::termios::{Winsize, tcsetwinsize};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{UnixListener, UnixStream};
use tokio::process::{Child, Command};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::sync::{Notify, watch};
use tokio::task::JoinSet;

use super::output::{Output, Piece};
use super::screen::Size;
use super::shell::{self, end_session};
use crate::holder::HolderFiles;
use crate::identity::write_private;
use crate::paths::lock_file;

/// How long to wait for the last output when something keeps the terminal open.
const LAST_OUTPUT: Duration = Duration::from_millis(500);
/// How long those who watch get to receive the last output.
const GOODBYE: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TerminalLaunch {
    pub shell: String,
    pub folder: String,
    pub columns: u16,
    pub rows: u16,
}

/// How the shell ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShellExit {
    /// Missing when a signal ended it.
    pub code: Option<i32>,
}

// A holder can be older or newer than the server that talks to it. So these may get new
// kinds and new optional fields, but what is here must keep its meaning. Both sides skip
// what they cannot read.

/// From the server to the holder, one JSON object per line.
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum ToTerminal {
    /// Asks for the output, once per connection.
    Attach { after: Option<u64> },
    /// Asks for the title, now and whenever it changes.
    Watch,
    /// The bytes are in base64.
    Input { bytes: String },
    /// Answered with `Resized`.
    Resize { columns: u16, rows: u16 },
    /// Ends the shell and what runs in it.
    Close,
}

/// From the holder to the server, one JSON object per line.
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum FromTerminal {
    /// The bytes are in base64.
    Output {
        position: u64,
        reset: bool,
        bytes: String,
    },
    /// Nothing when the program in the terminal set none.
    Title {
        title: Option<String>,
    },
    Resized,
    /// The shell is gone, and all output was sent before this.
    Ended,
}

impl From<&Piece> for FromTerminal {
    fn from(piece: &Piece) -> Self {
        Self::Output {
            position: piece.position,
            reset: piece.reset,
            bytes: STANDARD.encode(&piece.bytes),
        }
    }
}

/// The screen as it was when the shell ended.
#[derive(Debug, Serialize, Deserialize)]
pub struct LastScreen {
    pub position: u64,
    pub bytes: String,
}

/// What the connections share.
struct Shared {
    output: Mutex<Output>,
    /// Counts what happened, to wake those who wait for something new.
    news: watch::Sender<u64>,
    ended: watch::Sender<bool>,
    input: mpsc::Sender<Vec<u8>>,
    terminal: File,
    close: Notify,
}

pub async fn run(folder: &Path) -> Result<()> {
    // Leaves the server's session, so that signals meant for the server miss it.
    let _ = nix::unistd::setsid();
    let files = HolderFiles(folder.to_owned());
    let Some(_lock) = lock_file(&files.lock())? else {
        bail!("this terminal already has a holder");
    };
    let launch: TerminalLaunch = serde_json::from_slice(&std::fs::read(files.launch())?)?;
    let result = hold(&files, &launch).await;
    if let Err(error) = &result {
        let _ = write_private(&files.errors(), &format!("{error:#}"));
    }
    let _ = std::fs::remove_file(files.socket());
    result
}

async fn hold(files: &HolderFiles, launch: &TerminalLaunch) -> Result<()> {
    let listener = UnixListener::bind(files.socket()).context("could not open the socket")?;
    let size = Size::new(launch.columns, launch.rows);
    let (terminal, mut child) = start_shell(launch, size)?;
    let shell = child.id().context("the shell is gone already")?;

    let (input, inputs) = mpsc::channel();
    let shared = Arc::new(Shared {
        output: Mutex::new(Output::new(size)),
        news: watch::Sender::new(0),
        ended: watch::Sender::new(false),
        input,
        terminal: terminal.try_clone()?,
        close: Notify::new(),
    });
    // Threads, because reading and writing a terminal can block for as long as it likes.
    let writer = terminal.try_clone()?;
    std::thread::spawn(move || write_input(writer, inputs));
    let (all_read, reading) = tokio::sync::oneshot::channel();
    let reader = shared.clone();
    std::thread::spawn(move || {
        read_output(terminal, &reader);
        let _ = all_read.send(());
    });

    let mut connections = JoinSet::new();
    let mut closing = None;
    let status = loop {
        tokio::select! {
            status = child.wait() => break status?,
            () = shared.close.notified(), if closing.is_none() => {
                closing = Some(tokio::spawn(end_session(Pid::from_raw(shell as i32))));
            }
            Ok((stream, _)) = listener.accept() => {
                connections.spawn(serve(stream, shared.clone()));
            }
        }
    };
    if let Some(closing) = closing {
        closing.await?;
    }
    let _ = tokio::time::timeout(LAST_OUTPUT, reading).await;
    let last = shared.output().redraw();
    let last = LastScreen {
        position: last.position,
        bytes: STANDARD.encode(last.bytes),
    };
    write_private(&files.last_screen(), &serde_json::to_string(&last)?)?;
    let exit = ShellExit {
        code: status.code(),
    };
    write_private(&files.exit(), &serde_json::to_string(&exit)?)?;
    shared.ended.send_replace(true);
    let _ = tokio::time::timeout(GOODBYE, connections.join_all()).await;
    Ok(())
}

fn start_shell(launch: &TerminalLaunch, size: Size) -> Result<(File, Child)> {
    let pair =
        rustix_openpty::openpty(None, Some(&winsize(size))).context("could not open a terminal")?;
    let user = || Ok::<_, std::io::Error>(Stdio::from(pair.user.try_clone()?));
    let mut command = Command::new(std::env::current_exe()?);
    for name in shell::WITHOUT {
        command.env_remove(name);
    }
    let child = command
        .arg("become-shell")
        .arg(&launch.shell)
        .envs(shell::environment())
        .env("SHELL", &launch.shell)
        .current_dir(&launch.folder)
        // Some programs prefer this over asking, because it keeps links in the path.
        .env("PWD", &launch.folder)
        .stdin(user()?)
        .stdout(user()?)
        .stderr(user()?)
        .spawn()
        .with_context(|| format!("could not start {}", launch.shell))?;
    Ok((File::from(pair.controller), child))
}

fn winsize(size: Size) -> Winsize {
    Winsize {
        ws_row: size.rows,
        ws_col: size.columns,
        ws_xpixel: 0,
        ws_ypixel: 0,
    }
}

fn read_output(mut terminal: File, shared: &Shared) {
    let mut buffer = vec![0; 64 * 1024];
    loop {
        // Linux reports an error once nobody has the other side open.
        let count = match terminal.read(&mut buffer) {
            Ok(0) => return,
            Ok(count) => count,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return,
        };
        let answer = shared.output().feed(&buffer[..count]);
        if !answer.is_empty() {
            let _ = shared.input.send(answer);
        }
        shared.news.send_modify(|number| *number += 1);
    }
}

fn write_input(mut terminal: File, inputs: mpsc::Receiver<Vec<u8>>) {
    for bytes in inputs {
        if terminal.write_all(&bytes).is_err() {
            return;
        }
    }
}

impl Shared {
    fn output(&self) -> MutexGuard<'_, Output> {
        self.output.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn resize(&self, size: Size) {
        // Both under one lock, so that the program's answer to it comes after.
        let mut output = self.output();
        if output.resize(size) {
            let _ = tcsetwinsize(&self.terminal, winsize(size));
        }
    }
}

/// What a connection asked for.
#[derive(Default)]
struct Wishes {
    /// Where its output goes on, or nothing to start over.
    output: Option<Option<u64>>,
    title: bool,
    resized: bool,
}

async fn serve(stream: UnixStream, shared: Arc<Shared>) -> Result<()> {
    let (reader, writer) = stream.into_split();
    let (wishes, wished) = unbounded_channel();
    tokio::select! {
        result = read_requests(reader, &shared, &wishes) => result,
        result = send_news(writer, &shared, wished) => result,
    }
}

async fn read_requests(
    reader: OwnedReadHalf,
    shared: &Shared,
    wishes: &UnboundedSender<Wishes>,
) -> Result<()> {
    let mut lines = BufReader::new(reader).lines();
    while let Some(line) = lines.next_line().await? {
        let Ok(message) = serde_json::from_str(&line) else {
            continue;
        };
        match message {
            ToTerminal::Attach { after } => {
                let after = after.filter(|after| shared.output().can_continue(*after));
                wishes.send(Wishes {
                    output: Some(after),
                    ..Wishes::default()
                })?;
            }
            ToTerminal::Watch => wishes.send(Wishes {
                title: true,
                ..Wishes::default()
            })?,
            ToTerminal::Input { bytes } => {
                if let Ok(bytes) = STANDARD.decode(bytes) {
                    let _ = shared.input.send(bytes);
                }
            }
            ToTerminal::Resize { columns, rows } => {
                shared.resize(Size::new(columns, rows));
                wishes.send(Wishes {
                    resized: true,
                    ..Wishes::default()
                })?;
            }
            ToTerminal::Close => shared.close.notify_one(),
        }
    }
    Ok(())
}

async fn send_news(
    mut writer: OwnedWriteHalf,
    shared: &Shared,
    mut wished: UnboundedReceiver<Wishes>,
) -> Result<()> {
    let mut news = shared.news.subscribe();
    let mut ended = shared.ended.subscribe();
    let mut position: Option<Option<u64>> = None;
    let mut watches = false;
    let mut title = None;
    loop {
        // Looked at before the output, so that the output is complete when it is true.
        let is_over = *ended.borrow_and_update();
        news.mark_unchanged();
        if watches {
            let now = shared.output().title().map(str::to_owned);
            if title.as_ref() != Some(&now) {
                title = Some(now.clone());
                send(&mut writer, &FromTerminal::Title { title: now }).await?;
            }
        }
        if let Some(sent) = position {
            // Taken in one step, because sending can take long and the lock must not.
            let piece = shared.output().after(sent);
            if let Some(piece) = piece {
                send(&mut writer, &FromTerminal::from(&piece)).await?;
                position = Some(Some(piece.end()));
                continue;
            }
        }
        if is_over && (watches || position.is_some()) {
            return send(&mut writer, &FromTerminal::Ended).await;
        }
        tokio::select! {
            changed = news.changed() => changed?,
            changed = ended.changed() => changed?,
            Some(wishes) = wished.recv() => {
                if let Some(after) = wishes.output {
                    position = Some(after);
                }
                watches |= wishes.title;
                if wishes.resized {
                    send(&mut writer, &FromTerminal::Resized).await?;
                }
            }
        }
    }
}

async fn send(writer: &mut OwnedWriteHalf, message: &FromTerminal) -> Result<()> {
    let line = serde_json::to_string(message)? + "\n";
    Ok(writer.write_all(line.as_bytes()).await?)
}
