use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::Flags;

use super::PLACEMENT;
use crate::terminals::screen::{Screen, Size};

fn screen(output: &[u8]) -> Screen {
    let mut screen = Screen::new(Size::new(20, 6));
    screen.feed(output);
    screen
}

/// Every cell of the history and the screen, and where the cursor is.
fn contents(screen: &Screen) -> String {
    let grid = screen.term().grid();
    let mut all = format!(
        "{:?} {} {:?}\n",
        grid.cursor.point,
        grid.cursor.input_needs_wrap,
        screen.mode()
    );
    for line in -(grid.history_size() as i32)..grid.screen_lines() as i32 {
        for column in 0..grid.columns() {
            let cell = &grid[Line(line)][Column(column)];
            let is_half = cell.flags.contains(Flags::WIDE_CHAR)
                && (column + 1 == grid.columns()
                    || !grid[Line(line)][Column(column + 1)]
                        .flags
                        .contains(Flags::WIDE_CHAR_SPACER));
            let character = if cell.c == '\t' || is_half {
                ' '
            } else {
                cell.c
            };
            let flags = cell.flags - PLACEMENT;
            all += &format!(
                "{character:?}{:?}{:?}{:?}{flags:?}{:?}{:?} ",
                cell.zerowidth().unwrap_or_default(),
                // Nobody can see the color of a space.
                (character != ' ' || !flags.is_empty()).then_some(cell.fg),
                cell.bg,
                cell.underline_color(),
                cell.hyperlink(),
            );
        }
        all.push('\n');
    }
    all
}

fn text(screen: &Screen) -> String {
    let grid = screen.term().grid();
    let lines = (0..grid.screen_lines()).map(|line| {
        let row = &grid[Line(line as i32)];
        let line: String = (0..grid.columns())
            .map(|column| row[Column(column)].c)
            .collect();
        line.trim_end().to_owned()
    });
    lines.collect::<Vec<_>>().join("\n").trim_end().to_owned()
}

#[track_caller]
fn compare(copy: &Screen, original: &Screen, what: &str) {
    let (copy, original) = (contents(copy), contents(original));
    let lines = copy.lines().zip(original.lines()).enumerate();
    for (number, (copy, original)) in lines {
        let cells = copy
            .split_inclusive("None ")
            .zip(original.split_inclusive("None "));
        for (column, (copy, original)) in cells.enumerate() {
            assert_eq!(copy, original, "line {number}, column {column} of {what}");
        }
    }
    assert_eq!(copy.lines().count(), original.lines().count(), "{what}");
}

/// Draws what `output` leads to on another screen, and compares the two, now and after
/// `next` arrives on both.
#[track_caller]
fn check(output: &[u8], next: &[u8]) {
    let mut original = screen(output);
    let (redrawn, position) = original.redraw();
    let mut copy = screen(b"something else\x1b[31m\x1b[?1000h");
    copy.feed(&redrawn);
    let shown = String::from_utf8_lossy(output).into_owned();
    // The part of a sequence that was still unfinished comes after the redraw.
    copy.feed(&output[position as usize..]);
    compare(&copy, &original, &format!("{shown:?}"));
    original.feed(next);
    copy.feed(next);
    let next = String::from_utf8_lossy(next);
    compare(&copy, &original, &format!("{shown:?} then {next:?}"));
}

#[test]
fn text_with_styles_and_wide_characters_is_drawn_again() {
    check(b"", b"hello");
    check(b"one\r\ntwo\r\n$ ", b"ls\r\n");
    check(
        b"\x1b[1;4:3;58:5:9;31mred\x1b[0;7;44m blue \x1b[38;2;1;2;3;48;5;200mown\x1b[m\tz",
        b"x",
    );
    check(
        "wide 日本語 e\u{301} 🙂 日本語日本語日本語".as_bytes(),
        b"x",
    );
    check(
        b"\x1b]8;;https://example.com\x1b\\link\x1b]8;;\x1b\\ no",
        b"x",
    );
    check(b"\x1b[41mfills the rest\x1b[K\r\nnext", b"x");
}

#[test]
fn long_lines_and_history_are_drawn_again() {
    let mut output = Vec::new();
    for number in 0..40 {
        let line = format!(
            "\x1b[4{}m{}\x1b[m end\r\n",
            number % 8,
            "word ".repeat(number % 9)
        );
        output.extend(line.bytes());
    }
    check(&output, b"more\r\nand more");
    check(b"exactly twenty wide.", b"x");
    check(b"exactly twenty wide.\r\n", b"x");
    check(b"exactly twenty wide.and\x1b[2;1H   ", b"x");
}

#[test]
fn a_full_screen_program_is_drawn_again_with_what_is_behind_it() {
    let output = b"$ vim\r\n\x1b[?1049h\x1b[?1h\x1b=\x1b[?2004h\x1b[?1002h\x1b[?1006h\
        \x1b[2;5r\x1b[2J\x1b[H\x1b[33m~\x1b[m one\x1b[6;1H-- INSERT --\x1b[3;4H\x1b[?25l\x1b[6 q";
    check(output, b"\x1b[5;1H\r\n\r\nscrolls only the middle");
    check(output, b"\x1b[?1049l\x1b[?25hback");
}

#[test]
fn modes_and_the_saved_cursor_are_restored() {
    check(b"\x1b[3;4H\x1b[32m\x1b7\x1b[H\x1b[mhome", b"\x1b8green");
    check(b"\x1b[2;4r\x1b[?6h\x1b[2;2H", b"x\x1b[1;1Hy");
    check(b"\x1b[?7lno wrapping at the end of a line", b"x");
    check(b"\x1b(0lqqk", b"x\x1b(Bx");
    check(b"\x1b(0qqqqqqqqqqqqqqqqqqqq", b"x");
    check(b"abc\x1b[H\x1b[4h", b"inserted");
}

#[test]
fn a_sequence_that_is_not_complete_carries_on_after_the_redraw() {
    check(b"plain \x1b[3", b"1mred");
    check(b"plain \x1b]0;tit", b"le\x07after");
    check(&"plain é".as_bytes()[..7], &"é".as_bytes()[1..]);
}

/// Every mix of these has to come out the same, also the ones nobody thought of.
#[test]
fn random_output_is_drawn_again() {
    let mut pieces: Vec<&[u8]> = vec![
        b"a",
        b"some words ",
        b"\r\n",
        b"\n",
        b"\r",
        b"\t",
        b"\x08",
        b"\x1b[31m",
        b"\x1b[1;44m",
        b"\x1b[m",
        b"\x1b[7m",
        b"\x1b[K",
        b"\x1b[1K",
        b"\x1b[J",
        b"\x1b[2J",
        b"\x1b[H",
        b"\x1b[3;18H",
        b"\x1b[6;1H",
        b"\x1b[A",
        b"\x1b[5C",
        b"\x1b[L",
        b"\x1b[M",
        b"\x1b[2P",
        b"\x1b[3@",
        b"\x1b[2X",
        b"\x1bM",
        b"\x1b[2;4r",
        b"\x1b[r",
        b"\x1b7",
        b"\x1b8",
        b"\x1b[?1049h",
        b"\x1b[?1049l",
        b"\x1b[?25l",
        b"\x1b[?25h",
        b"\x1b[?2004h",
        b"\x1b(0",
        b"\x1b(B",
        b"\x1b[S",
        b"\x1b[T",
        "e\u{301}".as_bytes(),
        b"a longer line that has to wrap",
        b"\x1b[?2026h",
        b"\x1b[?2026l",
    ];
    let mut seed = 1u64;
    let mut random = |limit: usize| {
        // A plain generator, so that a failure happens again.
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % limit as u64) as usize
    };
    let mut mix = |pieces: &[&[u8]], length: usize| -> Vec<u8> {
        (0..random(length))
            .flat_map(|_| pieces[random(pieces.len())].to_vec())
            .collect()
    };
    // The other screen can have a saved cursor of its own, from an earlier program. No
    // program counts on that.
    let next: Vec<_> = pieces
        .iter()
        .copied()
        .filter(|piece| *piece != b"\x1b8")
        .collect();
    for _ in 0..3000 {
        check(&mix(&pieces, 40), &mix(&next, 10));
    }
    pieces.extend(["日本".as_bytes(), "🙂".as_bytes()]);
    for _ in 0..3000 {
        // Half a wide character looks like a space, but writing over it is different.
        check(&mix(&pieces, 40), b"");
    }
}

#[test]
fn the_oldest_history_is_left_out_when_there_is_too_much() {
    let mut original = Screen::new(Size::new(400, 5));
    for number in 0..4000 {
        original.feed(format!("{number} {}\r\n", "x".repeat(390)).as_bytes());
    }
    let (redrawn, _) = original.redraw();
    assert!(redrawn.len() < 600_000, "{}", redrawn.len());
    let mut copy = Screen::new(Size::new(400, 5));
    copy.feed(&redrawn);
    assert_eq!(text(&copy), text(&original));
}

#[test]
fn programs_get_answers_and_can_set_the_title() {
    let mut screen = screen(b"ab");
    assert_eq!(screen.feed(b"\x1b[6n"), b"\x1b[1;3R");
    assert_eq!(
        screen.feed(b"\x1b]11;?\x07"),
        b"\x1b]11;rgb:1c1c/1919/1717\x07"
    );
    assert_eq!(screen.feed(b"\x1b[?2026h\x1b[6n"), b"\x1b[1;3R");
    screen.feed(b"\x1b]0; make \x07");
    assert_eq!(screen.title(), Some("make"));
    screen.feed(b"\x1b]0;\x07");
    assert_eq!(screen.title(), None);
}

#[test]
fn an_odd_size_does_no_harm() {
    let mut screen = Screen::new(Size::new(0, 0));
    screen.feed("日本語 and more\r\n\x1b[5;9r".as_bytes());
    screen.redraw();
    screen.resize(Size::new(u16::MAX, u16::MAX));
    screen.feed(b"\x1b[999;999Hx");
    screen.resize(Size::new(3, 2));
    screen.redraw();
}
