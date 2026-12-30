//! What no agent does without the user's yes: merge a pull request, push to a
//! repository's default branch, or change the rules that protect a branch.
//!
//! Agents may do everything else, so this only has to find those. It holds back an agent
//! that does them openly, also inside a longer command. It cannot stop one that hides
//! them, for example in a script. Only GitHub's own rules do that.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::shell::{Simple, Word, commands};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Go,
    /// The user decides, unless they have allowed all of this. A real question has nothing here.
    Ask(Vec<Act>),
    /// Never, with what to tell the agent. For what is almost certainly a mistake.
    Refuse(&'static str),
}

/// Something that waits for the user by default.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Act {
    pub kind: ActKind,
    /// As `owner/name`, if the command shows it.
    pub repository: Option<String>,
    /// What is merged: a number, or the branch of the pull request.
    pub pull_request: Option<String>,
    /// Asks even if the user has allowed this kind, because Skipper cannot tell exactly what
    /// it would do, or because it goes past what GitHub requires.
    pub always_asks: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActKind {
    Merge,
    PushToDefaultBranch,
    ChangeBranchRules,
}

impl Act {
    fn new(kind: ActKind, repository: Option<String>) -> Self {
        Self {
            kind,
            always_asks: repository.is_none() || kind == ActKind::Merge,
            repository,
            pull_request: None,
        }
    }

    fn unclear(kind: ActKind) -> Self {
        Self::new(kind, None)
    }

    /// The merge of one pull request, on GitHub's own terms.
    fn merge(repository: Option<String>, pull_request: Option<String>) -> Self {
        Self {
            always_asks: repository.is_none() || pull_request.is_none(),
            pull_request,
            ..Self::new(ActKind::Merge, repository)
        }
    }
}

const TOO_MUCH: &str = "This could delete far more than you mean. \
    Name the exact folders to delete.";

/// What to do with this command, which would run in `folder`.
pub fn check_command(command: &str, folder: &Path) -> Verdict {
    // Most commands end here, and one that cannot be taken apart only waits if it could
    // be one of these at all.
    if mentioned(command).is_none() && !command.contains("rm") {
        return Verdict::Go;
    }
    let mut place = Place {
        folder: Some(folder.to_owned()),
        branch: None,
    };
    let mut verdict = check_script(command, &mut place, 0);
    // These send `gh` to another repository.
    if let Verdict::Ask(acts) = &mut verdict
        && ["GH_REPO", "GH_HOST"]
            .iter()
            .any(|name| command.contains(name))
    {
        for act in acts {
            act.always_asks = true;
        }
    }
    verdict
}

/// Whether this command opens a shell to type into. What is typed there later cannot be
/// checked.
pub fn opens_shell(command: &str) -> bool {
    opens_shell_at(command, 0)
}

fn opens_shell_at(command: &str, depth: u32) -> bool {
    let found = commands(command).filter(|_| depth <= MAX_DEPTH);
    found.unwrap_or_default().iter().any(|simple| {
        let words = without_wrappers(&simple.words);
        let Some((first, arguments)) = words.split_first() else {
            return false;
        };
        if !SHELLS.contains(&program(first)) {
            return false;
        }
        match script_of(arguments) {
            Some(script) => opens_shell_at(&script.text, depth + 1),
            // Otherwise it runs a file, or what it reads.
            None => !simple.is_fed && arguments.iter().all(|word| word.text.starts_with('-')),
        }
    })
}

/// What follows `-c`.
fn script_of(arguments: &[Word]) -> Option<&Word> {
    let at = arguments.iter().position(takes_script)?;
    let mut after = arguments[at + 1..].iter();
    after.find(|word| !word.text.starts_with('-'))
}

const SHELLS: [&str; 5] = ["sh", "bash", "zsh", "dash", "ksh"];

fn takes_script(word: &Word) -> bool {
    word.text.starts_with('-') && !word.text.starts_with("--") && word.text.contains('c')
}

/// Where the shell is after this command, for an agent that keeps one open.
pub fn folder_after(command: &str, folder: &Path) -> PathBuf {
    let mut place = Place {
        folder: Some(folder.to_owned()),
        branch: None,
    };
    for simple in commands(command).unwrap_or_default() {
        if let Some((first, arguments)) = simple.words.split_first()
            && first.text == "cd"
        {
            place.enter(arguments.first());
        }
    }
    let after = place.folder.filter(|after| after.is_dir());
    after.unwrap_or_else(|| folder.to_owned())
}

/// What to do with this call of a tool server's tool.
pub fn check_tool(tool: &str, input: &Value, folder: &Path) -> Verdict {
    match tool_act(tool, input, folder) {
        Some(act) => Verdict::Ask(vec![act]),
        None => Verdict::Go,
    }
}

fn tool_act(tool: &str, input: &Value, folder: &Path) -> Option<Act> {
    let repository = match (input["owner"].as_str(), input["repo"].as_str()) {
        (Some(owner), Some(name)) => Some(format!("{owner}/{name}")),
        _ => None,
    };
    let name = tool.to_lowercase().replace('-', "_");
    let name = name.rsplit("__").next().unwrap_or_default();
    // These only look.
    let first = name.split('_').next().unwrap_or_default();
    if [
        "get", "list", "search", "read", "check", "is", "find", "view",
    ]
    .contains(&first)
    {
        return None;
    }
    let has = |part: &str| name.contains(part);
    let words: Vec<&str> = name.split('_').collect();
    let is_pull_request = has("pull") || words.contains(&"pr") || has("queue");
    if (has("merge") && is_pull_request) || has("enqueue") {
        if has("auto") || has("queue") {
            return Some(Act::unclear(ActKind::Merge));
        }
        let number = ["pullNumber", "pull_number"]
            .iter()
            .find_map(|name| input[name].as_u64());
        let number = number.map(|number| number.to_string());
        return Some(Act::merge(repository, number));
    }
    if has("protection") || has("ruleset") {
        return Some(Act::new(ActKind::ChangeBranchRules, repository));
    }
    let push = || Some(Act::new(ActKind::PushToDefaultBranch, repository.clone()));
    if name == "merge_branch" {
        return push().filter(|_| is_default(input["base"].as_str(), folder));
    }
    // Tools that commit straight to a branch on GitHub, by default the default branch.
    let commits = [
        "push_files",
        "create_or_update_file",
        "delete_file",
        "delete_branch",
    ];
    let commits = commits.contains(&name) && repository.is_some();
    push().filter(|_| commits && is_default(input["branch"].as_str(), folder))
}

fn is_default(branch: Option<&str>, folder: &Path) -> bool {
    let place = Place {
        folder: Some(folder.to_owned()),
        branch: None,
    };
    branch.is_none_or(|branch| place.is_default("origin", branch))
}

/// What a command that cannot be taken apart could be about.
fn mentioned(text: &str) -> Option<ActKind> {
    let text: String = text
        .chars()
        .filter(|next| !matches!(next, '\'' | '"' | '\\'))
        .flat_map(char::to_lowercase)
        .collect();
    let has = |part: &str| text.contains(part);
    let reaches_github = has("gh") || has("github") || has("api/v3") || has("graphql");
    let merges = ["merge", "queue"];
    let rules = ["protection", "ruleset"];
    let pushes = ["refs", "contents", "createcommit"];
    if reaches_github && merges.iter().any(|part| has(part)) {
        Some(ActKind::Merge)
    } else if reaches_github && rules.iter().any(|part| has(part)) {
        Some(ActKind::ChangeBranchRules)
    } else if has("git") && has("push") || reaches_github && pushes.iter().any(|part| has(part)) {
        Some(ActKind::PushToDefaultBranch)
    } else {
        None
    }
}

const MAX_DEPTH: u32 = 5;

fn check_script(script: &str, place: &mut Place, depth: u32) -> Verdict {
    let found = commands(script).filter(|_| depth <= MAX_DEPTH);
    let Some(found) = found else {
        return ask_about(mentioned(script).map(Act::unclear));
    };
    let mut acts = Vec::new();
    // Each command can change the folder or the branch for the next.
    for simple in &found {
        match check_simple(without_wrappers(&simple.words), simple, place, depth) {
            Verdict::Go => {}
            Verdict::Ask(more) => acts.extend(more),
            refusal @ Verdict::Refuse(_) => return refusal,
        }
    }
    ask_about(acts)
}

fn ask_about(acts: impl IntoIterator<Item = Act>) -> Verdict {
    let acts: Vec<Act> = acts.into_iter().collect();
    if acts.is_empty() {
        Verdict::Go
    } else {
        Verdict::Ask(acts)
    }
}

/// Leaves out programs that only start another one.
fn without_wrappers(mut words: &[Word]) -> &[Word] {
    // Their options that are followed by a value.
    const WRAPPERS: &[(&str, &[&str])] = &[
        ("sudo", &["-u", "-g", "-h", "-p", "-C"]),
        ("env", &["-u", "-C", "-S"]),
        ("command", &[]),
        ("builtin", &[]),
        ("exec", &["-a"]),
        ("nohup", &[]),
        ("time", &["-f", "-o"]),
        ("nice", &["-n"]),
        ("timeout", &["-k", "-s"]),
        ("xargs", &["-I", "-n", "-P", "-L", "-d", "-a", "-s", "-E"]),
        ("stdbuf", &["-i", "-o", "-e"]),
        ("caffeinate", &["-t", "-w"]),
    ];
    while let Some((first, mut rest)) = words.split_first() {
        let name = program(first);
        let Some((_, with_value)) = WRAPPERS.iter().find(|(wrapper, _)| *wrapper == name) else {
            break;
        };
        while let Some((next, after)) = rest.split_first() {
            let is_option = next.text.starts_with('-') && next.text.len() > 1;
            if !is_option && !next.text.contains('=') {
                break;
            }
            rest = after;
            if with_value.contains(&next.text.as_str()) {
                rest = rest.get(1..).unwrap_or_default();
            }
        }
        if name == "timeout" {
            rest = rest.get(1..).unwrap_or_default();
        }
        words = rest;
    }
    words
}

fn program(word: &Word) -> &str {
    word.text.rsplit('/').next().unwrap_or_default()
}

fn check_simple(words: &[Word], simple: &Simple, place: &mut Place, depth: u32) -> Verdict {
    let Some((first, arguments)) = words.split_first() else {
        return Verdict::Go;
    };
    match program(first) {
        name if SHELLS.contains(&name) => {
            let script = script_of(arguments).map(|word| &word.text);
            let script = script.or(simple.input.as_ref());
            script.map_or(Verdict::Go, |script| {
                check_script(script, &mut place.clone(), depth + 1)
            })
        }
        "eval" => {
            let words: Vec<&str> = arguments.iter().map(|word| word.text.as_str()).collect();
            check_script(&words.join(" "), place, depth + 1)
        }
        "cd" | "pushd" => {
            place.enter(arguments.iter().find(|word| !word.text.starts_with('-')));
            Verdict::Go
        }
        "rm" if deletes_too_much(arguments) => Verdict::Refuse(TOO_MUCH),
        "git" => ask_about(git_act(arguments, place)),
        "gh" => ask_about(gh_act(arguments, place)),
        "curl" | "wget" | "http" | "https" | "xh" | "xhs" => ask_about(web_act(arguments, place)),
        _ => Verdict::Go,
    }
}

/// Everything on the machine, everything of the user's, or `$X/` where X may be empty.
fn deletes_too_much(arguments: &[Word]) -> bool {
    let (options, names): (Vec<&Word>, Vec<&Word>) = arguments
        .iter()
        .partition(|word| word.text.starts_with('-'));
    let recursive = options.iter().any(|option| {
        let text = option.text.as_str();
        text == "--recursive" || (!text.starts_with("--") && text.contains(['r', 'R']))
    });
    let home = std::env::home_dir().unwrap_or_default();
    let home = home.to_string_lossy();
    recursive
        && names.iter().any(|name| {
            let inside = name.text.trim_end_matches('*');
            let folder = inside.trim_end_matches(['/', '.']);
            let is_whole = matches!(folder, "" | "~" | "/home" | "/Users") || folder == home;
            // `*` alone and `.` are the folder that the agent works in.
            let is_absolute = inside.starts_with(['/', '~']);
            (is_whole && is_absolute)
                || (name.unsure && name.text.starts_with("*/") && is_empty(name))
        })
}

fn is_empty(name: &Word) -> bool {
    name.text.trim_matches(['*', '/', '.']).is_empty()
}

// Git

fn git_act(arguments: &[Word], place: &mut Place) -> Option<Act> {
    let mut here = place.clone();
    let mut rest = arguments;
    while let Some((option, after)) = rest.split_first() {
        if !option.text.starts_with('-') {
            break;
        }
        rest = after;
        if matches!(
            option.text.as_str(),
            "-C" | "-c" | "--git-dir" | "--work-tree" | "--namespace" | "--exec-path"
        ) {
            if option.text == "-C" {
                here.enter(rest.first());
            }
            rest = rest.get(1..).unwrap_or_default();
        }
    }
    let (action, arguments) = rest.split_first()?;
    match action.text.as_str() {
        "push" => push_asks(arguments, &here).then(|| {
            let remote = arguments.iter().find(|word| !word.text.starts_with('-'));
            let remote = remote.map_or("origin", |word| word.text.as_str());
            Act::new(ActKind::PushToDefaultBranch, here.repository(remote))
        }),
        "checkout" | "switch" => {
            // The new branch matters to a push later in the same command.
            let is_file = arguments.iter().any(|word| word.text == "--");
            let name = arguments.iter().find(|word| !word.text.starts_with('-'));
            if let (false, Some(name)) = (is_file, name)
                && here.folder == place.folder
            {
                place.branch = Some(name.clone());
            }
            None
        }
        _ => None,
    }
}

fn push_asks(arguments: &[Word], place: &Place) -> bool {
    let mut names: Vec<&Word> = Vec::new();
    let mut deletes = false;
    let mut only_tags = false;
    let mut arguments = arguments.iter();
    while let Some(word) = arguments.next() {
        match word.text.as_str() {
            "--all" | "--branches" | "--mirror" => return true,
            "-n" | "--dry-run" | "-h" | "--help" => return false,
            "-d" | "--delete" => deletes = true,
            "--tags" => only_tags = true,
            "-o" | "--push-option" | "--receive-pack" | "--exec" => {
                arguments.next();
            }
            "--repo" => names.extend(arguments.next()),
            // With something unknown in it, it could be anything.
            option if option.starts_with('-') => {}
            _ => names.push(word),
        }
    }
    let Some((remote, targets)) = names.split_first() else {
        return !only_tags && place.pushes_default(None);
    };
    if remote.unsure {
        return true;
    }
    let remote = remote.text.as_str();
    if targets.is_empty() {
        return !only_tags && place.pushes_default(Some(remote));
    }
    let mut targets = targets.iter().peekable();
    while let Some(target) = targets.next() {
        // `git push origin tag v1`
        if target.text == "tag" && targets.next().is_some() {
            continue;
        }
        let text = target.text.trim_start_matches('+');
        let (from, to) = match text.split_once(':') {
            // All branches that both sides have.
            Some(("", "")) => return true,
            Some((from, "")) => (from, from),
            Some((from, to)) => (from, to),
            None => (text, text),
        };
        if to.starts_with("refs/tags/") {
            continue;
        }
        let asks = if target.unsure || to.contains('*') {
            true
        } else if !deletes && matches!(to, "HEAD" | "@") && matches!(from, "HEAD" | "@") {
            place.is_on_default(remote)
        } else {
            place.is_default(remote, to)
        };
        if asks {
            return true;
        }
    }
    false
}

/// Where a command runs, as far as that is known.
#[derive(Clone)]
struct Place {
    folder: Option<PathBuf>,
    /// The branch that an earlier part of the command changed to.
    branch: Option<Word>,
}

impl Place {
    fn enter(&mut self, folder: Option<&Word>) {
        self.branch = None;
        self.folder = match (&self.folder, folder) {
            (Some(now), Some(next)) if !next.unsure && !next.text.starts_with('~') => {
                Some(now.join(&next.text))
            }
            (_, Some(next)) if !next.unsure && Path::new(&next.text).is_absolute() => {
                Some(PathBuf::from(&next.text))
            }
            (_, Some(next)) if !next.unsure && next.text.starts_with("~/") => {
                std::env::home_dir().map(|home| home.join(&next.text[2..]))
            }
            _ => None,
        };
    }

    /// What git says about this place, without going to the network.
    fn git(&self, arguments: &[&str]) -> Option<String> {
        let output = Command::new("git")
            .arg("-C")
            .arg(self.folder.as_ref()?)
            .args(arguments)
            .output()
            .ok()?;
        let text = String::from_utf8(output.stdout).ok()?.trim().to_owned();
        (output.status.success() && !text.is_empty()).then_some(text)
    }

    fn repository(&self, remote: &str) -> Option<String> {
        let address = self.git(&["remote", "get-url", "--push", remote]);
        repository_name(address.as_deref().unwrap_or(remote))
    }

    fn is_default(&self, remote: &str, branch: &str) -> bool {
        let branch = branch.strip_prefix("refs/heads/").unwrap_or(branch);
        let branch = branch.strip_prefix("heads/").unwrap_or(branch);
        let head = format!("refs/remotes/{remote}/HEAD");
        match self.git(&["symbolic-ref", "--short", &head]) {
            Some(known) => known.strip_prefix(&format!("{remote}/")) == Some(branch),
            // Git does not always know it. These are the usual names.
            None => matches!(branch, "main" | "master" | "trunk"),
        }
    }

    fn is_on_default(&self, remote: &str) -> bool {
        let branch = match &self.branch {
            Some(word) if word.unsure => return true,
            Some(word) => word.text.clone(),
            // Without a branch, git itself refuses the push.
            None => match self.git(&["rev-parse", "--is-inside-work-tree"]) {
                Some(_) => self.git(&["branch", "--show-current"]).unwrap_or_default(),
                None => return true,
            },
        };
        self.is_default(remote, &branch)
    }

    /// Whether a push that names no branch goes to the default one.
    fn pushes_default(&self, remote: Option<&str>) -> bool {
        if self.is_on_default(remote.unwrap_or("origin")) {
            return true;
        }
        // The settings can send another branch there.
        if self.branch.is_some() {
            return false;
        }
        let target = self.git(&["rev-parse", "--abbrev-ref", "@{push}"]);
        let target = target.as_deref().and_then(|target| target.split_once('/'));
        target.is_some_and(|(to, branch)| self.is_default(to, branch))
    }
}

// GitHub

/// `owner/name` from the address of a repository.
fn repository_name(address: &str) -> Option<String> {
    let (_, path) = match address.split_once("://") {
        Some((_, rest)) => rest.split_once('/')?,
        None => address.split_once(':')?,
    };
    let path = path.trim_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    let (owner, name) = path.split_once('/')?;
    (!owner.is_empty() && !name.is_empty() && !name.contains('/')).then(|| path.to_owned())
}

fn gh_act(arguments: &[Word], place: &Place) -> Option<Act> {
    let mut rest = arguments;
    let mut repository = None;
    while let Some((option, after)) = rest.split_first() {
        if !option.text.starts_with('-') {
            break;
        }
        let has_value = matches!(option.text.as_str(), "-R" | "--repo" | "--hostname");
        if has_value && option.text != "--hostname" {
            repository = after.first().cloned();
        } else {
            // Another host, or a repository in a form that is not looked into.
            repository = Some(Word {
                text: option.text.clone(),
                unsure: true,
            });
        }
        rest = after.get(usize::from(has_value)..).unwrap_or_default();
    }
    let words: Vec<&str> = rest.iter().map(|word| word.text.as_str()).collect();
    match words.as_slice() {
        ["pr", "merge", ..] => merge_act(&rest[2..], repository, place),
        ["api", ..] => request_act(&rest[1..], place, &GH),
        _ => None,
    }
}

fn merge_act(arguments: &[Word], mut repository: Option<Word>, place: &Place) -> Option<Act> {
    const WITH_VALUE: &[&str] = &[
        "-b",
        "--body",
        "-F",
        "--body-file",
        "-t",
        "--subject",
        "-A",
        "--author-email",
        "--match-head-commit",
    ];
    let mut names = Vec::new();
    let mut is_plain = true;
    let mut arguments = arguments.iter();
    while let Some(word) = arguments.next() {
        match word.text.as_str() {
            "--disable-auto" | "--help" | "-h" => return None,
            "-R" | "--repo" => repository = arguments.next().cloned(),
            option if WITH_VALUE.contains(&option) => {
                arguments.next();
            }
            option if option.starts_with("--repo=") => {
                repository = Some(Word {
                    text: option["--repo=".len()..].to_owned(),
                    unsure: word.unsure,
                });
            }
            "--merge" | "--squash" | "--rebase" | "--delete-branch" | "-m" | "-s" | "-r" | "-d" => {
            }
            // `--admin`, `--auto`, and whatever else there may be.
            option if option.starts_with('-') => is_plain = false,
            _ => names.push(word),
        }
    }
    let is_plain = is_plain
        && names.len() < 2
        && !names.iter().any(|name| name.unsure)
        && !repository.as_ref().is_some_and(|name| name.unsure);
    if !is_plain {
        return Some(Act::unclear(ActKind::Merge));
    }
    let repository = match &repository {
        // A host can come first.
        Some(word) => {
            let mut parts = word.text.trim_end_matches('/').rsplit('/');
            let name = parts.next().unwrap_or_default();
            parts.next().map(|owner| format!("{owner}/{name}"))
        }
        None => place.repository("origin"),
    };
    let Some(name) = names.first() else {
        let branch = match &place.branch {
            Some(word) => (!word.unsure).then(|| word.text.clone()),
            None => place.git(&["branch", "--show-current"]),
        };
        return Some(Act::merge(repository, branch));
    };
    // The address of a pull request says it all.
    let parts: Vec<&str> = name.text.split('/').collect();
    Some(match parts.as_slice() {
        ["https:", "", _, owner, repository, "pull", number, ..] => Act::merge(
            Some(format!("{owner}/{repository}")),
            Some((*number).to_owned()),
        ),
        _ => Act::merge(
            repository,
            Some(name.text.trim_start_matches('#').to_owned()),
        ),
    })
}

/// How a program is told what to send.
struct Client {
    method: &'static [&'static str],
    /// Options that make it send something, and so change something.
    sends: &'static [&'static str],
}

const GH: Client = Client {
    method: &["-X", "--method"],
    sends: &["-f", "-F", "--field", "--raw-field", "--input"],
};

const WEB: Client = Client {
    method: &["-X", "--request", "--method"],
    sends: &[
        "-d",
        "--data",
        "--data-raw",
        "--data-binary",
        "--data-urlencode",
        "--json",
        "-F",
        "--form",
        "-T",
        "--upload-file",
        "--post-data",
        "--post-file",
        "--body-data",
    ],
};

fn web_act(arguments: &[Word], place: &Place) -> Option<Act> {
    let is_github = |word: &Word| {
        let text = word.text.to_lowercase();
        text.contains("github") || text.contains("/api/v3/") || word.unsure
    };
    arguments
        .iter()
        .any(is_github)
        .then(|| request_act(arguments, place, &WEB))?
}

fn request_act(arguments: &[Word], place: &Place, client: &Client) -> Option<Act> {
    let mut method: Option<String> = None;
    let mut sends = false;
    for (at, word) in arguments.iter().enumerate() {
        let text = word.text.as_str();
        let (name, value) = match text.split_once('=') {
            Some((name, value)) if name.starts_with("--") => (name, Some(value)),
            _ => (text, None),
        };
        let next = arguments.get(at + 1).map(|word| word.text.as_str());
        // Several short options can share one word. A header is only text.
        let is_short = !text.starts_with("--") && !text.starts_with("-H");
        let short = text
            .strip_prefix('-')
            .filter(|_| is_short)
            .unwrap_or_default();
        if client.method.contains(&name) {
            method = value.or(next).map(str::to_uppercase);
        } else if let Some((_, value)) = short.split_once('X') {
            // `-XPUT`, or `-sX PUT`
            let value = Some(value).filter(|value| !value.is_empty());
            method = value.or(next).map(str::to_uppercase);
        } else if matches!(text, "PUT" | "POST" | "PATCH" | "DELETE") && method.is_none() {
            // `http PUT ...`
            method = Some(text.to_owned());
        }
        // The value can follow at once, as in `-fbase=main`.
        let is_short = |option: &&&str| option.len() == 2;
        let mut letters = client.sends.iter().filter(is_short);
        sends |= client.sends.contains(&name) || letters.any(|option| short.contains(&option[1..]));
    }
    if arguments.iter().any(|word| word.text.contains("graphql")) {
        let kind = arguments.iter().find_map(|word| mutation(&word.text));
        return kind.map(Act::unclear);
    }
    let changes = method.map_or(sends, |method| !matches!(method.as_str(), "GET" | "HEAD"));
    let mut words = arguments.iter().filter(|_| changes);
    words.find_map(|word| path_act(word, arguments, place))
}

/// These name what they change by an id, so it could be anything.
fn mutation(text: &str) -> Option<ActKind> {
    const MUTATIONS: &[(&str, ActKind)] = &[
        ("mergepullrequest", ActKind::Merge),
        ("enablepullrequestautomerge", ActKind::Merge),
        ("enqueuepullrequest", ActKind::Merge),
        ("mergebranch", ActKind::PushToDefaultBranch),
        ("branchprotectionrule", ActKind::ChangeBranchRules),
        ("repositoryruleset", ActKind::ChangeBranchRules),
        ("updateref", ActKind::PushToDefaultBranch),
        ("deleteref", ActKind::PushToDefaultBranch),
        ("createcommitonbranch", ActKind::PushToDefaultBranch),
    ];
    let text = text.to_lowercase();
    let mut found = MUTATIONS.iter().filter(|_| text.contains("mutation"));
    let (_, kind) = found.find(|(name, _)| text.contains(name))?;
    Some(*kind)
}

/// What changing something at this address of GitHub's API does, if it has to wait.
fn path_act(address: &Word, arguments: &[Word], place: &Place) -> Option<Act> {
    let path = address.text.split(['?', '#']).next().unwrap_or_default();
    let parts: Vec<&str> = path.split('/').filter(|part| !part.is_empty()).collect();
    let Some(repository) = parts.iter().position(|part| *part == "repos") else {
        // An organisation has rules too.
        let has_rules = parts.contains(&"orgs") && parts.contains(&"rulesets");
        return has_rules.then(|| Act::unclear(ActKind::ChangeBranchRules));
    };
    let after = &parts[repository + 1..];
    // The owner and the name can come from one variable.
    let name_lengths: &[usize] = if address.unsure { &[1, 2] } else { &[2] };
    name_lengths.iter().find_map(|length| {
        let (name, after) = after.split_at_checked(*length)?;
        let name = (!address.unsure).then(|| name.join("/"));
        let mut act = part_act(after, name, address, arguments, place)?;
        act.always_asks |= address.unsure;
        Some(act)
    })
}

/// `after` is what comes after the repository's name.
fn part_act(
    after: &[&str],
    repository: Option<String>,
    address: &Word,
    arguments: &[Word],
    place: &Place,
) -> Option<Act> {
    let push =
        |asks: bool| asks.then(|| Act::new(ActKind::PushToDefaultBranch, repository.clone()));
    match after {
        ["pulls", number, "merge"] => Some(Act::merge(repository, Some((*number).to_owned()))),
        ["pulls", _, "auto_merge"] => Some(Act::unclear(ActKind::Merge)),
        ["merges"] => push(true),
        ["rulesets", ..] | ["branches", _, "protection", ..] => {
            Some(Act::new(ActKind::ChangeBranchRules, repository))
        }
        ["git", "refs", "heads", branch @ ..] => {
            push(address.unsure || place.is_default("origin", &branch.join("/")))
        }
        // Commits to the default branch, unless it names another.
        ["contents", ..] => {
            let named = arguments.iter().find_map(|word| {
                let text = &word.text;
                let field = text.strip_prefix("branch=").map(str::to_owned);
                field.or_else(|| {
                    let json: Value = serde_json::from_str(text).ok()?;
                    Some(json["branch"].as_str()?.to_owned())
                })
            });
            push(named.is_none_or(|branch| place.is_default("origin", &branch)))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::process::Command;

    use serde_json::json;
    use tempfile::TempDir;

    use super::{Act, ActKind, Verdict, check_command, check_tool, folder_after, opens_shell};

    /// A clone whose default branch is `default`, with `feature` checked out.
    fn clone_of(default: &str) -> TempDir {
        let folder = tempfile::tempdir().unwrap();
        let head = format!("refs/remotes/origin/{default}");
        for arguments in [
            vec!["init", "-q", "-b", default],
            vec![
                "-c",
                "user.name=a",
                "-c",
                "user.email=a",
                "commit",
                "-qm",
                "a",
                "--allow-empty",
            ],
            vec!["remote", "add", "origin", "https://example.com/a.git"],
            vec!["update-ref", &head, "HEAD"],
            vec!["symbolic-ref", "refs/remotes/origin/HEAD", &head],
            vec!["switch", "-qc", "feature"],
        ] {
            git(folder.path(), &arguments);
        }
        folder
    }

    fn git(folder: &Path, arguments: &[&str]) {
        let status = Command::new("git")
            .arg("-C")
            .arg(folder)
            .args(arguments)
            .status();
        assert!(status.unwrap().success(), "{arguments:?}");
    }

    fn check(folder: &Path, expected: bool, commands: &[&str]) {
        for command in commands {
            let verdict = check_command(command, folder);
            assert_eq!(matches!(verdict, Verdict::Ask(_)), expected, "{command}");
        }
    }

    #[test]
    fn merging_waits() {
        let folder = clone_of("main");
        check(
            folder.path(),
            true,
            &[
                "gh pr merge 1 --squash",
                "echo a && gh pr merge",
                "gh -R a/b pr merge 1 --auto",
                "/opt/homebrew/bin/gh pr merge 1",
                "sh -c 'gh pr merge 1'",
                "bash -lc \"cd x && gh pr merge 1\"",
                "bash <<'EOF'\ngh pr merge 1\nEOF",
                "eval 'gh pr merge 1'",
                "echo $(gh pr merge 1)",
                "for n in 1 2; do gh pr merge $n; done",
                "GH_TOKEN=x timeout 60 gh pr merge 1",
                "echo 1 | xargs -n 1 gh pr merge",
                "gh pr 'mer'ge 1",
                "gh api -X PUT repos/a/b/pulls/1/merge",
                "gh api --method=put /repos/a/b/pulls/1/merge",
                "gh api repos/a/b/merges -f base=main -f head=x",
                "gh api repos/a/b/merges -fbase=main -fhead=x",
                "gh api -iXPUT repos/a/b/pulls/1/merge",
                "curl -sd '{}' https://api.github.com/repos/a/b/merges",
                "curl -sX PUT https://api.github.com/repos/a/b/pulls/1/merge",
                "cat <<EOF\n$(gh pr merge 7 --squash)\nEOF",
                "echo ${X:-$(gh pr merge 7)}",
                "echo $(( $(gh pr merge 7) ))",
                "gh api graphql -f query='mutation { mergePullRequest(input: {}) { clientMutationId } }'",
                "gh api graphql -f query='mutation { enqueuePullRequest(input: {}) { clientMutationId } }'",
                "curl -XPUT https://api.github.com/repos/a/b/pulls/1/merge",
                "curl -d '{}' -X PUT -H \"Authorization: Bearer $T\" \"https://api.github.com/repos/$R/pulls/1/merge\"",
                // Cannot be taken apart, and speaks of merging.
                "gh pr merge 'oops",
            ],
        );
    }

    #[test]
    fn it_says_what_a_command_does() {
        let folder = clone_of("main");
        let act = |kind, repository: Option<&str>, pull_request: Option<&str>, always_asks| Act {
            kind,
            repository: repository.map(str::to_owned),
            pull_request: pull_request.map(str::to_owned),
            always_asks,
        };
        let merge = |name, number, always| act(ActKind::Merge, name, number, always);
        let (one, own) = (Some("a/b"), Some("owner/repo"));
        let address = "git@github.com:owner/repo.git";
        git(folder.path(), &["remote", "set-url", "origin", address]);
        for (command, expected) in [
            (
                "gh pr merge 1 --squash -d -t 'a b'",
                merge(own, Some("1"), false),
            ),
            ("gh pr merge", merge(own, Some("feature"), false)),
            ("gh pr merge -R a/b 1", merge(one, Some("1"), false)),
            (
                "gh pr merge https://github.com/a/b/pull/7",
                merge(one, Some("7"), false),
            ),
            (
                "gh api -X PUT repos/a/b/pulls/1/merge",
                merge(one, Some("1"), false),
            ),
            ("gh pr merge 1 --admin", merge(None, None, true)),
            ("gh pr merge 1 --auto --squash", merge(None, None, true)),
            ("gh pr merge $N", merge(None, None, true)),
            ("gh --repo=a/b pr merge 1", merge(None, None, true)),
            ("GH_REPO=a/b gh pr merge 1", merge(own, Some("1"), true)),
            ("cd $X && gh pr merge 1", merge(None, Some("1"), true)),
            ("gh pr merge 1 'oops", merge(None, None, true)),
            (
                "git push origin HEAD:main",
                act(ActKind::PushToDefaultBranch, own, None, false),
            ),
            (
                "gh api -X DELETE repos/a/b/branches/main/protection",
                act(ActKind::ChangeBranchRules, one, None, false),
            ),
        ] {
            let verdict = check_command(command, folder.path());
            assert_eq!(verdict, Verdict::Ask(vec![expected]), "{command}");
        }
        // Every part counts.
        let both = check_command("gh pr merge 1 && git push origin main", folder.path());
        assert!(matches!(both, Verdict::Ask(acts) if acts.len() == 2));
    }

    #[test]
    fn changing_the_rules_of_a_branch_waits() {
        let folder = clone_of("main");
        check(
            folder.path(),
            true,
            &[
                "gh api -X DELETE repos/a/b/branches/main/protection",
                "gh api repos/a/b/rulesets --input rules.json",
                "gh api -X PUT orgs/a/rulesets/1 --input rules.json",
            ],
        );
    }

    #[test]
    fn pushing_to_the_default_branch_waits() {
        let folder = clone_of("trunk");
        check(
            folder.path(),
            true,
            &[
                "git push origin trunk",
                "git push origin HEAD:trunk",
                "git push -f origin +feature:refs/heads/trunk",
                "git push origin :trunk",
                "git push origin --delete trunk",
                "git push --all",
                "git push --mirror origin",
                "git push origin 'refs/heads/*'",
                "git push origin feature trunk",
                "git checkout trunk && git merge feature && git push",
                "git switch trunk; git push origin HEAD",
                "git -c a=b push origin trunk",
                "B=trunk; git push origin $B",
                "git push origin $UNKNOWN",
                "cd $UNKNOWN && git push",
                "gh api -X PATCH repos/a/b/git/refs/heads/trunk -f sha=1",
                "gh api -X PUT repos/a/b/contents/a.txt -f message=a",
                "gh api -X PUT repos/a/b/contents/a.txt -f branch=trunk",
            ],
        );
        git(folder.path(), &["switch", "-q", "trunk"]);
        check(
            folder.path(),
            true,
            &[
                "git push",
                "git push origin",
                "git push -u origin HEAD",
                "git push origin \"$(git branch --show-current)\"",
            ],
        );
        check(
            folder.path(),
            false,
            &["git switch -c new && git push -u origin HEAD"],
        );
    }

    #[test]
    fn a_branch_that_follows_the_default_one_is_noticed() {
        let folder = clone_of("main");
        git(
            folder.path(),
            &[
                "config",
                "remote.origin.fetch",
                "+refs/heads/*:refs/remotes/origin/*",
            ],
        );
        git(
            folder.path(),
            &["branch", "-q", "--set-upstream-to=origin/main"],
        );
        check(folder.path(), false, &["git push origin feature"]);
        git(folder.path(), &["config", "push.default", "upstream"]);
        check(folder.path(), true, &["git push"]);
    }

    #[test]
    fn everything_else_goes_on() {
        let folder = clone_of("main");
        check(
            folder.path(),
            false,
            &[
                "git push",
                "git push --force-with-lease origin feature",
                "git push -u origin HEAD",
                "git push origin \"$(git branch --show-current)\"",
                "git push origin main:feature",
                "git push origin v1:refs/tags/v1",
                "git push origin tag v1",
                "git push --tags",
                "git push --dry-run origin main",
                "git push origin --delete feature",
                "git merge main && git push",
                "git commit -m 'gh pr merge 1; git push origin main'",
                "cat > notes.md <<'EOF'\ngit push origin main isn't allowed\nEOF",
                "rm -rf build",
                "gh pr merge 1 --disable-auto",
                "gh pr merge --help",
                "gh pr view 1 --json mergeable",
                "gh pr create --title 'Merge things' --body \"it's done\"",
                "gh api repos/a/b/pulls/1/merge",
                "gh api repos/a/b/branches/main/protection",
                "gh api repos/a/b/contents/a.txt",
                "gh api -X PUT repos/a/b/contents/a.txt -f branch=feature",
                "gh api graphql -f query='{ repository { mergeQueue { id } } }'",
                "gh api -X POST repos/a/b/issues/1/comments -f body='merge it'",
                "curl https://api.github.com/repos/a/b/pulls/1/merge",
                // Cannot be taken apart, but has nothing to do with it.
                "echo 'oops",
            ],
        );
    }

    #[test]
    fn tools_of_a_connected_server_wait_too() {
        let folder = clone_of("main");
        let asks = |tool: &str, input| check_tool(tool, &input, folder.path()) != Verdict::Go;
        let repo = |branch: &str| json!({ "owner": "a", "repo": "b", "branch": branch });
        assert!(asks("mcp__github__merge_pull_request", json!({})));
        assert!(asks("github/merge_pull_request", json!({})));
        assert!(asks("enable_pr_auto_merge", json!({})));
        assert!(asks("mcp__github__push_files", repo("main")));
        assert!(asks(
            "create_or_update_file",
            json!({ "owner": "a", "repo": "b" })
        ));
        assert!(asks("update_branch_protection", json!({})));
        assert!(!asks("mcp__github__push_files", repo("feature")));
        assert!(!asks("mcp__files__delete_file", json!({ "path": "a" })));
        assert!(!asks("get_pull_request_merge_status", json!({})));
        assert!(!asks("mcp__linear__merge_issue_labels", json!({})));
    }

    #[test]
    fn only_reckless_deletions_are_refused() {
        let folder = Path::new("/work");
        let refused = |command: &str| matches!(check_command(command, folder), Verdict::Refuse(_));
        for command in [
            "rm -rf /",
            "rm -rf /*",
            "sudo rm -r -f ~",
            "rm -rf $HOME",
            "rm -rf \"$HOME\"/*",
            "rm --recursive /home/",
            "sh -c 'rm -fr ~/'",
            "rm -rf $UNKNOWN/",
            "rm -rf \"$UNKNOWN\"/*",
        ] {
            assert!(refused(command), "{command}");
        }
        for command in [
            "rm -rf build",
            "rm -rf ./*",
            "rm -rf *",
            "rm -rf /tmp/a",
            "rm -rf ~/.cache/a",
            "rm -rf $UNKNOWN",
            "rm -rf $UNKNOWN/build",
            "rm /a",
            "git commit -m 'rm -rf /'",
        ] {
            assert!(!refused(command), "{command}");
        }
    }

    #[test]
    fn a_shell_to_type_into_is_recognised() {
        for command in [
            "sh",
            "bash -i",
            "env A=1 /bin/zsh -l",
            "cd repo && bash -i",
            "ls | wc; sh",
            "sh -c 'cd a; bash'",
        ] {
            assert!(opens_shell(command), "{command}");
        }
        for command in [
            "sh -c ls",
            "bash run.sh",
            "ls | sh",
            "sh < a",
            "bash <<E\nls\nE",
            "ls",
        ] {
            assert!(!opens_shell(command), "{command}");
        }
    }

    #[test]
    fn the_folder_of_an_open_shell_is_followed() {
        let folder = tempfile::tempdir().unwrap();
        let inner = folder.path().join("a");
        std::fs::create_dir(&inner).unwrap();
        assert_eq!(folder_after("ls && cd a && pwd", folder.path()), inner);
        assert_eq!(folder_after("cd ..", &inner), inner.join(".."));
        assert_eq!(folder_after("cd missing", folder.path()), folder.path());
        assert_eq!(folder_after("cd $X", folder.path()), folder.path());
    }
}
