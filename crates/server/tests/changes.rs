//! What changed in a worktree, with real git repositories.

mod common;

use std::path::{Path, PathBuf};

use common::repository::{git, repository};
use skipper_protocol::*;
use skipper_server::changes::{changed_files, file_change};
use tempfile::TempDir;

struct Setting {
    _place: TempDir,
    repository: PathBuf,
    folder: PathBuf,
}

/// A worktree on its own branch, from a main branch with these files.
fn begin(files: &[(&str, &str)]) -> Setting {
    let place = tempfile::tempdir().unwrap();
    let repository = repository(place.path(), "app");
    for (path, text) in files {
        write(&repository, path, text);
    }
    git(&repository, &["add", "."]);
    git(
        &repository,
        &["commit", "-q", "--allow-empty", "-m", "More"],
    );
    git(&repository, &["push", "-q"]);
    let folder = place.path().join("worktree");
    let path = folder.to_str().unwrap();
    git(&repository, &["worktree", "add", "-q", "-b", "topic", path]);
    Setting {
        _place: place,
        repository,
        folder,
    }
}

fn write(folder: &Path, path: &str, content: impl AsRef<[u8]>) {
    let file = folder.join(path);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, content).unwrap();
}

impl Setting {
    fn commit(&self) {
        git(&self.folder, &["add", "."]);
        git(&self.folder, &["commit", "-q", "-m", "Work"]);
    }

    async fn files(&self) -> Vec<ChangedFile> {
        let found = changed_files(&self.repository, &self.folder).await.unwrap();
        assert!(!found.has_more);
        found.files
    }

    /// Such as `M README.md +1 -0`, with a star when it is not committed.
    async fn list(&self) -> Vec<String> {
        let files = self.files().await;
        files.iter().map(describe).collect()
    }

    async fn content(&self, path: &str) -> FileChangeContent {
        let found = file_change(&self.repository, &self.folder, path).await;
        found.unwrap().unwrap().content
    }

    /// The changed lines, with a sign in front.
    async fn lines(&self, path: &str) -> Vec<String> {
        let FileChangeContent::Text(change) = self.content(path).await else {
            panic!("{path} is not shown");
        };
        let lines = change.hunks.iter().flat_map(|hunk| &hunk.lines);
        let changed = lines.filter_map(|line| match line.kind {
            LineKind::Added => Some(format!("+{}", line.text)),
            LineKind::Removed => Some(format!("-{}", line.text)),
            LineKind::Unchanged => None,
        });
        changed.collect()
    }
}

fn describe(file: &ChangedFile) -> String {
    let kind = match file.kind {
        FileChangeKind::Added => "A".to_owned(),
        FileChangeKind::Modified => "M".to_owned(),
        FileChangeKind::Deleted => "D".to_owned(),
        FileChangeKind::Renamed => format!("R {} to", file.old_path.as_ref().unwrap()),
    };
    let count = |lines: Option<u32>| lines.map_or("?".to_owned(), |lines| lines.to_string());
    let star = if file.uncommitted { " *" } else { "" };
    let (added, removed) = (count(file.added_lines), count(file.removed_lines));
    format!("{kind} {} +{added} -{removed}{star}", file.path)
}

#[tokio::test]
async fn unsaved_committed_and_pushed_work_all_count() {
    let set = begin(&[("old.txt", "one\n"), ("kept.txt", "same\n")]);
    assert!(set.list().await.is_empty());

    write(&set.folder, "README.md", "This is app\npushed\n");
    set.commit();
    git(&set.folder, &["push", "-q", "-u", "origin", "topic"]);
    write(&set.folder, "committed.txt", "a\nb\n");
    set.commit();
    write(&set.folder, "committed.txt", "a\nc\n");
    write(&set.folder, "new folder/näw\tfile.txt", "new\n");
    write(&set.folder, "staged.txt", "staged\n");
    git(&set.folder, &["add", "staged.txt"]);
    std::fs::remove_file(set.folder.join("old.txt")).unwrap();
    // The main branch goes on, which is no change of this branch.
    write(&set.repository, "kept.txt", "different\n");
    git(&set.repository, &["commit", "-q", "-a", "-m", "Other work"]);
    git(&set.repository, &["push", "-q"]);

    let status = git(&set.folder, &["status", "--porcelain"]);
    let expected = [
        "M README.md +1 -0",
        "A committed.txt +2 -0 *",
        "A new folder/näw\tfile.txt +1 -0 *",
        "D old.txt +0 -1 *",
        "A staged.txt +1 -0 *",
    ];
    assert_eq!(set.list().await, expected);
    assert_eq!(set.lines("README.md").await, ["+pushed"]);
    assert_eq!(set.lines("committed.txt").await, ["+a", "+c"]);
    assert_eq!(set.lines("new folder/näw\tfile.txt").await, ["+new"]);
    assert_eq!(set.lines("old.txt").await, ["-one"]);
    for path in ["kept.txt", "../app/kept.txt", "*", ""] {
        let found = file_change(&set.repository, &set.folder, path).await;
        assert_eq!(found.unwrap(), None);
    }
    // The agent's own view of its work stays the same.
    assert_eq!(git(&set.folder, &["status", "--porcelain"]), status);
}

#[tokio::test]
async fn renames_are_followed_whether_committed_or_not() {
    let text: String = (0..40).map(|line| format!("line {line}\n")).collect();
    let set = begin(&[("a.txt", &text), ("b.txt", &text.replace("line", "row"))]);
    git(&set.folder, &["mv", "a.txt", "moved.txt"]);
    set.commit();
    std::fs::rename(set.folder.join("b.txt"), set.folder.join("other.txt")).unwrap();
    let changed = text
        .replace("line", "row")
        .replace("row 20\n", "row twenty\n");
    write(&set.folder, "other.txt", changed);

    let expected = ["R a.txt to moved.txt +0 -0", "R b.txt to other.txt +1 -1 *"];
    assert_eq!(set.list().await, expected);
    let nothing = FileChangeContent::Text(TextChange { hunks: Vec::new() });
    assert_eq!(set.content("moved.txt").await, nothing);
    assert_eq!(set.lines("other.txt").await, ["-row 20", "+row twenty"]);
    let FileChangeContent::Text(change) = set.content("other.txt").await else {
        panic!("it is text");
    };
    assert_eq!(
        (change.hunks[0].old_start, change.hunks[0].new_start),
        (18, 18)
    );
    assert_eq!(change.hunks[0].lines.len(), 8);
}

#[tokio::test]
async fn a_folder_in_the_place_of_a_renamed_file_is_not_mixed_up() {
    let text: String = (0..40).map(|line| format!("line {line}\n")).collect();
    let set = begin(&[("a", &text)]);
    git(&set.folder, &["mv", "a", "z"]);
    write(&set.folder, "a/b", "inside\n");
    assert_eq!(set.list().await, ["A a/b +1 -0 *", "R a to z +0 -0 *"]);
    assert!(set.lines("z").await.is_empty());
    assert_eq!(set.lines("a/b").await, ["+inside"]);
}

#[tokio::test]
async fn large_and_binary_files_are_named_but_not_sent() {
    let set = begin(&[("a", "file\n"), ("large.txt", "small\n")]);
    write(&set.folder, "image.png", [0x89, b'P', 0, 1, 2]);
    write(&set.folder, "large.txt", "long line\n".repeat(100_000));
    write(&set.folder, "huge.txt", "long line\n".repeat(2_000_000));
    write(&set.folder, "empty.txt", "");

    let expected = [
        "A empty.txt +0 -0 *",
        "A huge.txt +? -? *",
        "A image.png +? -? *",
        "M large.txt +100000 -1 *",
    ];
    assert_eq!(set.list().await, expected);
    assert_eq!(set.content("image.png").await, FileChangeContent::Binary);
    assert_eq!(set.content("large.txt").await, FileChangeContent::TooLarge);
    assert_eq!(set.content("huge.txt").await, FileChangeContent::TooLarge);
    assert!(set.lines("empty.txt").await.is_empty());
}

#[tokio::test]
async fn unusual_changes_are_shown_for_what_they_are() {
    let set = begin(&[("a", "file\n"), ("link", "text\n"), ("both.txt", "start\n")]);
    // A folder in the place of a file, and a link in the place of another.
    std::fs::remove_file(set.folder.join("a")).unwrap();
    write(&set.folder, "a/b", "inside\n");
    std::fs::remove_file(set.folder.join("link")).unwrap();
    std::os::unix::fs::symlink("a/b", set.folder.join("link")).unwrap();
    // A merge with a conflict.
    write(&set.folder, "both.txt", "mine\n");
    git(&set.folder, &["commit", "-q", "-m", "Mine", "both.txt"]);
    git(&set.folder, &["branch", "-q", "theirs", "HEAD~1"]);
    let tree = git(&set.repository, &["rev-parse", "main"]);
    write(&set.repository, "both.txt", "theirs\n");
    git(&set.repository, &["commit", "-q", "-a", "-m", "Theirs"]);
    assert_ne!(tree, git(&set.repository, &["rev-parse", "main"]));
    let merge = std::process::Command::new("git")
        .arg("-C")
        .arg(&set.folder)
        .args(["merge", "-q", "main"])
        .output();
    assert!(!merge.unwrap().status.success());

    // Settings of the user, and a program that would show differences its own way.
    git(&set.repository, &["config", "diff.external", "false"]);
    git(&set.repository, &["config", "diff.noprefix", "true"]);
    git(&set.repository, &["config", "color.ui", "always"]);
    let expected = [
        "D a +0 -1 *",
        "A a/b +1 -0 *",
        "M both.txt +5 -1 *",
        "M link +1 -1 *",
    ];
    assert_eq!(set.list().await, expected);
    assert_eq!(set.lines("a").await, ["-file"]);
    assert_eq!(set.lines("a/b").await, ["+inside"]);
    assert_eq!(set.lines("link").await, ["-text", "+a/b"]);
    assert_eq!(set.lines("both.txt").await[1], "+<<<<<<< HEAD");

    // What is in the folder does not make the file too large.
    write(&set.folder, "a/large", "long line\n".repeat(100_000));
    assert_eq!(set.lines("a").await, ["-file"]);
}

#[tokio::test]
async fn nothing_in_the_worktree_decides_what_git_does() {
    let set = begin(&[]);
    write(&set.folder, "new.txt", "new\n");
    // Another repository in its place, with a setting that starts a program.
    let ran = set.repository.join("ran");
    std::fs::remove_file(set.folder.join(".git")).unwrap();
    git(&set.folder, &["init", "-q"]);
    let program = format!("touch '{}'; false", ran.display());
    git(&set.folder, &["config", "core.fsmonitor", &program]);
    git(&set.repository, &["config", "core.fsmonitor", &program]);
    assert_eq!(set.list().await, ["A new.txt +1 -0 *"]);
    let unpushed = skipper_server::git::unpushed(&set.repository, &set.folder).await;
    let unpushed = unpushed.unwrap().unwrap();
    assert!(unpushed.message.contains("1 changed file"), "{unpushed:?}");
    assert!(!ran.exists());

    // Or a link to somewhere else.
    let moved = set.folder.with_file_name("moved");
    std::fs::rename(&set.folder, &moved).unwrap();
    std::os::unix::fs::symlink(&moved, &set.folder).unwrap();
    assert!(changed_files(&set.repository, &set.folder).await.is_err());
}

#[tokio::test]
async fn a_repository_that_was_never_pushed_works_too() {
    let set = begin(&[]);
    git(&set.repository, &["remote", "remove", "origin"]);
    for number in 0..1001 {
        write(&set.folder, &format!("files/{number:04}"), "x\n");
    }
    let found = changed_files(&set.repository, &set.folder).await.unwrap();
    assert_eq!((found.files.len(), found.has_more), (1000, true));
    assert_eq!(found.files[999].path, "files/0999");
}

#[tokio::test]
async fn a_snapshot_stands_for_exactly_what_would_get_lost() {
    let set = begin(&[]);
    let look = async || {
        let lost = skipper_server::git::unpushed(&set.repository, &set.folder).await;
        lost.unwrap().unwrap()
    };
    write(&set.folder, "naïve name.txt", "one\n");
    let mut before = look().await;
    assert!(before.snapshot.is_some());
    assert_eq!(look().await, before);

    // Each of these leaves the number of changed files as it is.
    let changes: [&dyn Fn(); 4] = [
        &|| write(&set.folder, "naïve name.txt", "two\n"),
        &|| git(&set.folder, &["add", "."]).clear(),
        &|| {
            git(&set.folder, &["rm", "-q", "--cached", "naïve name.txt"]);
            std::fs::remove_file(set.folder.join("naïve name.txt")).unwrap();
            write(&set.folder, "nested/inside.txt", "one\n");
            git(&set.folder.join("nested"), &["init", "-q"]);
        },
        &|| write(&set.folder, "nested/inside.txt", "two\n"),
    ];
    for (number, change) in changes.iter().enumerate() {
        change();
        let after = look().await;
        assert_eq!(after.message, before.message, "{number}");
        assert_ne!(after.snapshot, before.snapshot, "{number}");
        before = after;
    }

    // Changes inside a submodule are not looked at, so nothing can stand for them.
    let commit = git(&set.folder, &["rev-parse", "HEAD"]);
    let entry = format!("160000,{commit},module");
    git(
        &set.folder,
        &["update-index", "--add", "--cacheinfo", &entry],
    );
    assert_eq!(look().await.snapshot, None);
}
