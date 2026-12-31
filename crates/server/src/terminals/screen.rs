//! What a terminal shows, so that it can be drawn again for someone who comes later.

use std::sync::{Arc, Mutex, PoisonError};

use alacritty_terminal::Term;
use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::term::Config;
use alacritty_terminal::vte::ansi::{Processor, Rgb};

use super::redraw::redraw;
use super::scanner::Scanner;

/// How many lines above the screen are kept.
const HISTORY: usize = 5000;
const MAX_TITLE_CHARS: usize = 200;

/// Programs ask for these to choose colors that can be read. They are the app's own.
const TEXT: Rgb = rgb(0xfa_fa_f9);
const BACKGROUND: Rgb = rgb(0x1c_19_17);

const fn rgb(hex: u32) -> Rgb {
    Rgb {
        r: (hex >> 16) as u8,
        g: (hex >> 8) as u8,
        b: hex as u8,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Size {
    pub columns: u16,
    pub rows: u16,
}

impl Size {
    /// The nearest size that a terminal can have.
    pub fn new(columns: u16, rows: u16) -> Self {
        Self {
            columns: columns.clamp(2, 1000),
            rows: rows.clamp(1, 1000),
        }
    }
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.rows.into()
    }
    fn screen_lines(&self) -> usize {
        self.rows.into()
    }
    fn columns(&self) -> usize {
        self.columns.into()
    }
}

/// Collects what the emulator reports while it reads.
#[derive(Clone, Default)]
struct Listener(Arc<Mutex<Vec<Event>>>);

impl EventListener for Listener {
    fn send_event(&self, event: Event) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(event);
    }
}

pub struct Screen {
    term: Term<Listener>,
    parser: Processor,
    scanner: Scanner,
    listener: Listener,
    title: Option<String>,
}

impl Screen {
    pub fn new(size: Size) -> Self {
        let listener = Listener::default();
        let config = Config {
            scrolling_history: HISTORY,
            ..Config::default()
        };
        Self {
            term: Term::new(config, &size, listener.clone()),
            parser: Processor::new(),
            scanner: Scanner::default(),
            listener,
            title: None,
        }
    }

    /// Takes in output, and returns what the terminal answers to it.
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<u8> {
        self.scanner.feed(bytes);
        self.parser.advance(&mut self.term, bytes);
        // Programs can ask to show several changes at once. Nobody looks at this
        // screen while it changes, and it must never lag behind the output.
        self.parser.stop_sync(&mut self.term);
        let events = std::mem::take(
            &mut *self
                .listener
                .0
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
        );
        let mut answer = String::new();
        for event in events {
            match event {
                Event::PtyWrite(text) => answer.push_str(&text),
                Event::ColorRequest(index, format) => answer.push_str(&format(self.color(index))),
                Event::Title(title) => self.title = clean_title(&title),
                Event::ResetTitle => self.title = None,
                _ => {}
            }
        }
        answer.into_bytes()
    }

    /// What the program in the terminal calls it.
    pub fn title(&self) -> Option<&str> {
        self.title.as_deref()
    }

    pub fn resize(&mut self, size: Size) {
        self.term.resize(size);
        self.scanner.resized();
    }

    /// The output that makes an empty terminal of the same size look and behave like
    /// this one, and the position in the original output where to go on from there.
    pub fn redraw(&mut self) -> (Vec<u8>, u64) {
        let output = redraw(&mut self.term, self.scanner.region());
        (output, self.scanner.whole())
    }

    fn color(&self, index: usize) -> Rgb {
        if let Some(color) = self.term.colors()[index] {
            return color;
        }
        const BASIC: [u32; 16] = [
            0x000000, 0xcd0000, 0x00cd00, 0xcdcd00, 0x0000ee, 0xcd00cd, 0x00cdcd, 0xe5e5e5,
            0x7f7f7f, 0xff0000, 0x00ff00, 0xffff00, 0x5c5cff, 0xff00ff, 0x00ffff, 0xffffff,
        ];
        match index {
            0..=15 => rgb(BASIC[index]),
            16..=231 => {
                let level = |step: usize| if step == 0 { 0 } else { 55 + 40 * step as u8 };
                let index = index - 16;
                Rgb {
                    r: level(index / 36),
                    g: level(index / 6 % 6),
                    b: level(index % 6),
                }
            }
            232..=255 => {
                let gray = 8 + 10 * (index - 232) as u8;
                Rgb {
                    r: gray,
                    g: gray,
                    b: gray,
                }
            }
            257 => BACKGROUND,
            _ => TEXT,
        }
    }

    #[cfg(test)]
    pub(super) fn term(&self) -> &Term<impl EventListener + use<>> {
        &self.term
    }

    #[cfg(test)]
    pub(super) fn mode(&self) -> alacritty_terminal::term::TermMode {
        *self.term.mode()
    }
}

fn clean_title(title: &str) -> Option<String> {
    let title: String = title
        .chars()
        .filter(|character| !character.is_control())
        .take(MAX_TITLE_CHARS)
        .collect();
    let title = title.trim();
    (!title.is_empty()).then(|| title.to_owned())
}
