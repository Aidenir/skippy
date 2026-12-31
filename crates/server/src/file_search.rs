//! Finds files in a chat's folder while the user types a mention.

use std::path::Path;
use std::time::{Duration, Instant};

use ignore::WalkBuilder;
use skipper_protocol::{FindFilesQuery, FoundFile};

use crate::folders::rank;

const MAX_FILES: u32 = 100;
const MAX_TIME: Duration = Duration::from_millis(500);

/// Leaves out what the repository's own rules leave out. Links are listed but not
/// followed, so nothing outside the folder shows up. Looks on the disk, so do not call
/// it where waiting is a problem.
pub fn find(query: &FindFilesQuery, folder: &Path) -> Vec<FoundFile> {
    let began = Instant::now();
    let text = query.text.trim().to_lowercase();
    let walk = WalkBuilder::new(folder)
        .hidden(false)
        .follow_links(false)
        .parents(false)
        .git_global(false)
        .filter_entry(|entry| entry.file_name() != ".git" && entry.file_name() != "node_modules")
        .build();
    let mut found = Vec::new();
    for entry in walk.take_while(|_| began.elapsed() < MAX_TIME).flatten() {
        let Some(path) = entry
            .path()
            .strip_prefix(folder)
            .ok()
            .and_then(Path::to_str)
        else {
            continue;
        };
        if path.is_empty() {
            continue;
        }
        let lower = path.to_lowercase();
        let name = lower.rsplit('/').next().unwrap_or(&lower);
        // A match in the name counts for more than one across the path.
        let rank = match (rank(name, &text), rank(&lower, &text)) {
            (Some(in_name), _) if in_name < 3 => in_name,
            (_, Some(in_path)) => in_path + 3,
            _ => continue,
        };
        let is_folder = entry.file_type().is_some_and(|kind| kind.is_dir());
        found.push((
            (rank, entry.depth(), path.len(), lower),
            FoundFile {
                path: path.to_owned(),
                is_folder,
            },
        ));
    }
    found.sort_by(|(one, _), (other, _)| one.cmp(other));
    found.truncate(query.limit.clamp(1, MAX_FILES) as usize);
    found.into_iter().map(|(_, file)| file).collect()
}

#[cfg(test)]
mod tests {
    use skipper_protocol::ChatId;

    use super::*;

    #[test]
    fn files_are_found_by_part_of_their_path() {
        let place = tempfile::tempdir().unwrap();
        let folder = place.path().join("chat");
        for file in [
            "src/form.html",
            "src/form/index.ts",
            "tests/old-form.html",
            ".github/checks.yml",
            ".git/form",
            "node_modules/form/index.js",
            "dist/form.js",
        ] {
            let path = folder.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "").unwrap();
        }
        std::fs::write(folder.join(".gitignore"), "dist\n").unwrap();
        std::fs::create_dir_all(place.path().join("outside")).unwrap();
        std::fs::write(place.path().join("outside/form-secret"), "").unwrap();
        std::os::unix::fs::symlink(place.path().join("outside"), folder.join("link")).unwrap();

        let find = |text: &str, limit| -> Vec<String> {
            let query = FindFilesQuery {
                chat_id: ChatId("chat".into()),
                text: text.into(),
                limit,
            };
            let found = find(&query, &folder).into_iter();
            found.map(|file| file.path).collect()
        };
        assert_eq!(
            find("Form", 20),
            [
                "src/form",
                "src/form.html",
                "tests/old-form.html",
                "src/form/index.ts"
            ]
        );
        assert_eq!(find("form", 1), ["src/form"]);
        assert_eq!(find("src/form/", 20), ["src/form/index.ts"]);
        assert_eq!(find("checks", 20), [".github/checks.yml"]);
        assert!(find("secret", 20).is_empty());
        assert!(find("", 20).contains(&"src".to_owned()));
    }
}
