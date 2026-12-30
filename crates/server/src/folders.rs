//! Finds folders on the server while the user types.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use skipper_protocol::{FindFoldersQuery, Folder};

const MAX_FOLDERS: u32 = 100;
const MAX_DEPTH: u32 = 5;
const MAX_TIME: Duration = Duration::from_millis(300);
/// Full of folders that nobody looks for.
const SKIPPED: [&str; 3] = ["node_modules", "target", "Library"];
/// In the home folder of a Mac, looking inside one of these makes macOS ask the user.
const GUARDED: [&str; 7] = [
    "Desktop",
    "Documents",
    "Downloads",
    "Movies",
    "Music",
    "Pictures",
    "Public",
];

/// Replaces a `~` at the start with the home folder.
pub fn expand(folder: &str) -> String {
    match std::env::home_dir() {
        Some(home) => expand_with(folder, &home),
        None => folder.to_owned(),
    }
}

fn expand_with(folder: &str, home: &Path) -> String {
    match folder.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => {
            format!("{}{rest}", home.to_string_lossy())
        }
        _ => folder.to_owned(),
    }
}

/// Looks on the disk, so do not call it where waiting is a problem.
pub fn find(query: &FindFoldersQuery, start: Option<&str>) -> Vec<Folder> {
    let Some(home) = std::env::home_dir() else {
        return Vec::new();
    };
    let finder = Finder {
        start: start.map_or_else(|| home.clone(), PathBuf::from),
        guarded: if cfg!(target_os = "macos") {
            GUARDED.iter().map(|name| home.join(name)).collect()
        } else {
            Vec::new()
        },
        home,
    };
    finder.find(query)
}

struct Finder {
    start: PathBuf,
    home: PathBuf,
    guarded: Vec<PathBuf>,
}

struct Found {
    path: PathBuf,
    name: String,
    is_repository: bool,
    is_link: bool,
}

impl Finder {
    fn find(&self, query: &FindFoldersQuery) -> Vec<Folder> {
        let text = query.text.trim_start();
        let mut found = if text.starts_with(['/', '~']) {
            self.complete(text, query.repositories_only)
        } else if text.is_empty() && !query.repositories_only {
            self.inside(&self.start, false)
        } else {
            self.search(text.trim_end(), query.repositories_only)
        };
        found.truncate(query.limit.clamp(1, MAX_FOLDERS) as usize);
        found
            .into_iter()
            .map(|found| Folder {
                path: found.path.to_string_lossy().into_owned(),
                is_repository: found.is_repository,
            })
            .collect()
    }

    /// Continues a path that is being typed.
    fn complete(&self, text: &str, repositories_first: bool) -> Vec<Found> {
        let text = if text == "~" { "~/" } else { text };
        let path = expand_with(text, &self.home);
        // Someone else's home folder, such as `~name`.
        let Some((parent, start)) = path.rsplit_once('/').filter(|_| path.starts_with('/')) else {
            return Vec::new();
        };
        let parent = if parent.is_empty() { "/" } else { parent };
        let start = start.to_lowercase();
        let mut found = self.inside(Path::new(parent), start.starts_with('.'));
        found.retain(|found| found.name.to_lowercase().starts_with(&start));
        if repositories_first {
            found.sort_by_key(|found| !found.is_repository);
        }
        found
    }

    /// Searches by name below the start folder, a level at a time.
    fn search(&self, text: &str, repositories_only: bool) -> Vec<Found> {
        let began = Instant::now();
        let text = text.to_lowercase();
        let mut found = Vec::new();
        let mut waiting = VecDeque::from([(self.start.clone(), 1)]);
        while let Some((folder, depth)) = waiting.pop_front() {
            if began.elapsed() > MAX_TIME {
                break;
            }
            for inside in self.inside(&folder, false) {
                if SKIPPED.contains(&inside.name.as_str()) {
                    continue;
                }
                let goes_on = !inside.is_repository
                    && !inside.is_link
                    && depth < MAX_DEPTH
                    && !self.guarded.contains(&inside.path);
                if goes_on {
                    waiting.push_back((inside.path.clone(), depth + 1));
                }
                if repositories_only && !inside.is_repository {
                    continue;
                }
                let below = inside.path.strip_prefix(&self.start).ok();
                let name = match below {
                    Some(below) if text.contains('/') => below.to_string_lossy().to_lowercase(),
                    _ => inside.name.to_lowercase(),
                };
                if let Some(rank) = rank(&name, &text) {
                    found.push(((rank, !inside.is_repository, depth), inside));
                }
            }
        }
        // Folders were found in the order of their names, and a stable sort keeps that.
        found.sort_by_key(|(order, _)| *order);
        found.into_iter().map(|(_, found)| found).collect()
    }

    /// The folders in a folder, by name. None if it cannot be read.
    fn inside(&self, folder: &Path, hidden: bool) -> Vec<Found> {
        let Ok(entries) = std::fs::read_dir(folder) else {
            return Vec::new();
        };
        let mut found: Vec<Found> = entries
            .filter_map(|entry| {
                let entry = entry.ok()?;
                let name = entry.file_name().into_string().ok()?;
                let kind = entry.file_type().ok()?;
                let is_link = kind.is_symlink();
                let path = entry.path();
                if name.starts_with('.') && !hidden || !(kind.is_dir() || is_link && path.is_dir())
                {
                    return None;
                }
                Some(Found {
                    is_repository: !self.guarded.contains(&path) && path.join(".git").exists(),
                    path,
                    name,
                    is_link,
                })
            })
            .collect();
        found.sort_by_cached_key(|found| (found.name.to_lowercase(), found.name.clone()));
        found
    }
}

/// How well a name fits what was typed. Lower is better, and `None` does not fit.
pub(crate) fn rank(name: &str, text: &str) -> Option<u8> {
    if name == text {
        return Some(0);
    }
    if name.starts_with(text) {
        return Some(1);
    }
    if name.contains(text) {
        return Some(2);
    }
    // All letters in the right order, such as `wbst` for `website`.
    let mut letters = name.chars();
    text.chars()
        .all(|letter| letters.any(|other| other == letter))
        .then_some(3)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn finder(home: &Path) -> Finder {
        for folder in [
            "code/website/.git",
            "code/website/src/web",
            "code/Web-tools",
            "code/old/website-2/.git",
            "code/node_modules/webpack",
            "Documents/web",
            ".config/web",
        ] {
            std::fs::create_dir_all(home.join(folder)).unwrap();
        }
        std::fs::write(home.join("code/web.txt"), "").unwrap();
        std::os::unix::fs::symlink(home.join("code"), home.join("code/webloop")).unwrap();
        Finder {
            start: home.to_owned(),
            home: home.to_owned(),
            guarded: vec![home.join("Documents")],
        }
    }

    fn names(finder: &Finder, text: &str, repositories_only: bool) -> Vec<String> {
        let query = FindFoldersQuery {
            text: text.into(),
            repositories_only,
            limit: 20,
        };
        let home = finder.home.to_string_lossy().into_owned() + "/";
        let found = finder.find(&query).into_iter();
        found
            .map(|folder| folder.path.strip_prefix(&home).unwrap().to_owned())
            .collect()
    }

    #[test]
    fn a_path_is_completed() {
        let home = tempfile::tempdir().unwrap();
        let finder = finder(home.path());
        let home = home.path().to_str().unwrap();
        for text in ["~", "~/", &format!("{home}/")] {
            assert_eq!(names(&finder, text, false), ["code", "Documents"], "{text}");
        }
        let typed = names(&finder, "~/CODE/we", false);
        // Folders on a Mac also open when their case is wrong.
        assert!(typed.is_empty() || cfg!(target_os = "macos"));
        let typed = names(&finder, "~/code/WE", false);
        assert_eq!(typed, ["code/Web-tools", "code/webloop", "code/website"]);
        let first = &names(&finder, "~/code/we", true)[0];
        assert_eq!(first, "code/website");
        assert_eq!(names(&finder, "~/.c", false), [".config"]);
        for nothing in ["~/missing/", "~someone/", "~/code/website/x"] {
            assert!(names(&finder, nothing, false).is_empty(), "{nothing}");
        }
    }

    #[test]
    fn a_name_is_searched_below_the_start_folder() {
        let home = tempfile::tempdir().unwrap();
        let mut finder = finder(home.path());
        // Neither inside repositories and guarded folders, nor hidden or skipped ones.
        assert_eq!(
            names(&finder, "web", false),
            [
                "code/website",
                "code/old/website-2",
                "code/Web-tools",
                "code/webloop"
            ]
        );
        assert_eq!(names(&finder, "wbst2", false), ["code/old/website-2"]);
        assert_eq!(names(&finder, "old/web", false), ["code/old/website-2"]);
        let repositories = ["code/website", "code/old/website-2"];
        assert_eq!(names(&finder, "", true), repositories);

        finder.start = home.path().join("code");
        let all = ["code/node_modules", "code/old", "code/Web-tools"];
        assert_eq!(names(&finder, "", false)[..3], all);
        finder.start = home.path().join("missing");
        assert!(names(&finder, "web", false).is_empty());
    }

    #[test]
    fn only_the_users_own_home_folder_is_filled_in() {
        let home = Path::new("/home/me");
        for (folder, expected) in [
            ("~", "/home/me"),
            ("~/code", "/home/me/code"),
            ("~other/code", "~other/code"),
            ("/a/~", "/a/~"),
        ] {
            assert_eq!(expand_with(folder, home), expected);
        }
    }
}
