//! Files that are sent with a message.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;

use anyhow::{Context, Result};
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use rusqlite::{OptionalExtension, params};
use skipper_protocol::{
    Attachment, AttachmentId, AttachmentPart, AttachmentQuery, CommandOutcome, Failure,
    FailureReason, ItemId, MAX_ATTACHMENT_BYTES, MAX_ATTACHMENT_PART_BYTES, QueryOutcome,
    UploadAttachment,
};

use crate::chats::failed;
use crate::paths::DataDir;
use crate::store::{Tx, to_json};

/// How long a file waits for its message.
const KEPT_MS: u64 = 24 * 60 * 60 * 1000;
/// How many files can wait for a message at once.
const MAX_WAITING: u32 = 100;
pub const MAX_PER_MESSAGE: usize = 20;
const MAX_NAME_CHARS: usize = 200;

/// Agents tell from the end of a name how to read a file. Nothing the client sends
/// becomes part of a path, so only these are used.
const ENDINGS: [(&str, &str); 9] = [
    ("image/png", ".png"),
    ("image/jpeg", ".jpg"),
    ("image/gif", ".gif"),
    ("image/webp", ".webp"),
    ("application/pdf", ".pdf"),
    ("application/json", ".json"),
    ("text/csv", ".csv"),
    ("text/markdown", ".md"),
    ("text/plain", ".txt"),
];

impl DataDir {
    /// Where the server keeps a file. The id is a UUID, which `upload` has checked.
    pub fn attachment(&self, attachment: &Attachment) -> PathBuf {
        let ending = ENDINGS
            .iter()
            .find(|(mime_type, _)| *mime_type == attachment.mime_type)
            .map_or("", |(_, ending)| *ending);
        self.attachments()
            .join(format!("{}{ending}", attachment.id.0))
    }
}

fn invalid(message: &str) -> CommandOutcome {
    failed(FailureReason::Invalid, message)
}

impl Tx<'_> {
    pub(crate) fn upload(
        &self,
        upload: &UploadAttachment,
        dir: &DataDir,
    ) -> Result<CommandOutcome> {
        let attachment = &upload.attachment;
        // The one way of writing it, so that two ids never mean the same file.
        let id = uuid::Uuid::try_parse(&attachment.id.0).map(|id| id.to_string());
        if id.ok().as_ref() != Some(&attachment.id.0) {
            return Ok(invalid("The id of a file has to be a UUID in lower case."));
        }
        if attachment.size_bytes == 0 || attachment.size_bytes > MAX_ATTACHMENT_BYTES {
            return Ok(invalid(
                "A file can have at most 20 MB, and cannot be empty.",
            ));
        }
        let name = &attachment.name;
        if name.is_empty()
            || name.chars().count() > MAX_NAME_CHARS
            || name
                .chars()
                .any(|letter| letter.is_control() || letter == '/')
        {
            return Ok(invalid("That name cannot be used for a file."));
        }
        let part = BASE64_STANDARD.decode(&upload.data).unwrap_or_default();
        let end = upload.offset.saturating_add(part.len() as u64);
        if part.is_empty()
            || part.len() as u64 > MAX_ATTACHMENT_PART_BYTES
            || end > attachment.size_bytes
        {
            return Ok(invalid("That part of the file cannot be read."));
        }
        let known = self.saved_attachment(&attachment.id)?;
        let received = match &known {
            None => 0,
            Some(known) if known.item.is_some() || known.attachment != *attachment => {
                return Ok(invalid("That id belongs to another file."));
            }
            Some(known) => known.received,
        };
        if upload.offset != received {
            return Ok(failed(
                FailureReason::WrongState,
                "The parts of a file have to arrive in order.",
            ));
        }
        if known.is_none() {
            let waiting: u32 = self.sql.query_row(
                "SELECT count(*) FROM attachments WHERE item_id IS NULL",
                [],
                |row| row.get(0),
            )?;
            if waiting >= MAX_WAITING {
                return Ok(invalid("Too many files are waiting for their message."));
            }
        }
        // If the server dies before this is saved, the same part is written again.
        let mut file = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .mode(0o600)
            .open(dir.attachment(attachment))?;
        file.set_len(upload.offset)?;
        file.seek(SeekFrom::Start(upload.offset))?;
        file.write_all(&part)?;
        file.sync_all()?;
        self.run(
            "INSERT INTO attachments (id, created_at, received, value) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (id) DO UPDATE SET received = excluded.received",
            params![
                attachment.id.0,
                self.now as i64,
                end as i64,
                to_json(attachment)?
            ],
        )?;
        Ok(CommandOutcome::Done)
    }

    fn saved_attachment(&self, id: &AttachmentId) -> Result<Option<Saved>> {
        let row = self
            .sql
            .query_row(
                "SELECT value, received, item_id FROM attachments WHERE id = ?1",
                [&id.0],
                |row| {
                    let item: Option<String> = row.get(2)?;
                    Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?, item))
                },
            )
            .optional()?;
        row.map(|(value, received, item)| {
            Ok(Saved {
                attachment: serde_json::from_str(&value)?,
                received: u64::try_from(received)?,
                item: item.map(ItemId),
            })
        })
        .transpose()
    }

    /// The uploaded files for a message, which may carry them already, or nothing if one is missing.
    pub(crate) fn uploaded(
        &self,
        ids: &[AttachmentId],
        carrier: Option<&ItemId>,
    ) -> Result<Option<Vec<Attachment>>> {
        let mut found: Vec<Attachment> = Vec::new();
        for id in ids {
            let saved = self.saved_attachment(id)?;
            let Some(saved) = saved.filter(|saved| {
                (saved.item.is_none() || saved.item.as_ref() == carrier)
                    && saved.received == saved.attachment.size_bytes
                    && found.iter().all(|other| other.id != *id)
            }) else {
                return Ok(None);
            };
            found.push(saved.attachment);
        }
        Ok(Some(found))
    }

    /// A file that is passed on to another chat stays with the message it came with.
    pub(crate) fn attach(&self, item: &ItemId, attachments: &[Attachment]) -> Result<()> {
        for attachment in attachments {
            self.run(
                "UPDATE attachments SET item_id = ?2 WHERE id = ?1 AND item_id IS NULL",
                [&attachment.id.0, &item.0],
            )?;
        }
        Ok(())
    }

    /// Forgets the files that never got a message. Returns them, to delete the files.
    pub fn forget_old_attachments(&self) -> Result<Vec<Attachment>> {
        let before = self.now.saturating_sub(KEPT_MS) as i64;
        let old = self.many(
            "SELECT value FROM attachments WHERE item_id IS NULL AND created_at < ?1",
            [before],
        )?;
        self.run(
            "DELETE FROM attachments WHERE item_id IS NULL AND created_at < ?1",
            [before],
        )?;
        Ok(old)
    }

    /// The whole of a file that has arrived, for the query about its parts.
    pub fn whole_attachment(&self, id: &AttachmentId) -> Result<Option<Attachment>> {
        let saved = self.saved_attachment(id)?;
        let whole = saved.filter(|saved| saved.received == saved.attachment.size_bytes);
        Ok(whole.map(|saved| saved.attachment))
    }
}

struct Saved {
    attachment: Attachment,
    received: u64,
    /// The message that carries it.
    item: Option<ItemId>,
}

/// Reads from the disk, so do not call it where waiting is a problem.
pub fn read_part(
    query: &AttachmentQuery,
    attachment: Option<&Attachment>,
    dir: &DataDir,
) -> Result<QueryOutcome> {
    let Some(attachment) = attachment.filter(|found| query.offset < found.size_bytes) else {
        return Ok(QueryOutcome::Failed(Failure {
            reason: FailureReason::NotFound,
            message: "That file does not exist.".into(),
        }));
    };
    let mut file = File::open(dir.attachment(attachment)).context("a sent file is missing")?;
    file.seek(SeekFrom::Start(query.offset))?;
    let mut part = Vec::new();
    file.take(MAX_ATTACHMENT_PART_BYTES)
        .read_to_end(&mut part)?;
    Ok(QueryOutcome::Attachment(AttachmentPart {
        data: BASE64_STANDARD.encode(part),
    }))
}
