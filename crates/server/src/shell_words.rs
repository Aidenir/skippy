//! Takes a shell command apart, far enough to see which programs it runs with what.
//! It runs nothing. What it cannot know, such as an unknown variable, it says so.

use std::collections::{BTreeMap, BTreeSet};

/// One program with its arguments, as in `git push origin main`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Simple {
    pub words: Vec<Word>,
    /// What a here-document gives the program to read.
    pub input: Option<String>,
    /// Whether it reads from another program, a file or a here-document.
    pub is_fed: bool,
    /// The subshells that it runs in, from the outermost. What changes in one, such as the
    /// folder, is over at its end.
    pub subshells: Vec<u32>,
    /// Whether it may not run at all, as after `if` or `||`.
    pub is_conditional: bool,
    /// Commands with the same number are joined with `&&`, so each one that runs shows that
    /// those before it worked.
    pub chain: u32,
    /// Whether it comes after `&&`, so that it only runs if what is before it works.
    pub follows_and: bool,
    /// Whether it may run again after what comes later.
    pub repeats: bool,
    /// The files that it reads or writes with `<` and `>`.
    pub files: Vec<Word>,
    /// The values that it gets as variables, as in `A=b program`.
    pub variables: Vec<Word>,
    /// What it puts into variables for later, as in `A=b` and `for A in b c`, or gives in
    /// place of one, as in `${A:-b}`.
    pub given: Vec<Word>,
}

/// A here-document that starts on the next line.
struct HereDocument {
    end: String,
    strips_tabs: bool,
    /// Whether the shell looks for `$` in it.
    expands: bool,
    /// Whose input it is.
    own: usize,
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
    Some(parsed(text)?.found)
}

/// The same, but nothing unless these are commands that just follow each other. With
/// loops, calculations or variables of its own, a shell can run what is in a quoted text.
pub fn plain_commands(text: &str) -> Option<Vec<Simple>> {
    let parser = parsed(text)?;
    parser.is_plain.then_some(parser.found)
}

fn parsed(text: &str) -> Option<Parser> {
    let mut parser = Parser::new(text, 0, BTreeSet::new());
    parser.list(None)?;
    if parser.varying.is_empty() {
        return Some(parser);
    }
    // Which of its values a variable has where is not worked out, so it has none.
    let mut parser = Parser::new(text, 0, parser.varying);
    parser.list(None)?;
    Some(parser)
}

fn is_name(next: char) -> bool {
    next.is_ascii_alphanumeric() || next == '_'
}

const MAX_DEPTH: u32 = 20;

/// Longer words are not kept, because variables could make them grow without end.
const MAX_WORD: usize = 200_000;

/// Stands for a blank that splits a word in two, from a variable without quotes.
const SPLIT: char = '\u{e000}';

/// Programs that give a variable another value.
const SETTERS: &[&str] = &[
    "read",
    "unset",
    "mapfile",
    "readarray",
    "getopts",
    "printf",
    "let",
];

const DECLARATIONS: &[&str] = &["export", "declare", "typeset", "local", "readonly"];

/// Words that come before a command without being one.
const KEYWORDS: &[&str] = &[
    "if", "then", "else", "elif", "fi", "do", "done", "while", "until", "!", "{", "}", "time",
];

const LOOPS: &[&str] = &["for", "select", "foreach"];

/// Words after which a name or a value follows, and not a command.
const STARTS_BLOCK: &[&str] = &["for", "select", "foreach", "repeat", "case"];

/// Where one part of a command ends and where the next begins.
type Cut = (usize, usize);

struct Parser {
    rest: Vec<char>,
    at: usize,
    found: Vec<Simple>,
    /// Variables that were set to something known.
    values: BTreeMap<String, Word>,
    /// Variables that get more than one value, or perhaps none.
    varying: BTreeSet<String>,
    waiting: Vec<HereDocument>,
    depth: u32,
    subshells: Vec<u32>,
    last_subshell: u32,
    /// How many `if`, `while` and so on it is inside.
    blocks: u32,
    loops: u32,
    /// Whether a function was defined. What it does happens later, or never.
    has_function: bool,
    follows_or: bool,
    chain: u32,
    last_chain: u32,
    /// After `set -e`, a command that fails ends it all.
    stops_early: bool,
    follows_and: bool,
    /// Whether there are only commands that follow each other, without anything that sets
    /// or takes apart a variable.
    is_plain: bool,
    /// For the command that is read next.
    given: Vec<Word>,
}

impl Parser {
    fn new(text: &str, depth: u32, varying: BTreeSet<String>) -> Self {
        let home = Word {
            text: "~".into(),
            unsure: false,
        };
        Self {
            rest: text.chars().collect(),
            at: 0,
            found: Vec::new(),
            values: BTreeMap::from([("HOME".to_owned(), home)]),
            varying,
            waiting: Vec::new(),
            depth,
            subshells: Vec::new(),
            last_subshell: 0,
            blocks: 0,
            loops: 0,
            has_function: false,
            follows_or: false,
            chain: 0,
            last_chain: 0,
            stops_early: false,
            follows_and: false,
            is_plain: true,
            given: Vec::new(),
        }
    }

    fn start_chain(&mut self) {
        self.last_chain += 1;
        self.chain = self.last_chain;
    }

    fn is_conditional(&self) -> bool {
        self.blocks > 0 || self.has_function || self.follows_or
    }

    fn set(&mut self, name: String, value: Word) {
        let differs = self.values.get(&name).is_some_and(|known| *known != value);
        if differs || self.is_conditional() {
            self.varying.insert(name.clone());
        }
        self.values.insert(name, value);
    }

    fn keyword(&mut self, word: &str) {
        match word {
            "if" => self.blocks += 1,
            "while" | "until" => {
                self.blocks += 1;
                self.loops += 1;
            }
            "fi" => self.blocks = self.blocks.saturating_sub(1),
            "done" => {
                self.blocks = self.blocks.saturating_sub(1);
                self.loops = self.loops.saturating_sub(1);
            }
            _ => {}
        }
    }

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
        let mut cuts: Vec<Cut> = Vec::new();
        // Known before the command is complete, because a here-document needs it.
        let mut own = self.reserve();
        loop {
            let Some(next) = self.peek() else {
                self.finish(own, words, &cuts);
                self.depth -= 1;
                return (end.is_none() && self.waiting.is_empty()).then_some(());
            };
            if Some(next) == end {
                self.at += 1;
                self.finish(own, words, &cuts);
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
                    self.finish(own, std::mem::take(&mut words), &std::mem::take(&mut cuts));
                    // `||` only starts another command, and so does `&&`.
                    let is_pipe = next == '|' && !self.eat('|');
                    let is_or = next == '|' && !is_pipe;
                    let is_background = next == '&' && self.peek() != Some('>') && !self.eat('&');
                    if is_pipe {
                        self.eat('&');
                    }
                    if is_pipe || is_background {
                        self.isolate(own);
                        let words = &self.found[own].words;
                        self.stops_early &= words.first().is_none_or(|word| word.text != "set");
                    }
                    if next == '\n' {
                        self.here_documents()?;
                    } else if next == '&' && self.eat('>') {
                        self.eat('>');
                        self.target(own)?;
                    }
                    // `a || b && c` can come to `c` without `b`.
                    let ends = matches!(next, ';' | '\n') || is_background;
                    self.follows_or = is_or || self.follows_or && !ends;
                    if is_background {
                        self.found[own].is_conditional = true;
                    }
                    // `a && b`, or a new line after `&&`
                    let is_empty = self.found[own].words.is_empty();
                    let is_and = next == '&' && !is_background;
                    // `set -e` lets a failure before `&&` pass.
                    let stops = self.stops_early && self.blocks == 0 && !self.follows_and;
                    let joins =
                        is_and || matches!(next, ';' | '\n') && stops || next == '\n' && is_empty;
                    if !joins {
                        self.start_chain();
                    }
                    self.follows_and = is_and || self.follows_and && is_empty;
                    own = self.reserve();
                    self.found[own].is_fed = is_pipe;
                    if is_pipe {
                        self.isolate(own);
                    }
                }
                '(' => {
                    self.at += 1;
                    self.is_plain = false;
                    // `name()`, but not `list=()`
                    if self.peek() == Some(')')
                        && words.last().is_some_and(|word| !word.text.ends_with('='))
                    {
                        self.at += 1;
                        self.has_function = true;
                        words.clear();
                        cuts.clear();
                    } else {
                        let before = self.found.len();
                        self.subshell()?;
                        if words
                            .first()
                            .is_some_and(|word| LOOPS.contains(&word.text.as_str()))
                        {
                            let inside = self.found[before..].iter();
                            self.given.extend(inside.flat_map(|one| one.words.clone()));
                        }
                        // `for a (b c) d` in zsh, and `case a in (b) c` in every shell
                        cuts.push((words.len(), words.len()));
                    }
                }
                // The end of a pattern in `case`, or of a function's name.
                ')' => {
                    self.at += 1;
                    words.clear();
                    cuts.clear();
                }
                '<' | '>' => self.redirect(own)?,
                _ => {
                    let start = self.at;
                    let word = self.word()?;
                    // In zsh a command can follow right after these.
                    let written: String = self.rest[start..self.at].iter().collect();
                    let is_cut = ["]]", "{", "}"].contains(&written.as_str());
                    // The number in `2>&1`.
                    let is_number = word.text.bytes().all(|byte| byte.is_ascii_digit());
                    let redirects = matches!(self.peek(), Some('<' | '>'));
                    let is_keyword = words.is_empty() && KEYWORDS.contains(&word.text.as_str());
                    let defines = words.first().is_some_and(|word| word.text == "function");
                    if is_keyword {
                        self.is_plain = false;
                        self.keyword(&word.text);
                        self.mark(own);
                        self.found[own].is_conditional |= word.text == "!";
                    } else if defines && word.text == "{" {
                        self.has_function = true;
                        words.clear();
                        cuts.clear();
                    } else if !(is_number && redirects && !word.text.is_empty()) {
                        let is_value = assignment(&word).is_some()
                            && words.iter().all(|word| assignment(word).is_some());
                        if is_value {
                            words.push(word.whole());
                        } else {
                            words.extend(word.split());
                        }
                        if is_cut {
                            cuts.push((words.len() - 1, words.len()));
                        }
                    }
                }
            }
        }
    }

    /// Reads what follows `(`.
    fn subshell(&mut self) -> Option<()> {
        self.last_subshell += 1;
        self.subshells.push(self.last_subshell);
        let values = self.values.clone();
        let chain = self.chain;
        let stops_early = self.stops_early;
        let follows_and = std::mem::take(&mut self.follows_and);
        self.start_chain();
        let follows_or = std::mem::take(&mut self.follows_or);
        self.blocks += u32::from(follows_or);
        self.list(Some(')'))?;
        self.blocks = self.blocks.saturating_sub(u32::from(follows_or));
        self.follows_or = follows_or;
        self.values = values;
        self.chain = chain;
        self.stops_early = stops_early;
        self.follows_and = follows_and;
        self.subshells.pop();
        Some(())
    }

    /// A part of a pipe, and what runs in the background, have a subshell for themselves.
    fn isolate(&mut self, own: usize) {
        self.last_subshell += 1;
        self.found[own].subshells.push(self.last_subshell);
    }

    fn reserve(&mut self) -> usize {
        self.found.push(Simple {
            subshells: self.subshells.clone(),
            ..Simple::default()
        });
        let own = self.found.len() - 1;
        self.mark(own);
        own
    }

    fn mark(&mut self, own: usize) {
        self.found[own].chain = self.chain;
        self.found[own].follows_and = self.follows_and;
        self.found[own].is_conditional = self.is_conditional();
        self.found[own].repeats = self.loops > 0 || self.has_function;
    }

    /// Keeps the command, and also each part of it that could be one in zsh, such as `b` in
    /// `if [[ a ]] b` and `while (a) { b }`. Whether it is one is not worked out.
    fn finish(&mut self, own: usize, words: Vec<Word>, cuts: &[Cut]) {
        let first = words.first().map_or("", |word| word.text.as_str());
        let mut cuts = cuts.to_vec();
        if first == "repeat" && words.len() > 2 {
            cuts.insert(0, (2, 2));
        }
        let mut parts = Vec::new();
        let mut start = 0;
        for (end, next) in cuts.into_iter().chain([(words.len(), words.len())]) {
            parts.push(words.get(start..end).unwrap_or_default().to_vec());
            start = next;
        }
        let is_beginning = |word: &Word| {
            KEYWORDS.contains(&word.text.as_str()) || ["always", "do"].contains(&&*word.text)
        };
        for part in &mut parts[1..] {
            let count = part.iter().take_while(|word| is_beginning(word)).count();
            part.drain(..count);
        }
        self.finish_one(own, words);
        if parts[1..].iter().all(Vec::is_empty) {
            return;
        }
        self.is_plain = false;
        let own = self.found[own].clone();
        for part in parts.into_iter().filter(|part| !part.is_empty()) {
            if STARTS_BLOCK.contains(&part[0].text.as_str()) {
                continue;
            }
            self.found.push(Simple {
                words: Vec::new(),
                variables: Vec::new(),
                is_conditional: true,
                repeats: true,
                ..own.clone()
            });
            self.finish_one(self.found.len() - 1, part);
        }
    }

    fn finish_one(&mut self, own: usize, words: Vec<Word>) {
        let mut words = words.into_iter().peekable();
        while let Some((name, value)) = words.peek().and_then(assignment) {
            self.is_plain = false;
            words.next();
            if words.peek().is_none_or(|word| assignment(word).is_some()) {
                self.given.push(value.clone());
                self.set(name, value);
            } else {
                self.found[own].variables.push(value);
            }
        }
        let mut words: Vec<Word> = words.collect();
        let first = words.first().map(|word| word.text.clone());
        let first = first.unwrap_or_default();
        if DECLARATIONS.contains(&first.as_str()) {
            for (name, value) in words.iter().filter_map(assignment) {
                self.given.push(value.clone());
                self.set(name, value);
            }
        }
        let stops = |word: &Word| word.text.starts_with('-') && word.text.contains('e');
        if first == "set" {
            self.given.extend(words.iter().skip(1).cloned());
            let ends = words.iter().any(|word| word.text.starts_with('+'));
            let is_here = self.found[own].subshells == self.subshells;
            let starts = words.get(1).is_some_and(stops);
            let starts = starts && is_here && !self.found[own].is_conditional;
            self.stops_early = !ends && (self.stops_early || starts);
        }
        if SETTERS.contains(&first.as_str()) {
            let names = words[1..].iter().map(|word| word.text.clone());
            self.varying.extend(names);
        }
        // `for name in ...` gives the name a value that is not looked into.
        if LOOPS.contains(&first.as_str()) {
            self.is_plain = false;
            self.given.extend(words.iter().skip(2).cloned());
            if let Some(name) = words.get(1) {
                self.varying.insert(name.text.clone());
            }
            self.blocks += 1;
            self.loops += 1;
            words.clear();
        }
        self.found[own].words = words;
        self.found[own].given = std::mem::take(&mut self.given);
    }

    fn redirect(&mut self, own: usize) -> Option<()> {
        let into = self.next() == Some('<');
        self.found[own].is_fed |= into;
        if into && self.eat('(') || !into && self.eat('(') {
            return self.subshell();
        }
        if into && self.eat('<') {
            if self.eat('<') {
                self.blanks();
                let word = self.word()?;
                self.found[own].input = Some(word.whole().text);
                return Some(());
            }
            let strips_tabs = self.eat('-');
            self.blanks();
            let start = self.at;
            let end = self.word()?.text;
            let written = &self.rest[start..self.at];
            let expands = !written.iter().any(|next| ['\'', '"', '\\'].contains(next));
            self.waiting.push(HereDocument {
                end,
                strips_tabs,
                expands,
                own,
            });
            return Some(());
        }
        let mut is_copy = false;
        while let Some(next @ ('>' | '&' | '|')) = self.peek() {
            is_copy = next == '&';
            self.at += 1;
        }
        if is_copy {
            // `2>&1` and `2>&-` name no file.
            let start = self.at;
            while self
                .peek()
                .is_some_and(|next| next.is_ascii_digit() || next == '-')
            {
                self.at += 1;
            }
            let ends = |next| " \t\n;&|<>()".contains(next);
            if self.at > start && self.peek().is_none_or(ends) {
                return Some(());
            }
            self.at = start;
        }
        self.target(own)
    }

    fn target(&mut self, own: usize) -> Option<()> {
        self.blanks();
        let file = self.word()?.whole();
        self.found[own].files.push(file);
        Some(())
    }

    fn blanks(&mut self) {
        while matches!(self.peek(), Some(' ' | '\t')) {
            self.at += 1;
        }
    }

    fn here_documents(&mut self) -> Option<()> {
        for document in std::mem::take(&mut self.waiting) {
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
                let line = if document.strips_tabs {
                    line.trim_start_matches('\t')
                } else {
                    &line
                };
                if line == document.end {
                    break;
                }
                text.push_str(line);
                text.push('\n');
            }
            if document.expands {
                text = self.expanded(&text)?;
            }
            self.found[document.own].input = Some(text);
        }
        Some(())
    }

    /// Text that the shell only looks for `$` in. What that runs is found too.
    fn expanded(&mut self, text: &str) -> Option<String> {
        let rest = std::mem::replace(&mut self.rest, text.chars().collect());
        let at = std::mem::take(&mut self.at);
        let mut word = Word {
            text: String::new(),
            unsure: false,
        };
        while let Some(next) = self.peek() {
            match next {
                '\\' => {
                    self.at += 1;
                    match self.next()? {
                        '\n' => {}
                        next @ ('\\' | '$' | '`') => word.text.push(next),
                        next => word.text.extend(['\\', next]),
                    }
                }
                '$' | '`' => self.expansion(&mut word)?,
                next => {
                    self.at += 1;
                    word.text.push(next);
                }
            }
        }
        self.rest = rest;
        self.at = at;
        Some(word.text)
    }

    /// Reads a part whose value does not matter, up to `end`. What it runs is found.
    fn skip_until(&mut self, end: char) -> Option<()> {
        let mut open = 0;
        loop {
            match self.peek()? {
                '$' | '`' => self.expansion(&mut unknown())?,
                next => {
                    self.at += 1;
                    match next {
                        '\\' => {
                            self.next()?;
                        }
                        '(' if end == ')' => open += 1,
                        next if next == end && open == 0 => return Some(()),
                        next if next == end => open -= 1,
                        _ => {}
                    }
                }
            }
        }
    }

    fn word(&mut self) -> Option<Word> {
        let mut word = Word {
            text: String::new(),
            unsure: false,
        };
        // Where a `{` without quotes is.
        let mut brace = None;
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
                '$' | '`' => {
                    let mut value = Word {
                        text: String::new(),
                        unsure: false,
                    };
                    self.expansion(&mut value)?;
                    let blank = [' ', '\t', '\n'];
                    value.text = value.text.replace(blank, &SPLIT.to_string());
                    word.add(&value);
                }
                _ => {
                    self.at += 1;
                    if next == '{' {
                        brace = Some(word.text.len());
                    }
                    word.text.push(next);
                    // `{a,b}` becomes several words.
                    if next == '}'
                        && let Some(inside) = brace.and_then(|start| word.text.get(start..))
                    {
                        word.unsure |= inside.contains(',') || inside.contains("..");
                    }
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
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return None;
        }
        self.expand(word)?;
        self.depth -= 1;
        Some(())
    }

    fn expand(&mut self, word: &mut Word) -> Option<()> {
        if self.next() == Some('`') {
            let mut inner = String::new();
            loop {
                match self.next()? {
                    '`' => break,
                    '\\' => match self.next()? {
                        next @ ('`' | '\\' | '$') => inner.push(next),
                        next => inner.extend(['\\', next]),
                    },
                    next => inner.push(next),
                }
            }
            let mut parser = Parser::new(&inner, self.depth, self.varying.clone());
            parser.list(None)?;
            self.is_plain &= parser.is_plain;
            let mut found = parser.found;
            self.last_subshell += 1;
            let before = self.last_chain + 1;
            self.last_chain = before + parser.last_chain;
            for simple in &mut found {
                simple.chain += before;
                let outside = self.subshells.iter().copied().chain([self.last_subshell]);
                // Their own numbers start again at one.
                simple.subshells = outside.chain(simple.subshells.iter().copied()).collect();
                simple.is_conditional |= self.is_conditional();
                simple.repeats |= self.loops > 0 || self.has_function;
            }
            self.found.extend(found);
            word.add(&output_of(&inner));
            return Some(());
        }
        match self.peek() {
            Some('(') => {
                self.at += 1;
                let start = self.at;
                if self.eat('(') {
                    // A calculation. It ends with two brackets.
                    self.skip_until(')')?;
                    if !self.eat(')') {
                        return None;
                    }
                    self.is_plain = false;
                    word.add(&unknown());
                    return Some(());
                }
                self.subshell()?;
                let inner: String = self.rest[start..self.at - 1].iter().collect();
                word.add(&output_of(&inner));
            }
            Some('{') => {
                self.at += 1;
                let start = self.at;
                self.skip_until('}')?;
                let name: String = self.rest[start..self.at - 1].iter().collect();
                self.is_plain &= name.chars().all(is_name);
                if let Some((_, instead)) = name.split_once(['-', '=', '+']) {
                    self.given.push(Word {
                        text: instead.to_owned(),
                        unsure: true,
                    });
                }
                // `${=a}` is `$a` in zsh, split into words.
                word.add(&self.value(name.trim_start_matches(['=', '~', '^'])));
            }
            Some('\'') => {
                self.at += 1;
                loop {
                    match self.next()? {
                        '\'' => break,
                        // What it stands for is not worked out.
                        '\\' => {
                            self.next()?;
                            word.add(&unknown());
                        }
                        next => word.text.push(next),
                    }
                }
            }
            Some('"') => {
                self.at += 1;
                self.double_quoted(word)?;
            }
            Some(next) if next.is_ascii_alphanumeric() || "_@*?#$!-".contains(next) => {
                let mut name = String::new();
                while let Some(next) = self.peek() {
                    if !is_name(next) {
                        break;
                    }
                    name.push(next);
                    self.at += 1;
                }
                if name.is_empty() {
                    self.at += 1;
                }
                // In zsh, `$a[b]` and `$#a` look into the variable too.
                let follows = self.peek();
                self.is_plain &= follows != Some('[');
                self.is_plain &= !name.is_empty() || !follows.is_some_and(is_name);
                word.add(&self.value(&name));
            }
            Some('=' | '~' | '^') if self.rest.get(self.at + 1).copied().is_some_and(is_name) => {
                // The same without brackets.
                self.is_plain = false;
                self.at += 1;
                let start = self.at;
                while self.peek().is_some_and(is_name) {
                    self.at += 1;
                }
                let name: String = self.rest[start..self.at].iter().collect();
                word.add(&self.value(&name));
            }
            next => {
                // Such as the calculation in `$[a]`, or `$~a` in zsh.
                self.is_plain &= !next.is_some_and(|next| "[~=^+:".contains(next));
                word.text.push('$');
            }
        }
        Some(())
    }

    fn value(&self, name: &str) -> Word {
        let known = self
            .values
            .get(name)
            .filter(|_| !self.varying.contains(name));
        known.cloned().unwrap_or_else(unknown)
    }
}

impl Word {
    /// With blanks where variables without quotes had them.
    fn whole(mut self) -> Self {
        self.text = self.text.replace(SPLIT, " ");
        self
    }

    fn split(self) -> Vec<Self> {
        if !self.text.contains(SPLIT) {
            return vec![self];
        }
        let parts = self.text.split(SPLIT).filter(|part| !part.is_empty());
        let part = |text: &str| Self {
            text: text.to_owned(),
            unsure: self.unsure,
        };
        parts.map(part).collect()
    }

    fn add(&mut self, other: &Self) {
        if self.text.len() + other.text.len() > MAX_WORD {
            *self = unknown();
            return;
        }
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

/// What a few common questions to git give, in a form that means the same.
fn output_of(command: &str) -> Word {
    let words: Vec<&str> = command.split_whitespace().collect();
    let known = match words.as_slice() {
        ["git", "branch", "--show-current"]
        | ["git", "rev-parse", "--abbrev-ref", "HEAD"]
        | ["git", "symbolic-ref", "--short", "HEAD"] => "HEAD",
        ["git", "rev-parse", "--show-toplevel"] | ["pwd"] => ".",
        _ => return unknown(),
    };
    Word {
        text: known.into(),
        unsure: false,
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
            ("a $((1 + (2))) b", vec!["a|*?|b"]),
            ("a $((1 + $(b)))", vec!["a|*?", "b"]),
            ("a ${X:-$(b c)}", vec!["a|*?", "b|c"]),
            ("a \"${X:-`b`}\"", vec!["a|*?", "b"]),
            ("a \\\n b", vec!["a|b"]),
            // The first of each is the whole, as another shell would read it.
            ("if [[ a ]] b c", vec!["[[|a|]]|b|c", "[[|a", "b|c"]),
            ("if [[ a || b ]] c", vec!["[[|a", "b|]]|c", "b", "c"]),
            ("for a (b c) d $a", vec!["b|c", "d|*?"]),
            (
                "{ a } always { b c }",
                vec!["a|}|always|{|b|c|}", "a", "b|c"],
            ),
            (
                "case a in (b) c d;; esac",
                vec!["case|a|in|c|d", "b", "c|d", "esac"],
            ),
            ("repeat 3 a b", vec!["repeat|3|a|b", "a|b"]),
            ("a '}' b", vec!["a|}|b"]),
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
    fn a_here_document_can_run_something() {
        let runs = "cat <<EOF\nit's $(a b) and `c`, \\$(d)\nEOF\ne";
        assert_eq!(words(runs).unwrap(), ["cat", "a|b", "c", "e"]);
        let input = commands(runs).unwrap()[0].input.clone().unwrap();
        assert_eq!(input, "it's * and *, $(d)\n");
        for end in ["'EOF'", "\"EOF\"", "\\EOF"] {
            let text = format!("cat <<{end}\n$(a b)\nEOF");
            assert_eq!(words(&text).unwrap(), ["cat"], "{text}");
        }
    }

    #[test]
    fn it_knows_who_reads_from_something_else() {
        let found = commands("a | b || c |& d; e < f && g <<< h").unwrap();
        let found = found.iter().filter(|command| !command.words.is_empty());
        let fed: Vec<bool> = found.map(|command| command.is_fed).collect();
        assert_eq!(fed, [false, true, false, true, true, true]);
    }

    #[test]
    fn what_is_incomplete_is_not_guessed() {
        for text in ["a 'b", "a \"b", "a $(b", "(a", "cat <<EOF\nb", "a `b"] {
            assert_eq!(words(text), None, "{text}");
        }
        for opening in ["$(", "${", "(", "`${", "\"$(", "$(( ", "<<<${", "<("] {
            let text = format!("a {}", opening.repeat(20_000));
            assert_eq!(words(&text), None, "{opening}");
        }
    }

    #[test]
    fn a_variable_cannot_grow_without_end() {
        let doubled = |(from, to)| format!("{to}=\"${from}${from}\"; ");
        let names: Vec<String> = (0..60).map(|number| format!("V{number}")).collect();
        let pairs = names.iter().zip(&names[1..]);
        let steps: String = pairs.map(doubled).collect();
        let found = words(&format!("V0=aaaaaaaa; {steps} a $V59")).unwrap();
        assert!(found[0].len() < 1000);
    }

    #[test]
    fn a_variable_with_several_values_is_unknown() {
        for text in [
            "A=x; if b; then A=y; fi; c $A",
            "if b; then A=x; fi; c $A",
            "A=x; b || A=y; c $A",
            "A=x; read A; c $A",
            "f() { c $A; }; A=x; f",
            "for A in x y; do c $A; done",
        ] {
            let found = words(text).unwrap();
            assert!(found.contains(&"c|*?".to_owned()), "{text} {found:?}");
        }
        assert_eq!(words("A=x; (A=x; b); c $A").unwrap(), ["b", "c|x"]);
    }

    #[test]
    fn a_word_can_become_several() {
        for (text, expected) in [
            ("A='b c'; $A d", "b|c|d"),
            ("A='b c'; a \"$A\"", "a|b c"),
            ("a {b,c}", "a|{b,c}?"),
            ("a '{b,c}' {b}", "a|{b,c}|{b}"),
            ("a $'b\\x41' $\"c\"", "a|b*41?|c"),
        ] {
            assert_eq!(words(text).unwrap(), [expected], "{text}");
        }
        let function = "m() { a b; }; function n { c; }; m";
        assert_eq!(words(function).unwrap(), ["a|b", "c", "m"]);
    }
}
