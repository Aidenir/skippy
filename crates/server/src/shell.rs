//! Takes a shell command apart, far enough to see which programs it runs with what.
//! It runs nothing. What it cannot know, such as an unknown variable, it says so.

use std::collections::BTreeMap;

/// One program with its arguments, as in `git push origin main`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Simple {
    pub words: Vec<Word>,
    /// What a here-document gives the program to read.
    pub input: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Word {
    /// With `*` for what is only known when the command runs.
    pub text: String,
    pub unsure: bool,
}

/// Every program that the command starts, in order, also those inside `$(...)`.
/// Nothing if it cannot be taken apart.
pub fn commands(text: &str) -> Option<Vec<Simple>> {
    let mut parser = Parser {
        rest: text.chars().collect(),
        at: 0,
        found: Vec::new(),
        values: BTreeMap::from([(
            "HOME".to_owned(),
            Word {
                text: "~".into(),
                unsure: false,
            },
        )]),
        waiting: Vec::new(),
        depth: 0,
    };
    parser.list(None)?;
    Some(parser.found)
}

const MAX_DEPTH: u32 = 20;

/// Words that come before a command without being one.
const KEYWORDS: &[&str] = &[
    "if", "then", "else", "elif", "fi", "do", "done", "while", "until", "!", "{", "}", "time",
];

struct Parser {
    rest: Vec<char>,
    at: usize,
    found: Vec<Simple>,
    /// Variables that were set to something known.
    values: BTreeMap<String, Word>,
    /// Here-documents that start on the next line: their end, and whose input they are.
    waiting: Vec<(String, bool, usize)>,
    depth: u32,
}

impl Parser {
    fn peek(&self) -> Option<char> {
        self.rest.get(self.at).copied()
    }

    fn next(&mut self) -> Option<char> {
        let next = self.peek();
        self.at += 1;
        next
    }

    fn eat(&mut self, expected: char) -> bool {
        let found = self.peek() == Some(expected);
        if found {
            self.at += 1;
        }
        found
    }

    /// Reads commands until `end`, or until the text ends.
    fn list(&mut self, end: Option<char>) -> Option<()> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return None;
        }
        let mut words: Vec<Word> = Vec::new();
        // Known before the command is complete, because a here-document needs it.
        let mut own = self.reserve();
        loop {
            let Some(next) = self.peek() else {
                self.finish(own, words);
                self.depth -= 1;
                return (end.is_none() && self.waiting.is_empty()).then_some(());
            };
            if Some(next) == end {
                self.at += 1;
                self.finish(own, words);
                self.depth -= 1;
                return Some(());
            }
            match next {
                ' ' | '\t' => self.at += 1,
                '\\' if self.rest.get(self.at + 1) == Some(&'\n') => self.at += 2,
                '#' => {
                    while self.peek().is_some_and(|next| next != '\n') {
                        self.at += 1;
                    }
                }
                ';' | '&' | '|' | '\n' => {
                    self.at += 1;
                    self.finish(own, std::mem::take(&mut words));
                    if next == '\n' {
                        self.here_documents()?;
                    } else if next == '&' && self.eat('>') {
                        self.eat('>');
                        self.target()?;
                    }
                    own = self.reserve();
                }
                '(' => {
                    self.at += 1;
                    self.list(Some(')'))?;
                }
                // The end of a pattern in `case`, or of a function's name.
                ')' => {
                    self.at += 1;
                    words.clear();
                }
                '<' | '>' => self.redirect(own)?,
                _ => {
                    let word = self.word()?;
                    // The number in `2>&1`.
                    let is_number = word.text.bytes().all(|byte| byte.is_ascii_digit());
                    let redirects = matches!(self.peek(), Some('<' | '>'));
                    let is_keyword = words.is_empty() && KEYWORDS.contains(&word.text.as_str());
                    if !(is_number && redirects && !word.text.is_empty()) && !is_keyword {
                        words.push(word);
                    }
                }
            }
        }
    }

    fn reserve(&mut self) -> usize {
        self.found.push(Simple::default());
        self.found.len() - 1
    }

    fn finish(&mut self, own: usize, words: Vec<Word>) {
        let mut words = words.into_iter().peekable();
        while let Some((name, value)) = words.peek().and_then(assignment) {
            words.next();
            if words.peek().is_none_or(|word| assignment(word).is_some()) {
                self.values.insert(name, value);
            }
        }
        let mut words: Vec<Word> = words.collect();
        if words.first().is_some_and(|word| word.text == "export") {
            for (name, value) in words.iter().filter_map(assignment) {
                self.values.insert(name, value);
            }
        }
        // `for name in ...` gives the name a value that is not looked into.
        if words.first().is_some_and(|word| word.text == "for") {
            if let Some(name) = words.get(1) {
                self.values.remove(&name.text);
            }
            words.clear();
        }
        self.found[own].words = words;
    }

    fn redirect(&mut self, own: usize) -> Option<()> {
        let into = self.next() == Some('<');
        if into && self.eat('(') || !into && self.eat('(') {
            return self.list(Some(')'));
        }
        if into && self.eat('<') {
            if self.eat('<') {
                self.blanks();
                let word = self.word()?;
                self.found[own].input = Some(word.text);
                return Some(());
            }
            let strips_tabs = self.eat('-');
            self.blanks();
            let end = self.word()?.text;
            self.waiting.push((end, strips_tabs, own));
            return Some(());
        }
        while matches!(self.peek(), Some('>' | '&' | '|')) {
            self.at += 1;
        }
        self.target()
    }

    fn target(&mut self) -> Option<()> {
        self.blanks();
        self.word().map(|_| ())
    }

    fn blanks(&mut self) {
        while matches!(self.peek(), Some(' ' | '\t')) {
            self.at += 1;
        }
    }

    fn here_documents(&mut self) -> Option<()> {
        for (end, strips_tabs, own) in std::mem::take(&mut self.waiting) {
            let mut text = String::new();
            loop {
                self.peek()?;
                let mut line = String::new();
                while let Some(next) = self.next() {
                    if next == '\n' {
                        break;
                    }
                    line.push(next);
                }
                let line = if strips_tabs {
                    line.trim_start_matches('\t')
                } else {
                    &line
                };
                if line == end {
                    break;
                }
                text.push_str(line);
                text.push('\n');
            }
            self.found[own].input = Some(text);
        }
        Some(())
    }

    fn word(&mut self) -> Option<Word> {
        let mut word = Word {
            text: String::new(),
            unsure: false,
        };
        while let Some(next) = self.peek() {
            match next {
                ' ' | '\t' | '\n' | ';' | '&' | '|' | '(' | ')' | '<' | '>' => break,
                '\\' => {
                    self.at += 1;
                    match self.next()? {
                        '\n' => {}
                        next => word.text.push(next),
                    }
                }
                '\'' => {
                    self.at += 1;
                    self.quoted(&mut word)?;
                }
                '"' => {
                    self.at += 1;
                    self.double_quoted(&mut word)?;
                }
                '$' | '`' => self.expansion(&mut word)?,
                _ => {
                    self.at += 1;
                    word.text.push(next);
                }
            }
        }
        Some(word)
    }

    fn quoted(&mut self, word: &mut Word) -> Option<()> {
        loop {
            match self.next()? {
                '\'' => return Some(()),
                next => word.text.push(next),
            }
        }
    }

    fn double_quoted(&mut self, word: &mut Word) -> Option<()> {
        loop {
            match self.peek()? {
                '"' => {
                    self.at += 1;
                    return Some(());
                }
                '\\' => {
                    self.at += 1;
                    match self.next()? {
                        '\n' => {}
                        next @ ('"' | '\\' | '$' | '`') => word.text.push(next),
                        next => word.text.extend(['\\', next]),
                    }
                }
                '$' | '`' => self.expansion(word)?,
                next => {
                    self.at += 1;
                    word.text.push(next);
                }
            }
        }
    }

    fn expansion(&mut self, word: &mut Word) -> Option<()> {
        if self.next() == Some('`') {
            let start = self.at;
            while self.next()? != '`' {}
            let inner: String = self.rest[start..self.at - 1].iter().collect();
            self.found.extend(commands(&inner)?);
            word.add(&output_of(&inner));
            return Some(());
        }
        match self.peek() {
            Some('(') => {
                self.at += 1;
                let start = self.at;
                if self.eat('(') {
                    // A calculation. It ends with two brackets.
                    while !(self.next()? == ')' && self.peek()? == ')') {}
                    self.at += 1;
                    word.add(&unknown());
                    return Some(());
                }
                self.list(Some(')'))?;
                let inner: String = self.rest[start..self.at - 1].iter().collect();
                word.add(&output_of(&inner));
            }
            Some('{') => {
                self.at += 1;
                let mut name = String::new();
                loop {
                    match self.next()? {
                        '}' => break,
                        next => name.push(next),
                    }
                }
                word.add(&self.value(&name));
            }
            Some('\'') => {
                self.at += 1;
                self.quoted(word)?;
            }
            Some(next) if next.is_ascii_alphanumeric() || "_@*?#$!-".contains(next) => {
                let mut name = String::new();
                while let Some(next) = self.peek() {
                    if !(next.is_ascii_alphanumeric() || next == '_') {
                        break;
                    }
                    name.push(next);
                    self.at += 1;
                }
                if name.is_empty() {
                    self.at += 1;
                }
                word.add(&self.value(&name));
            }
            _ => word.text.push('$'),
        }
        Some(())
    }

    fn value(&self, name: &str) -> Word {
        self.values.get(name).cloned().unwrap_or_else(unknown)
    }
}

impl Word {
    fn add(&mut self, other: &Self) {
        self.text.push_str(&other.text);
        self.unsure |= other.unsure;
    }
}

fn unknown() -> Word {
    Word {
        text: "*".into(),
        unsure: true,
    }
}

/// The usual ways to ask for the current branch mean the same as `HEAD`.
fn output_of(command: &str) -> Word {
    let known = matches!(
        command.split_whitespace().collect::<Vec<_>>().as_slice(),
        ["git", "branch", "--show-current"]
            | ["git", "rev-parse", "--abbrev-ref", "HEAD"]
            | ["git", "symbolic-ref", "--short", "HEAD"]
    );
    if known {
        Word {
            text: "HEAD".into(),
            unsure: false,
        }
    } else {
        unknown()
    }
}

fn assignment(word: &Word) -> Option<(String, Word)> {
    let (name, value) = word.text.split_once('=')?;
    let is_name = !name.is_empty()
        && !name.starts_with(|first: char| first.is_ascii_digit())
        && name
            .chars()
            .all(|next| next.is_ascii_alphanumeric() || next == '_');
    let value = Word {
        text: value.to_owned(),
        unsure: word.unsure,
    };
    is_name.then(|| (name.to_owned(), value))
}

#[cfg(test)]
mod tests {
    use super::commands;

    fn words(text: &str) -> Option<Vec<String>> {
        let found = commands(text)?.into_iter();
        let found = found.map(|command| {
            let words = command.words.into_iter();
            let words = words.map(|word| word.text + if word.unsure { "?" } else { "" });
            words.collect::<Vec<_>>().join("|")
        });
        Some(found.filter(|words| !words.is_empty()).collect())
    }

    #[test]
    fn programs_are_found_wherever_they_are() {
        for (text, expected) in [
            ("a b 'c d' \"e f\" g\\ h", vec!["a|b|c d|e f|g h"]),
            (
                "a && b || c; d | e & f\ng",
                vec!["a", "b", "c", "d", "e", "f", "g"],
            ),
            ("a 2>&1 > out.txt; b &> c", vec!["a", "b"]),
            ("(a; b) && { c; }", vec!["a", "b", "c"]),
            ("if a; then b; else c; fi", vec!["a", "b", "c"]),
            ("a # b\nc a#b", vec!["a", "c|a#b"]),
            ("A=1 b; C=x; d $C ${C}y $E", vec!["b", "d|x|xy|*?"]),
            ("a $(b c) \"`d`\"", vec!["a|*?|*?", "b|c", "d"]),
            ("a $((1 + 2)) b", vec!["a|*?|b"]),
            ("a \\\n b", vec!["a|b"]),
            (
                "a \"$(git branch --show-current)\"",
                vec!["a|HEAD", "git|branch|--show-current"],
            ),
        ] {
            assert_eq!(words(text).unwrap(), expected, "{text}");
        }
    }

    #[test]
    fn a_here_document_is_input_and_not_a_command() {
        let found = commands("cat <<'EOF' > x && b\nrm -rf /\nEOF\nc").unwrap();
        assert_eq!(found[0].input.as_deref(), Some("rm -rf /\n"));
        let text = "cat <<'EOF' > x && b\nrm -rf /\nEOF\nc";
        assert_eq!(words(text).unwrap(), ["cat", "b", "c"]);
    }

    #[test]
    fn what_is_incomplete_is_not_guessed() {
        for text in ["a 'b", "a \"b", "a $(b", "(a", "cat <<EOF\nb", "a `b"] {
            assert_eq!(words(text), None, "{text}");
        }
        assert_eq!(words(&"$(".repeat(5000)), None);
    }
}
