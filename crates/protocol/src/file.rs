use serde::{Deserialize, Serialize};
use typeshare::typeshare;

use crate::{ChatId, WorktreeId};

/// Whose files to show. Nothing outside its folder can be read or saved, also not
/// through links.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "camelCase")]
pub enum FilesPlace {
    Chat(ChatId),
    Worktree(WorktreeId),
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListFolderQuery {
    pub place: FilesPlace,
    /// Relative to the folder of the place. Empty for that folder itself.
    pub path: String,
}

/// Folders first, then by name.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderContents {
    pub entries: Vec<FolderEntry>,
    /// There are more than the server lists.
    pub has_more: bool,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderEntry {
    pub name: String,
    pub is_folder: bool,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadFileQuery {
    pub place: FilesPlace,
    pub path: String,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "camelCase")]
pub enum FileContent {
    Text(TextFile),
    Binary,
    TooLarge,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextFile {
    pub text: String,
    /// Names exactly this content.
    pub version: String,
}

/// Saves a text file. If it is not the opened version any more, nothing is saved, and the
/// outcome is `fileChanged`.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveFile {
    pub place: FilesPlace,
    pub path: String,
    pub text: String,
    /// The version that was opened. Missing to create a file that is not there yet.
    pub version: Option<String>,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileSaved {
    pub version: String,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileChanged {
    /// The version that is there now. Missing when the file is gone.
    pub version: Option<String>,
}
