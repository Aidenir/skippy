//! The small process that owns one agent, so that the agent outlives the server.
//!
//! It writes the agent's output to `output.log` and passes on input from a local
//! socket. The files are the truth: the socket only says that there is more to read.
//! That way nothing is lost while no server is connected.

use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use nix::sys::signal::{Signal, killpg};
use nix::unistd::Pid;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::{Mutex, watch};

use crate::driver::Launch;
use crate::identity::write_private;
use crate::paths::lock_file;

/// The files of one agent process.
#[derive(Debug, Clone)]
pub struct HolderFiles(pub PathBuf);

impl HolderFiles {
    pub fn launch(&self) -> PathBuf {
        self.0.join("launch.json")
    }
    pub fn output(&self) -> PathBuf {
        self.0.join("output.log")
    }
    pub fn errors(&self) -> PathBuf {
        self.0.join("errors.log")
    }
    /// Written once all output is saved.
    pub fn exit(&self) -> PathBuf {
        self.0.join("exit.json")
    }
    /// Only for terminals.
    pub fn last_screen(&self) -> PathBuf {
        self.0.join("screen.json")
    }
    pub fn socket(&self) -> PathBuf {
        self.0.join("socket")
    }
    /// Held for as long as the holder lives.
    pub fn lock(&self) -> PathBuf {
        self.0.join("lock")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Exit {
    /// In words, such as `exit status: 1`.
    pub status: String,
}

/// From the server to the holder, one JSON object per line.
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum ToHolder {
    /// Ignored when input with this number or a higher one was already written.
    Input { seq: u64, data: String },
    /// Ends the agent.
    Stop {
        /// Without asking first. A shell can ignore the question, while the step it waits
        /// for ends, and then it would go on with the next one.
        #[serde(default)]
        at_once: bool,
    },
}

/// From the holder to the server, one JSON object per line.
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum FromHolder {
    OutputGrew,
    /// All input up to this number was written to the agent.
    InputWritten {
        seq: u64,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stop {
    Politely,
    AtOnce,
}

struct AgentInput {
    pipe: ChildStdin,
    last_seq: u64,
}

pub async fn run(dir: &Path) -> Result<()> {
    // Leaves the server's session, so that signals meant for the server miss it.
    let _ = nix::unistd::setsid();
    let files = HolderFiles(dir.to_owned());
    let Some(_lock) = lock_file(&files.lock())? else {
        bail!("this agent already has a holder");
    };
    // The server removes this file when it gives up on a holder that is not up yet.
    let launch: Launch = serde_json::from_slice(&std::fs::read(files.launch())?)?;

    let status = match hold(&files, &launch).await {
        Ok(status) => status.to_string(),
        Err(error) => format!("{error:#}"),
    };
    write_private(&files.exit(), &serde_json::to_string(&Exit { status })?)?;
    let _ = std::fs::remove_file(files.socket());
    Ok(())
}

async fn hold(files: &HolderFiles, launch: &Launch) -> Result<ExitStatus> {
    let listener = UnixListener::bind(files.socket()).context("could not open the socket")?;
    let mut command = Command::new(&launch.program);
    for name in &launch.without {
        command.env_remove(name);
    }
    let mut child = command
        .args(&launch.arguments)
        .envs(&launch.environment)
        .current_dir(&launch.folder)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(std::fs::File::create(files.errors())?)
        .process_group(0)
        .spawn()
        .with_context(|| format!("could not start {}", launch.program))?;
    let group = child.id().map(|id| Pid::from_raw(id as i32));
    let output = child.stdout.take().context("the agent has no output")?;
    let input = Arc::new(Mutex::new(AgentInput {
        pipe: child.stdin.take().context("the agent has no input")?,
        last_seq: 0,
    }));

    let grew = watch::Sender::new(0u64);
    let mut copying = tokio::spawn(copy_output(output, files.output(), grew.clone()));
    let stop = watch::Sender::new(None);
    let serving = tokio::spawn(serve(listener, input, grew, stop.clone()));

    let status = wait(&mut child, group, stop.subscribe()).await;
    // Background commands of an agent that is gone have nobody left to report to.
    if let Some(group) = group {
        end_group(group).await;
    }
    // Something that left the group can keep the pipe open, so this wait is limited.
    if tokio::time::timeout(Duration::from_secs(2), &mut copying)
        .await
        .is_err()
    {
        copying.abort();
    }
    serving.abort();
    status
}

/// Asks everything the agent started to end, and ends what is left after a while.
async fn end_group(group: Pid) {
    // An error means that nobody is left in the group.
    if killpg(group, Signal::SIGTERM).is_err() {
        return;
    }
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(20)).await;
        if killpg(group, None).is_err() {
            return;
        }
    }
    let _ = killpg(group, Signal::SIGKILL);
}

async fn wait(
    child: &mut Child,
    group: Option<Pid>,
    mut stop: watch::Receiver<Option<Stop>>,
) -> Result<ExitStatus> {
    let asked = async {
        stop.wait_for(Option::is_some)
            .await
            .ok()
            .and_then(|stop| *stop)
    };
    let stop = tokio::select! {
        status = child.wait() => return Ok(status?),
        stop = asked => stop,
    };
    let signal = |signal| group.map(|group| killpg(group, signal));
    if stop == Some(Stop::AtOnce) {
        // They do not all get a signal at the same moment, and nothing may go on in between.
        signal(Signal::SIGSTOP);
    } else {
        signal(Signal::SIGTERM);
        if let Ok(status) = tokio::time::timeout(Duration::from_secs(5), child.wait()).await {
            return Ok(status?);
        }
    }
    signal(Signal::SIGKILL);
    Ok(child.wait().await?)
}

async fn copy_output(
    mut output: ChildStdout,
    path: PathBuf,
    grew: watch::Sender<u64>,
) -> Result<()> {
    let mut file = tokio::fs::File::create(path).await?;
    let mut buffer = vec![0; 64 * 1024];
    loop {
        let count = output.read(&mut buffer).await?;
        if count == 0 {
            return Ok(());
        }
        file.write_all(&buffer[..count]).await?;
        file.flush().await?;
        grew.send_modify(|total| *total += count as u64);
    }
}

async fn serve(
    listener: UnixListener,
    input: Arc<Mutex<AgentInput>>,
    grew: watch::Sender<u64>,
    stop: watch::Sender<Option<Stop>>,
) {
    loop {
        if let Ok((stream, _)) = listener.accept().await {
            tokio::spawn(serve_one(
                stream,
                input.clone(),
                grew.subscribe(),
                stop.clone(),
            ));
        }
    }
}

async fn write_input(input: Arc<Mutex<AgentInput>>, seq: u64, data: String) -> Result<()> {
    let mut input = input.lock().await;
    if seq > input.last_seq {
        input.pipe.write_all(data.as_bytes()).await?;
        input.pipe.flush().await?;
        input.last_seq = seq;
    }
    Ok(())
}

async fn serve_one(
    stream: UnixStream,
    input: Arc<Mutex<AgentInput>>,
    mut grew: watch::Receiver<u64>,
    stop: watch::Sender<Option<Stop>>,
) -> Result<()> {
    // The server may have looked at the output before this connection was accepted.
    grew.mark_changed();
    let (reader, mut writer) = stream.into_split();
    let mut lines = BufReader::new(reader).lines();
    // Writing to a busy agent can block, which must not hold up news about output.
    let (written, mut news) = tokio::sync::mpsc::unbounded_channel();
    let reading = async {
        while let Some(line) = lines.next_line().await? {
            match serde_json::from_str(&line)? {
                ToHolder::Input { seq, data } => {
                    // A task of its own, because it has to finish what it started even
                    // if this connection ends halfway.
                    tokio::spawn(write_input(input.clone(), seq, data)).await??;
                    written.send(seq)?;
                }
                ToHolder::Stop { at_once } => {
                    let how = if at_once {
                        Stop::AtOnce
                    } else {
                        Stop::Politely
                    };
                    stop.send_replace(Some(how));
                }
            }
        }
        anyhow::Ok(())
    };
    let writing = async {
        loop {
            let message = tokio::select! {
                changed = grew.changed() => {
                    changed?;
                    FromHolder::OutputGrew
                }
                Some(seq) = news.recv() => FromHolder::InputWritten { seq },
            };
            let line = serde_json::to_string(&message)? + "\n";
            writer.write_all(line.as_bytes()).await?;
        }
    };
    tokio::select! {
        result = reading => result,
        result = writing => result,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn holders_and_servers_of_other_versions_can_stop() {
        #[derive(Deserialize)]
        #[serde(tag = "type", rename_all = "camelCase")]
        enum Old {
            Stop,
        }
        let new = serde_json::to_string(&ToHolder::Stop { at_once: true }).unwrap();
        assert!(matches!(serde_json::from_str(&new), Ok(Old::Stop)));
        let old = serde_json::from_str(r#"{"type":"stop"}"#);
        assert!(matches!(old, Ok(ToHolder::Stop { at_once: false })));
    }
}
