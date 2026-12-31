mod color;
mod output;
mod pointer;
pub use output::OutputError;
pub use pointer::Pointer;

use alacritty_terminal::{
    Term,
    event::{Event, EventListener, WindowSize},
    grid::{Dimensions, Scroll},
    index::{Column, Line, Point, Side},
    selection::{Selection, SelectionType},
    term::{Config, TermMode, cell::Flags},
    vte::ansi::{Color, CursorShape, NamedColor, Processor, Rgb},
};
use std::{
    cell::{Cell, OnceCell, RefCell},
    rc::Rc,
};

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Size {
    pub cols: usize,
    pub rows: usize,
}
impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.rows
    }
    fn screen_lines(&self) -> usize {
        self.rows
    }
    fn columns(&self) -> usize {
        self.cols
    }
}
#[derive(Default, Clone)]
struct Replies(Rc<RefCell<Vec<u8>>>, Rc<Cell<(u16, u16)>>);
impl EventListener for Replies {
    fn send_event(&self, event: Event) {
        let reply = match event {
            Event::PtyWrite(s) => s,
            Event::ColorRequest(index, answer) => {
                let rgb = match index {
                    0..=255 => color::rgb(Color::Indexed(index as u8), &color::palette()),
                    n if n == NamedColor::Foreground as usize => color::FOREGROUND,
                    n if n == NamedColor::Background as usize => color::BACKGROUND,
                    n if n == NamedColor::Cursor as usize => color::CURSOR,
                    _ => return,
                };
                let [_, r, g, b] = rgb.to_be_bytes();
                answer(Rgb { r, g, b })
            }
            Event::TextAreaSizeRequest(answer) => {
                let (num_cols, num_lines) = self.1.get();
                answer(WindowSize {
                    num_cols,
                    num_lines,
                    cell_width: 9,
                    cell_height: 21,
                })
            }
            _ => return,
        };
        let mut bytes = self.0.borrow_mut();
        if bytes.len() + reply.len() <= 32768 {
            bytes.extend_from_slice(reply.as_bytes());
        }
    }
}
pub struct Terminal {
    state: OnceCell<Box<Emulator>>,
    size: Size,
}
struct Emulator {
    term: Term<Replies>,
    // vte reserves 2 MiB for synchronized updates on construction. A preview
    // or a reconnect with retained scrollback doesn't need it yet.
    parser: Option<Processor>,
    replies: Replies,
    last_mouse: Cell<Option<(usize, usize, u8)>>,
    output: output::History,
    wheel: i32,
}
pub struct Glyph<'a> {
    pub row: usize,
    pub col: usize,
    pub ch: char,
    pub marks: &'a [char],
    pub fg: u32,
    pub bg: u32,
    pub bold: bool,
    pub underline: bool,
    pub wide: bool,
}
impl Terminal {
    pub fn new(size: Size) -> Self {
        Self {
            size,
            state: OnceCell::new(),
        }
    }

    fn state(&self) -> &Emulator {
        self.state.get_or_init(|| {
            let replies = Replies::default();
            let config = Config {
                scrolling_history: 2000,
                ..Default::default()
            };
            Box::new(Emulator {
                term: Term::new(config, &self.size, replies.clone()),
                parser: None,
                replies,
                last_mouse: Cell::new(None),
                output: Default::default(),
                wheel: 0,
            })
        })
    }

    fn active(&mut self) -> &mut Emulator {
        self.state();
        self.state.get_mut().unwrap()
    }

    pub fn feed(&mut self, bytes: &[u8]) -> Vec<u8> {
        if bytes.is_empty() {
            return Vec::new();
        }
        let state = self.active();
        state.replies.1.set((
            state.term.columns().min(7281) as u16,
            state.term.screen_lines().min(3120) as u16,
        ));
        let parser = state.parser.get_or_insert_with(Processor::new);
        state
            .output
            .feed(bytes, |chunk| parser.advance(&mut state.term, chunk));
        state.replies.0.take()
    }

    pub fn input_sent(&mut self, enter: bool) {
        if !self.alternate() {
            let state = self.active();
            state.output.input(enter, &state.term);
        }
    }

    pub fn output_count(&self) -> usize {
        self.state.get().map_or(0, |s| s.output.count())
    }

    pub fn last_output(&self, count: usize) -> Result<String, OutputError> {
        self.state
            .get()
            .ok_or(OutputError::Unavailable)?
            .output
            .last(count)
    }

    /// Keep primary-screen history without carrying a partial escape sequence,
    /// input mode or pending terminal reply into a different PTY.
    pub fn restart(&mut self) {
        let Some(mut old) = self.state.take() else {
            return;
        };
        if old.term.mode().contains(TermMode::ALT_SCREEN) {
            old.term.swap_alt();
        }
        let grid = self.active().term.grid_mut();
        std::mem::swap(grid, old.term.grid_mut());
        grid.cursor = Default::default();
        grid.saved_cursor = Default::default();
        grid.scroll_display(Scroll::Bottom);
        grid.clear_viewport();
        grid.truncate();
    }

    /// Drop only Alacritty's spare rows when a pane is hidden. Growing the
    /// grid reserves 1000 rows at once, so never do this on the hot feed path.
    pub fn compact(&mut self) {
        if let Some(state) = self.state.get_mut() {
            state.term.grid_mut().truncate();
        }
    }
    pub fn size(&self) -> Size {
        self.size
    }
    pub fn resize(&mut self, size: Size) {
        if size != self.size {
            if let Some(state) = self.state.get_mut() {
                state.term.resize(size);
            }
            self.size = size;
        }
    }
    pub fn scroll(&mut self, lines: i32) {
        if let Some(state) = self.state.get_mut() {
            state.term.scroll_display(Scroll::Delta(lines))
        }
    }
    pub fn history(&self) -> (usize, usize) {
        self.state.get().map_or((0, 0), |state| {
            let grid = state.term.grid();
            (grid.display_offset(), grid.history_size())
        })
    }
    pub fn wheel(&mut self, delta: i16, remote: bool) -> i32 {
        let unit = if remote { 120 } else { 30 };
        let state = self.active();
        state.wheel += i32::from(delta);
        let ticks = state.wheel / unit;
        state.wheel %= unit;
        ticks
    }
    pub fn follow(&mut self) {
        if let Some(state) = self.state.get_mut() {
            state.term.selection = None;
            state.term.scroll_display(Scroll::Bottom)
        }
    }
    pub fn alternate(&self) -> bool {
        self.state
            .get()
            .is_some_and(|s| s.term.mode().contains(TermMode::ALT_SCREEN))
    }
    pub fn arrow(&self, key: char) -> Vec<u8> {
        vec![
            27,
            if self.state().term.mode().contains(TermMode::APP_CURSOR) {
                b'O'
            } else {
                b'['
            },
            key as u8,
        ]
    }
    pub fn paste(&self, text: &str) -> Vec<u8> {
        let mut clean = text.replace("\r\n", "\n");
        clean.retain(|c| !c.is_control() || matches!(c, '\n' | '\t' | '\r'));
        if self.state().term.mode().contains(TermMode::BRACKETED_PASTE) {
            format!("\x1b[200~{clean}\x1b[201~").into_bytes()
        } else {
            clean.replace('\n', "\r").into_bytes()
        }
    }
    pub fn select(&mut self, x: usize, y: usize, start: bool) {
        let term = &mut self.active().term;
        let point = Point::new(
            Line(y as i32 - term.grid().display_offset() as i32),
            Column(x),
        );
        if start {
            term.selection = Some(Selection::new(SelectionType::Simple, point, Side::Left));
        } else if let Some(sel) = &mut term.selection {
            sel.update(point, Side::Right)
        }
    }
    pub fn selected(&self) -> Option<String> {
        self.state.get()?.term.selection_to_string()
    }
    pub fn clear_selection(&mut self) {
        if let Some(state) = self.state.get_mut() {
            state.term.selection = None;
        }
    }
    pub fn draw(&self, mut visit: impl FnMut(Glyph<'_>)) {
        let view = self.state().term.renderable_content();
        let ansi = color::palette();
        for item in view.display_iter {
            let c = item.cell;
            if c.flags.contains(Flags::WIDE_CHAR_SPACER) {
                continue;
            }
            let mut fg = color::rgb(c.fg, &ansi);
            let mut bg = color::rgb(c.bg, &ansi);
            if c.flags.contains(Flags::INVERSE) {
                std::mem::swap(&mut fg, &mut bg);
            }
            if view.selection.is_some_and(|s| s.contains(item.point)) {
                bg = color::SELECTION;
                fg = ansi[15];
            }
            if view.cursor.shape != CursorShape::Hidden && view.cursor.point == item.point {
                bg = color::CURSOR;
                fg = color::BACKGROUND;
            }
            visit(Glyph {
                row: (item.point.line.0 + view.display_offset as i32) as usize,
                col: item.point.column.0,
                ch: if c.flags.contains(Flags::HIDDEN) {
                    ' '
                } else {
                    c.c
                },
                marks: c.zerowidth().unwrap_or_default(),
                fg,
                bg,
                bold: c.flags.contains(Flags::BOLD),
                underline: c.flags.intersects(Flags::ALL_UNDERLINES),
                wide: c.flags.contains(Flags::WIDE_CHAR),
            });
        }
    }
}
pub use color::{ANSI, BACKGROUND, VGA, set_ansi_palette};

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(t: &Terminal) -> String {
        let mut text = String::new();
        t.draw(|g| text.push(g.ch));
        text
    }

    #[test]
    fn midnight_commander_ctrl_o_restores_shell_on_every_toggle() {
        // ncurses MC wraps the legacy xterm screen switch in DECSC/DECRC.
        let mut t = Terminal::new(Size { cols: 40, rows: 4 });
        t.feed(b"oldest\r\none\r\ntwo\r\nthree\r\n$ mc");
        for line in [b"first".as_slice(), b"second"] {
            let before = screen(&t);
            let history = t.history();
            let cursor = t.feed(b"\x1b[6n");
            for byte in b"\x1b7\x1b[?47h\x1b[H\x1b[2Jpanels" {
                t.feed(&[*byte]);
            }
            assert!(t.alternate());
            assert!(screen(&t).starts_with("panels"));
            assert_eq!(t.history(), (0, 0));
            t.compact();
            t.feed(b"\x1b[2J\x1b[?47l\x1b8\x1b[m");
            assert!(!t.alternate());
            assert_eq!(screen(&t), before);
            assert_eq!(t.history(), history);
            assert_eq!(t.feed(b"\x1b[6n"), cursor);
            t.feed(b"\r\n");
            t.feed(line);
        }
        assert!(screen(&t).contains("first"));
        t.scroll(100);
        assert!(screen(&t).starts_with("oldest"));
    }

    #[test]
    fn legacy_screen_modes_share_the_native_buffer_and_exclude_panel_output() {
        let mut t = Terminal::new(Size { cols: 40, rows: 4 });
        t.feed(b"\x1b]133;C\x07before\x1b[?1;1047h\x1b[H\x1b[2Jpanels\x1b[?1049h");
        assert!(t.alternate());
        assert_eq!(t.arrow('A'), b"\x1bOA");
        t.resize(Size { cols: 42, rows: 5 });
        t.feed(b"\x1b[?47l\x1b[?1049lAfter\x1b]133;D\x07");
        assert!(!t.alternate());
        assert!(screen(&t).contains("beforeAfter"));
        assert_eq!(t.last_output(1).unwrap(), "beforeAfter");
        t.feed(b"\x1b[?1049heditor\x1b[?1047l");
        assert!(!t.alternate());
        assert!(screen(&t).contains("beforeAfter"));
    }

    #[test]
    fn restart_preserves_history_but_discards_modes_and_pending_escapes() {
        let mut t = Terminal::new(Size { cols: 40, rows: 4 });
        t.feed(b"original\x1b[?1049h\x1b[?1h\x1b[?2004hother\x1b[");
        t.restart();
        assert!(t.state().parser.is_none());
        assert_eq!(t.arrow('A'), b"\x1b[A");
        assert_eq!(t.paste("line\n"), b"line\r");
        assert!(t.feed(b"6n").is_empty());
        t.scroll(1);
        let mut text = String::new();
        t.draw(|g| text.push(g.ch));
        assert!(text.starts_with("original"));
        assert!(!text.contains("other"));
        assert!(text.contains("6n"));
    }
    #[test]
    fn split_utf8_color_selection_and_resize() {
        let mut t = Terminal::new(Size { cols: 80, rows: 24 });
        for b in "\x1b[31mПривет".as_bytes() {
            t.feed(&[*b]);
        }
        t.select(0, 0, true);
        t.select(5, 0, false);
        assert_eq!(t.selected().as_deref(), Some("Привет"));
        t.follow();
        t.resize(Size { cols: 90, rows: 30 });
        t.draw(|g| {
            if g.row == 0 && g.col == 0 {
                assert_eq!(g.fg, color::ANSI[1]);
                assert_eq!(g.ch, 'П')
            }
        });
        assert_eq!(t.feed(b"\x1b[6n"), b"\x1b[1;7R");
    }
    #[test]
    fn unused_terminal_does_not_allocate_grids() {
        let mut t = Terminal::new(Size { cols: 80, rows: 24 });
        t.resize(Size {
            cols: 140,
            rows: 45,
        });
        t.scroll(3);
        t.follow();
        t.compact();
        t.feed(b"");
        assert!(t.state.get().is_none());
        t.draw(|_| {});
        assert!(t.state().parser.is_none());
        t.feed(b"\x1b[45;140H");
        assert_eq!(t.feed(b"\x1b[6n"), b"\x1b[45;140R");
    }
    #[test]
    fn hiding_preserves_scrollback_selection_and_partial_sequences() {
        let mut t = Terminal::new(Size { cols: 40, rows: 4 });
        t.feed(b"one\r\ntwo\r\nthree\r\nfour\r\n\x1b]133;C\x07five\r\n\x1b[3");
        t.scroll(2);
        t.select(0, 0, true);
        t.select(2, 0, false);
        t.compact();
        assert_eq!(t.history(), (2, 2));
        assert_eq!(t.selected().as_deref(), Some("one"));
        t.feed(b"1msix\x1b]133;D\x07\r\n");
        assert_eq!(t.history(), (3, 3));
        assert_eq!(t.last_output(1).unwrap(), "five\r\nsix");
        t.follow();
        t.draw(|g| {
            if g.row == 2 && g.col == 0 {
                assert_eq!((g.ch, g.fg), ('s', color::ANSI[1]));
            }
        });
        t.feed(&b"log\r\n".repeat(2200));
        t.compact();
        assert_eq!(t.history(), (0, 2000));
        t.feed(b"\x1b[?1049heditor");
        t.compact();
        t.feed(b"\x1b[?1049l");
        assert_eq!(t.history(), (0, 2000));
    }
    #[test]
    fn palette_changes_existing_cells_and_osc_but_not_extended_colors() {
        let mut t = Terminal::new(Size { cols: 80, rows: 24 });
        t.feed(b"\x1b[44mA\x1b[48;5;4mB\x1b[104mC\x1b[48;5;21mD\x1b[48;2;1;2;3mE");
        let colors = |t: &Terminal| {
            let mut cells = Vec::new();
            t.draw(|g| {
                if g.row == 0 && g.col < 5 {
                    cells.push(g.bg);
                }
            });
            cells
        };
        let default = colors(&t);
        set_ansi_palette(VGA);
        let classic = colors(&t);
        let reply = t.feed(b"\x1b]4;4;?\x07");
        let mut custom = VGA;
        custom[4] = 0x123456;
        set_ansi_palette(custom);
        let edited = colors(&t);
        let custom_reply = t.feed(b"\x1b]4;4;?\x07");
        set_ansi_palette(ANSI);
        assert_eq!(default, [ANSI[4], ANSI[4], ANSI[12], 0x0000ff, 0x010203]);
        assert_eq!(classic, [0x0000aa, 0x0000aa, 0x5555ff, 0x0000ff, 0x010203]);
        assert_eq!(colors(&t), default);
        assert_eq!(edited, [0x123456, 0x123456, 0x5555ff, 0x0000ff, 0x010203]);
        assert!(String::from_utf8_lossy(&custom_reply).contains("rgb:1212/3434/5656"));
        assert!(String::from_utf8_lossy(&reply).contains("rgb:0000/0000/aaaa"));
    }

    #[test]
    fn clearing_selection_preserves_scrollback_position() {
        let mut t = Terminal::new(Size { cols: 80, rows: 2 });
        t.feed(b"alpha\r\nbeta\r\ngamma");
        t.scroll(1);
        t.select(0, 0, true);
        assert!(t.selected().is_none_or(|s| s.is_empty()));
        t.select(4, 0, false);
        assert_eq!(t.selected().as_deref(), Some("alpha"));
        t.clear_selection();
        assert_eq!(t.history().0, 1);
        assert!(t.selected().is_none());
    }

    #[test]
    fn app_keys_and_bracketed_paste() {
        let mut t = Terminal::new(Size { cols: 80, rows: 24 });
        t.feed(b"\x1b[?1h\x1b[?2004h");
        assert_eq!(t.arrow('A'), b"\x1bOA");
        assert_eq!(t.paste("a\x1bb"), b"\x1b[200~ab\x1b[201~");
    }
}
