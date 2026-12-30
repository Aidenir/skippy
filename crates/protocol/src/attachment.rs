use serde::{Deserialize, Serialize};
use typeshare::typeshare;

use crate::AttachmentId;

/// A file or image that was sent with a message.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Attachment {
    pub id: AttachmentId,
    /// What the user calls it. It says nothing about where the server keeps it.
    pub name: String,
    pub mime_type: String,
    #[typeshare(serialized_as = "U53")]
    pub size_bytes: u64,
}

/// Uploads a file of at most 20 MiB in one or more parts, in order, before the message that carries it. The
/// server forgets one that no message carries within a day.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UploadAttachment {
    pub attachment: Attachment,
    #[typeshare(serialized_as = "U53")]
    pub offset: u64,
    /// Standard base64, for at most 1 MiB of the file.
    pub data: String,
}

#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AttachmentQuery {
    pub attachment_id: AttachmentId,
    #[typeshare(serialized_as = "U53")]
    pub offset: u64,
}

/// More follows until the offset and the length reach the size of the attachment.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AttachmentPart {
    /// Standard base64.
    pub data: String,
}

pub const MAX_ATTACHMENT_BYTES: u64 = 20 * 1024 * 1024;
pub const MAX_ATTACHMENT_PART_BYTES: u64 = 1024 * 1024;
