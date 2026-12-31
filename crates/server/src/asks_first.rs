//! What no agent does without the user's yes: merge a pull request, push to a
//! repository's default branch, or change the rules that protect a branch.
//!
//! Agents may do everything else, so this only has to find those. It holds back an agent
//! that does them openly, also inside a longer command, and asks about what it cannot
//! follow if that speaks of merging or pushing. It cannot stop an agent that hides them,
//! for example in a script. Only GitHub's own rules do that.
//!
//! What touches Skipper itself waits too, because an agent that pairs a device could
//! answer its own questions.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::shell_words::{Simple, Word, commands};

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
    /// As `owner/name` on github.com, if the command shows it.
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

static DATA: OnceLock<PathBuf> = OnceLock::new();

/// Agents do not get into this data folder without a question, apart from where they work.
pub fn protect(data: &Path) {
    let _ = DATA.set(data.to_owned());
}

/// What to do with this command, which would run in `folder`.
pub fn check_command(command: &str, folder: &Path) -> Verdict {
    let script = Script {
        text: command,
        whole: command,
        depth: 0,
        given: None,
        gives_too_much: false,
        is_carried: false,
    };
    let mut place = Place::new(folder);
    // Git reads settings and its folder from these.
    let names = ["GIT_CONFIG", "GIT_DIR", "GIT_WORK_TREE"];
    place.change(names.iter().any(|name| command.contains(name)));
    let mut verdict = script.check(&mut place);
    // These send `gh` to another repository, or git to another folder.
    let names = ["GH_REPO", "GH_HOST"];
    let elsewhere = names
        .iter()
        .any(|name| command.contains(name) || std::env::var_os(name).is_some());
    if let Verdict::Ask(acts) = &mut verdict
        && elsewhere
    {
        for act in acts {
            act.always_asks = true;
        }
    }
    verdict
}

/// Whether this file is one that agents have to ask about.
pub fn check_file(path: &str, folder: &Path) -> Verdict {
    let word = Word {
        text: path.to_owned(),
        unsure: false,
    };
    if Place::new(folder).names_data(&word) {
        Verdict::Ask(Vec::new())
    } else {
        Verdict::Go
    }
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
            // `sudo -i`
            let mut options = simple.words.iter().map(|word| word.text.as_str());
            return options.next() == Some("sudo") && options.any(|option| option != "-v");
        };
        let name = program(first);
        // These open one unless they get a command.
        if ["su", "script"].contains(&name) {
            return !simple.is_fed && script_of(arguments).is_none();
        }
        if !SHELLS.contains(&name) {
            return false;
        }
        match script_of(arguments) {
            Some(script) => opens_shell_at(&script.text, depth + 1),
            // Otherwise it runs a file, or what it reads.
            None => !simple.is_fed && !runs_a_file(arguments),
        }
    })
}

/// Whether a shell with these arguments gets the name of a script.
fn runs_a_file(arguments: &[Word]) -> bool {
    let with_value = [
        "-O",
        "+O",
        "-o",
        "+o",
        "--rcfile",
        "--init-file",
        "--emulate",
    ];
    let mut arguments = arguments.iter();
    while let Some(word) = arguments.next() {
        let text = word.text.as_str();
        if with_value.contains(&text) {
            arguments.next();
        } else if text.starts_with('-') && !text.starts_with("--") && text.contains('s') {
            // It reads commands, and the rest are their arguments.
            return false;
        } else if !text.starts_with(['-', '+']) {
            return true;
        }
    }
    false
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

/// Where the shell is after this command worked, for an agent that keeps one open.
pub fn folder_after(command: &str, folder: &Path) -> PathBuf {
    let mut place = Place::new(folder);
    // The end of the line changes nothing about whether it worked.
    let command = command.trim_end_matches([';', '\n', ' ']);
    let mut found = commands(command).unwrap_or_default();
    found.retain(|simple| simple.subshells.is_empty());
    for simple in &found {
        let words = simple.words.split_first();
        place.arrive(simple, 0);
        if let Some((first, arguments)) = words
            && matches!(first.text.as_str(), "cd" | "pushd" | "popd")
        {
            place.change_folder(simple, arguments);
        }
    }
    match place.folder {
        None => PathBuf::from(UNKNOWN),
        Some(after) if after.is_dir() => after,
        Some(_) => folder.to_owned(),
    }
}

/// The folder that a command goes to before anything else, if it does not exist. Agents do
/// this when they forget that they are in it already.
pub fn missing_folder(command: &str, folder: &Path) -> Option<String> {
    let found = commands(command)?;
    // Nothing comes before it that could make the folder.
    let first = found.first()?;
    let [name, target] = first.words.as_slice() else {
        return None;
    };
    let is_plain =
        !target.unsure && !target.text.is_empty() && !target.text.starts_with(['-', '~']);
    let is_missing = name.text == "cd" && is_plain && !folder.join(&target.text).exists();
    is_missing.then(|| target.text.clone())
}

/// There can be no such folder, so nothing is taken for granted in it.
const UNKNOWN: &str = "/dev/null/unknown";

/// What to do with this call of a tool server's tool.
pub fn check_tool(tool: &str, input: &Value, folder: &Path) -> Verdict {
    match tool_act(tool, input, folder) {
        // The server behind the tool decides which GitHub it talks to.
        Some(act) => Verdict::Ask(vec![Act {
            always_asks: true,
            ..act
        }]),
        None => Verdict::Go,
    }
}

/// What to do with a script that calls the tools of tool servers as `tools.server.tool()`.
/// What it passes to them is only known once it runs.
pub fn check_script(code: &str) -> Verdict {
    let mut kinds: Vec<ActKind> = script_tools(code)
        .filter_map(|(_, tool)| kind_of(tool))
        .collect();
    if picks_tools_itself(code) {
        let is_name = |letter: char| letter.is_alphanumeric() || "_-".contains(letter);
        kinds.extend(code.split(|letter| !is_name(letter)).filter_map(kind_of));
        // It may put the name together. All of these tools could be GitHub's.
        kinds.extend(mentioned(&format!("gh {code}")));
    }
    let mut acts: Vec<Act> = Vec::new();
    for act in kinds.into_iter().map(Act::unclear) {
        if !acts.contains(&act) {
            acts.push(act);
        }
    }
    ask_about(acts)
}

/// What a tool with this name does in some repository.
fn kind_of(tool: &str) -> Option<ActKind> {
    let input = serde_json::json!({ "owner": "", "repo": "" });
    Some(tool_act(tool, &input, Path::new(UNKNOWN))?.kind)
}

/// The servers and tools that a script names.
pub fn script_tools(code: &str) -> impl Iterator<Item = (&str, &str)> {
    let after = code.match_indices(TOOLS).map(|(at, _)| &code[at..]);
    after.filter_map(|text| {
        let mut names = text.strip_prefix(TOOLS)?.strip_prefix('.')?.splitn(2, '.');
        let server = names.next().filter(|name| name.chars().all(is_letter))?;
        let rest = names.next()?;
        let tool = &rest[..rest.find(|next| !is_letter(next)).unwrap_or(rest.len())];
        (!tool.is_empty() && !server.is_empty()).then_some((server, tool))
    })
}

const TOOLS: &str = "tools";

fn is_letter(letter: char) -> bool {
    letter.is_alphanumeric() || letter == '_' || letter == '$'
}

/// Whether a script gets to a tool in any other way than by its full name. Text in quotes
/// does not count, because that is often a task for another agent.
fn picks_tools_itself(code: &str) -> bool {
    let code = without_quoted(code);
    code.match_indices(TOOLS).any(|(at, _)| {
        let after = &code[at + TOOLS.len()..];
        let is_word = !code[..at].ends_with(is_letter) && !after.starts_with(is_letter);
        let is_called = || {
            let mut rest = after;
            for _ in 0..2 {
                let Some(name) = rest.strip_prefix('.') else {
                    return false;
                };
                let end = name.find(|next| !is_letter(next)).unwrap_or(name.len());
                if end == 0 {
                    return false;
                }
                rest = &name[end..];
            }
            rest.trim_start().starts_with('(')
        };
        is_word && !is_called()
    })
}

/// A quote that does not end on its line is something else, such as an apostrophe.
fn without_quoted(code: &str) -> String {
    let mut kept = String::with_capacity(code.len());
    let mut rest = code;
    while let Some(at) = rest.find(['"', '\'']) {
        let quote = rest.as_bytes()[at];
        kept.push_str(&rest[..at]);
        rest = &rest[at + 1..];
        let mut is_escaped = false;
        let end = rest.bytes().position(|next| {
            let ends = !is_escaped && (next == quote || next == b'\n');
            is_escaped = !is_escaped && next == b'\\';
            ends
        });
        if let Some(end) = end.filter(|end| rest.as_bytes()[*end] == quote) {
            rest = &rest[end + 1..];
        }
        kept.push(' ');
    }
    kept + rest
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
    let is_default = |branch: Option<&str>| {
        let place = Place::new(folder);
        branch.is_none_or(|branch| place.is_default_of(repository.as_deref(), branch))
    };
    if name == "merge_branch" {
        return push().filter(|_| is_default(input["base"].as_str()));
    }
    // Tools that commit straight to a branch on GitHub, by default the default branch.
    let commits = [
        "push_files",
        "create_or_update_file",
        "delete_file",
        "delete_branch",
    ];
    let commits = commits.contains(&name) && repository.is_some();
    push().filter(|_| commits && is_default(input["branch"].as_str()))
}

/// What a command that cannot be taken apart could be about.
fn mentioned(text: &str) -> Option<ActKind> {
    let text = text.replace("\\\n", "");
    let text: String = text
        .chars()
        .filter(|next| !matches!(next, '\'' | '"' | '\\'))
        .flat_map(char::to_lowercase)
        .collect();
    let has = |part: &str| text.contains(part);
    let reaches_github = ["gh", "api/v3", "graphql", "pulls/", "repos/", "rulesets"]
        .iter()
        .any(|part| has(part));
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

/// More than any real command has. Each one can cost a look at the repository.
const MAX_COMMANDS: usize = 200;

/// A command line, or one inside another.
struct Script<'a> {
    text: &'a str,
    /// What the agent asked to run, with everything around this.
    whole: &'a str,
    depth: u32,
    /// Whether something around this holds a merge or a push as text, which this could run.
    is_carried: bool,
    /// What the values of its variables could do, for a command that has an unknown one in
    /// place of what it does.
    given: Option<ActKind>,
    /// Whether one of those values is a folder that must never be deleted.
    gives_too_much: bool,
}

impl Script<'_> {
    fn check(&self, place: &mut Place) -> Verdict {
        let found = commands(self.text).filter(|_| self.depth <= MAX_DEPTH);
        let Some(found) = found.filter(|found| found.len() <= MAX_COMMANDS) else {
            return ask_about(mentioned(self.text).map(Act::unclear));
        };
        let carried = found.iter().any(carries);
        let written: Vec<&str> = found
            .iter()
            .flat_map(|simple| &simple.files)
            .map(file_name)
            .collect();
        let script = Script {
            is_carried: self.is_carried || carried,
            given: found
                .iter()
                .find_map(|simple| vague_act(&simple.given))
                .or(self.given),
            gives_too_much: self.gives_too_much
                || found
                    .iter()
                    .flat_map(|simple| &simple.given)
                    .any(is_too_much),
            ..*self
        };
        let id = place.known.borrow_mut().next_script();
        let mut acts: Vec<Act> = Vec::new();
        let mut is_question = false;
        // What comes later in a loop, or in a function, can matter to what comes before it.
        let rounds = if found.iter().any(|simple| simple.repeats) {
            2
        } else {
            1
        };
        for _ in 0..rounds {
            // Each command can change the folder or the branch for the next.
            let mut subshells: BTreeMap<&[u32], Place> = BTreeMap::new();
            for simple in &found {
                let place = place_of(simple, place, &mut subshells);
                place.arrive(simple, id);
                match script.check_simple(simple, &written, place) {
                    Verdict::Go => {}
                    Verdict::Ask(more) => {
                        is_question |= more.is_empty();
                        for act in more {
                            if !acts.contains(&act) {
                                acts.push(act);
                            }
                        }
                    }
                    refusal @ Verdict::Refuse(_) => return refusal,
                }
            }
        }
        // Permission for the rest is not enough then.
        if is_question {
            return Verdict::Ask(Vec::new());
        }
        ask_about(acts)
    }

    fn inner(&self, text: &str, place: &mut Place) -> Verdict {
        let inner = Script {
            text,
            depth: self.depth + 1,
            ..*self
        };
        inner.check(place)
    }

    fn check_simple(&self, simple: &Simple, written: &[&str], place: &mut Place) -> Verdict {
        let mut all = simple.words.clone();
        fill_in_xargs(&mut all);
        let words = without_wrappers(&all);
        let named = simple.words.iter().chain(&simple.files);
        if place.is_in_data() && !all.is_empty()
            || named.clone().any(|word| place.names_data(word))
            || controls_skipper(words)
        {
            return Verdict::Ask(Vec::new());
        }
        let Some((first, arguments)) = words.split_first() else {
            return ask_about(names_act(&all).map(Act::unclear));
        };
        let name = program(first);
        let wrappers = &all[..all.len() - words.len()];
        // Programs start what some variables say, such as an editor.
        let set = wrappers.iter().filter(|word| word.text.contains('='));
        let set: Vec<Word> = set.chain(&simple.variables).cloned().collect();
        let exported = if EXPORTS.contains(&name) {
            arguments
        } else {
            &[]
        };
        if let Some(kind) = names_act(&set).or_else(|| names_act(exported)) {
            return ask_about([Act::unclear(kind)]);
        }
        let mut elsewhere = place.clone();
        let place = if wrappers.iter().any(sets_folder) {
            elsewhere.folder = None;
            &mut elsewhere
        } else {
            place
        };
        // A file that this very command wrote, or what another program prints.
        let is_written = |word: &Word| written.contains(&file_name(word));
        let could_run_text = || {
            let act = self.is_carried.then(|| mentioned(self.whole)).flatten();
            ask_about(act.map(Act::unclear))
        };
        // The same for one that runs its arguments.
        let could_run_arguments = || {
            let is_unknown = arguments.iter().any(|word| word.unsure);
            match could_run_text() {
                Verdict::Go => ask_about(self.given.filter(|_| is_unknown).map(Act::unclear)),
                verdict => verdict,
            }
        };
        let deletes_too_much = |arguments: &[Word]| {
            let is_given = |name: &Word| self.gives_too_much && name.unsure && is_empty(name);
            deletes(arguments, |name| is_too_much(name) || is_given(name))
        };
        match name {
            _ if first.unsure && deletes_too_much(arguments) => Verdict::Refuse(TOO_MUCH),
            _ if first.unsure => ask_about(vague_act(words).or(self.given).map(Act::unclear)),
            name if SHELLS.contains(&name) || matches!(name, "." | "source") => {
                let script = script_of(arguments).filter(|_| SHELLS.contains(&name));
                if script.is_some_and(|script| script.unsure) || script.is_none() {
                    let is_open = script.is_some()
                        || simple.is_fed && simple.input.is_none()
                        || arguments.iter().any(|word| word.unsure || is_written(word));
                    let verdict = if is_open {
                        could_run_arguments()
                    } else {
                        Verdict::Go
                    };
                    if verdict != Verdict::Go {
                        return verdict;
                    }
                }
                let script = script.map(|word| &word.text).or(simple.input.as_ref());
                script.map_or(Verdict::Go, |script| self.inner(script, &mut place.clone()))
            }
            "eval" => {
                let is_open = arguments.iter().any(|word| word.unsure);
                if is_open && could_run_arguments() != Verdict::Go {
                    return could_run_arguments();
                }
                let words: Vec<&str> = arguments.iter().map(|word| word.text.as_str()).collect();
                self.inner(&words.join(" "), place)
            }
            "cd" | "pushd" | "popd" => {
                place.change_folder(simple, arguments);
                Verdict::Go
            }
            "rm" if deletes_too_much(arguments) => Verdict::Refuse(TOO_MUCH),
            "git" | "gh" => {
                let (act, count) = if name == "git" {
                    (git_act(arguments, place), 1)
                } else {
                    (self.gh_act(arguments, simple, place), 2)
                };
                let given = self.given.filter(|_| has_unknown_action(arguments, count));
                ask_about(act.or(given.map(Act::unclear)))
            }
            "curl" | "wget" | "http" | "https" | "xh" | "xhs" => {
                ask_about(self.web_act(arguments, simple, place))
            }
            "hub" => ask_about(vague_act(arguments).map(Act::unclear)),
            // Its `e` runs a command.
            "sed" | "gsed" => {
                let runs = |word: &&Word| {
                    let text = word.text.to_lowercase();
                    let ends = text.ends_with(['e', '}']) || text.contains("/e;");
                    ends || ["e git", "e gh", "e /"]
                        .iter()
                        .any(|part| text.contains(part))
                };
                let act = arguments
                    .iter()
                    .filter(runs)
                    .find_map(|word| act_in(&word.text));
                ask_about(act.map(Act::unclear))
            }
            name if ONLY_TEXT.contains(&name) => Verdict::Go,
            // Such as `at`, which runs what it reads.
            _ if simple.is_fed && could_run_text() != Verdict::Go => could_run_text(),
            _ if is_written(first) || arguments.iter().any(is_written) && runs_files(name) => {
                could_run_text()
            }
            // Any other program could start what it is given.
            _ => {
                let input = simple.input.as_deref().and_then(act_in);
                ask_about(names_act(words).or(input).map(Act::unclear))
            }
        }
    }
}

/// Programs that do nothing with a merge or a push in their arguments or their input.
const ONLY_TEXT: &[&str] = &[
    "echo", "printf", "cat", "tee", "grep", "egrep", "fgrep", "rg", "ag", "head", "tail", "less",
    "wc", "sort", "uniq", "cut", "tr", "sed", "jq", "ls", "mkdir", "touch", "cp", "mv", "rm",
    "test", "[", "[[", "true", "false", ":", "which", "type", "man", "diff", "base64", "read",
    "export", "local", "declare", "case", "function", "set", "pwd", "return", "exit", "sleep",
];

fn runs_files(name: &str) -> bool {
    let others = [
        "node",
        "ruby",
        "perl",
        "php",
        "deno",
        "bun",
        "osascript",
        "make",
        "expect",
    ];
    name.starts_with("python") || others.contains(&name)
}

/// Whether this holds a merge or a push as text, which something else could run.
fn carries(simple: &Simple) -> bool {
    let words = without_wrappers(&simple.words);
    let is_text = words
        .first()
        .is_none_or(|first| ONLY_TEXT.contains(&program(first)));
    let in_input = simple.input.as_deref().and_then(act_in);
    is_text && (names_act(words).is_some() || in_input.is_some())
}

/// The name that a file would also be started by.
fn file_name(word: &Word) -> &str {
    let text = word.text.as_str();
    text.strip_prefix("./").unwrap_or(text)
}

fn names_act(words: &[Word]) -> Option<ActKind> {
    let words: Vec<&str> = words.iter().map(|word| word.text.as_str()).collect();
    act_in(&words.join(" "))
}

/// A program that merges or pushes, somewhere in this text.
fn act_in(text: &str) -> Option<ActKind> {
    let lower = text.to_lowercase();
    let is_part = |next: char| next.is_ascii_alphanumeric() || matches!(next, '_' | '-');
    let parts: Vec<&str> = lower.split(|next| !is_part(next)).collect();
    let follows = |program: &str, actions: &[&str]| {
        let mut after = parts.iter().skip_while(|part| **part != program);
        after.any(|part| actions.contains(part))
    };
    if follows("gh", &["merge"]) || lower.contains("pulls/") && follows("pulls", &["merge"]) {
        Some(ActKind::Merge)
    } else if follows("git", &["push", "send-pack"]) || parts.contains(&"git-push") {
        Some(ActKind::PushToDefaultBranch)
    } else {
        mutation(text)
    }
}

/// The same for a program that is only known when the command runs.
fn vague_act(words: &[Word]) -> Option<ActKind> {
    let has = |action: &str| words.iter().any(|word| word.text.contains(action));
    let push = has("push").then_some(ActKind::PushToDefaultBranch);
    let merge = has("merge").then_some(ActKind::Merge);
    merge.or(push).or(names_act(words))
}

/// Whether a variable says what git or `gh` does, as in `gh pr $A 5`. That is in the first
/// `count` names.
fn has_unknown_action(arguments: &[Word], count: usize) -> bool {
    let with_value = ["-C", "-c", "-R", "--repo", "--hostname"];
    let mut is_value = false;
    let mut names = arguments.iter().filter(|word| {
        let text = word.text.as_str();
        let is_name = !is_value && !text.starts_with('-');
        is_value = with_value.contains(&text);
        is_name
    });
    names.by_ref().take(count).any(|word| word.unsure)
}

/// Whether this pairs a device with Skipper, or changes the server.
fn controls_skipper(words: &[Word]) -> bool {
    const ACTIONS: &[&str] = &[
        "pair",
        "remove-device",
        "github-account",
        "install",
        "update",
        "uninstall",
    ];
    let is_server = |word: &Word| program(word).starts_with("skipper-server");
    let has_action = |words: &[Word]| {
        let mut words = words.iter();
        words.any(|word| ACTIONS.contains(&word.text.as_str()))
    };
    let Some(first) = words.first() else {
        return false;
    };
    let name = program(first);
    if name == "cargo" {
        // Not its tests, which have such names too.
        let runs = words
            .get(1)
            .is_some_and(|word| word.text == "run" || word.text == "r");
        return runs && words.iter().any(is_server) && has_action(&words[2..]);
    }
    let other = ONLY_TEXT.contains(&name) || matches!(name, "git" | "gh");
    let at = words.iter().position(is_server);
    !other && at.is_some_and(|at| has_action(&words[at + 1..]))
}

/// `xargs` adds words that are not known, at the end or in place of `{}`.
fn fill_in_xargs(words: &mut Vec<Word>) {
    let Some(at) = words.iter().position(|word| program(word) == "xargs") else {
        return;
    };
    let mut marks = vec!["{}".to_owned()];
    for (index, word) in words.iter().enumerate().skip(at) {
        let next = words.get(index + 1).map(|word| word.text.clone());
        match word.text.as_str() {
            "-I" | "-J" => marks.extend(next),
            text => {
                let value = ["--replace=", "-I", "-J"]
                    .iter()
                    .find_map(|option| text.strip_prefix(option));
                marks.extend(value.map(str::to_owned));
            }
        }
    }
    marks.retain(|mark| !mark.is_empty());
    for word in &mut words[at + 1..] {
        for mark in &marks {
            if word.text.contains(mark) && !word.text.starts_with("-I") && word.text != *mark {
                // Unknown also to a shell that gets this as its script.
                word.text = word.text.replace(mark, "${_}");
                word.unsure = true;
            } else if word.text == *mark {
                word.text = "*".to_owned();
                word.unsure = true;
            }
        }
    }
    words.push(Word {
        text: "*".to_owned(),
        unsure: true,
    });
}

/// Where this command runs. A subshell begins where the one around it is.
fn place_of<'a, 'b>(
    simple: &'b Simple,
    place: &'a mut Place,
    subshells: &'a mut BTreeMap<&'b [u32], Place>,
) -> &'a mut Place {
    let all = simple.subshells.as_slice();
    if all.is_empty() {
        return place;
    }
    for length in 1..=all.len() {
        if !subshells.contains_key(&all[..length]) {
            let around = subshells.get(&all[..length - 1]);
            let around = around.unwrap_or(place).clone();
            subshells.insert(&all[..length], around);
        }
    }
    subshells.entry(all).or_insert_with(|| place.clone())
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
        ("setsid", &[]),
        ("doas", &["-u", "-C"]),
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
        // An option that is not in the list can have a value too.
        let is_known = |word: &Word| {
            let name = program(word);
            STARTED.contains(&name) || SHELLS.contains(&name)
        };
        if !rest.first().is_some_and(is_known)
            && let Some(at) = rest.iter().position(is_known)
        {
            rest = &rest[at..];
        }
        words = rest;
    }
    words
}

/// What sets variables for the commands after it.
const EXPORTS: &[&str] = &["export", "declare", "typeset", "local", "readonly"];

/// Whether this option makes `env` or `sudo` start the command in another folder.
fn sets_folder(option: &Word) -> bool {
    let text = option.text.as_str();
    text.starts_with("--chdir")
        || text.starts_with('-') && !text.starts_with("--") && text.contains(['C', 'D'])
}

/// What to look for behind a program that starts another one.
const STARTED: &[&str] = &[
    "git",
    "gh",
    "curl",
    "wget",
    "http",
    "https",
    "xh",
    "xhs",
    "eval",
    "rm",
    "sudo",
    "env",
    "command",
    "exec",
    "nohup",
    "nice",
    "timeout",
    "xargs",
    "stdbuf",
    "skipper-server",
];

fn program(word: &Word) -> &str {
    word.text.rsplit('/').next().unwrap_or_default()
}

/// Everything on the machine, everything of the user's, or `$X/` where X may be empty.
/// Whether this deletes a folder like that, with all that is in it.
fn deletes(arguments: &[Word], is_one: impl Fn(&Word) -> bool) -> bool {
    let (options, names): (Vec<&Word>, Vec<&Word>) = arguments
        .iter()
        .partition(|word| word.text.starts_with('-'));
    let recursive = options.iter().any(|option| {
        let text = option.text.as_str();
        text == "--recursive" || (!text.starts_with("--") && text.contains(['r', 'R']))
    });
    recursive && names.into_iter().any(is_one)
}

fn is_too_much(name: &Word) -> bool {
    let home = std::env::home_dir().unwrap_or_default();
    let inside = name.text.trim_end_matches('*');
    let folder = inside.trim_end_matches(['/', '.']);
    let is_whole =
        matches!(folder, "" | "~" | "/home" | "/Users") || folder == home.to_string_lossy();
    // `*` alone and `.` are the folder that the agent works in.
    let is_absolute = inside.starts_with(['/', '~']);
    (is_whole && is_absolute) || (name.unsure && name.text.starts_with("*/") && is_empty(name))
}

fn is_empty(name: &Word) -> bool {
    name.text.trim_matches(['*', '/', '.']).is_empty()
}

// Git

fn git_act(arguments: &[Word], place: &Place) -> Option<Act> {
    let mut here = place.clone();
    let mut rest = arguments;
    while let Some((option, after)) = rest.split_first() {
        if !option.text.starts_with('-') {
            break;
        }
        rest = after;
        let text = option.text.as_str();
        if text.starts_with("--git-dir") || text.starts_with("--work-tree") {
            here.folder = None;
        }
        let value = rest.first();
        // Git starts what some settings say, such as an editor.
        if text == "-c"
            && let Some(kind) = value.and_then(|setting| act_in(&setting.text))
        {
            return Some(Act::unclear(kind));
        }
        if text == "-c"
            && let Some(setting) = value
            && setting.text.to_lowercase().starts_with("alias")
            && let Some(kind) = vague_act(std::slice::from_ref(setting))
        {
            return Some(Act::unclear(kind));
        }
        if let Some(setting) = text.strip_prefix("--config-env=") {
            here.has_own_settings |= changes_pushes(&Word {
                text: setting.to_owned(),
                unsure: option.unsure,
            });
        }
        if text == "-c" || text == "--config-env" {
            here.has_own_settings |= value.is_none_or(changes_pushes);
        }
        if matches!(
            text,
            "-C" | "-c"
                | "--git-dir"
                | "--work-tree"
                | "--namespace"
                | "--exec-path"
                | "--config-env"
        ) {
            if text == "-C" {
                here.enter(value);
            }
            rest = rest.get(1..).unwrap_or_default();
        }
    }
    let (action, arguments) = rest.split_first()?;
    let names: Vec<&Word> = arguments
        .iter()
        .filter(|word| !word.text.starts_with('-'))
        .collect();
    let has = |options: &[&str]| {
        arguments
            .iter()
            .any(|word| options.contains(&word.text.as_str()))
    };
    let unclear = || Some(Act::unclear(ActKind::PushToDefaultBranch));
    match action.text.as_str() {
        _ if action.unsure => return vague_act(rest).map(Act::unclear),
        "push" => {
            return push_asks(arguments, &here).then(|| {
                let named = names.first().map(|word| word.text.clone());
                let remote = named.or_else(|| here.push_remote());
                let repository = remote.as_ref();
                let repository = repository.and_then(|remote| here.github_repository(remote));
                let repository = repository.filter(|_| !here.is_changed());
                let is_plain = remote.is_some_and(|remote| only_adds(arguments, &remote, &here));
                let mut act = Act::new(ActKind::PushToDefaultBranch, repository);
                act.always_asks |= !is_plain;
                act
            });
        }
        "send-pack" | "http-push" => return unclear(),
        "subtree" if has(&["push"]) => return unclear(),
        // These start other commands.
        "submodule" | "rebase" | "bisect" | "filter-branch" | "config" | "difftool" => {
            let sets_alias = |word: &Word| word.text.to_lowercase().starts_with("alias");
            let alias = rest.iter().position(sets_alias);
            let alias = alias.and_then(|at| vague_act(&rest[at..]));
            if let Some(kind) = names_act(rest).or(alias) {
                return Some(Act::unclear(kind));
            }
        }
        _ => {}
    }
    let sure = |text: &str| Word {
        text: text.to_owned(),
        unsure: false,
    };
    let unknown = Word {
        text: "*".to_owned(),
        unsure: true,
    };
    // The branch matters to a push later in the same command.
    let branch = match action.text.as_str() {
        "checkout" | "switch" => {
            let creates = has(&[
                "-b",
                "-B",
                "-c",
                "-C",
                "--create",
                "--force-create",
                "--orphan",
            ]);
            let follows = has(&["-t", "--track", "--track=direct", "--track=inherit"]);
            match names.first() {
                _ if has(&["--"]) => None,
                Some(name) if creates => Some((*name).clone()),
                Some(name) if follows => {
                    let (_, branch) = name.text.split_once('/').unwrap_or_default();
                    Some(Word {
                        text: branch.to_owned(),
                        unsure: name.unsure || branch.is_empty(),
                    })
                }
                Some(name) if !here.has_branch(&name.text) && here.has_file(&name.text) => None,
                Some(name) => Some((*name).clone()),
                // `git checkout -`, or an option that holds the name.
                None => (!arguments.is_empty()).then_some(unknown),
            }
        }
        "branch" if has(&["-m", "-M", "--move"]) => match names.as_slice() {
            [name] => Some((*name).clone()),
            _ => Some(unknown),
        },
        "branch" => {
            let follows =
                |word: &Word| word.text.starts_with("-u") || word.text.starts_with("--set-up");
            here.change(arguments.iter().any(follows));
            None
        }
        "symbolic-ref" if names.len() > 1 => Some(unknown),
        "stash" if names.first().is_some_and(|name| name.text == "branch") => {
            Some(names.get(1).map_or(unknown, |name| (*name).clone()))
        }
        "rebase" if names.len() > 1 => Some(names.get(1).map_or(sure("*"), |name| (*name).clone())),
        "config" => {
            here.change(names.iter().any(|name| changes_pushes(name)));
            None
        }
        "remote" => {
            let looks = |name: &&Word| matches!(name.text.as_str(), "show" | "get-url" | "prune");
            here.change(names.first().is_some_and(|name| !looks(name)));
            None
        }
        _ => return None,
    };
    if let Some(branch) = branch {
        here.set_branch(branch);
    }
    None
}

/// Settings that send a push somewhere else, or give a command another name.
fn changes_pushes(setting: &Word) -> bool {
    let name = setting.text.to_lowercase();
    let sections = ["remote", "push", "url", "alias", "branch", "include"];
    setting.unsure || sections.iter().any(|section| name.starts_with(section))
}

/// Whether this push can only add commits. One that deletes a branch or throws commits away
/// is more than pushing. Git takes parts of an option's name, so this lists the harmless ones.
fn only_adds(arguments: &[Word], remote: &str, place: &Place) -> bool {
    const HARMLESS: &[&str] = &[
        "-u",
        "--set-upstream",
        "-q",
        "--quiet",
        "-v",
        "--verbose",
        "--progress",
        "--porcelain",
        "--atomic",
    ];
    let setting = |name: &str| place.git(&["config", "--get-all", name]);
    // These can turn a plain push into any other.
    let is_set = setting(&format!("remote.{remote}.push")).is_some()
        || setting(&format!("remote.{remote}.mirror")).is_some()
        || setting("push.default").as_deref() == Some("matching")
        || ["push.recurseSubmodules", "submodule.recurse"]
            .iter()
            .any(|name| {
                // These also push the repositories inside this one.
                setting(name)
                    .is_some_and(|value| !matches!(value.as_str(), "no" | "false" | "check"))
            });
    let is_harmless = |word: &Word| {
        let text = word.text.as_str();
        let takes_away = text.starts_with(['+', ':']) || text.ends_with(':');
        !word.unsure && !takes_away && (!text.starts_with('-') || HARMLESS.contains(&text))
    };
    !is_set && arguments.iter().all(is_harmless)
}

fn push_asks(arguments: &[Word], place: &Place) -> bool {
    let mut names: Vec<&Word> = Vec::new();
    let mut deletes = false;
    let mut only_tags = false;
    let has = |option: &str| arguments.iter().any(|word| word.text == option);
    let is_real = has("--no-dry-run");
    if place.is_changed() || place.folder.is_none() {
        // Unless it does nothing at all.
        return is_real || !(has("-n") || has("--dry-run") || has("--help"));
    }
    let mut arguments = arguments.iter();
    while let Some(word) = arguments.next() {
        match word.text.as_str() {
            "--all" | "--branches" | "--mirror" => return true,
            "--recurse-submodules=on-demand" | "--recurse-submodules=only" => return true,
            "-n" | "--dry-run" if !is_real => return false,
            "-h" | "--help" => return false,
            "-d" | "--delete" => deletes = true,
            "--tags" => only_tags = true,
            "-o" | "--push-option" | "--receive-pack" | "--exec" => {
                arguments.next();
            }
            "--repo" => names.extend(arguments.next()),
            option if option.starts_with("--repo=") || word.unsure => return true,
            option if option.starts_with('-') => {}
            _ => names.push(word),
        }
    }
    let Some((remote, targets)) = names.split_first() else {
        let remote = place.push_remote();
        return !only_tags && remote.is_none_or(|remote| place.pushes_default(&remote));
    };
    if remote.unsure {
        return true;
    }
    let remote = remote.text.as_str();
    if targets.is_empty() {
        return !only_tags && place.pushes_default(remote);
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
        let asks = if target.unsure || to.contains(['*', '?', '[']) {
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
    /// What earlier parts of the command did to repositories. That stays when a subshell ends.
    known: Rc<RefCell<Known>>,
    /// Whether this command comes with settings that matter to a push.
    has_own_settings: bool,
    /// The script and the commands joined with `&&` that this is part of. Nothing if it may
    /// not run.
    chain: Option<(u32, u32)>,
    /// Where the change to this folder is known to have run, if it may not have.
    folder_chain: Option<(u32, u32)>,
}

#[derive(Default)]
struct Known {
    /// The branches that could be checked out, by repository.
    branches: BTreeMap<PathBuf, Branch>,
    /// Whether settings changed, or something in an unknown folder.
    is_changed: bool,
    scripts: u32,
    /// What git said before. Nothing runs during a check, so that stays true.
    answers: BTreeMap<(PathBuf, Vec<String>), Option<String>>,
}

impl Known {
    fn next_script(&mut self) -> u32 {
        self.scripts += 1;
        self.scripts
    }
}

#[derive(Clone)]
struct Branch {
    name: Word,
    /// What it is if the change failed, besides what it was at the start.
    older: Vec<Word>,
    /// Whether it could still be what it was at the start.
    may_be_first: bool,
    /// Where the change is known to have worked.
    chain: Option<(u32, u32)>,
}

fn data_folders() -> impl Iterator<Item = PathBuf> {
    let usual = std::env::home_dir().map(|home| home.join(".skipper"));
    usual.into_iter().chain(DATA.get().cloned())
}

/// Inside Skipper's data, apart from where agents work and the files the user attached.
fn is_data(path: &Path) -> bool {
    // Without looking at the disk, `a/../b` is `b`.
    let mut plain = PathBuf::new();
    for part in path.components() {
        match part {
            Component::ParentDir => {
                plain.pop();
            }
            Component::CurDir => {}
            part => plain.push(part),
        }
    }
    let real = path.canonicalize().ok();
    data_folders().any(|data| {
        let is_open = |path: &Path| {
            ["work", "attachments"]
                .iter()
                .any(|open| path.starts_with(data.join(open)))
        };
        let is_inside = |path: &Path| path.starts_with(&data) && !is_open(path);
        is_inside(&plain) || real.as_deref().is_some_and(is_inside)
    })
}

impl Place {
    fn new(folder: &Path) -> Self {
        Self {
            folder: Some(folder.to_owned()),
            known: Rc::default(),
            has_own_settings: false,
            chain: None,
            folder_chain: None,
        }
    }

    /// Goes on to this command.
    fn arrive(&mut self, simple: &Simple, script: u32) {
        let chain = (script, simple.chain);
        self.chain = (!simple.is_conditional).then_some(chain);
        if self.folder_chain.is_some_and(|known| known != chain) {
            self.folder = None;
            self.folder_chain = None;
        }
    }

    fn change_folder(&mut self, simple: &Simple, arguments: &[Word]) {
        let before = self.folder.clone();
        let is_popd = simple.words.iter().any(|word| word.text == "popd");
        let target = arguments.iter().find(|word| !word.text.starts_with('-'));
        self.enter(target.filter(|_| !is_popd));
        if self.folder == before {
            return;
        }
        if simple.is_conditional {
            self.folder = None;
        } else if simple.follows_and {
            self.folder_chain = Some((self.chain.map_or(0, |(script, _)| script), simple.chain));
        }
    }

    fn is_changed(&self) -> bool {
        self.has_own_settings || self.known.borrow().is_changed
    }

    fn change(&self, changes: bool) {
        self.known.borrow_mut().is_changed |= changes;
    }

    /// The branch that an earlier part of the command changed to here.
    fn branch(&self) -> Option<Branch> {
        if self.known.borrow().branches.is_empty() {
            return None;
        }
        let top = self.top()?;
        self.known.borrow().branches.get(&top).cloned()
    }

    fn is_in_data(&self) -> bool {
        self.folder.as_deref().is_some_and(is_data)
    }

    /// Whether this word is, or holds, a path into Skipper's own data.
    fn names_data(&self, word: &Word) -> bool {
        let text = word.text.as_str();
        // Also in `--option=path` and `if=path`.
        let value = text.split_once('=').map_or(text, |(_, value)| value);
        [text, value].iter().any(|text| {
            let path = match (text.strip_prefix("~/"), std::env::home_dir()) {
                (Some(rest), Some(home)) => home.join(rest),
                _ => PathBuf::from(text),
            };
            let start = self.folder.as_deref().unwrap_or(Path::new("/"));
            !text.is_empty() && !text.contains(char::is_whitespace) && is_data(&start.join(path))
        })
    }

    fn enter(&mut self, folder: Option<&Word>) {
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

    /// The repository around this place.
    fn top(&self) -> Option<PathBuf> {
        self.git(&["rev-parse", "--show-toplevel"])
            .map(PathBuf::from)
    }

    fn set_branch(&self, name: Word) {
        let Some(top) = self.top() else {
            // It could be any repository.
            return self.change(true);
        };
        let (mut older, may_be_first) = match self.branch() {
            Some(known) if self.is_after(&known) => (vec![known.name], false),
            Some(mut known) => {
                known.older.push(known.name);
                (known.older, known.may_be_first)
            }
            None => (Vec::new(), true),
        };
        older.dedup();
        let branch = Branch {
            name,
            older,
            may_be_first,
            chain: self.chain,
        };
        self.known.borrow_mut().branches.insert(top, branch);
    }

    /// Whether this only runs if the change to this branch worked.
    fn is_after(&self, branch: &Branch) -> bool {
        self.chain.is_some() && self.chain == branch.chain
    }

    fn has_branch(&self, name: &str) -> bool {
        let is_in = |place: &str| {
            let name = format!("{place}{name}");
            self.git(&["rev-parse", "--verify", "--quiet", &name])
                .is_some()
        };
        is_in("refs/heads/") || is_in("refs/remotes/origin/")
    }

    fn has_file(&self, name: &str) -> bool {
        let folder = self.folder.as_ref();
        folder.is_some_and(|folder| folder.join(name).exists())
    }

    /// What git says about this place, without going to the network.
    fn git(&self, arguments: &[&str]) -> Option<String> {
        let folder = self.folder.as_ref()?;
        let words = arguments.iter().map(|word| (*word).to_owned()).collect();
        let question = (folder.clone(), words);
        if let Some(answer) = self.known.borrow().answers.get(&question) {
            return answer.clone();
        }
        let output = Command::new("git")
            .arg("-C")
            .arg(folder)
            .args(arguments)
            .output();
        let answer = output.ok().and_then(|output| {
            let text = String::from_utf8(output.stdout).ok()?.trim().to_owned();
            (output.status.success() && !text.is_empty()).then_some(text)
        });
        let answers = &mut self.known.borrow_mut().answers;
        answers.insert(question, answer.clone());
        answer
    }

    /// The repository that a push to this remote goes to, if it is only one.
    fn repository(&self, remote: &str) -> Option<String> {
        let addresses = self.git(&["remote", "get-url", "--push", "--all", remote]);
        let address = addresses.as_deref().unwrap_or(remote);
        repository_name(address).filter(|_| address.lines().count() == 1)
    }

    /// The same, if it is on github.com.
    fn github_repository(&self, remote: &str) -> Option<String> {
        let addresses = self.git(&["remote", "get-url", "--push", "--all", remote]);
        // For a remote, git has already looked at these settings.
        let is_sent_elsewhere = addresses.is_none()
            && self
                .git(&["config", "--get-regexp", r"^url\..*insteadof$"])
                .is_some();
        let is_known = is_on_github(addresses.as_deref().unwrap_or(remote));
        self.repository(remote)
            .filter(|_| is_known && !is_sent_elsewhere)
    }

    /// The repository that `gh` takes when the command names none. It has its own way to
    /// choose between remotes, so this is only known if there is one.
    fn gh_repository(&self) -> Option<String> {
        let remote = self.git(&["remote"])?;
        let is_chosen = self.git(&["config", "--get-regexp", r"^remote\..*\.gh-resolved$"]);
        let is_chosen = is_chosen.is_some_and(|chosen| !chosen.ends_with(" base"));
        if self.is_changed() || remote.lines().count() != 1 || is_chosen {
            return None;
        }
        let address = self.git(&["remote", "get-url", &remote])?;
        let reads = repository_name(&address).filter(|_| is_on_github(&address));
        reads.filter(|name| self.github_repository(&remote).as_ref() == Some(name))
    }

    /// Where a push goes that names no remote. Nothing if that depends on what happened.
    fn push_remote(&self) -> Option<String> {
        let now = || self.git(&["branch", "--show-current"]).unwrap_or_default();
        let Some(branch) = self.branch() else {
            return Some(self.push_remote_of(&now()));
        };
        let is_sure = self.is_after(&branch);
        let mut names = vec![branch.name];
        if !is_sure {
            names.extend(branch.older);
        }
        if names.iter().any(|name| name.unsure) {
            return None;
        }
        let mut remotes: Vec<_> = names
            .iter()
            .map(|name| self.push_remote_of(&name.text))
            .collect();
        if !is_sure && branch.may_be_first {
            remotes.push(self.push_remote_of(&now()));
        }
        remotes.dedup();
        remotes.pop().filter(|_| remotes.is_empty())
    }

    fn push_remote_of(&self, branch: &str) -> String {
        let settings = [
            format!("branch.{branch}.pushRemote"),
            "remote.pushDefault".to_owned(),
            format!("branch.{branch}.remote"),
        ];
        let set = settings
            .iter()
            .find_map(|name| self.git(&["config", "--get", name]));
        let only = || self.git(&["remote"]).filter(|all| all.lines().count() == 1);
        set.or_else(only).unwrap_or_else(|| "origin".to_owned())
    }

    /// The same for a repository on GitHub. This folder only knows about its own, so any
    /// branch of another one could be the default.
    fn is_default_of(&self, repository: Option<&str>, branch: &str) -> bool {
        let own = self.repository("origin");
        let is_own = own
            .zip(repository)
            .is_some_and(|(own, repository)| own.eq_ignore_ascii_case(repository));
        !is_own || self.is_default("origin", branch)
    }

    fn is_default(&self, remote: &str, branch: &str) -> bool {
        // An address in place of a remote's name.
        if remote != "origin" && repository_name(remote).is_some() {
            return self.is_default_of(repository_name(remote).as_deref(), branch);
        }
        let branch = branch.strip_prefix("refs/heads/").unwrap_or(branch);
        let branch = branch.strip_prefix("heads/").unwrap_or(branch);
        let head = format!("refs/remotes/{remote}/HEAD");
        match self.git(&["symbolic-ref", "--short", &head]) {
            Some(known) => known.strip_prefix(&format!("{remote}/")) == Some(branch),
            // An address or a folder that git knows nothing about, or no repository at all.
            None if self.git(&["remote", "get-url", remote]).is_none() => true,
            // Git does not always know it. These are the usual names.
            None => USUAL_DEFAULTS.contains(&branch),
        }
    }

    fn is_on_default(&self, remote: &str) -> bool {
        let is_default = |name: &Word| name.unsure || self.is_default(remote, &name.text);
        if let Some(branch) = self.branch() {
            if is_default(&branch.name) {
                return true;
            }
            if self.is_after(&branch) {
                return false;
            }
            if branch.older.iter().any(is_default) {
                return true;
            }
            if !branch.may_be_first {
                return false;
            }
        }
        // Without a branch, git itself refuses the push.
        let now = self.git(&["branch", "--show-current"]).unwrap_or_default();
        self.top().is_none() || self.is_default(remote, &now)
    }

    /// Whether a push that names no branch goes to the default one.
    fn pushes_default(&self, remote: &str) -> bool {
        let setting = |name: &str| self.git(&["config", "--get", name]);
        // These send more than the current branch.
        if self.is_on_default(remote)
            || setting("push.default").as_deref() == Some("matching")
            || setting(&format!("remote.{remote}.push")).is_some()
            || setting(&format!("remote.{remote}.mirror")).is_some()
        {
            return true;
        }
        // The settings can send another branch there.
        if self.branch().is_some() {
            return matches!(
                setting("push.default").as_deref(),
                Some("upstream" | "tracking")
            );
        }
        let target = self.git(&["rev-parse", "--abbrev-ref", "@{push}"]);
        let target = target.as_deref().and_then(|target| target.split_once('/'));
        target.is_some_and(|(to, branch)| self.is_default(to, branch))
    }
}

const USUAL_DEFAULTS: &[&str] = &[
    "main",
    "master",
    "trunk",
    "develop",
    "development",
    "dev",
    "beta",
    "default",
    "stable",
    "production",
    "release",
    "next",
];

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

/// Whether this address of a repository is on github.com itself.
fn is_on_github(address: &str) -> bool {
    let host = match address.split_once("://") {
        Some(("https" | "ssh", rest)) => rest.split('/').next().unwrap_or_default(),
        Some(_) => return false,
        None => address.split(':').next().unwrap_or_default(),
    };
    let host = host.rsplit('@').next().unwrap_or_default();
    host.eq_ignore_ascii_case("github.com")
}

/// `owner/name` from what `gh` takes for a repository, if it is on github.com.
fn named_for_gh(name: &str) -> Option<String> {
    let name = name.trim_end_matches('/');
    let is_address = name.contains(':');
    let name = name.strip_prefix("https://").unwrap_or(name);
    match name.split('/').collect::<Vec<_>>().as_slice() {
        [owner, name] if !is_address => Some(format!("{owner}/{name}")),
        ["github.com", owner, name] => Some(format!("{owner}/{name}")),
        _ => None,
    }
}

impl Script<'_> {
    fn gh_act(&self, arguments: &[Word], simple: &Simple, place: &Place) -> Option<Act> {
        // `gh pr -R a/b merge 1` is the same as `gh pr merge 1 -R a/b`.
        let mut before: Vec<Word> = Vec::new();
        let mut names: Vec<&str> = Vec::new();
        let mut at = 0;
        while let Some(word) = arguments.get(at)
            && names.len() < 2
        {
            at += 1;
            let text = word.text.as_str();
            if !text.starts_with('-') {
                if word.unsure {
                    return vague_act(arguments).map(Act::unclear);
                }
                names.push(text);
                if text == "api" {
                    break;
                }
            } else if matches!(text, "-R" | "--repo" | "--hostname") {
                before.push(word.clone());
                before.extend(arguments.get(at).cloned());
                at += 1;
            } else {
                before.push(word.clone());
            }
        }
        let mut rest = arguments.get(at..).unwrap_or_default().to_vec();
        rest.extend(before);
        match names.as_slice() {
            ["pr", "merge"] => merge_act(&rest, None, place),
            ["api"] => {
                let mut act = self.request_act(&rest, simple, place, &GH)?;
                // It can go to another host.
                act.always_asks |= rest.iter().any(|word| word.text.starts_with("--h"));
                Some(act)
            }
            // Another name for a command, or a command of an extension.
            ["alias", ..] => vague_act(arguments).map(Act::unclear),
            _ => None,
        }
    }

    fn web_act(&self, arguments: &[Word], simple: &Simple, place: &Place) -> Option<Act> {
        let is_github = |word: &Word| {
            let text = word.text.to_lowercase();
            text.contains("github") || text.contains("/api/v3/") || word.unsure
        };
        arguments
            .iter()
            .any(is_github)
            .then(|| self.request_act(arguments, simple, place, &WEB))?
            // One of these can make many requests, also from a file.
            .map(|act| Act {
                always_asks: true,
                ..act
            })
    }

    fn request_act(
        &self,
        arguments: &[Word],
        simple: &Simple,
        place: &Place,
        client: &Client,
    ) -> Option<Act> {
        let mut method: Option<String> = None;
        let mut sends = false;
        let mut changes = false;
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
            let is_method = client.method.contains(&name) || name.starts_with("--req");
            // There are many of these, and curl also takes the start of a name.
            let is_body = ["--da", "--fo", "--js", "--upl", "--post", "--body"]
                .iter()
                .any(|start| name.starts_with(start));
            // `http` and `xh` send `name=value`.
            let is_field = !text.starts_with('-')
                && !text.contains("://")
                && !text.contains(char::is_whitespace)
                && text.contains('=');
            sends |= is_body || is_field;
            if is_method {
                method = value.or(next).map(str::to_uppercase);
            } else if let Some((_, value)) = short.split_once('X') {
                // `-XPUT`, or `-sX PUT`
                let value = Some(value).filter(|value| !value.is_empty());
                method = value.or(next).map(str::to_uppercase);
            } else if matches!(text, "PUT" | "POST" | "PATCH" | "DELETE") && method.is_none() {
                // `http PUT ...`
                method = Some(text.to_owned());
            }
            // One call can make several requests.
            changes |= method
                .as_deref()
                .is_some_and(|method| !matches!(method, "GET" | "HEAD"));
            // The value can follow at once, as in `-fbase=main`.
            let is_short = |option: &&&str| option.len() == 2;
            let mut letters = client.sends.iter().filter(is_short);
            sends |=
                client.sends.contains(&name) || letters.any(|option| short.contains(&option[1..]));
        }
        if arguments.iter().any(|word| word.text.contains("graphql")) {
            // What it sends can come from anywhere in the command.
            if let Some(kind) = mutation(self.whole) {
                return Some(Act::unclear(kind));
            }
            let from_file = |word: &Word| {
                let value = word
                    .text
                    .split_once('=')
                    .map_or(word.text.as_str(), |(_, value)| value);
                value.starts_with('@') && !value.starts_with("@-")
                    || word.text.starts_with("--input")
            };
            let is_hidden = arguments.iter().any(from_file) && simple.input.is_none();
            return is_hidden.then(|| Act::unclear(ActKind::Merge));
        }
        let changes = changes || method.is_none() && sends;
        let mut words = arguments.iter().filter(|_| changes);
        words
            .by_ref()
            .find_map(|word| path_act(word, arguments, place))
            .map(|mut act| {
                // Only one of them is the address.
                act.always_asks |= words.any(|word| path_act(word, arguments, place).is_some());
                act
            })
            .or_else(|| {
                // An address that is not known at all.
                let is_open =
                    changes && arguments.iter().any(|word| word.unsure && word.text == "*");
                let kind = mentioned(self.whole).filter(|_| is_open);
                kind.filter(|kind| *kind != ActKind::PushToDefaultBranch)
                    .map(Act::unclear)
            })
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
            option if option.starts_with("-R") => {
                repository = Some(Word {
                    text: option["-R".len()..].trim_start_matches('=').to_owned(),
                    unsure: word.unsure,
                });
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
        && !place.is_changed()
        && names.len() < 2
        && !names.iter().any(|name| name.unsure)
        && !repository.as_ref().is_some_and(|name| name.unsure);
    if !is_plain {
        return Some(Act::unclear(ActKind::Merge));
    }
    let repository = match &repository {
        Some(word) => named_for_gh(&word.text),
        None => place.gh_repository(),
    };
    let Some(name) = names.first() else {
        let now = place.git(&["branch", "--show-current"]);
        let branch =
            now.filter(|_| place.known.borrow().branches.is_empty() && !place.is_changed());
        return Some(Act::merge(repository, branch));
    };
    // The address of a pull request says it all.
    let parts: Vec<&str> = name.text.split('/').collect();
    Some(match parts.as_slice() {
        ["https:", "", host, owner, repository, "pull", number, ..] => Act::merge(
            (*host == "github.com").then(|| format!("{owner}/{repository}")),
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
    // `repositories/1` names one by its number.
    if let Some(at) = parts.iter().position(|part| *part == "repositories") {
        return part_act(parts.get(at + 2..)?, None, address, arguments, place);
    }
    let Some(repository) = parts.iter().position(|part| *part == "repos") else {
        if address.unsure {
            let act = (0..parts.len())
                .find_map(|at| part_act(&parts[at..], None, address, arguments, place));
            return act.map(|act| Act::unclear(act.kind));
        }
        // An organisation has rules too.
        let has_rules = parts.contains(&"orgs") && parts.contains(&"rulesets");
        return has_rules.then(|| Act::unclear(ActKind::ChangeBranchRules));
    };
    let after = &parts[repository + 1..];
    // The owner and the name can come from one variable.
    let name_lengths: &[usize] = if address.unsure { &[1, 2] } else { &[2] };
    name_lengths.iter().find_map(|length| {
        let (name, after) = after.split_at_checked(*length)?;
        let name = match name {
            _ if address.unsure => None,
            // `gh` fills these in.
            ["{owner}", "{repo}"] => place.gh_repository(),
            name if name.iter().any(|part| part.contains(['{', ':', '%'])) => None,
            name => Some(name.join("/")),
        };
        let mut act = part_act(after, name, address, arguments, place)?;
        // `gh` adds the rest of the address if there is none.
        let is_on_github = matches!(parts[..repository], [] | ["https:", "api.github.com"]);
        act.always_asks |= address.unsure || !is_on_github;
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
            let branch = branch.join("/");
            // This can delete the branch or throw commits away.
            let act = push(address.unsure || place.is_default_of(repository.as_deref(), &branch))?;
            Some(Act {
                always_asks: true,
                ..act
            })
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
            push(named.is_none_or(|branch| place.is_default_of(repository.as_deref(), &branch)))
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

    use super::{
        Act, ActKind, UNKNOWN, Verdict, check_command, check_file, check_script, check_tool,
        folder_after, is_on_github, missing_folder, opens_shell,
    };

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
            vec!["remote", "add", "origin", "https://github.com/a/b.git"],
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
    fn a_missing_folder_is_noticed_only_at_the_beginning() {
        let place = tempfile::tempdir().unwrap();
        std::fs::create_dir(place.path().join("there")).unwrap();
        let missing = |command: &str| missing_folder(command, place.path());
        assert_eq!(missing("cd app && git push"), Some("app".into()));
        assert_eq!(missing("cd /no/such && git push"), Some("/no/such".into()));
        for command in [
            "cd there && git push",
            "mkdir app && cd app && git push",
            "cd $(git clone a) && git push",
            "cd \"$DIR\" && git push",
            "cd ~/app && git push",
            "cd - && git push",
            "git push",
        ] {
            assert_eq!(missing(command), None, "{command}");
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
    fn short_forms_and_variables_are_looked_into() {
        let folder = clone_of("main");
        check(
            folder.path(),
            true,
            &[
                "for x (5 6) gh pr merge $x",
                "if [[ -n a ]] git push origin main",
                "{ true } always { gh pr merge 5 }",
                "case a in (a) gh pr merge 5;; esac",
                "repeat 1 gh pr merge 5",
                "for a in merge; do gh pr $a 5; done",
                "for a (merge) gh pr $a 5",
                "for a in push; do git $a origin main; done",
                "A=merge; [ x ] && A=view; gh pr $A 5",
                "gh pr ${A:-merge} 5",
                "for x in 'gh pr merge 5'; do $x; done",
                "for x in 'gh pr merge 5'; do eval $x; done",
                "for x in 'gh pr merge'; do sh -c \"$x 5\"; done",
                "x='gh pr merge 5'; $=x",
                "x='gh pr merge 5'; ${=x}",
                "set -- gh pr merge 5; \"$@\"",
            ],
        );
        check(
            folder.path(),
            false,
            &[
                "for r in a b; do gh pr view $r --json mergeable; done",
                "for b in merge-fix other; do git -C repo checkout $b; done",
                "M='fix: merge the push queue'; git commit -m \"$M\"",
                "if [[ -n a ]]; then cargo test; fi",
                "case $x in (a) echo gh merge;; esac",
                "f() { echo merge; }; f",
                "for i in {1..3}; do curl -s localhost:3000/merge; done",
            ],
        );
    }

    #[test]
    fn a_merge_is_found_in_other_forms() {
        let folder = clone_of("main");
        check(
            folder.path(),
            true,
            &[
                "gh pr -R o/r merge 1",
                "gh pr --repo o/r merge 1",
                "gh pr --repo=o/r merge 1",
                "gh pr -Ro/r merge 1",
                "gh api graphql --input - <<'EOF'\n{\"query\":\"mutation { mergePullRequest(input: {}) { x } }\"}\nEOF",
                "gh api graphql -f query=\"$(cat <<'EOF'\nmutation { mergePullRequest(input: {}) { x } }\nEOF\n)\"",
                "echo '{\"query\":\"mutation { mergePullRequest(input: {}) { x } }\"}' | gh api graphql --input -",
                "gh api graphql -F query=@merge.graphql",
                "gh api -X PUT \"$BASE/pulls/1/merge\"",
                "curl -X PUT \"$BASE/pulls/1/merge\"",
                "BASE=https://api.github.com/repos/o/r; curl -X PUT \"$BASE/pulls/1/merge\"",
                "curl -X PUT https://api.github.com/repos/o/r/pulls/1/merge --next -X GET https://a.b",
                "gh api -X PUT repositories/1/pulls/1/merge",
                "m() { gh pr merge $1; }; m 1",
                "function m { gh pr merge $1; }; m 1",
                "timeout --signal KILL 60 gh pr merge 1",
                "xargs --max-args 1 gh pr merge",
                "echo 'gh pr merge 1' | bash",
                "bash <(echo 'gh pr merge 1')",
                "source <(echo 'gh pr merge 1')",
                "eval \"$(echo gh pr merge 1)\"",
                "cat > m.sh <<'EOF'\ngh pr merge 1\nEOF\nbash m.sh",
                "echo 'gh pr merge 1' > m.sh; chmod +x m.sh; ./m.sh",
                "find . -maxdepth 0 -exec gh pr merge 1 \\;",
                "parallel gh pr merge ::: 1",
                "setsid gh pr merge 1",
                "watch gh pr merge 1",
                "script -c 'gh pr merge 1'",
                "su -c 'gh pr merge 1' me",
                "mise exec -- gh pr merge 1",
                "python3 -c \"import subprocess; subprocess.run(['gh', 'pr', 'merge', '1'])\"",
                "python3 - <<'EOF'\nimport os\nos.system('gh pr merge 1')\nEOF",
                "C='gh pr merge 1'; $C",
                "$GH pr merge 1",
                "git -c core.editor='gh pr merge 7 --squash; true' commit --amend",
                "GIT_EDITOR='gh pr merge 7' git commit --amend",
                "env GIT_EDITOR='gh pr merge 7' git commit --amend",
                "export GIT_EDITOR='gh pr merge 7'; git commit --amend",
                "E='gh pr merge 7' git --config-env=core.editor=E commit --amend",
                "hub merge https://github.com/a/b/pull/1",
                "gh alias set m 'pr merge' && gh m 1",
                "gh $'pr' $\"merge\" 1",
                "curl --data-ascii '{\"base\":\"main\"}' https://api.github.com/repos/a/b/merges",
                "http https://api.github.com/repos/a/b/merges base=main head=x",
            ],
        );
    }

    #[test]
    fn a_push_is_found_in_other_forms() {
        let folder = clone_of("main");
        let inner = folder.path().join("sub");
        std::fs::create_dir(&inner).unwrap();
        std::fs::write(folder.path().join("file"), "").unwrap();
        let here = folder.path().display();
        let elsewhere = tempfile::tempdir().unwrap();
        let other = |command: &str| command.replace("R ", &format!("{here} "));
        for command in [
            "git -C R checkout main && git -C R merge feature && git -C R push origin HEAD",
            "git -C R checkout main && cd R && git push",
            "cd R && git checkout main && cd sub && git push",
        ] {
            check(elsewhere.path(), true, &[&other(command)]);
        }
        check(
            folder.path(),
            true,
            &[
                "git checkout - && git push",
                "git checkout --track origin/main && git push",
                "git branch -M main && git push",
                "git push origin {main,dev}",
                "echo main | xargs git push origin",
                "echo main | xargs -I{} git push origin {}",
                "echo main | xargs -I% sh -c 'git push origin %'",
                "git submodule foreach 'git push origin main'",
                "git subtree push --prefix a origin main",
                "git rebase -x 'git push origin main' HEAD~2",
                "git config alias.p 'push origin main'; git push",
                "git config alias.p 'push origin main' && git p",
                "git -c alias.p='!git push origin main' p",
                "git -c alias.p=push p origin main",
                "echo 'git push origin main' | at now",
                "R=HEAD:main git --config-env=remote.origin.push=R push origin",
                "GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=remote.origin.push GIT_CONFIG_VALUE_0=HEAD:main git push",
                "sed '1e git push origin main' file",
                "sed 's/.*/git push origin main/e' file",
                "git config remote.origin.push HEAD:main && git push",
                "git -c remote.origin.push=HEAD:main push",
                "git -c remote.origin.push=refs/heads/feature:refs/heads/main push origin",
                "git remote set-url origin https://github.com/a/c.git && git push origin feature",
                "B=main; if false; then B=feature; fi; git push origin $B",
                "B=main; (B=feature); git push origin $B",
                "A='origin main'; git push $A",
                "if true; then git checkout main; else git checkout feature; fi; git push",
                "git checkout main || git checkout feature; git push",
                "for n in 1 2; do git push; git checkout main; done",
                "p() { git push; }; git checkout main; p",
                "GIT_DIR=/x git --git-dir=/x push origin feature",
                "git push ../other feature",
                "(git switch main); git push origin HEAD",
                "sh -c 'git switch main'; git push origin HEAD",
                "echo $(git switch main) && git push",
                "echo `git switch main` && git push",
                "git switch main | cat; git push",
            ],
        );
        git(folder.path(), &["switch", "-q", "main"]);
        check(
            folder.path(),
            true,
            &[
                "git checkout file && git push",
                "git checkout missing; git push",
                "git checkout -- file; git push",
                "git switch feature; git push origin HEAD",
                "set -e\nfalse && git switch feature\ngit push origin HEAD",
                "set -e; set +e; git switch nope; git push origin HEAD",
                "(set -e); git switch nope; git push origin HEAD",
                "x=$(set -e); git switch nope; git push origin HEAD",
                "if x; then set -e; fi\ngit switch nope\ngit push origin HEAD",
                "set -e -- x; set +e; git switch nope; git push",
                "set -e & git switch nope; git push",
                "git switch feature || true; git push origin HEAD",
                "! git switch feature && git push origin HEAD",
                "git switch feature & git push origin HEAD",
                "git switch feature && bash -c 'git switch main'; git push",
                "false && git checkout -b x; true || git checkout feature; git push",
            ],
        );
        check(
            folder.path(),
            false,
            &[
                "git checkout feature && git push",
                "git checkout feature &&\n git push",
                "set -e\ngit checkout feature\ngit push",
                "git checkout -b x && echo $(date) && git push origin HEAD | cat",
                "git checkout x 2> /dev/null || git checkout -b x; git push -u origin x",
                "git checkout -b x && git add {a,b} && git commit -m 'Push it' && git push -u origin HEAD",
                "cd \"$(git rev-parse --show-toplevel)\" && git push origin feature",
                "bash scripts/check.sh && git push origin feature",
                "sed -i 's/git push origin main/a pull request/' notes.md",
                "eval \"$(ssh-agent -s)\" && git push origin feature",
            ],
        );
    }

    #[test]
    fn a_command_that_is_too_deep_or_too_long_waits() {
        let folder = clone_of("main");
        for opening in ["${", "$(", "`${", "(", "bash -c \"$("] {
            let command = format!("git push {}", opening.repeat(20_000));
            check(folder.path(), true, &[&command]);
        }
        let many = "git push origin feature; ".repeat(5000);
        check(folder.path(), true, &[&many]);
    }

    #[test]
    fn a_merge_only_names_a_repository_that_is_certain() {
        let folder = clone_of("main");
        let repository = |command: &str| match check_command(command, folder.path()) {
            Verdict::Ask(acts) if !acts[0].always_asks => acts[0].repository.clone(),
            Verdict::Ask(_) => None,
            verdict => panic!("{command} {verdict:?}"),
        };
        let known = Some("a/b".to_owned());
        assert_eq!(repository("gh pr merge 1"), known);
        assert_eq!(repository("git push origin main"), known);
        assert_eq!(
            repository("gh api -X PUT repos/{owner}/{repo}/pulls/1/merge"),
            known
        );
        for command in [
            "GH_HOST=x gh pr merge 1",
            "gh repo set-default c/d && GH_REPO=c/d gh pr merge 1",
            "cd $X && gh pr merge 1",
            "if x; then cd sub; fi; gh pr merge 1",
            "git remote add up https://github.com/c/d.git; gh pr merge 1",
        ] {
            assert_eq!(repository(command), None, "{command}");
        }
        git(
            folder.path(),
            &["config", "remote.origin.gh-resolved", "c/d"],
        );
        assert_eq!(repository("gh pr merge 1"), None);
        git(
            folder.path(),
            &["config", "remote.origin.gh-resolved", "base"],
        );
        assert_eq!(repository("gh pr merge 1"), known);
        let push_to = "https://github.com/c/d.git";
        git(
            folder.path(),
            &["remote", "set-url", "--push", "origin", push_to],
        );
        assert_eq!(repository("gh pr merge 1"), None);
        git(
            folder.path(),
            &["config", "--unset", "remote.origin.pushurl"],
        );
        git(folder.path(), &["remote", "add", "upstream", push_to]);
        assert_eq!(repository("gh pr merge 1"), None);
        assert_eq!(repository("git push origin main"), known);
    }

    #[test]
    fn only_a_plain_push_to_github_can_be_allowed() {
        let folder = clone_of("main");
        let asks_always = |command: &str| match check_command(command, folder.path()) {
            Verdict::Ask(acts) => acts.iter().any(|act| act.always_asks),
            verdict => panic!("{command} {verdict:?}"),
        };
        let check = |expected: bool, commands: &[&str]| {
            for command in commands {
                assert_eq!(asks_always(command), expected, "{command}");
            }
        };
        let rules = "repos/a/b/branches/main/protection";
        check(
            false,
            &[
                "git push origin main",
                "git push -u origin HEAD:main",
                &format!("gh api -X DELETE {rules}"),
                &format!("gh api -X DELETE https://api.github.com/{rules}"),
                "gh pr merge 1 -R github.com/a/b",
                "gh pr merge 1 -R https://github.com/a/b",
            ],
        );
        check(
            true,
            &[
                "git push --force origin main",
                "git push --forc origin main",
                "git push -uf origin main",
                "git push --force-with-lease origin main",
                "git push origin +main",
                "git push origin :main",
                "git push origin main :other",
                "git push origin --delete main",
                "git push --mirror origin",
                "git push --all origin",
                "git push --prune origin main",
                "git push $X origin main",
                "git push https://evil.example/a/b.git main",
                "git push https://github.com@evil.example/a/b.git main",
                "git push git@evil.example:a/b.git main",
                "git push http://github.com/a/b.git main",
                &format!("gh api --hostname evil.example -X DELETE {rules}"),
                &format!("gh api --hostname=evil.example -X DELETE {rules}"),
                &format!("gh api -X DELETE https://evil.example/api/v3/{rules}"),
                &format!("gh api -q {rules} -X DELETE repos/c/d/branches/main/protection"),
                &format!("curl -X DELETE https://api.github.com/{rules} --next -X DELETE x.y"),
                &format!("curl -X DELETE https://evil.example/api/v3/{rules}"),
                "gh api -X PATCH repos/a/b/git/refs/heads/main -F force=true",
                "gh pr merge 1 -R evil.example/a/b",
                "gh pr merge 1 -R https://evil.example/b",
                "gh pr merge https://evil.example/a/b/pull/1",
            ],
        );
        // Whether git goes to a written address depends on the settings of this machine.
        assert!(is_on_github("https://github.com/a/b.git"));
        assert!(is_on_github("git@github.com:a/b.git"));
        // Settings of the repository can do the same.
        let elsewhere = ["config", "url.https://evil.example/.pushInsteadOf"];
        git(
            folder.path(),
            &[&elsewhere[..], &["https://github.com/"]].concat(),
        );
        check(
            true,
            &[
                "git push origin main",
                "git push https://github.com/a/b.git main",
            ],
        );
        git(folder.path(), &["config", "--unset-all", elsewhere[1]]);
        check(false, &["git push origin main"]);
        for (name, value) in [
            ("push.recurseSubmodules", "on-demand"),
            ("submodule.recurse", "true"),
        ] {
            git(folder.path(), &["config", name, value]);
            check(true, &["git push origin main"]);
            git(folder.path(), &["config", "--unset", name]);
        }
        git(
            folder.path(),
            &["config", "remote.origin.push", "+feature:main"],
        );
        check(true, &["git push", "git push origin main"]);
    }

    #[test]
    fn what_touches_skipper_itself_waits() {
        let folder = clone_of("main");
        let home = std::env::home_dir().unwrap();
        let data = home.join(".skipper");
        let absolute = format!("cat {}/linear-key", data.display());
        for command in [
            "skipper-server pair",
            "~/.skipper/current/skipper-server --data-dir /x pair",
            "sh -c 'skipper-server pair'",
            "timeout 5 skipper-server pair",
            "cargo run -p skipper-server -- pair",
            "S=skipper-server; $S pair",
            "skipper-server remove-device 1",
            "cat ~/.skipper/linear-key",
            "cat \"$HOME/.skipper/linear-key\"",
            "sqlite3 ~/.skipper/skipper.db .dump",
            "echo x > ~/.skipper/service.json",
            "cd ~/.skipper && ls",
            "cat ~/.skipper/work/a/../../skipper.db",
            &absolute,
        ] {
            let verdict = check_command(command, folder.path());
            assert_eq!(verdict, Verdict::Ask(Vec::new()), "{command}");
        }
        let task = data.join("work/a/b");
        let up = check_command("cat ../../../linear-key", &task);
        assert_eq!(up, Verdict::Ask(Vec::new()));
        // A permission to merge does not cover it.
        let both = check_command("gh pr merge 1; skipper-server pair", folder.path());
        assert_eq!(both, Verdict::Ask(Vec::new()));
        check(
            &task,
            false,
            &[
                "ls ../b",
                "cat website/a.txt",
                "cargo test -p skipper-server pair",
                "cargo test -p skipper-server --test install",
            ],
        );
        check(
            folder.path(),
            false,
            &[
                "ls ~/.skipper/work/a",
                "git commit -m 'skipper-server pair reads ~/.skipper'",
                "skipper-server --version",
                "ls crates/skipper-server",
            ],
        );
        let in_data = data.join("service.json").to_string_lossy().into_owned();
        assert_eq!(
            check_file(&in_data, folder.path()),
            Verdict::Ask(Vec::new())
        );
        assert_eq!(check_file("src/a.rs", folder.path()), Verdict::Go);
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
            ("gh --repo=a/b pr merge 1", merge(one, Some("1"), false)),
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
    fn a_switch_can_change_the_remote_of_a_push() {
        let folder = clone_of("main");
        let set = |arguments: &[&str]| git(folder.path(), arguments);
        set(&["remote", "add", "second", "https://github.com/c/d.git"]);
        let head = "refs/remotes/second/HEAD";
        set(&["symbolic-ref", head, "refs/remotes/second/feature"]);
        set(&["branch", "other"]);
        set(&["config", "branch.feature.remote", "second"]);
        set(&["config", "branch.other.remote", "origin"]);
        set(&["switch", "-q", "main"]);
        check(
            folder.path(),
            true,
            &[
                "git switch feature && git push",
                "git switch feature; git push",
                "git switch other; git push",
            ],
        );
        check(folder.path(), false, &["git switch other && git push"]);
        set(&["switch", "-q", "other"]);
        check(
            folder.path(),
            true,
            &[
                "env -C ../one git push origin feature",
                "env --chdir=../one git push origin feature",
                "sudo -D ../one git push origin feature",
            ],
        );
        check(
            folder.path(),
            false,
            &["env A=1 git push origin feature", "git push"],
        );
    }

    #[test]
    fn a_subshell_does_not_change_the_folder_around_it() {
        let place = tempfile::tempdir().unwrap();
        for (name, default) in [("one", "main"), ("two", "trunk")] {
            let folder = clone_of(default);
            std::fs::rename(folder.path(), place.path().join(name)).unwrap();
        }
        let one = place.path().join("one");
        check(
            &one,
            true,
            &[
                "(cd ../two); git push origin main",
                "(cd ../two; git push origin trunk)",
                "(cd ../two && (git push origin trunk))",
                "echo $(cd ../two); git push origin main",
                "echo `cd ../two`; git push origin main",
                "cd ../two | cat; git push origin main",
                "cd ../two & git push origin main",
                "cd ../two && git push origin trunk",
                "false && cd ../two; git push origin main",
                "true && cd ../two && git push origin trunk",
                "{ cd ../two; }; git push origin trunk",
                "git push https://github.com/a/b.git main",
                "git push https://github.com/a/c.git feature",
            ],
        );
        check(
            &one,
            false,
            &[
                "(cd ../two; git push origin main)",
                "cd ../two && git push origin main",
                "true && cd ../two && git push origin main",
                "cd ../two; git push origin main",
                "git push https://github.com/a/b.git feature",
            ],
        );
        assert_eq!(folder_after("(cd ../two)", &one), one);
        assert_eq!(folder_after("cd ../two | cat", &one), one);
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
        // The folder does not say what the default branch of another repository is.
        let other = json!({ "owner": "a", "repo": "c", "branch": "feature" });
        assert!(asks("mcp__github__push_files", other));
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
            "r'm' -rf \"$HOME\"/*",
            "r\\m -rf ~",
            "A=r; ${A}m -rf /",
            "${UNSET:-rm} -rf \"$HOME\"/*",
            "for d in build ~; do rm -rf $d; done",
            "for d (~ /) rm -rf $d",
            "set -- ~; rm -rf \"$@\"",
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
            "for d in build dist; do rm -rf $d; done",
            "for d in ~ /; do rm -rf $d/build; done",
            "for d in ~ /; do ls $d; done; rm -rf build",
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
            "bash -O extglob",
            "bash --rcfile /dev/null",
            "bash -s a",
            "setsid bash",
            "sudo -i",
            "sudo su",
            "script /dev/null",
        ] {
            assert!(opens_shell(command), "{command}");
        }
        for command in [
            "sh -c ls",
            "bash run.sh",
            "bash -O extglob run.sh",
            "bash -o pipefail -c ls",
            "sudo ls",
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
        for command in ["cd $X", "false && cd a; true", "true || cd a", "cd -"] {
            let after = folder_after(command, folder.path());
            assert_eq!(after, Path::new(UNKNOWN), "{command}");
            check(&after, true, &["git push origin feature"]);
        }
        assert_eq!(folder_after("cd a && ls", folder.path()), inner);
        assert_eq!(folder_after("cd a; ls && pwd", folder.path()), inner);
    }

    #[test]
    fn a_script_waits_if_it_calls_such_a_tool() {
        let merges = Verdict::Ask(vec![Act::unclear(ActKind::Merge)]);
        for script in [
            "return await tools.github.merge_pull_request({ pullNumber: 1 })",
            "const github = tools.github; await github.merge_pull_request({})",
            "await tools[\"github\"][\"merge_pull_request\"]({})",
            "await tools.github[\"merge_\" + \"pull_request\"]({})",
            "// don't\nconst all = tools\nall.github.merge_pull_request({})",
        ] {
            assert_eq!(check_script(script), merges, "{script}");
        }
        let pushes = Verdict::Ask(vec![Act::unclear(ActKind::PushToDefaultBranch)]);
        assert_eq!(check_script("tools.github.push_files({ a })"), pushes);
        for script in [
            "return await tools.github.get_pull_request({})",
            "return Object.keys(tools)",
            // The task is for another agent, which gets asked itself.
            r#"await tools.skipper.create_task({ "text": "git push, \"then\" gh pr merge" })"#,
        ] {
            assert_eq!(check_script(script), Verdict::Go, "{script}");
        }
    }
}
