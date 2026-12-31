//! Turns what a terminal shows back into output that draws it.

use std::fmt::Write;

use alacritty_terminal::Term;
use alacritty_terminal::event::EventListener;
use alacritty_terminal::grid::{Cursor, Dimensions, Grid};
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::TermMode;
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::vte::ansi::{
    CharsetIndex, Color, CursorShape, CursorStyle, NamedColor, StandardCharset,
};

/// The oldest lines are left out when the whole would be larger than this.
const MAX_HISTORY_BYTES: usize = 512 * 1024;

/// These say how a cell belongs to its neighbors, and not how it looks.
const PLACEMENT: Flags = Flags::WRAPLINE
    .union(Flags::WIDE_CHAR)
    .union(Flags::WIDE_CHAR_SPACER)
    .union(Flags::LEADING_WIDE_CHAR_SPACER);

/// The line where the cursor goes, and the first line it counts from.
struct Origin(i32);

pub fn redraw<T: EventListener>(term: &mut Term<T>, region: Option<(usize, usize)>) -> Vec<u8> {
    // Starts from nothing, whatever the terminal showed before.
    let mut out = String::from("\x1bc\x1b[3J");
    let mode = *term.mode();
    if mode.contains(TermMode::ALT_SCREEN) {
        // The screen behind a full-screen program comes back when that ends. Looking at
        // it empties the program's own screen, so that is put back afterwards.
        let front = term.grid().clone();
        term.swap_alt();
        write_all_lines(&mut out, term.grid());
        write_cursor(&mut out, term.grid(), &term.grid().cursor, &Origin(0));
        term.swap_alt();
        *term.grid_mut() = front;
        out.push_str("\x1b[?1049h\x1b[m\x1b(B\x1b[2J");
        write_screen(&mut out, term.grid());
    } else {
        write_all_lines(&mut out, term.grid());
    }

    let grid = term.grid();
    write_cursor(&mut out, grid, &grid.saved_cursor, &Origin(0));
    out.push_str("\x1b7");
    let mut origin = Origin(0);
    if let Some((top, bottom)) = region {
        let bottom = bottom.min(grid.screen_lines());
        let _ = write!(out, "\x1b[{top};{bottom}r");
        if mode.contains(TermMode::ORIGIN) {
            origin = Origin(top as i32 - 1);
        }
    }
    write_modes(&mut out, mode);
    write_cursor_style(&mut out, term.cursor_style());
    // Last, because setting some of the others moves the cursor.
    write_cursor(&mut out, grid, &grid.cursor, &origin);
    // It would change how the cell under the cursor is drawn.
    if !mode.contains(TermMode::LINE_WRAP) {
        out.push_str("\x1b[?7l");
    }
    if mode.contains(TermMode::INSERT) {
        out.push_str("\x1b[4h");
    }
    out.into_bytes()
}

/// The history and the screen, one line after the other.
fn write_all_lines(out: &mut String, grid: &Grid<Cell>) {
    let first = -(grid.history_size() as i32);
    let last = grid.screen_lines() as i32 - 1;
    let mut lines = Vec::new();
    let mut length = 0;
    for line in (first..=last).rev() {
        let row = row(grid, Line(line));
        length += row.text.len();
        if line < 0 && length > MAX_HISTORY_BYTES {
            break;
        }
        lines.push(row);
    }
    let mut wrapped = false;
    let mut lines = lines.into_iter().rev().peekable();
    while let Some(line) = lines.next() {
        out.push_str(&line.text);
        if wrapped && !line.is_full {
            // Wrapping can have filled the new line with the color of its first character.
            out.push_str("\x1b[K");
        }
        let Some(next) = lines.peek() else { break };
        // The terminal only wraps when there is something to put on the next line.
        wrapped = line.wraps && !next.text.is_empty();
        if !wrapped {
            out.push_str("\r\n");
        }
    }
}

/// Only what is on the screen, for a program that uses all of it.
fn write_screen(out: &mut String, grid: &Grid<Cell>) {
    for line in 0..grid.screen_lines() {
        let row = row(grid, Line(line as i32));
        if !row.text.is_empty() {
            let _ = write!(out, "\x1b[{}H{}", line + 1, row.text);
        }
    }
}

struct Row {
    /// Without what is blank at the end. Starts and ends with the standard style.
    text: String,
    is_full: bool,
    wraps: bool,
}

fn row(grid: &Grid<Cell>, line: Line) -> Row {
    let columns = grid.columns();
    let cells: Vec<&Cell> = (0..columns)
        .map(|column| &grid[line][Column(column)])
        .collect();
    let wraps = cells[columns - 1].flags.contains(Flags::WRAPLINE);
    let has = |column: usize, flag: Flags| {
        cells
            .get(column)
            .is_some_and(|cell| cell.flags.contains(flag))
    };
    let length = cells
        .iter()
        .rposition(|cell| !is_blank(cell))
        .map_or(0, |last| last + 1);
    let mut text = String::new();
    let mut style = Style::default();
    let mut link = None;
    for (column, cell) in cells.iter().enumerate().take(length) {
        // Drawing a wide character fills the second half too.
        if has(column, Flags::WIDE_CHAR_SPACER) && column > 0 && has(column - 1, Flags::WIDE_CHAR) {
            continue;
        }
        let next_link = cell.hyperlink();
        if next_link != link {
            match &next_link {
                Some(link) => {
                    let _ = write!(text, "\x1b]8;id={};{}\x1b\\", link.id(), link.uri());
                }
                None => text.push_str("\x1b]8;;\x1b\\"),
            }
            link = next_link;
        }
        let next_style = Style::of(cell);
        if next_style != style {
            next_style.write(&mut text);
            style = next_style;
        }
        // Moving part of a line can leave half of a wide character behind.
        if has(column, Flags::WIDE_CHAR) && !has(column + 1, Flags::WIDE_CHAR_SPACER) {
            text.push(' ');
        } else {
            write_character(&mut text, cell);
        }
    }
    if link.is_some() {
        text.push_str("\x1b]8;;\x1b\\");
    }
    if style != Style::default() {
        text.push_str("\x1b[m");
    }
    Row {
        text,
        is_full: length == columns,
        wraps: length == columns && wraps,
    }
}

fn write_character(text: &mut String, cell: &Cell) {
    // The emulator marks where a tab was.
    text.push(if cell.c.is_control() { ' ' } else { cell.c });
    text.extend(cell.zerowidth().into_iter().flatten());
}

fn is_blank(cell: &Cell) -> bool {
    matches!(cell.c, ' ' | '\t')
        && cell.bg == Color::Named(NamedColor::Background)
        && (cell.flags - PLACEMENT).is_empty()
        && cell.zerowidth().is_none_or(<[char]>::is_empty)
        && cell.hyperlink().is_none()
}

#[derive(PartialEq)]
struct Style {
    text: Color,
    background: Color,
    underline: Option<Color>,
    flags: Flags,
}

impl Default for Style {
    fn default() -> Self {
        Self::of(&Cell::default())
    }
}

impl Style {
    fn of(cell: &Cell) -> Self {
        Self {
            text: cell.fg,
            background: cell.bg,
            underline: cell.underline_color(),
            flags: cell.flags - PLACEMENT,
        }
    }

    fn write(&self, out: &mut String) {
        out.push_str("\x1b[0");
        for (flag, code) in [
            (Flags::BOLD, "1"),
            (Flags::DIM, "2"),
            (Flags::ITALIC, "3"),
            (Flags::UNDERLINE, "4"),
            (Flags::DOUBLE_UNDERLINE, "4:2"),
            (Flags::UNDERCURL, "4:3"),
            (Flags::DOTTED_UNDERLINE, "4:4"),
            (Flags::DASHED_UNDERLINE, "4:5"),
            (Flags::INVERSE, "7"),
            (Flags::HIDDEN, "8"),
            (Flags::STRIKEOUT, "9"),
        ] {
            if self.flags.contains(flag) {
                let _ = write!(out, ";{code}");
            }
        }
        write_color(out, self.text, 30);
        write_color(out, self.background, 40);
        match self.underline {
            Some(Color::Spec(color)) => {
                let _ = write!(out, ";58:2::{}:{}:{}", color.r, color.g, color.b);
            }
            Some(Color::Indexed(index)) => {
                let _ = write!(out, ";58:5:{index}");
            }
            _ => {}
        }
        out.push('m');
    }
}

/// `base` is 30 for text and 40 for the background.
fn write_color(out: &mut String, color: Color, base: usize) {
    let _ = match color {
        Color::Spec(color) => write!(out, ";{};2;{};{};{}", base + 8, color.r, color.g, color.b),
        Color::Indexed(index) => write!(out, ";{};5;{index}", base + 8),
        Color::Named(name) => match name as usize {
            index @ 0..=7 => write!(out, ";{}", base + index),
            index @ 8..=15 => write!(out, ";{}", base + 60 + index - 8),
            // The standard color, which the style starts with.
            _ => Ok(()),
        },
    };
}

/// Puts the cursor in its place, with the style and characters it writes with.
fn write_cursor(out: &mut String, grid: &Grid<Cell>, cursor: &Cursor<Cell>, origin: &Origin) {
    let line = (cursor.point.line.0 - origin.0 + 1).max(1);
    let mut column = cursor.point.column.0;
    if cursor.input_needs_wrap {
        // Writing the last character again leaves the cursor just after it.
        let row = &grid[cursor.point.line];
        if row[Column(column)].flags.contains(Flags::WIDE_CHAR_SPACER) {
            column = column.saturating_sub(1);
        }
        let _ = write!(out, "\x1b(B\x0f\x1b[{line};{}H", column + 1);
        Style::of(&row[Column(column)]).write(out);
        write_character(out, &row[Column(column)]);
    } else {
        let _ = write!(out, "\x1b[{line};{}H", column + 1);
    }
    Style::of(&cursor.template).write(out);
    for (index, place) in [
        (CharsetIndex::G0, '('),
        (CharsetIndex::G1, ')'),
        (CharsetIndex::G2, '*'),
        (CharsetIndex::G3, '+'),
    ] {
        let name = match cursor.charsets[index] {
            StandardCharset::Ascii => 'B',
            StandardCharset::SpecialCharacterAndLineDrawing => '0',
        };
        let _ = write!(out, "\x1b{place}{name}");
    }
}

fn write_modes(out: &mut String, mode: TermMode) {
    for (flag, code) in [
        (TermMode::APP_CURSOR, "\x1b[?1h"),
        (TermMode::ORIGIN, "\x1b[?6h"),
        (TermMode::MOUSE_REPORT_CLICK, "\x1b[?1000h"),
        (TermMode::MOUSE_DRAG, "\x1b[?1002h"),
        (TermMode::MOUSE_MOTION, "\x1b[?1003h"),
        (TermMode::FOCUS_IN_OUT, "\x1b[?1004h"),
        (TermMode::UTF8_MOUSE, "\x1b[?1005h"),
        (TermMode::SGR_MOUSE, "\x1b[?1006h"),
        (TermMode::BRACKETED_PASTE, "\x1b[?2004h"),
        (TermMode::LINE_FEED_NEW_LINE, "\x1b[20h"),
        (TermMode::APP_KEYPAD, "\x1b="),
    ] {
        if mode.contains(flag) {
            out.push_str(code);
        }
    }
    if !mode.contains(TermMode::ALTERNATE_SCROLL) {
        out.push_str("\x1b[?1007l");
    }
    if !mode.contains(TermMode::SHOW_CURSOR) {
        out.push_str("\x1b[?25l");
    }
}

fn write_cursor_style(out: &mut String, style: CursorStyle) {
    if style == CursorStyle::default() {
        return;
    }
    let steady = match style.shape {
        CursorShape::Underline => 4,
        CursorShape::Beam => 6,
        _ => 2,
    };
    let _ = write!(out, "\x1b[{} q", steady - u8::from(style.blinking));
}

#[cfg(test)]
#[path = "redraw_tests.rs"]
mod tests;
