use super::components::{Frame, Palette};
use crate::{
    layout::Layout,
    native::{copy, dialog, focus, paste, pressed},
    scene::Phase,
    workspace::Workspace,
};
use veyra_i18n::tr;
use veyra_terminal::{OutputError, Pointer, Terminal};
use veyra_ui::{Canvas, Font, Rect, rect, tone::*};
use windows::Win32::{
    Foundation::POINT,
    Graphics::Gdi::ScreenToClient,
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

pub(crate) const TIMER: usize = crate::motion::TIMER + 3;

#[derive(Default)]
pub(crate) struct Controls {
    menu: Option<Count>,
    drag: Option<f32>,
    notice: Option<&'static str>,
    copied_enter: bool,
}

// Use physical C/V positions regardless of layout. Synthetic key events may
// have no scan code. Extended keys (e.g. mute) can share the low byte.
fn clipboard_key(key: VIRTUAL_KEY, lparam: isize) -> Option<VIRTUAL_KEY> {
    match (lparam >> 16) & 0x1ff {
        0x2e => Some(VK_C),
        0x2f => Some(VK_V),
        0 if matches!(key, VK_C | VK_V) => Some(key),
        _ => None,
    }
}

fn right_click_pastes(classic: bool, mouse_keys: usize) -> bool {
    // Use the state captured for this mouse event, even if Ctrl has since been released.
    const MK_CONTROL: usize = 0x0008;
    classic && mouse_keys & MK_CONTROL == 0
}

#[derive(Clone, Copy)]
struct Count {
    n: usize,
    edited: bool,
}

impl Count {
    fn change(&mut self, n: usize, max: usize) {
        self.n = n.min(max);
        self.edited = false;
    }

    fn digit(&mut self, digit: usize) {
        let n = if self.edited {
            self.n * 10 + digit
        } else {
            digit
        };
        if n <= 100 {
            self.n = n;
            self.edited = true;
        }
    }
}

struct Scrollbar {
    track: Rect,
    thumb: Rect,
    max: usize,
}
impl Scrollbar {
    fn new(l: &Layout, t: &Terminal) -> Option<Self> {
        let (offset, max) = t.history();
        if max == 0 || l.grid.h <= 32. {
            return None;
        }
        let g = l.grid;
        let track = rect(g.x + g.w, g.y, 16., g.h);
        let rows = l.size.rows as f32;
        let height = (g.h * rows / (rows + max as f32)).max(32.);
        let y = g.y + (g.h - height) * (1. - offset as f32 / max as f32);
        Some(Self {
            track,
            thumb: rect(track.x + 5., y, 6., height),
            max,
        })
    }

    fn offset(&self, y: f32, grab: f32) -> i32 {
        let ratio = ((y - self.track.y - grab) / (self.track.h - self.thumb.h)).clamp(0., 1.);
        ((1. - ratio) * self.max as f32).round() as i32
    }
}

pub(crate) fn draw_scrollbar(c: &Canvas, l: &Layout, t: &Terminal) {
    if let Some(bar) = Scrollbar::new(l, t) {
        c.rounded_tint(
            bar.thumb,
            3.,
            ACCENT,
            if t.history().0 == 0 { 0.42 } else { 0.88 },
        );
    }
}

struct Menu {
    button: Rect,
    area: Rect,
    last: Rect,
    minus: Rect,
    plus: Rect,
    copy: Rect,
}

impl Menu {
    fn new(g: Rect, desk: bool) -> Self {
        let right = g.x + g.w;
        let bottom = g.y + g.h;
        let button = if desk {
            rect(right - 306., bottom + 21., 100., 33.)
        } else {
            rect(right - 95., bottom + 3., 100., 33.)
        };
        let x = button.x.min(right - 298.).max(g.x);
        let y = bottom - 192.;
        Self {
            button,
            area: rect(x, y, 298., 190.),
            last: rect(x + 12., y + 46., 274., 42.),
            minus: rect(x + 12., y + 130., 40., 42.),
            plus: rect(x + 104., y + 130., 40., 42.),
            copy: rect(x + 152., y + 130., 134., 42.),
        }
    }

    fn draw(&self, app: &Workspace, c: &Canvas, n: usize, max: usize) {
        let p = Palette::current();
        let (x, y) = (self.area.x, self.area.y);
        Frame::new(c, app).dialog_surface(self.area);
        c.label(
            rect(x + 20., y + 5., 258., 40.),
            tr!("Копировать вывод"),
            Font::Label,
            p.ink,
        );
        c.fill(self.last, 16., p.sel);
        c.label(
            rect(x + 24., y + 46., 163., 42.),
            tr!("Последняя команда"),
            Font::Body,
            p.fg,
        );
        c.center(
            rect(x + 185., y + 46., 95., 42.),
            "Ctrl+Shift+Y",
            Font::SmallMono,
            p.fg,
        );
        c.label(
            rect(x + 20., y + 89., 264., 40.),
            &tr!(format!("Сколько команд скопировать · до {max}")),
            Font::Caption,
            p.sub,
        );
        for (r, more) in [(self.minus, false), (self.plus, true)] {
            c.fill(r, 18., p.high);
            let enabled = if more { n < max } else { n > 1 };
            let color = if enabled { p.ink } else { p.sub };
            c.fill(rect(r.x + 14., r.y + 20., 12., 2.), 1., color);
            if more {
                c.fill(rect(r.x + 19., r.y + 15., 2., 12.), 1., color);
            }
        }
        let valid = n > 0 && n <= max;
        c.center(
            rect(x + 52., y + 130., 52., 42.),
            &n.to_string(),
            Font::Label,
            if valid { p.ink } else { p.error },
        );
        c.fill(self.copy, 21., if valid { p.fg } else { p.high });
        c.center(
            self.copy,
            tr!("Скопировать"),
            Font::Label,
            if valid { p.on } else { p.sub },
        );
    }
}

impl Workspace {
    pub(crate) fn draw_transcript(&self, c: &Canvas) {
        let g = self.layout.grid;
        let menu = Menu::new(g, self.on_desk());
        let b = menu.button;
        c.fill(
            b,
            17.,
            if self.transcript.menu.is_some() {
                SECONDARY
            } else {
                FIELD
            },
        );
        c.symbol("content_copy", rect(b.x + 8., b.y, 24., b.h), 17., ACCENT);
        c.center(
            rect(b.x + 30., b.y, 62., b.h),
            tr!("Вывод"),
            Font::Caption,
            INK,
        );
        if let Some(count) = self.transcript.menu {
            menu.draw(
                self,
                c,
                count.n,
                self.tabs[self.current].term.output_count(),
            );
        } else if let Some(text) = self.transcript.notice {
            let r = rect(g.x + (g.w - 320.) / 2., g.y + g.h - 46., 320., 40.);
            c.fill(r, 20., SECONDARY);
            c.center(r, text, Font::Caption, INK);
        }
    }

    pub(crate) fn clear_copy_notice(&mut self) {
        unsafe {
            let _ = KillTimer(Some(self.hwnd), TIMER);
        }
        self.transcript.notice = None;
        self.redraw();
    }

    fn copy_output(&mut self, n: usize) {
        let term = &self.tabs[self.current].term;
        let message = match term.last_output(n) {
            Ok(s) if copy(self.hwnd, &s).is_ok() => tr!("Вывод скопирован"),
            Ok(_) => tr!("Не удалось открыть буфер обмена"),
            Err(OutputError::Empty) => tr!("Нет текста для копирования"),
            Err(OutputError::TooLarge) => tr!("Вывод превышает лимит 512 КиБ"),
            Err(OutputError::Unavailable) => tr!("Нет распознанного вывода команд"),
        };
        self.transcript.menu = None;
        self.copy_notice(message);
    }

    fn copy_notice(&mut self, message: &'static str) {
        self.transcript.notice = Some(message);
        unsafe {
            SetTimer(Some(self.hwnd), TIMER, 2100, None);
        }
        self.redraw();
    }

    fn copy_selection(&mut self, clear: bool) -> bool {
        let term = &mut self.tabs[self.current].term;
        let Some(text) = term.selected().filter(|s| !s.is_empty()) else {
            return false;
        };
        if copy(self.hwnd, &text).is_err() {
            self.copy_notice(tr!("Не удалось открыть буфер обмена"));
        } else if clear {
            term.clear_selection();
            self.redraw();
        }
        true
    }

    fn paste_terminal(&mut self) {
        if self.tabs[self.current].view.phase == Phase::Online
            && let Some(text) = paste(self.hwnd)
            && (!text.contains(['\n', '\r'])
                || dialog(
                    self.hwnd,
                    tr!("Вставить несколько строк в терминал? Команды могут выполниться сразу."),
                    MB_YESNO | MB_DEFBUTTON2 | MB_ICONWARNING,
                ) == IDYES)
        {
            self.send(self.tabs[self.current].term.paste(&text));
        }
    }

    fn wheel_at(&mut self, i: usize, x: f32, y: f32, delta: i16) {
        let layout = if i == self.current {
            &self.layout
        } else {
            self.peer.as_ref().unwrap()
        };
        let t = &mut self.tabs[i];
        let remote = !pressed(VK_SHIFT) && t.term.reports_wheel();
        let steps = t.term.wheel(delta, remote);
        if steps == 0 {
            return;
        }
        if remote {
            let (col, row) = layout.cell(x, y);
            if let Some(bytes) = t.term.pointer(
                Pointer::Wheel(steps),
                col,
                row,
                pressed(VK_CONTROL),
                pressed(VK_MENU),
            ) {
                self.write(i, bytes);
            }
        } else {
            t.term.scroll(steps);
            self.redraw();
        }
    }

    pub(crate) fn transcript_input(&mut self, m: &MSG) -> bool {
        if m.hwnd != self.hwnd
            || self.desk.panel.is_some()
            || self.connecting_form()
            || !self.tabs[self.current].text_surface()
            || (self.on_desk() && !self.live_term())
            || self.tabs[self.current].verification.is_some()
        {
            return false;
        }
        let mut pt = POINT {
            x: m.lParam.0 as i16 as i32,
            y: (m.lParam.0 >> 16) as i16 as i32,
        };
        if m.message == WM_MOUSEWHEEL && !unsafe { ScreenToClient(self.hwnd, &mut pt) }.as_bool() {
            return false;
        }
        let (x, y) = (pt.x as f32 / self.scale, pt.y as f32 / self.scale);
        let key = VIRTUAL_KEY(m.wParam.0 as u16);
        let g = self.layout.grid;
        let menu = Menu::new(g, self.on_desk());
        if let Some(grab) = self.transcript.drag {
            if m.message == WM_LBUTTONUP || unsafe { GetCapture() } != self.hwnd {
                self.transcript.drag = None;
                if unsafe { GetCapture() } == self.hwnd {
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                }
                return m.message == WM_LBUTTONUP;
            }
            if m.message == WM_MOUSEMOVE {
                let term = &mut self.tabs[self.current].term;
                if let Some(bar) = Scrollbar::new(&self.layout, term) {
                    term.scroll(bar.offset(y, grab) - term.history().0 as i32);
                    self.redraw();
                }
                return true;
            }
        }
        let term = &self.tabs[self.current].term;
        if let Some(mut count) = self.transcript.menu {
            let max = term.output_count();
            let mut action = None;
            match m.message {
                WM_KEYDOWN => match key {
                    VK_RETURN if count.n > 0 && count.n <= max => action = Some(count.n),
                    VK_ESCAPE => action = Some(0),
                    VK_UP | VK_RIGHT => count.change(count.n + 1, max),
                    VK_DOWN | VK_LEFT => count.change(count.n.saturating_sub(1).max(1), max),
                    VK_BACK => {
                        count.n /= 10;
                        count.edited = true;
                    }
                    k if (VK_0.0..=VK_9.0).contains(&k.0) => count.digit((k.0 - VK_0.0) as usize),
                    k if (VK_NUMPAD0.0..=VK_NUMPAD9.0).contains(&k.0) => {
                        count.digit((k.0 - VK_NUMPAD0.0) as usize)
                    }
                    _ => {}
                },
                WM_LBUTTONDOWN => {
                    if menu.last.contains(x, y) {
                        action = Some(1);
                    } else if menu.copy.contains(x, y) && count.n > 0 && count.n <= max {
                        action = Some(count.n);
                    } else if menu.minus.contains(x, y) {
                        count.change(count.n.saturating_sub(1).max(1), max);
                    } else if menu.plus.contains(x, y) {
                        count.change(count.n + 1, max);
                    } else if !menu.area.contains(x, y) {
                        action = Some(0);
                    }
                }
                WM_RBUTTONUP => action = Some(0),
                WM_MOUSEMOVE | WM_MOUSEWHEEL | WM_LBUTTONUP | WM_CHAR => return true,
                _ => return false,
            }
            match action {
                Some(0) => self.transcript.menu = None,
                Some(n) => self.copy_output(n),
                None => self.transcript.menu = Some(count),
            }
            self.redraw();
            return true;
        }
        let classic = self.desk.typography.classic_clipboard;
        if classic && self.selecting && m.message == WM_LBUTTONUP {
            self.copy_selection(false);
            // Let the normal selection path release mouse capture.
            return false;
        }
        if m.message == WM_KEYDOWN && key == VK_RETURN {
            if m.lParam.0 & (1 << 30) == 0 {
                self.transcript.copied_enter = classic
                    && !pressed(VK_CONTROL)
                    && !pressed(VK_SHIFT)
                    && !pressed(VK_MENU)
                    && self.copy_selection(true);
            }
            // Do not leak repeated Enter events to the shell after clearing.
            return self.transcript.copied_enter;
        }
        if m.message == WM_KEYDOWN && pressed(VK_SHIFT) && !pressed(VK_MENU) {
            if pressed(VK_CONTROL)
                && let Some(shortcut) = clipboard_key(key, m.lParam.0)
            {
                if m.lParam.0 & (1 << 30) == 0 {
                    if shortcut == VK_C {
                        self.copy_selection(false);
                    } else {
                        self.paste_terminal();
                    }
                }
                return true;
            }
            match key {
                VK_HOME if !term.alternate() => {
                    let (_, max) = term.history();
                    self.tabs[self.current].term.scroll(max as i32);
                }
                VK_END if !term.alternate() => self.tabs[self.current].term.follow(),
                VK_Y if pressed(VK_CONTROL) && self.tabs[self.current].has_terminal() => {
                    self.copy_output(1)
                }
                VK_O if pressed(VK_CONTROL) && self.tabs[self.current].has_terminal() => {
                    self.open_output()
                }
                _ => return false,
            }
            self.redraw();
            return true;
        }
        if self.desk.down.is_some()
            || self.selecting
            || self.tabs[self.current].view.pressed.is_some()
        {
            return false;
        }
        if m.message == WM_MOUSEWHEEL {
            let i = if let (Some(peer), Some(i)) = (&self.peer, self.other())
                && peer.panel.contains(x, y)
            {
                i
            } else if g.inset(-16.).contains(x, y) {
                self.current
            } else {
                return false;
            };
            self.wheel_at(i, x, y, (m.wParam.0 >> 16) as i16);
            return true;
        }
        if matches!(m.message, WM_LBUTTONDOWN | WM_RBUTTONUP)
            && let Some(peer) = &self.peer
            && peer.grid.inset(-16.).contains(x, y)
            && let Some(i) = self.other()
        {
            self.switch(i);
        }
        let term = &self.tabs[self.current].term;
        if m.message == WM_LBUTTONDOWN
            && let Some(bar) = Scrollbar::new(&self.layout, term)
            && bar.track.contains(x, y)
        {
            focus(self.hwnd);
            let grab = if (bar.thumb.y..bar.thumb.y + bar.thumb.h).contains(&y) {
                y - bar.thumb.y
            } else {
                bar.thumb.h / 2.
            };
            let delta = bar.offset(y, grab) - term.history().0 as i32;
            self.tabs[self.current].term.scroll(delta);
            self.transcript.drag = Some(grab);
            unsafe {
                SetCapture(self.hwnd);
            }
            self.redraw();
            return true;
        }
        let right = m.message == WM_RBUTTONUP && self.layout.grid.contains(x, y);
        if right && right_click_pastes(classic, m.wParam.0) {
            focus(self.hwnd);
            self.paste_terminal();
            return true;
        }
        if self.tabs[self.current].embedded.is_some() {
            return false;
        }
        if right || (m.message == WM_LBUTTONDOWN && menu.button.contains(x, y)) {
            focus(self.hwnd);
            self.open_output();
            return true;
        }
        false
    }

    fn open_output(&mut self) {
        let max = self.tabs[self.current].term.output_count();
        if max == 0 {
            self.copy_output(1);
            return;
        }
        self.transcript.menu = Some(Count {
            n: max.min(3),
            edited: false,
        });
        self.redraw();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clipboard_shortcuts_use_physical_keys_and_ignore_extended_scan_codes() {
        assert_eq!(clipboard_key(VK_PACKET, 0x002e0001), Some(VK_C));
        assert_eq!(clipboard_key(VK_PACKET, 0x002f0001), Some(VK_V));
        assert_eq!(clipboard_key(VK_C, 0), Some(VK_C));
        assert_eq!(clipboard_key(VK_V, 0), Some(VK_V));
        assert_eq!(clipboard_key(VK_C, 0x012e0001), None);
        assert_eq!(clipboard_key(VK_V, 0x002d0001), None);
    }

    #[test]
    fn only_a_plain_classic_right_click_pastes() {
        assert!(right_click_pastes(true, 0));
        assert!(!right_click_pastes(true, 8));
        assert!(!right_click_pastes(false, 0));
        assert!(!right_click_pastes(false, 8));
    }

    #[test]
    fn scrollbar_tracks_both_limits_and_the_pointer_grab() {
        let l = Layout::new(1000., 700., true);
        let mut term = Terminal::new(l.size);
        assert!(Scrollbar::new(&l, &term).is_none());
        term.feed(&b"data\r\n".repeat(300));
        term.scroll(42);
        let b = Scrollbar::new(&l, &term).unwrap();
        assert_eq!(b.offset(b.thumb.y + 8., 8.), 42);
        assert_eq!(b.offset(0., 8.), b.max as i32);
        assert_eq!(b.offset(10000., 8.), 0);
    }

    #[test]
    fn count_accepts_typed_numbers_and_caps_steps_at_available_commands() {
        let mut count = Count {
            n: 3,
            edited: false,
        };
        count.digit(1);
        count.digit(2);
        assert_eq!(count.n, 12);
        count.change(13, 12);
        assert_eq!(count.n, 12);
        count.digit(2);
        assert_eq!(count.n, 2);
    }
}
