//! Which commands only look, for agents that plan before they change anything.

use std::collections::BTreeSet;

use crate::asks_first::script_tools;
use crate::shell_words::{Simple, Word, plain_commands};

pub const NOT_YET: &str = "You are planning, and the user has not approved a plan yet. Skipper \
    only allows what it knows to change nothing. Look at files and at the repository with simple \
    commands, joined with `&&`, `;` or `|` and without loops, conditions or variables of your \
    own, and leave the rest for after the approval.";

/// Programs that cannot write anywhere, whatever their arguments are.
const ONLY_LOOK: &[&str] = &[
    "cat", "head", "tail", "wc", "cut", "tr", "grep", "egrep", "fgrep", "ls", "stat", "diff",
    "cmp", "jq", "basename", "dirname", "realpath", "readlink", "du", "df", "pwd", "echo",
    "printf", "true", "false", "test", "[", "[[", ":", "which", "type", "uname", "cd",
];

/// The same for parts of git, apart from the options in `WRITES`.
const GIT: &[&str] = &[
    "status",
    "log",
    "diff",
    "show",
    "blame",
    "grep",
    "rev-parse",
    "rev-list",
    "ls-files",
    "ls-tree",
    "cat-file",
    "describe",
    "shortlog",
    "merge-base",
    "for-each-ref",
    "name-rev",
];

const GH: &[(&str, &[&str])] = &[
    ("pr", &["view", "list", "diff", "checks", "status"]),
    ("issue", &["view", "list", "status"]),
    ("run", &["view", "list"]),
    ("release", &["view", "list"]),
    ("repo", &["view", "list"]),
];

/// How options begin that write a file or start a program.
const WRITES: &[&str] = &[
    "--output",
    "-O",
    "--open-files",
    "--ext-diff",
    "--textconv",
    "--pre",
    "--hostname-bin",
    "--compress-program",
    "--filters",
    "-delete",
    "-exec",
    "-ok",
    "-fprint",
    "-fls",
    "--web",
    "-w",
];

/// Whether this changes nothing. When in doubt, it does.
pub fn only_looks(command: &str) -> bool {
    plain_commands(command).is_some_and(|found| found.iter().all(looks))
}

/// Whether a tool of a connected server changes nothing.
pub fn tool_only_looks(tool: &str) -> bool {
    let name = tool.rsplit("__").next().unwrap_or_default();
    let first = name.split(['_', '-']).next().unwrap_or_default();
    let looks = ["get", "list", "search", "read", "find", "view"];
    // What the user allows has nothing to do with the plan.
    looks.contains(&first.to_lowercase().as_str()) || tool == "mcp__skipper__set_standing_answer"
}

/// Whether a script only calls such tools. It has to name each of them.
pub fn script_only_looks(code: &str) -> bool {
    let named: Vec<&str> = script_tools(code).map(|(_, tool)| tool).collect();
    code.matches("tools").count() == named.len() && named.into_iter().all(tool_only_looks)
}

fn looks(simple: &Simple) -> bool {
    let is_nothing = |file: &Word| file.text == "/dev/null" && !file.unsure;
    let Some((first, arguments)) = simple.words.split_first() else {
        return simple.files.iter().all(is_nothing);
    };
    if first.unsure || !simple.variables.is_empty() || !simple.files.iter().all(is_nothing) {
        return false;
    }
    let texts: Vec<&str> = arguments.iter().map(|word| word.text.as_str()).collect();
    if ONLY_LOOK.contains(&first.text.as_str()) {
        let compares = ["test", "[", "[["].contains(&first.text.as_str());
        if !compares && first.text != "printf" {
            return true;
        }
        // Bash runs what stands in an index, as in `[[ 'a[$(touch b)]' -eq 1 ]]`. The index
        // can also be in a variable, which `-eq` and `-v` find by its name.
        let has_command = |text: &str| text.contains("$(") || text.contains('`');
        let is_safe =
            |word: &Word| !word.unsure && !has_command(&word.text) && !word.text.starts_with("-v");
        return arguments.iter().all(is_safe) && (!compares || compares_numbers(&texts));
    }
    if arguments.iter().any(|word| word.unsure) || texts.iter().any(|text| could_write(text)) {
        return false;
    }
    match first.text.as_str() {
        "find" | "rg" => true,
        "sort" => !texts.iter().any(|text| is_short(text, 'o')),
        "sed" => prints_lines(&texts),
        "git" => git_looks(&texts),
        "gh" => GH.iter().any(|(area, parts)| {
            texts.first() == Some(area) && texts.get(1).is_some_and(|part| parts.contains(part))
        }),
        _ => false,
    }
}

/// Whether every `-eq` and the like has plain numbers on both sides.
fn compares_numbers(texts: &[&str]) -> bool {
    let is_number = |text: Option<&&str>| text.is_some_and(|text| text.parse::<i64>().is_ok());
    texts.iter().enumerate().all(|(at, text)| {
        !["-eq", "-ne", "-lt", "-le", "-gt", "-ge"].contains(text)
            || at > 0 && is_number(texts.get(at - 1)) && is_number(texts.get(at + 1))
    })
}

fn could_write(text: &str) -> bool {
    // `--out=a` is enough for `--output=a`.
    let name = text.split('=').next().unwrap_or_default();
    let is_long = name.starts_with("--") && name.len() > 2;
    let begins = |option: &&str| text.starts_with(option) || is_long && option.starts_with(name);
    WRITES.iter().any(begins)
}

/// Whether this has the short option in it, also together with others as in `-uo`.
fn is_short(text: &str, option: char) -> bool {
    text.starts_with('-') && !text.starts_with("--") && text.contains(option)
}

/// As in `sed -n 1,20p file`. Other scripts can write files and start programs.
fn prints_lines(texts: &[&str]) -> bool {
    let ["-n", script, files @ ..] = texts else {
        return false;
    };
    let is_line = |sign: char| sign.is_ascii_digit() || [',', ';', '$', 'p'].contains(&sign);
    script.chars().all(is_line) && !files.iter().any(|file| file.starts_with('-'))
}

fn git_looks(texts: &[&str]) -> bool {
    let mut rest = texts;
    let (action, arguments) = loop {
        match rest {
            ["-C", _, after @ ..] | ["--no-pager", after @ ..] => rest = after,
            [action, arguments @ ..] => break (*action, arguments),
            [] => return false,
        }
    };
    let known: BTreeSet<&str> = match action {
        "branch" => ["-a", "-r", "-v", "-vv", "--list", "--show-current"].into(),
        "remote" => ["-v"].into(),
        "stash" | "worktree" => return arguments == ["list"],
        action => return GIT.contains(&action),
    };
    arguments.iter().all(|argument| known.contains(argument))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn looking_around_is_fine() {
        for command in [
            "cat a.txt",
            "ls -la src && git status",
            "git log --oneline -5 | head -3",
            "git -C other diff main...HEAD 2>/dev/null",
            "rg -n 'fn main' src 2>&1 | wc -l",
            "find . -name '*.rs' | sort | head",
            "sed -n '1,40p' src/main.rs",
            "cd src; pwd",
            "ls a &>/dev/null; echo $?",
            "ls a >/dev/null 2>&1 && echo yes 1>&2",
            "gh pr view 12",
            "git branch --show-current",
            "[ -f a.txt ] && [[ 3 -gt 2 ]] && echo \"$HOME ${USER}\" $?",
            "cat $(git ls-files)",
            "printf '%s\\n' a b",
            "rg '\\$\\(' src",
        ] {
            assert!(only_looks(command), "{command}");
        }
    }

    #[test]
    fn a_script_only_looks_if_all_its_tools_do() {
        assert!(script_only_looks("return await tools.github.get_me()"));
        assert!(script_only_looks("return 1 + 1"));
        for code in [
            "await tools.github.get_me(); await tools.github.create_issue({})",
            "const all = tools; await all.github.create_issue({})",
            "await tools.github['create' + '_issue']({})",
        ] {
            assert!(!script_only_looks(code), "{code}");
        }
    }

    #[test]
    fn everything_else_has_to_wait() {
        for command in [
            "touch a",
            "echo a > b",
            "cat a >> b",
            "echo a &> b",
            "echo a &>> b",
            "echo a >& b",
            "echo a >| b",
            "echo a > 1",
            "echo a &>1",
            "echo a >&1b",
            "sort --o=a b",
            "git diff --out=a",
            "echo $(touch a)",
            "ls; rm a",
            "find . -delete",
            "find . -exec rm {} +",
            "sort -uo a b",
            "sort --compress-program=./a b",
            "rg --hostname-bin=./a b",
            "rg --pre ./a b",
            "git cat-file --filters HEAD:a",
            "[[ 'a[$(touch b)]' -eq 1 ]]",
            // Each of these runs what is in the quotes.
            "for x in 'a[$(touch b)]'; do [[ $x -eq 1 ]]; done",
            "for x in '$(touch b)'; do echo ${x@P}; done",
            "x='$(touch b)'; cat <<E\n${x@P}\nE",
            "x='$(touch b)'; echo `echo ${x@P}`",
            "x='a[$(touch b)]'; [[ x -eq 1 ]]",
            "x='a[$(touch b)]'; [ -v 'a[x]' ]",
            "x='a[$(touch b)]'; printf -v 'a[x]' c",
            "x='a[$(touch b)]'; ((x))",
            "pwd='a[$(touch b)]'; ((pwd))",
            "x='a[$(touch b)]'; echo $((x))",
            "x='a[$(touch b)]'; echo \"$(( $x ))\"",
            "x='a[$(touch b)]'; echo $[x]",
            "x='a[$(touch b)]'; echo ${a[x]}",
            "x='a[$(touch b)]'; echo $a[x]",
            "x='a[$(touch b)]'; a=bc; echo ${a:x}",
            "x='a[$(touch b)]'; echo ${!x}",
            "for SECONDS in 'a[$(touch b)]'; do ls; done",
            "RANDOM='a[$(touch b)]'",
            "a=(1 2); x='a[$(touch b)1]'; echo $#a[x]",
            "echo $~x",
            "echo ${(e)x}",
            "ls *(e:'touch b':)",
            "if [[ -n a ]] touch b",
            "{ true } always { touch b }",
            "sed -i s/a/b/ c",
            "sed -n 'w b' a",
            "git commit -m a",
            "git branch new",
            "git diff --output=a",
            "git -c core.pager=touch log",
            "GIT_PAGER=touch git log",
            "git $X",
            "$X a",
            "gh pr create",
            "gh api -X POST a",
            "npm test",
            "bash -c 'cat a'",
            "xargs touch < a",
            "echo 'oops",
        ] {
            assert!(!only_looks(command), "{command}");
        }
        assert!(tool_only_looks("mcp__skipper__list_tasks"));
        assert!(!tool_only_looks("mcp__skipper__create_task"));
        assert!(!tool_only_looks("mcp__files__write_file"));
    }
}
