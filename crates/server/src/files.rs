//! Files in the folder of a chat or worktree, for the editor in the app.
//!
//! Every path goes through `cap_std`, which refuses whatever leads outside the folder,
//! also when an agent swaps a folder for a link at that very moment.

use std::io::{self, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};

use anyhow::Result;
use cap_std::ambient_authority;
use cap_std::fs::{Dir, DirEntry, File, OpenOptions, OpenOptionsExt};
use rustix::fs::{Mode, OFlags, openat};
use sha2::{Digest, Sha256};
use skipper_protocol::{
    CommandOutcome, Failure, FailureReason, FileChanged, FileContent, FileSaved, FilesPlace,
    FolderContents, FolderEntry, QueryOutcome, SaveFile, TextFile, WorktreeState,
};

use crate::identity::hex;
use crate::paths::DataDir;
use crate::store::Tx;

const MAX_ENTRIES: usize = 2000;
/// Together with its quotes, this has to fit in one message.
const MAX_BYTES: usize = 1024 * 1024;

/// The folder that a chat or worktree works in.
pub enum FilesFolder {
    /// The user picked it, and it can be a link.
    Picked(PathBuf),
    /// Skipper made it, at this path in the folder of all projects. Agents can write around
    /// it, so a link on the way there is not Skipper's, and is not followed.
    Made { work: PathBuf, path: PathBuf },
}

impl Tx<'_> {
    pub fn files_folder(&self, place: &FilesPlace, dir: &DataDir) -> Result<Option<FilesFolder>> {
        let folder = match place {
            FilesPlace::Chat(id) => match self.chat(id)? {
                Some(chat) if chat.project_id.is_none() => {
                    return Ok(Some(FilesFolder::Picked(chat.folder.into())));
                }
                chat => chat.map(|chat| chat.folder),
            },
            FilesPlace::Worktree(id) => self
                .worktree(id)?
                .filter(|it| matches!(it.state, WorktreeState::Ready | WorktreeState::Kept(_)))
                .map(|worktree| worktree.folder),
        };
        let work = dir.work();
        Ok(folder.and_then(|folder| {
            let path = Path::new(&folder).strip_prefix(&work).ok()?.to_owned();
            Some(FilesFolder::Made { work, path })
        }))
    }

    pub(crate) fn save_file(&self, file: &SaveFile, dir: &DataDir) -> Result<CommandOutcome> {
        let Some(folder) = self.files_folder(&file.place, dir)? else {
            return Ok(CommandOutcome::Failed(no_place()));
        };
        Ok(save(&folder, file).unwrap_or_else(|error| CommandOutcome::Failed(explain(&error))))
    }
}

pub fn list(folder: &FilesFolder, path: &str) -> QueryOutcome {
    match entries(folder, path) {
        Ok(contents) => QueryOutcome::Folder(contents),
        Err(error) => QueryOutcome::Failed(explain(&error)),
    }
}

pub fn read(folder: &FilesFolder, path: &str) -> QueryOutcome {
    let content = open_root(folder)
        .and_then(|root| read_bytes(&root, Path::new(path)))
        .map(content);
    match content {
        Ok(content) => QueryOutcome::File(content),
        Err(error) => QueryOutcome::Failed(explain(&error)),
    }
}

pub fn no_place() -> Failure {
    Failure {
        reason: FailureReason::NotFound,
        message: "That folder is not there any more.".into(),
    }
}

fn open_root(folder: &FilesFolder) -> io::Result<Dir> {
    let (work, path) = match folder {
        FilesFolder::Picked(path) => return Dir::open_ambient_dir(path, ambient_authority()),
        FilesFolder::Made { work, path } => (work, path),
    };
    let flags = OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let mut dir = std::fs::File::open(work)?;
    for part in path {
        dir = openat(&dir, part, flags, Mode::empty())?.into();
    }
    Ok(Dir::from_std_file(dir))
}

fn entries(folder: &FilesFolder, path: &str) -> io::Result<FolderContents> {
    let root = open_root(folder)?;
    let path = Path::new(if path.is_empty() { "." } else { path });
    let dir = root.open_dir(path)?;
    let mut entries = Vec::new();
    for entry in dir.entries()? {
        let entry = entry?;
        // The format has no way to name a file whose name is not text.
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if name == ".git" {
            continue;
        }
        let is_folder = is_folder(&root, &entry, &path.join(&name));
        entries.push(FolderEntry { name, is_folder });
    }
    entries.sort_by_cached_key(|entry| {
        let name = entry.name.to_lowercase();
        (!entry.is_folder, name, entry.name.clone())
    });
    let has_more = entries.len() > MAX_ENTRIES;
    entries.truncate(MAX_ENTRIES);
    Ok(FolderContents { entries, has_more })
}

fn is_folder(root: &Dir, entry: &DirEntry, path: &Path) -> bool {
    match entry.file_type() {
        // Only a link that stays inside the folder can be followed.
        Ok(kind) if kind.is_symlink() => root.metadata(path).is_ok_and(|found| found.is_dir()),
        Ok(kind) => kind.is_dir(),
        Err(_) => false,
    }
}

/// At most one byte more than an editor can open.
fn read_bytes(root: &Dir, path: &Path) -> io::Result<Vec<u8>> {
    let mut options = OpenOptions::new();
    // Without this, opening a pipe waits until something writes to it.
    let flags = OFlags::NONBLOCK.bits() as i32;
    let file = root.open_with(path, options.read(true).custom_flags(flags))?;
    if !file.metadata()?.is_file() {
        return Err(ErrorKind::IsADirectory.into());
    }
    let mut bytes = Vec::new();
    file.take(MAX_BYTES as u64 + 1).read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn content(bytes: Vec<u8>) -> FileContent {
    if bytes.contains(&0) {
        return FileContent::Binary;
    }
    if bytes.len() > MAX_BYTES {
        return FileContent::TooLarge;
    }
    let version = version(&bytes);
    match String::from_utf8(bytes) {
        Ok(text) => FileContent::Text(TextFile { text, version }),
        Err(_) => FileContent::Binary,
    }
}

fn version(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

fn save(folder: &FilesFolder, file: &SaveFile) -> io::Result<CommandOutcome> {
    if file.text.len() > MAX_BYTES {
        return Err(ErrorKind::FileTooLarge.into());
    }
    let root = open_root(folder)?;
    let new = version(file.text.as_bytes());
    let there = match read_bytes(&root, Path::new(&file.path)) {
        Ok(bytes) => Some(version(&bytes)),
        Err(error) if error.kind() == ErrorKind::NotFound => None,
        Err(error) => return Err(error),
    };
    // Also when the app repeats a save whose answer got lost.
    if there.as_ref() == Some(&new) {
        return Ok(CommandOutcome::FileSaved(FileSaved { version: new }));
    }
    if there != file.version {
        return Ok(CommandOutcome::FileChanged(FileChanged { version: there }));
    }
    let bytes = file.text.as_bytes();
    if there.is_some() {
        replace(&root, Path::new(&file.path), bytes)?;
    } else {
        let mut options = OpenOptions::new();
        let mut created = root.open_with(&file.path, options.write(true).create_new(true))?;
        write_all(&mut created, bytes)?;
    }
    Ok(CommandOutcome::FileSaved(FileSaved { version: new }))
}

/// Puts a complete new file in the place of the old one, so that nobody ever reads half
/// a file. A link stays a link, and the file it leads to is replaced.
fn replace(root: &Dir, path: &Path, bytes: &[u8]) -> io::Result<()> {
    let path = root.canonicalize(path)?;
    let mut options = OpenOptions::new();
    // Fails when the file is read-only, which replacing it would ignore.
    let old = root.open_with(&path, options.write(true))?;
    let permissions = old.metadata()?.permissions();
    let beside = path.with_file_name(format!(".skipper-{}", uuid::Uuid::now_v7().simple()));
    let mut options = OpenOptions::new();
    let mut new = root.open_with(&beside, options.write(true).create_new(true).mode(0o600))?;
    let done = write_all(&mut new, bytes)
        .and_then(|()| new.set_permissions(permissions))
        .and_then(|()| root.rename(&beside, root, &path));
    if done.is_err() {
        let _ = root.remove_file(&beside);
    }
    done
}

fn write_all(file: &mut File, bytes: &[u8]) -> io::Result<()> {
    file.write_all(bytes)?;
    file.sync_all()
}

fn explain(error: &io::Error) -> Failure {
    // `cap_std` refuses without asking the system, so there is no system error number.
    let is_outside = error.kind() == ErrorKind::PermissionDenied && error.raw_os_error().is_none();
    let (reason, message) = match error.kind() {
        _ if is_outside => (FailureReason::Invalid, "That leads outside the folder."),
        ErrorKind::NotFound => (FailureReason::NotFound, "That is not there any more."),
        ErrorKind::PermissionDenied => (
            FailureReason::Invalid,
            "The server is not allowed to open or change that.",
        ),
        ErrorKind::IsADirectory => (FailureReason::Invalid, "That is not a file."),
        ErrorKind::NotADirectory => (FailureReason::Invalid, "That is not a folder."),
        ErrorKind::FileTooLarge => (FailureReason::Invalid, "That is too large for the editor."),
        _ => {
            let message = format!("That did not work: {error}.");
            return Failure {
                reason: FailureReason::Internal,
                message,
            };
        }
    };
    Failure {
        reason,
        message: message.into(),
    }
}
