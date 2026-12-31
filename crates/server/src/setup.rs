//! Prepares a new worktree with the command that the user set for its repository, such
//! as one that installs packages.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use skipper_protocol::{SetupFailure, Worktree, WorktreeId, WorktreeSetup};
use tokio::task::JoinSet;
use tracing::error;

use crate::driver::Launch;
use crate::holder::{Exit, HolderFiles, ToHolder};
use crate::link::{Holders, Link};
use crate::runner::Server;
use crate::store::Tx;
use crate::terminals::shell::{WITHOUT, user_shell};

const TIMEOUT: Duration = Duration::from_secs(60 * 60);
/// How much of what it printed is kept when it fails.
const KEPT_OUTPUT: usize = 4000;
/// Many tools are only found with the settings that shells read for a person, so the
/// user's own shell runs the command as if they had typed it. Nobody can answer
/// questions, so there is no input.
///
/// Such a shell ignores the signal that stops it, and would go on with the next step. The
/// one around it ends the whole group instead.
const SCRIPT: &str = r#"trap 'kill -KILL 0' TERM
"$0" -l -i -c "$1" < /dev/null 2>&1 &
wait $!"#;

/// What a repository can hold to suggest its command.
const SUGGESTION: &str = ".skipper/setup";
pub(crate) const MAX_COMMAND: usize = 8 * 1024;
const LOOK_AT_SUGGESTIONS: Duration = Duration::from_secs(60);

/// Says where the user's own checkout is, for files that are not in git, such as `.env`.
const REPOSITORY_VARIABLE: &str = "SKIPPER_REPOSITORY";

pub struct Setup<'a> {
    pub command: &'a str,
    /// The new worktree.
    pub folder: &'a Path,
    /// The user's own checkout.
    pub repository: &'a Path,
}

/// Runs the command, or waits for it if it still runs from before the server restarted.
/// It never runs twice, because the result stays in `files`: remove them once it is saved.
/// The command is stopped when `unwanted` ends.
pub async fn set_up(
    holders: &Holders,
    files: &HolderFiles,
    setup: &Setup<'_>,
    unwanted: impl Future<Output = ()>,
) -> Result<Result<(), SetupFailure>> {
    let mut link = Link::connect(files, None).await?;
    if link.is_none() && !files.exit().exists() {
        // The first try, or the machine stopped halfway.
        if files.0.exists() {
            std::fs::remove_dir_all(&files.0)?;
        }
        let started = holders.start(files, &launch(setup))?;
        link = Link::connect(files, Some(started)).await?;
    }
    let mut stopped = None;
    let mut unwanted = std::pin::pin!(unwanted);
    let mut timeout = std::pin::pin!(tokio::time::sleep(TIMEOUT));
    while let Some(open) = &mut link {
        if stopped.is_none() {
            let ended = async { while open.next().await.is_some() {} };
            stopped = tokio::select! {
                () = ended => None,
                () = &mut unwanted => Some("it was not needed any more".to_owned()),
                () = &mut timeout => {
                    Some(format!("it took longer than {} minutes", TIMEOUT.as_secs() / 60))
                }
            };
        }
        // An error means that it ended by itself in the meantime.
        if stopped.is_some() && open.send(&ToHolder::Stop).await.is_ok() {
            while open.next().await.is_some() {}
        }
        // The connection ends a moment before the result is written. This waits until the
        // holder is gone.
        link = Link::connect(files, None).await?;
    }
    let exit = std::fs::read(files.exit()).unwrap_or_default();
    let status = serde_json::from_slice::<Exit>(&exit).map(|exit| exit.status);
    let status = status.unwrap_or_else(|_| "it was stopped from outside".into());
    if stopped.is_none() && status == "exit status: 0" {
        return Ok(Ok(()));
    }
    let output = std::fs::read(files.output()).unwrap_or_default();
    Ok(Err(SetupFailure {
        message: stopped.unwrap_or(status),
        output: last_part(&output),
    }))
}

fn launch(setup: &Setup<'_>) -> Launch {
    let arguments = ["-c", SCRIPT, &user_shell(), setup.command];
    let repository = setup.repository.to_string_lossy().into_owned();
    Launch {
        program: "/bin/sh".into(),
        arguments: arguments.map(str::to_owned).into(),
        // Tools that ask or draw when a person is there behave as on a build machine.
        environment: BTreeMap::from([
            ("CI".to_owned(), "true".to_owned()),
            ("TERM".to_owned(), "dumb".to_owned()),
            (REPOSITORY_VARIABLE.to_owned(), repository),
        ]),
        without: WITHOUT.map(str::to_owned).into(),
        folder: setup.folder.to_string_lossy().into_owned(),
    }
}

/// The command that a file in the repository suggests. Anyone who can change the
/// repository can change it, so it is only ever shown.
pub fn suggestion(repository: &Path) -> Option<String> {
    let file = repository.join(SUGGESTION);
    let about = std::fs::symlink_metadata(&file).ok()?;
    if !about.is_file() || about.len() > MAX_COMMAND as u64 {
        return None;
    }
    let text = std::fs::read_to_string(&file).ok()?.replace("\r\n", "\n");
    let text = text.trim();
    // The user approves what they see, so nothing may be hidden in it.
    (!text.is_empty() && !text.chars().any(is_hidden)).then(|| text.to_owned())
}

/// Letters that cannot be seen or that change how the text around them looks.
fn is_hidden(letter: char) -> bool {
    (letter.is_control() && letter != '\n' && letter != '\t')
        || matches!(letter,
            '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}'
            | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}'
            | '\u{ffa0}' | '\u{fff0}'..='\u{fffb}' | '\u{e0000}'..='\u{e0fff}')
}

impl Tx<'_> {
    fn save_setup(&self, id: &WorktreeId, setup: WorktreeSetup) -> Result<()> {
        // Its state may have changed in the meantime.
        if let Some(mut worktree) = self.worktree(id)? {
            worktree.setup = Some(setup);
            self.put_worktree(&worktree)?;
        }
        Ok(())
    }
}

/// Prepares new worktrees for as long as the server runs, several at the same time.
pub async fn look_after_setups(server: Arc<Server>) {
    let mut changes = server.store.watch();
    let mut running = HashSet::new();
    let mut tasks = JoinSet::new();
    let mut names = HashMap::new();
    let mut suggestions = tokio::time::interval(LOOK_AT_SUGGESTIONS);
    // The server may have stopped just after it saved a result.
    for worktree in server.store.read(|tx| tx.worktrees()).unwrap_or_default() {
        if !matches!(worktree.setup, None | Some(WorktreeSetup::Running)) {
            forget(&server, &worktree.id);
        }
    }
    loop {
        changes.mark_unchanged();
        let worktrees = server.store.read(|tx| tx.worktrees());
        for worktree in worktrees.unwrap_or_else(|error| {
            error!("worktrees could not be read: {error:#}");
            Vec::new()
        }) {
            let is_new = worktree.setup == Some(WorktreeSetup::Running);
            if is_new && running.insert(worktree.id.clone()) {
                let id = worktree.id.clone();
                let task = tasks.spawn(prepare(server.clone(), worktree));
                names.insert(task.id(), id);
            }
        }
        tokio::select! {
            _ = changes.changed() => {}
            Some(ended) = tasks.join_next_with_id() => {
                let task = match &ended {
                    Ok((task, ())) => *task,
                    Err(error) => error.id(),
                };
                if let Some(id) = names.remove(&task) {
                    running.remove(&id);
                }
            }
            _ = suggestions.tick() => {
                if let Err(error) = look_at_suggestions(&server) {
                    error!("the suggested setup commands could not be read: {error:#}");
                }
            }
        }
    }
}

async fn prepare(server: Arc<Server>, worktree: Worktree) {
    let setup = match try_to_prepare(&server, &worktree).await {
        Ok(Ok(())) => WorktreeSetup::Done,
        Ok(Err(failure)) => WorktreeSetup::Failed(failure),
        Err(error) => WorktreeSetup::Failed(SetupFailure {
            message: format!("{error:#}"),
            output: String::new(),
        }),
    };
    let saved = server.store.write(|tx| tx.save_setup(&worktree.id, setup));
    match saved {
        Ok(()) => forget(&server, &worktree.id),
        Err(error) => {
            error!("the setup of a worktree could not be saved: {error:#}");
            // It is tried again after this.
            tokio::time::sleep(LOOK_AT_SUGGESTIONS).await;
        }
    }
}

/// Removes what a setup left, once its result is saved.
fn forget(server: &Server, id: &WorktreeId) {
    let _ = std::fs::remove_dir_all(server.dir.setup(&id.0));
}

async fn try_to_prepare(server: &Server, worktree: &Worktree) -> Result<Result<(), SetupFailure>> {
    let repository = server
        .store
        .read(|tx| tx.repository(&worktree.repository_id))?
        .context("the repository is missing")?;
    let files = HolderFiles(server.dir.setup(&worktree.id.0));
    // Without a command, the user removed it just now. One that runs still ends.
    let command = repository.setup.as_deref().unwrap_or("true");
    let setup = Setup {
        command,
        folder: Path::new(&worktree.folder),
        repository: Path::new(&repository.folder),
    };
    let unwanted = async {
        let mut changes = server.store.watch();
        loop {
            changes.mark_unchanged();
            let is_over = server.store.read(|tx| tx.is_over(worktree));
            if is_over.unwrap_or(false) || changes.changed().await.is_err() {
                return;
            }
        }
    };
    set_up(&server.holders, &files, &setup, unwanted).await
}

fn look_at_suggestions(server: &Server) -> Result<()> {
    for known in server.store.read(|tx| tx.repositories())? {
        let suggested = suggestion(Path::new(&known.folder));
        if suggested == known.suggested_setup {
            continue;
        }
        server.store.write(|tx| {
            if let Some(mut repository) = tx.repository(&known.id)? {
                repository.suggested_setup = suggested;
                tx.put_repository(&repository)?;
            }
            Ok(())
        })?;
    }
    Ok(())
}

/// What bash says about itself when it runs like this.
const NOISE: [&str; 3] = [
    "bash: cannot set terminal process group",
    "bash: no job control in this shell",
    "logout",
];

/// Whole lines from the end, without colours.
fn last_part(output: &[u8]) -> String {
    let text = String::from_utf8_lossy(output);
    let mut plain = String::new();
    let mut letters = text.chars().peekable();
    while let Some(letter) = letters.next() {
        match letter {
            '\u{1b}' if letters.next_if_eq(&'[').is_some() => {
                // A sequence such as `ESC[31m` ends with a letter.
                letters.find(|letter| ('@'..='~').contains(letter));
            }
            // A progress bar writes over its own line.
            '\r' if letters.peek() != Some(&'\n') => {
                plain.truncate(plain.rfind('\n').map_or(0, |end| end + 1));
            }
            letter if letter == '\n' || letter == '\t' || !letter.is_control() => {
                plain.push(letter);
            }
            _ => {}
        }
    }
    let lines = plain.lines();
    let lines = lines.filter(|line| !NOISE.iter().any(|noise| line.starts_with(noise)));
    let plain = lines.collect::<Vec<_>>().join("\n");
    let plain = plain.trim();
    let start = plain.floor_char_boundary(plain.len().saturating_sub(KEPT_OUTPUT));
    let part = &plain[start..];
    match part.split_once('\n') {
        Some((_, whole)) if start > 0 => whole.to_owned(),
        _ => part.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_suggestion_hides_nothing() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join(SUGGESTION);
        let suggest = |text: &str| {
            std::fs::write(&file, text).unwrap();
            suggestion(folder.path())
        };
        assert_eq!(suggestion(folder.path()), None);
        std::fs::create_dir(folder.path().join(".skipper")).unwrap();
        let command = "pnpm install\n\tcp \"$SKIPPER_REPOSITORY/.env\" .";
        assert_eq!(suggest(&format!("{command}\r\n")).as_deref(), Some(command));
        for bad in ["", " \n", "a\rb", "a\u{1b}[8mb", "a\u{202e}b", "a\u{200b}b"] {
            assert_eq!(suggest(bad), None, "{bad:?}");
        }
        assert_eq!(suggest(&"a".repeat(MAX_COMMAND + 1)), None);
        std::fs::remove_file(&file).unwrap();
        std::os::unix::fs::symlink("/etc/hostname", &file).unwrap();
        assert_eq!(suggestion(folder.path()), None);
    }

    #[test]
    fn keeps_the_readable_end_of_the_output() {
        let text = "\u{1b}[31mred\u{1b}[0m\r\nstep 1\rstep 2\ndone\u{7}\n";
        assert_eq!(last_part(text.as_bytes()), "red\nstep 2\ndone");
        let long = "é line\n".repeat(2000);
        let part = last_part(long.as_bytes());
        assert!(part.len() <= KEPT_OUTPUT && part.starts_with("é line\n"));
    }
}
