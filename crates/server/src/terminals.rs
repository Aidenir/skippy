//! Terminals, whose shells run in holders of their own.

pub mod attachments;
pub mod holder;
mod link;
mod output;
mod redraw;
mod scanner;
mod screen;
pub mod shell;

use std::io::ErrorKind;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use rusqlite::params;
use skipper_protocol::{
    Change, CloseTerminal, Command, CommandOutcome, FailureReason, ItemId, OpenTerminal, ProjectId,
    ResizeTerminal, TaskId, Terminal, TerminalExit, TerminalId, TerminalOpened, TerminalPlace,
    TerminalState, WorktreeState,
};
use tokio::process::Child;
use tokio::sync::oneshot;
use tokio::time::Instant;
use tracing::{error, info, warn};

use crate::chats::failed;
use crate::holder::HolderFiles;
use crate::runner::Server;
use crate::store::{Tx, new_id, to_json};
use holder::{FromTerminal, ShellExit, TerminalLaunch, ToTerminal};
use link::TerminalLink;
use screen::Size;
use shell::{name_of, user_shell};

/// Some programs change the title many times a second.
const TITLE_PAUSE: Duration = Duration::from_secs(1);
const ANSWER_TIMEOUT: Duration = Duration::from_secs(2);
const START_TIMEOUT: Duration = Duration::from_secs(5);

impl Tx<'_> {
    pub fn terminal(&self, id: &TerminalId) -> Result<Option<Terminal>> {
        self.one("SELECT value FROM terminals WHERE id = ?1", [&id.0])
    }

    pub fn terminals(&self) -> Result<Vec<Terminal>> {
        self.many(
            "SELECT value FROM terminals WHERE NOT closed ORDER BY id",
            [],
        )
    }

    pub fn put_terminal(&self, terminal: &Terminal) -> Result<()> {
        self.run(
            "INSERT INTO terminals (id, closed, value) VALUES (?1, ?2, ?3)
             ON CONFLICT (id) DO UPDATE SET closed = excluded.closed, value = excluded.value",
            params![
                terminal.id.0,
                terminal.state == TerminalState::Closed,
                to_json(terminal)?
            ],
        )?;
        // Each change has the whole terminal, so the ones before it are of no use. A
        // title can change all day long.
        self.run("DELETE FROM events WHERE step_of = ?1", [&terminal.id.0])?;
        let step_of = ItemId(terminal.id.0.clone());
        self.append(&Change::Terminal(terminal.clone()), Some(&step_of))
    }

    /// Whether removing this folder would pull it out from under a shell.
    pub fn has_running_terminal_in(&self, folder: &str) -> Result<bool> {
        Ok(self.terminals()?.iter().any(|terminal| {
            terminal.state == TerminalState::Running
                && Path::new(&terminal.folder).starts_with(folder)
        }))
    }

    pub(crate) fn open_terminal(&self, command: &OpenTerminal) -> Result<CommandOutcome> {
        let place = match self.find_place(&command.place)? {
            Ok(place) => place,
            Err(outcome) => return Ok(outcome),
        };
        let folder = Path::new(&place.folder);
        if !folder.is_absolute() || !folder.is_dir() {
            return Ok(failed(
                FailureReason::Invalid,
                "That folder does not exist on the server.",
            ));
        }
        let size = Size::new(command.columns, command.rows);
        let terminal = Terminal {
            id: TerminalId(new_id()),
            project_id: place.project,
            task_id: place.task,
            title: name_of(&user_shell()).to_owned(),
            folder: place.folder,
            columns: size.columns,
            rows: size.rows,
            state: TerminalState::Running,
            created_at: self.now,
        };
        self.put_terminal(&terminal)?;
        Ok(CommandOutcome::TerminalOpened(TerminalOpened {
            terminal_id: terminal.id,
        }))
    }

    fn find_place(&self, place: &TerminalPlace) -> Result<Result<Place, CommandOutcome>> {
        let missing = |message| Ok(Err(failed(FailureReason::NotFound, message)));
        Ok(Ok(match place {
            TerminalPlace::Folder(folder) => {
                // The folder of a task's chat belongs to that task.
                let chats = self.many::<skipper_protocol::Chat>(
                    "SELECT value FROM chats WHERE project_id IS NOT NULL
                         AND value ->> 'folder' = ?1 LIMIT 1",
                    [folder],
                )?;
                let chat = chats.into_iter().next();
                Place {
                    folder: folder.clone(),
                    project: chat.as_ref().and_then(|chat| chat.project_id.clone()),
                    task: chat.and_then(|chat| chat.task_id),
                }
            }
            TerminalPlace::Worktree(id) => match self.worktree(id)? {
                Some(worktree)
                    if matches!(
                        worktree.state,
                        WorktreeState::Ready | WorktreeState::Kept(_)
                    ) =>
                {
                    Place {
                        folder: worktree.folder,
                        project: Some(worktree.project_id),
                        task: worktree.task_id,
                    }
                }
                Some(_) => {
                    return Ok(Err(failed(
                        FailureReason::WrongState,
                        "That worktree is not ready.",
                    )));
                }
                None => return missing("That worktree does not exist."),
            },
            TerminalPlace::Project(id) => {
                let Some(project) = self.project(id)? else {
                    return missing("That project does not exist.");
                };
                let Some(chat) = self.chat(&project.chat_id)? else {
                    return missing("That project has no chat.");
                };
                Place {
                    folder: chat.folder,
                    project: Some(project.id),
                    task: None,
                }
            }
        }))
    }

    pub(crate) fn resize_terminal(&self, command: &ResizeTerminal) -> Result<CommandOutcome> {
        let Some(terminal) = self.open_terminal_with(&command.terminal_id)? else {
            return Ok(no_terminal());
        };
        if terminal.state != TerminalState::Running {
            return Ok(failed(
                FailureReason::WrongState,
                "The shell in that terminal has ended.",
            ));
        }
        let size = Size::new(command.columns, command.rows);
        let resized = Terminal {
            columns: size.columns,
            rows: size.rows,
            ..terminal.clone()
        };
        if resized != terminal {
            self.put_terminal(&resized)?;
        }
        Ok(CommandOutcome::Done)
    }

    pub(crate) fn close_terminal(&self, command: &CloseTerminal) -> Result<CommandOutcome> {
        let Some(terminal) = self.open_terminal_with(&command.terminal_id)? else {
            return Ok(no_terminal());
        };
        self.put_terminal(&Terminal {
            state: TerminalState::Closed,
            ..terminal
        })?;
        Ok(CommandOutcome::Done)
    }

    fn open_terminal_with(&self, id: &TerminalId) -> Result<Option<Terminal>> {
        Ok(self
            .terminal(id)?
            .filter(|terminal| terminal.state != TerminalState::Closed))
    }

    /// Changes a terminal whose shell runs, as far as the database knows.
    fn edit_running(&self, id: &TerminalId, edit: impl FnOnce(&mut Terminal)) -> Result<()> {
        let Some(old) = self.terminal(id)? else {
            return Ok(());
        };
        if old.state == TerminalState::Running {
            let mut new = old.clone();
            edit(&mut new);
            if new != old {
                self.put_terminal(&new)?;
            }
        }
        Ok(())
    }
}

struct Place {
    folder: String,
    project: Option<ProjectId>,
    task: Option<TaskId>,
}

fn no_terminal() -> CommandOutcome {
    failed(FailureReason::NotFound, "That terminal does not exist.")
}

impl Server {
    pub(crate) fn terminal_files(&self, id: &TerminalId) -> HolderFiles {
        HolderFiles(self.dir.terminal(id))
    }

    /// Finds the shells that kept running, and ends those that were closed just before
    /// the last server stopped.
    pub fn resume_terminals(self: &Arc<Self>) -> Result<()> {
        let open = self.store.read(|tx| tx.terminals())?;
        for terminal in &open {
            if terminal.state == TerminalState::Running {
                self.follow_terminal(terminal.id.clone(), None);
            }
        }
        for entry in std::fs::read_dir(self.dir.terminals())?.flatten() {
            let id = TerminalId(entry.file_name().to_string_lossy().into_owned());
            let is_open = |terminal: &Terminal| self.dir.terminal(&terminal.id) == entry.path();
            if !open.iter().any(is_open) {
                let server = self.clone();
                tokio::spawn(async move { server.end_terminal(&id).await });
            }
        }
        Ok(())
    }

    /// Does what a saved command still needs, before the client hears that it is done.
    /// Doing it twice does no harm.
    pub(crate) async fn after_terminal_command(
        self: &Arc<Self>,
        command: &Command,
        outcome: &CommandOutcome,
    ) {
        match (command, outcome) {
            (Command::OpenTerminal(_), CommandOutcome::TerminalOpened(opened)) => {
                self.start_terminal(&opened.terminal_id).await;
            }
            (Command::ResizeTerminal(resize), _) => {
                // Waited for, so that whoever attaches next gets a screen of this size.
                let resizing = self.pass_on_size(&resize.terminal_id);
                match tokio::time::timeout(ANSWER_TIMEOUT, resizing).await {
                    Ok(Ok(())) => {}
                    Ok(Err(error)) => error!("could not resize a terminal: {error:#}"),
                    Err(_) => warn!("a terminal did not answer when it was resized"),
                }
            }
            (Command::CloseTerminal(close), _) => {
                // Programs get some time to end, which the client need not wait for.
                let server = self.clone();
                let id = close.terminal_id.clone();
                tokio::spawn(async move { server.end_terminal(&id).await });
            }
            _ => {}
        }
    }

    async fn start_terminal(self: &Arc<Self>, id: &TerminalId) {
        let files = self.terminal_files(id);
        // The client can send the same command again, and only one can make the folder.
        match std::fs::create_dir(&files.0) {
            Err(error) if error.kind() == ErrorKind::AlreadyExists => return,
            _ => {}
        }
        let started = self.store.read(|tx| tx.terminal(id)).and_then(|terminal| {
            let Some(terminal) = terminal else {
                return Ok(None);
            };
            let launch = TerminalLaunch {
                shell: user_shell(),
                folder: terminal.folder,
                columns: terminal.columns,
                rows: terminal.rows,
            };
            self.holders.start_terminal(&files, &launch).map(Some)
        });
        let child = started.unwrap_or_else(|error| {
            error!("terminal {}: {error:#}", id.0);
            None
        });
        // Also when it did not start, because then this says so to the user.
        let ready = self.follow_terminal(id.clone(), child);
        let _ = tokio::time::timeout(START_TIMEOUT, ready).await;
    }

    /// Keeps up with a terminal until its shell ends. The receiver hears when the
    /// terminal can be used, or that it never will be.
    fn follow_terminal(
        self: &Arc<Self>,
        id: TerminalId,
        started: Option<Child>,
    ) -> oneshot::Receiver<()> {
        let (ready, is_ready) = oneshot::channel();
        let server = self.clone();
        tokio::spawn(async move {
            if let Err(error) = server.follow_until_end(&id, started, ready).await {
                error!("terminal {}: {error:#}", id.0);
            }
        });
        is_ready
    }

    async fn follow_until_end(
        &self,
        id: &TerminalId,
        started: Option<Child>,
        ready: oneshot::Sender<()>,
    ) -> Result<()> {
        let files = self.terminal_files(id);
        let mut link = TerminalLink::connect(&files, started).await?;
        let _ = ready.send(());
        while let Some(connected) = &mut link {
            if connected.send(&ToTerminal::Watch).await.is_ok() {
                self.follow_title(id, connected).await?;
            }
            // Finds nothing once the holder has let go, and then all is written.
            link = TerminalLink::connect(&files, None).await?;
        }
        let state = match std::fs::read(files.exit()) {
            Ok(json) => {
                let exit: ShellExit = serde_json::from_slice(&json)?;
                TerminalState::Exited(TerminalExit { code: exit.code })
            }
            Err(_) => TerminalState::Lost,
        };
        if let Ok(reason) = std::fs::read_to_string(files.errors()) {
            error!("terminal {}: {reason}", id.0);
        }
        info!("terminal {} ended: {state:?}", id.0);
        self.store
            .write(|tx| tx.edit_running(id, |terminal| terminal.state = state))
    }

    /// Saves the title when it changes, until the holder is gone.
    async fn follow_title(&self, id: &TerminalId, link: &mut TerminalLink) -> Result<()> {
        let mut latest = None;
        let mut next_save = Instant::now();
        loop {
            let is_over = tokio::select! {
                news = link.next() => match news {
                    Some(FromTerminal::Title { title }) => {
                        latest = Some(title);
                        continue;
                    }
                    Some(_) => continue,
                    None => true,
                },
                () = tokio::time::sleep_until(next_save), if latest.is_some() => false,
            };
            if let Some(title) = latest.take() {
                let title = title.unwrap_or_else(|| name_of(&user_shell()).to_owned());
                self.store
                    .write(|tx| tx.edit_running(id, |terminal| terminal.title = title))?;
                next_save = Instant::now() + TITLE_PAUSE;
            }
            if is_over {
                return Ok(());
            }
        }
    }

    async fn pass_on_size(&self, id: &TerminalId) -> Result<()> {
        let Some(terminal) = self.store.read(|tx| tx.terminal(id))? else {
            return Ok(());
        };
        let Some(mut link) = TerminalLink::connect(&self.terminal_files(id), None).await? else {
            return Ok(());
        };
        let (columns, rows) = (terminal.columns, terminal.rows);
        link.send(&ToTerminal::Resize { columns, rows }).await?;
        while let Some(answer) = link.next().await {
            if matches!(answer, FromTerminal::Resized) {
                break;
            }
        }
        Ok(())
    }

    /// Ends the shell of a terminal that was closed, and removes its files.
    async fn end_terminal(&self, id: &TerminalId) {
        let files = self.terminal_files(id);
        let result = async {
            while let Some(mut link) = TerminalLink::connect(&files, None).await? {
                let sent = link.send(&ToTerminal::Close).await.is_ok();
                // Those who watch hear when it is over.
                if sent && link.send(&ToTerminal::Watch).await.is_ok() {
                    while link.next().await.is_some() {}
                }
            }
            if files.0.exists() {
                std::fs::remove_dir_all(&files.0)?;
            }
            anyhow::Ok(())
        };
        if let Err(error) = result.await {
            error!("could not close terminal {}: {error:#}", id.0);
        }
    }
}
