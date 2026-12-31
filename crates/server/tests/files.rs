//! Opening and saving files from the app.

mod common;

use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::PathBuf;

use common::{App, Client, TestServer};
use skipper_protocol::{
    ChatId, Command, CommandOutcome, FailureReason, FileChanged, FileContent, FilesPlace,
    FolderEntry, ListFolderQuery, Query, QueryOutcome, ReadFileQuery, SaveFile, TextFile,
};

struct Editor {
    client: Client,
    folder: PathBuf,
    place: FilesPlace,
    _server: TestServer,
}

impl Editor {
    async fn open() -> Self {
        let server = TestServer::start(5);
        let device = server.pair().await;
        let mut client = server.connect(&device, App::default()).await;
        let chat = client.create_chat(&server, "fake").await;
        let folder = PathBuf::from(&client.app.chats[&chat].folder).join("code");
        std::fs::create_dir(&folder).unwrap();
        Self {
            client,
            folder,
            place: FilesPlace::Chat(chat),
            _server: server,
        }
    }

    async fn list(&mut self, path: &str) -> QueryOutcome {
        let query = ListFolderQuery {
            place: self.place.clone(),
            path: path.into(),
        };
        self.client.query(Query::ListFolder(query)).await
    }

    async fn read(&mut self, path: &str) -> QueryOutcome {
        let query = ReadFileQuery {
            place: self.place.clone(),
            path: path.into(),
        };
        self.client.query(Query::ReadFile(query)).await
    }

    async fn text(&mut self, path: &str) -> TextFile {
        match self.read(path).await {
            QueryOutcome::File(FileContent::Text(file)) => file,
            other => panic!("no text in {path}: {other:?}"),
        }
    }

    async fn save(&mut self, path: &str, text: &str, version: Option<String>) -> CommandOutcome {
        let save = SaveFile {
            place: self.place.clone(),
            path: path.into(),
            text: text.into(),
            version,
        };
        self.client.command(Command::SaveFile(save)).await
    }

    fn on_disk(&self, name: &str) -> String {
        std::fs::read_to_string(self.folder.join(name)).unwrap()
    }
}

fn saved(outcome: CommandOutcome) -> String {
    match outcome {
        CommandOutcome::FileSaved(saved) => saved.version,
        other => panic!("not saved: {other:?}"),
    }
}

fn read_failed(outcome: QueryOutcome) -> FailureReason {
    match outcome {
        QueryOutcome::Failed(failure) => failure.reason,
        other => panic!("should have failed: {other:?}"),
    }
}

fn save_failed(outcome: CommandOutcome) -> FailureReason {
    match outcome {
        CommandOutcome::Failed(failure) => failure.reason,
        other => panic!("should have failed: {other:?}"),
    }
}

#[tokio::test]
async fn a_file_is_edited_and_saved() {
    let mut editor = Editor::open().await;
    let script = editor.folder.join("run.sh");
    std::fs::write(&script, "echo one\n").unwrap();
    std::fs::set_permissions(&script, PermissionsExt::from_mode(0o750)).unwrap();
    symlink("run.sh", editor.folder.join("link.sh")).unwrap();

    let opened = editor.text("code/run.sh").await;
    assert_eq!(opened.text, "echo one\n");
    let outcome = editor
        .save("code/run.sh", "echo två\n", Some(opened.version))
        .await;
    let version = saved(outcome);
    assert_eq!(editor.on_disk("run.sh"), "echo två\n");
    assert_eq!(editor.text("code/run.sh").await.version, version);

    // Saving through a link changes the file, and leaves the link.
    saved(editor.save("code/link.sh", "three", Some(version)).await);
    assert_eq!(editor.on_disk("run.sh"), "three");
    let link = std::fs::symlink_metadata(editor.folder.join("link.sh")).unwrap();
    assert!(link.is_symlink());
    let mode = std::fs::metadata(&script).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o750);

    saved(editor.save("code/new.txt", "new", None).await);
    assert_eq!(editor.on_disk("new.txt"), "new");
    // Nothing is left of the files that were written on the way.
    assert_eq!(std::fs::read_dir(&editor.folder).unwrap().count(), 3);
}

#[tokio::test]
async fn a_newer_change_is_not_overwritten() {
    let mut editor = Editor::open().await;
    let file = editor.folder.join("notes.txt");
    std::fs::write(&file, "one").unwrap();
    let opened = editor.text("code/notes.txt").await;

    std::fs::write(&file, "from an agent").unwrap();
    let there = editor.text("code/notes.txt").await.version;
    let changed = CommandOutcome::FileChanged(FileChanged {
        version: Some(there.clone()),
    });
    for version in [Some(opened.version.clone()), None] {
        let outcome = editor.save("code/notes.txt", "mine", version).await;
        assert_eq!(outcome, changed);
    }
    assert_eq!(editor.on_disk("notes.txt"), "from an agent");

    // The same text again is fine, and so is saving over what the user has now seen.
    let again = editor
        .save("code/notes.txt", "from an agent", Some(opened.version))
        .await;
    assert_eq!(saved(again), there);
    let version = saved(editor.save("code/notes.txt", "mine", Some(there)).await);

    std::fs::remove_file(&file).unwrap();
    let outcome = editor.save("code/notes.txt", "more", Some(version)).await;
    let gone = CommandOutcome::FileChanged(FileChanged { version: None });
    assert_eq!(outcome, gone);
    assert!(!file.exists());
}

#[tokio::test]
async fn nothing_outside_the_folder_is_reachable() {
    let mut editor = Editor::open().await;
    let outside = tempfile::tempdir().unwrap();
    let secret = outside.path().join("secret");
    std::fs::write(&secret, "secret").unwrap();
    symlink(&secret, editor.folder.join("file-link")).unwrap();
    symlink(outside.path(), editor.folder.join("folder-link")).unwrap();
    symlink("../../..", editor.folder.join("up-link")).unwrap();

    let secret_path = secret.to_str().unwrap().to_owned();
    for path in [
        "../secret",
        "code/../../secret",
        "code/file-link",
        "code/folder-link/secret",
        &secret_path,
    ] {
        assert_eq!(
            read_failed(editor.read(path).await),
            FailureReason::Invalid,
            "{path}"
        );
        let outcome = editor.save(path, "changed", None).await;
        assert_eq!(save_failed(outcome), FailureReason::Invalid, "{path}");
    }
    for path in ["..", "/", "code/folder-link", "code/up-link"] {
        let outcome = editor.list(path).await;
        assert_eq!(read_failed(outcome), FailureReason::Invalid, "{path}");
    }
    let outcome = editor.save("code/folder-link/new", "new", None).await;
    assert_eq!(save_failed(outcome), FailureReason::Invalid);
    assert_eq!(std::fs::read_to_string(&secret).unwrap(), "secret");
    assert_eq!(std::fs::read_dir(outside.path()).unwrap().count(), 1);
}

#[tokio::test]
async fn folders_come_first_and_odd_files_are_only_named() {
    let mut editor = Editor::open().await;
    let folder = editor.folder.clone();
    for name in ["src", ".git", "Docs"] {
        std::fs::create_dir(folder.join(name)).unwrap();
    }
    std::fs::write(folder.join("b.txt"), "").unwrap();
    std::fs::write(folder.join("A.bin"), [0, 1, 2]).unwrap();
    std::fs::write(folder.join("latin.txt"), [b'a', 0xe5]).unwrap();
    std::fs::write(folder.join("large.txt"), "a".repeat(1024 * 1024 + 1)).unwrap();
    symlink("src", folder.join("to-src")).unwrap();
    symlink("nowhere", folder.join("broken")).unwrap();
    symlink("../Docs", folder.join("src/to-docs")).unwrap();
    let pipe = std::process::Command::new("mkfifo")
        .arg(folder.join("pipe"))
        .status();
    assert!(pipe.unwrap().success());

    let QueryOutcome::Folder(found) = editor.list("code").await else {
        panic!("no list");
    };
    let entry = |(name, is_folder): (&str, bool)| FolderEntry {
        name: name.into(),
        is_folder,
    };
    let expected = [
        ("Docs", true),
        ("src", true),
        ("to-src", true),
        ("A.bin", false),
        ("b.txt", false),
        ("broken", false),
        ("large.txt", false),
        ("latin.txt", false),
        ("pipe", false),
    ];
    assert_eq!(found.entries, expected.map(entry));
    assert!(!found.has_more);

    // A link can lead to another folder beside the one that it is in.
    let QueryOutcome::Folder(found) = editor.list("code/src").await else {
        panic!("no list");
    };
    assert_eq!(found.entries, [entry(("to-docs", true))]);

    for (name, expected) in [
        ("A.bin", FileContent::Binary),
        ("latin.txt", FileContent::Binary),
        ("large.txt", FileContent::TooLarge),
    ] {
        let outcome = editor.read(&format!("code/{name}")).await;
        assert_eq!(outcome, QueryOutcome::File(expected), "{name}");
        let outcome = editor.save(&format!("code/{name}"), "text", None).await;
        assert!(matches!(outcome, CommandOutcome::FileChanged(_)), "{name}");
    }
    for path in ["code/pipe", "code/src", ""] {
        let outcome = editor.read(path).await;
        assert_ne!(read_failed(outcome), FailureReason::Internal, "{path}");
    }
    let missing = editor.read("code/nothing").await;
    assert_eq!(read_failed(missing), FailureReason::NotFound);
    let too_large = "a".repeat(1024 * 1024 + 1);
    let outcome = editor.save("code/new.txt", &too_large, None).await;
    assert_eq!(save_failed(outcome), FailureReason::Invalid);

    editor.place = FilesPlace::Chat(ChatId("nobody".into()));
    let outcome = editor.list("").await;
    assert_eq!(read_failed(outcome), FailureReason::NotFound);
}
