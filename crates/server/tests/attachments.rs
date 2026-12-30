//! Files that are sent with a message, and files that a message mentions.

mod common;

use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use common::{App, Client, TestServer};
use skipper_protocol::{
    Attachment, AttachmentId, AttachmentQuery, ChatId, Command, CommandOutcome, FindFilesQuery,
    MAX_ATTACHMENT_BYTES, MAX_ATTACHMENT_PART_BYTES, Query, QueryOutcome, UploadAttachment,
};

const ID: &str = "0b9f2f0e-7f0e-4c7e-9a52-3f0f5a1c2d3e";

fn attachment(id: &str, size_bytes: u64) -> Attachment {
    Attachment {
        id: AttachmentId(id.into()),
        name: "Screen.png".into(),
        mime_type: "image/png".into(),
        size_bytes,
    }
}

async fn upload(
    client: &mut Client,
    attachment: &Attachment,
    offset: u64,
    part: &[u8],
) -> CommandOutcome {
    let upload = Command::UploadAttachment(UploadAttachment {
        attachment: attachment.clone(),
        offset,
        data: BASE64_STANDARD.encode(part),
    });
    client.command(upload).await
}

async fn part(client: &mut Client, id: &str, offset: u64) -> Option<Vec<u8>> {
    let query = Query::Attachment(AttachmentQuery {
        attachment_id: AttachmentId(id.into()),
        offset,
    });
    match client.query(query).await {
        QueryOutcome::Attachment(part) => Some(BASE64_STANDARD.decode(part.data).unwrap()),
        _ => None,
    }
}

#[tokio::test]
async fn a_file_arrives_in_parts() {
    let mut server = TestServer::start(5);
    let device = server.pair().await;
    let mut client = server.connect(&device, App::default()).await;
    let size = MAX_ATTACHMENT_PART_BYTES + 10;
    let whole: Vec<u8> = (0..size).map(|n| (n % 251) as u8).collect();
    let (first, second) = whole.split_at(MAX_ATTACHMENT_PART_BYTES as usize);
    let file = attachment(ID, size);

    assert_eq!(
        upload(&mut client, &file, 0, first).await,
        CommandOutcome::Done
    );
    // It is not there before all of it is.
    assert_eq!(part(&mut client, ID, 0).await, None);
    let failed = |outcome| matches!(outcome, CommandOutcome::Failed(_));
    assert!(failed(upload(&mut client, &file, 0, first).await));
    assert!(failed(upload(&mut client, &file, 5, second).await));

    server.kill();
    server.restart();
    let mut client = server.connect(&device, App::default()).await;
    let outcome = upload(&mut client, &file, first.len() as u64, second).await;
    assert_eq!(outcome, CommandOutcome::Done);
    assert_eq!(part(&mut client, ID, 0).await.unwrap(), first);
    let rest = part(&mut client, ID, first.len() as u64).await;
    assert_eq!(rest.unwrap(), second);
    assert_eq!(part(&mut client, ID, size).await, None);
}

#[tokio::test]
async fn a_file_cannot_choose_its_place() {
    let server = TestServer::start(5);
    let device = server.pair().await;
    let mut client = server.connect(&device, App::default()).await;
    let named = |name: &str| Attachment {
        name: name.into(),
        ..attachment(ID, 1)
    };
    let of_type = |mime_type: &str| Attachment {
        mime_type: mime_type.into(),
        ..attachment(ID, 1)
    };
    for (file, bytes) in [
        (attachment("../../escaped", 1), &b"x"[..]),
        (attachment("/tmp/escaped", 1), b"x"),
        (attachment(&ID.to_uppercase(), 1), b"x"),
        (attachment(&ID.replace('-', ""), 1), b"x"),
        (attachment(ID, 0), b""),
        (attachment(ID, 1), b"too long"),
        (attachment(ID, MAX_ATTACHMENT_BYTES + 1), b"x"),
        (named("../../escaped"), b"x"),
        (named(""), b"x"),
    ] {
        let outcome = upload(&mut client, &file, 0, bytes).await;
        assert!(matches!(outcome, CommandOutcome::Failed(_)), "{file:?}");
    }
    let files = || {
        let files = std::fs::read_dir(server.data_dir().join("attachments")).unwrap();
        let names = files.map(|file| file.unwrap().file_name().into_string().unwrap());
        names.collect::<Vec<_>>()
    };
    assert!(files().is_empty());

    // An unknown type is fine, but does not show up in the path.
    let outcome = upload(&mut client, &of_type("x/../../../escaped"), 0, b"x").await;
    assert_eq!(outcome, CommandOutcome::Done);
    assert_eq!(files(), [ID]);
}

#[tokio::test]
async fn files_are_found_in_the_chats_folder() {
    let server = TestServer::start(5);
    let device = server.pair().await;
    let mut client = server.connect(&device, App::default()).await;
    let chat = client.create_chat(&server, "fake").await;
    std::fs::write(format!("{}/notes.md", server.folder()), "").unwrap();
    let query = |chat_id| {
        Query::FindFiles(FindFilesQuery {
            chat_id,
            text: "notes".into(),
            limit: 10,
        })
    };
    let QueryOutcome::Files(found) = client.query(query(chat)).await else {
        panic!("no files");
    };
    assert_eq!(found.files.len(), 1);
    assert_eq!(found.files[0].path, "notes.md");
    let outcome = client.query(query(ChatId("nobody".into()))).await;
    assert!(matches!(outcome, QueryOutcome::Failed(_)));
}
