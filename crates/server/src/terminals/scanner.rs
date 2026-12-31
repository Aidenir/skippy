//! Follows where control sequences begin and end, and nothing of what they do.

/// Knows two things about a terminal's output that the emulator keeps to itself.
#[derive(Debug, Default)]
pub struct Scanner {
    state: State,
    position: u64,
    /// Where the last unfinished sequence or character begins.
    whole: u64,
    parameters: Vec<u8>,
    region: Option<(usize, usize)>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq)]
enum State {
    #[default]
    Text,
    /// This many bytes of a character are still to come.
    Character(u8),
    Escape,
    EscapeIntermediate,
    Control,
    String,
}

const ESCAPE: u8 = 0x1b;

impl Scanner {
    pub fn feed(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.next(*byte);
            self.position += 1;
            if self.state == State::Text {
                self.whole = self.position;
            }
        }
    }

    /// Everything before this position has had its effect, and nothing after it has.
    pub fn whole(&self) -> u64 {
        self.whole
    }

    /// The first and last line that scroll, counted from one, if that is not all of them.
    pub fn region(&self) -> Option<(usize, usize)> {
        self.region
    }

    pub fn resized(&mut self) {
        self.region = None;
    }

    fn next(&mut self, byte: u8) {
        self.state = match (self.state, byte) {
            (_, ESCAPE) => {
                // A character that was cut short had no effect of its own.
                self.whole = self.position;
                State::Escape
            }
            (_, 0x18 | 0x1a) => State::Text,
            (State::Character(left), 0x80..=0xbf) if left > 1 => State::Character(left - 1),
            (State::Character(_), 0x80..=0xbf) => State::Text,
            (State::Text | State::Character(_), _) => {
                self.whole = self.position;
                match byte {
                    0xc2..=0xdf => State::Character(1),
                    0xe0..=0xef => State::Character(2),
                    0xf0..=0xf4 => State::Character(3),
                    _ => State::Text,
                }
            }
            (State::Escape, b'[') => {
                self.parameters.clear();
                State::Control
            }
            (State::Escape, b']' | b'P' | b'X' | b'^' | b'_') => State::String,
            (State::Escape, 0x20..=0x2f) => State::EscapeIntermediate,
            (State::Escape, 0x30..=0x7e) => {
                if byte == b'c' {
                    self.region = None;
                }
                State::Text
            }
            (State::EscapeIntermediate, 0x30..=0x7e) => State::Text,
            (State::Control, 0x40..=0x7e) => {
                if byte == b'r' {
                    self.set_region();
                }
                State::Text
            }
            (State::Control, 0x20..=0x3f) => {
                if self.parameters.len() < 64 {
                    self.parameters.push(byte);
                }
                State::Control
            }
            // The bell ends the kind of string that sets a title.
            (State::String, 0x07) => State::Text,
            (state, _) => state,
        };
    }

    fn set_region(&mut self) {
        let Ok(text) = std::str::from_utf8(&self.parameters) else {
            return;
        };
        let mut numbers = text.split(';').map(|number| match number {
            "" => Ok(0),
            number => number.parse::<usize>(),
        });
        // Something other than numbers means that it is another sequence.
        let (Ok(top), Ok(bottom)) = (
            numbers.next().unwrap_or(Ok(0)),
            numbers.next().unwrap_or(Ok(0)),
        ) else {
            return;
        };
        let bottom = if bottom == 0 { usize::MAX } else { bottom };
        let top = top.max(1);
        if top < bottom {
            self.region = (top > 1 || bottom < usize::MAX).then_some((top, bottom));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn whole_after(text: &[u8]) -> u64 {
        let mut scanner = Scanner::default();
        scanner.feed(text);
        scanner.whole()
    }

    #[test]
    fn an_unfinished_sequence_or_character_does_not_count() {
        assert_eq!(whole_after(b"ab"), 2);
        assert_eq!(whole_after(b"ab\x1b"), 2);
        assert_eq!(whole_after(b"ab\x1b[31"), 2);
        assert_eq!(whole_after(b"ab\x1b[31m"), 7);
        assert_eq!(whole_after(b"ab\x1b]0;title"), 2);
        assert_eq!(whole_after(b"ab\x1b]0;title\x07"), 12);
        assert_eq!(whole_after(b"ab\x1b]0;title\x1b\\"), 13);
        assert_eq!(whole_after(b"ab\x1b(0"), 5);
        assert_eq!(whole_after("aé".as_bytes()), 3);
        assert_eq!(whole_after(&"aé".as_bytes()[..2]), 1);
        assert_eq!(whole_after(&"a🙂".as_bytes()[..4]), 1);
        assert_eq!(whole_after("a🙂".as_bytes()), 5);
        assert_eq!(whole_after(b"a\xf0\x9fb"), 4);
    }

    #[test]
    fn the_scrolling_lines_are_known() {
        let region = |text: &[u8]| {
            let mut scanner = Scanner::default();
            scanner.feed(text);
            scanner.region()
        };
        assert_eq!(region(b"\x1b[2;5r"), Some((2, 5)));
        assert_eq!(region(b"\x1b[3r"), Some((3, usize::MAX)));
        assert_eq!(region(b"\x1b[2;5r\x1b[r"), None);
        assert_eq!(region(b"\x1b[2;5r\x1bc"), None);
        assert_eq!(region(b"\x1b[2;5r\x1b[?1r"), Some((2, 5)));
        assert_eq!(region(b"\x1b[2;5r\x1b[5;5r"), Some((2, 5)));
    }
}
