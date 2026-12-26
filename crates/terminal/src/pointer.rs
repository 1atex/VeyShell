use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Pointer {
    Press,
    Release,
    Drag,
    Move,
    Wheel(i32),
}

impl Terminal {
    pub fn reports_wheel(&self) -> bool {
        self.state.get().is_some_and(|s| {
            let mode = s.term.mode();
            mode.intersects(TermMode::MOUSE_MODE)
                || mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL)
        })
    }

    pub fn pointer(
        &self,
        event: Pointer,
        x: usize,
        y: usize,
        ctrl: bool,
        alt: bool,
    ) -> Option<Vec<u8>> {
        let state = self.state.get()?;
        let mode = *state.term.mode();
        if !mode.intersects(TermMode::MOUSE_MODE) {
            if let Pointer::Wheel(n) = event
                && mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL)
            {
                return Some(
                    self.arrow(if n > 0 { 'A' } else { 'B' })
                        .repeat(3 * n.unsigned_abs().min(8) as usize),
                );
            }
            return None;
        }
        let mut count = 1;
        let code = match event {
            Pointer::Press | Pointer::Release => 0,
            Pointer::Drag if mode.intersects(TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION) => 32,
            Pointer::Move if mode.contains(TermMode::MOUSE_MOTION) => 35,
            Pointer::Move | Pointer::Drag => return None,
            Pointer::Wheel(n) => {
                count = n.unsigned_abs().min(8) as usize;
                if n > 0 { 64 } else { 65 }
            }
        };
        let code = code + 16 * ctrl as u8 + 8 * alt as u8;
        let prev = state.last_mouse.replace(Some((x, y, code)));
        if matches!(event, Pointer::Move | Pointer::Drag) && prev == Some((x, y, code)) {
            return Some(vec![]);
        }
        let up = event == Pointer::Release;
        if mode.contains(TermMode::SGR_MOUSE) {
            let suffix = if up { 'm' } else { 'M' };
            return Some(
                format!("\x1b[<{code};{};{}{suffix}", x + 1, y + 1)
                    .into_bytes()
                    .repeat(count),
            );
        }
        let utf8 = mode.contains(TermMode::UTF8_MOUSE);
        if x.max(y) >= if utf8 { 2015 } else { 223 } {
            return Some(vec![]);
        }
        let mut msg = vec![27, b'[', b'M', 32 + if up { code | 3 } else { code }];
        for v in [x + 33, y + 33] {
            if utf8 && v >= 128 {
                msg.extend_from_slice(&[192 | (v >> 6) as u8, 128 | (v & 63) as u8])
            } else {
                msg.push(v as u8)
            }
        }
        Some(msg.repeat(count))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn screen() -> Terminal {
        Terminal::new(Size { cols: 80, rows: 24 })
    }

    #[test]
    fn vim_mouse_reports_drag_once_per_cell_and_reset() {
        let mut t = screen();
        t.feed(b"\x1b[?1049h\x1b[?1002h\x1b[?1006h");
        assert!(t.alternate());
        let mouse = |event| t.pointer(event, 3, 7, false, false).unwrap();
        assert_eq!(mouse(Pointer::Press), b"\x1b[<0;4;8M");
        assert_eq!(mouse(Pointer::Drag), b"\x1b[<32;4;8M");
        assert!(mouse(Pointer::Drag).is_empty());
        assert_eq!(mouse(Pointer::Release), b"\x1b[<0;4;8m");
        assert_eq!(mouse(Pointer::Wheel(-1)), b"\x1b[<65;4;8M");
        t.feed(b"\x1b[?1002l\x1b[?1049l");
        assert!(!t.alternate());
        assert!(t.pointer(Pointer::Press, 0, 0, false, false).is_none());
    }

    #[test]
    fn x10_limits_and_alt_screen_wheel() {
        let mut t = screen();
        t.feed(b"\x1b[?1000h");
        assert_eq!(
            t.pointer(Pointer::Press, 0, 0, false, false).unwrap(),
            b"\x1b[M !!"
        );
        assert!(
            t.pointer(Pointer::Press, 223, 0, false, false)
                .unwrap()
                .is_empty()
        );
        t.feed(b"\x1b[?1000l\x1b[?1049h\x1b[?1h");
        assert_eq!(
            t.pointer(Pointer::Wheel(1), 5, 7, false, false).unwrap(),
            b"\x1bOA\x1bOA\x1bOA"
        );
        t.restart();
        assert!(t.pointer(Pointer::Wheel(1), 5, 7, false, false).is_none());
    }

    #[test]
    fn tui_queries_and_clipboard_isolation() {
        let mut t = screen();
        assert_eq!(t.feed(b"\x1b[14t"), b"\x1b[4;504;720t");
        assert_eq!(t.feed(b"\x1b]11;?\x07"), b"\x1b]11;rgb:1515/1919/1e1e\x07");
        assert!(t.feed(b"\x1b]52;c;?\x07").is_empty());
        t.resize(Size { cols: 95, rows: 26 });
        assert_eq!(t.feed(b"\x1b[14t"), b"\x1b[4;546;855t");
    }
}
