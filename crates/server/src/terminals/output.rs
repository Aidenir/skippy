//! The output of a terminal: what it shows now, and the last part of the bytes themselves.

use std::collections::VecDeque;

use super::screen::{Screen, Size};

/// Someone who is further behind than this gets the screen drawn again instead. That
/// also keeps a program that never stops writing from filling the memory.
const KEPT: usize = 1024 * 1024;
const MAX_PIECE: usize = 32 * 1024;
/// Positions start here, so that there is always room in front of the output for the
/// bytes of a redraw.
const START: u64 = 1 << 40;

pub struct Output {
    screen: Screen,
    size: Size,
    recent: VecDeque<u8>,
    end: u64,
    /// What came before this was meant for another size.
    resized_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Piece {
    pub position: u64,
    pub reset: bool,
    pub bytes: Vec<u8>,
}

impl Piece {
    pub fn end(&self) -> u64 {
        self.position + self.bytes.len() as u64
    }
}

impl Output {
    pub fn new(size: Size) -> Self {
        Self {
            screen: Screen::new(size),
            size,
            recent: VecDeque::new(),
            end: START,
            resized_at: START,
        }
    }

    /// Takes in new output, and returns what the terminal answers to it.
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<u8> {
        self.end += bytes.len() as u64;
        self.recent.extend(bytes);
        let excess = self.recent.len().saturating_sub(KEPT);
        self.recent.drain(..excess);
        self.screen.feed(bytes)
    }

    /// Returns whether the size is a new one.
    pub fn resize(&mut self, size: Size) -> bool {
        if size == self.size {
            return false;
        }
        self.size = size;
        self.screen.resize(size);
        self.resized_at = self.end;
        true
    }

    pub fn title(&self) -> Option<&str> {
        self.screen.title()
    }

    /// Whether someone who has everything up to `position` can carry on from there after
    /// being away.
    pub fn can_continue(&self, position: u64) -> bool {
        self.is_kept(position) && position >= self.resized_at
    }

    fn is_kept(&self, position: u64) -> bool {
        (self.end - self.recent.len() as u64..=self.end).contains(&position)
    }

    /// What comes after `position`, or everything again when that is gone or missing.
    /// Returns nothing when there is nothing new.
    pub fn after(&mut self, position: Option<u64>) -> Option<Piece> {
        match position {
            Some(position) if position == self.end => None,
            Some(position) if self.is_kept(position) => {
                let from = self.recent.len() - (self.end - position) as usize;
                let to = self.recent.len().min(from + MAX_PIECE);
                Some(Piece {
                    position,
                    reset: false,
                    bytes: self.recent.range(from..to).copied().collect(),
                })
            }
            _ => Some(self.redraw()),
        }
    }

    pub fn redraw(&mut self) -> Piece {
        let (bytes, whole) = self.screen.redraw();
        let whole = START + whole;
        // The start of a sequence that goes on for very long can be gone.
        let end = if self.is_kept(whole) { whole } else { self.end };
        Piece {
            position: end - bytes.len() as u64,
            reset: true,
            bytes,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn output() -> Output {
        Output::new(Size::new(80, 24))
    }

    #[test]
    fn a_newcomer_gets_the_screen_and_then_what_is_new() {
        let mut output = output();
        output.feed(b"one\x1b[3");
        let first = output.after(None).unwrap();
        assert!(first.reset);
        // The unfinished sequence comes again, because it had no effect yet.
        let second = output.after(Some(first.end())).unwrap();
        assert_eq!((second.reset, &second.bytes[..]), (false, &b"\x1b[3"[..]));
        assert_eq!(output.after(Some(second.end())), None);
        output.feed(b"1mtwo");
        let third = output.after(Some(second.end())).unwrap();
        assert_eq!(third.bytes, b"1mtwo");
        assert_eq!(output.after(Some(third.end())), None);
    }

    #[test]
    fn someone_who_is_far_behind_starts_over() {
        let mut output = output();
        let start = output.after(None).unwrap().end();
        for _ in 0..3 {
            output.feed(&vec![b'x'; KEPT / 2]);
        }
        let piece = output.after(Some(start)).unwrap();
        assert!(piece.reset);
        assert_eq!(output.after(Some(piece.end())), None);
        // Something that never was a position.
        assert!(output.after(Some(3)).unwrap().reset);
        assert!(output.after(Some(u64::MAX)).unwrap().reset);
    }

    #[test]
    fn output_for_another_size_is_not_repeated() {
        let mut output = output();
        output.feed(b"before");
        let end = output.after(None).unwrap().end();
        assert!(output.can_continue(end));
        output.feed(b"more");
        assert!(output.can_continue(end));
        assert!(output.resize(Size::new(40, 24)));
        assert!(!output.can_continue(end));
        assert!(output.can_continue(end + 4));
        assert!(!output.resize(Size::new(40, 24)));
    }

    #[test]
    fn much_output_comes_in_pieces() {
        let mut output = output();
        let mut position = output.after(None).unwrap().end();
        let sent: Vec<u8> = (0..100_000u32)
            .map(|number| b'a' + (number % 26) as u8)
            .collect();
        output.feed(&sent);
        let mut received = Vec::new();
        while let Some(piece) = output.after(Some(position)) {
            assert!(!piece.reset && piece.position == position);
            position = piece.end();
            received.extend(piece.bytes);
        }
        assert_eq!(received, sent);
    }
}
