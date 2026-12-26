use crate::{layout::Button, native::*, scene::Phase, workspace::Workspace};
use veyra_i18n::tr;
use windows::Win32::UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*};

impl Workspace {
    fn terminal_pointer(&mut self, m: &MSG) -> bool {
        use veyra_terminal::Pointer;
        let event = match m.message {
            WM_LBUTTONDOWN => Pointer::Press,
            WM_LBUTTONUP => Pointer::Release,
            WM_MOUSEMOVE if m.wParam.0 & 1 != 0 => Pointer::Drag,
            WM_MOUSEMOVE => Pointer::Move,
            _ => return false,
        };
        if m.hwnd != self.hwnd
            || self.selecting
            || self.desk.down.is_some()
            || self.tabs[self.current].view.pressed.is_some()
            || !self.tabs[self.current].has_terminal()
            || (self.on_desk() && !self.live_term())
            || pressed(VK_SHIFT)
        {
            return false;
        }
        let pt = windows::Win32::Foundation::POINT {
            x: m.lParam.0 as i16 as i32,
            y: (m.lParam.0 >> 16) as i16 as i32,
        };
        let (x, y) = (pt.x as f32 / self.scale, pt.y as f32 / self.scale);
        if !self.layout.grid.contains(x, y) {
            return false;
        }
        let (x, y) = self.layout.cell(x, y);
        let Some(report) = self.tabs[self.current].term.pointer(
            event,
            x,
            y,
            pressed(VK_CONTROL),
            pressed(VK_MENU),
        ) else {
            return false;
        };
        if event == Pointer::Press {
            focus(self.hwnd);
        }
        let tab = &mut self.tabs[self.current];
        let count = report.len();
        if count > 0
            && let Some(s) = &tab.session
            && s.send(veyra_ssh::Input::Data(report))
        {
            tab.view.sent += count;
        }
        true
    }

    pub fn input(&mut self, m: &MSG) -> bool {
        if self.transcript_input(m) {
            return true;
        }
        if self.tab_input(m) {
            return true;
        }
        if m.message == WM_KEYDOWN
            && pressed(VK_CONTROL)
            && !pressed(VK_MENU)
            && self.desk.panel.is_none()
            && !self.bulk.busy()
        {
            let first = m.lParam.0 & (1 << 30) == 0;
            let key = VIRTUAL_KEY(m.wParam.0 as u16);
            if m.hwnd == self.hwnd && self.terminal_zoom(key, pressed(VK_SHIFT), first) {
                return true;
            }
            match key {
                VK_Z if !pressed(VK_SHIFT) && !self.closed.is_empty() && m.hwnd == self.hwnd => {
                    if first {
                        self.restore_tab()
                    }
                    return true;
                }
                VK_W if pressed(VK_SHIFT)
                    || (m.hwnd == self.hwnd && !self.tabs[self.current].has_terminal()) =>
                {
                    if first {
                        self.close_tab()
                    }
                    return true;
                }
                _ => {}
            }
        }
        if self.terminal_pointer(m) {
            if m.message == WM_LBUTTONDOWN
                && let Some(b) = self.tabs[self.current].browser.as_mut()
            {
                b.remote_focus = false;
            }
            return true;
        }
        if self.on_desk() {
            if self.desk_input(m) {
                return true;
            }
            if !self.live_term() {
                return false;
            }
        }
        if m.message == WM_KEYDOWN
            || (m.message == WM_SYSKEYDOWN
                && m.wParam.0 == VK_F10.0 as usize
                && self.tabs[self.current].has_terminal()
                && !pressed(VK_MENU))
        {
            if self.tabs[self.current].verification.is_some() {
                let k = VIRTUAL_KEY(m.wParam.0 as u16);
                match k {
                    VK_ESCAPE => self.activate(Button::Reject),
                    VK_TAB => {
                        let v = &mut self.tabs[self.current].view;
                        v.focus = Some(if v.focus == Some(Button::Reject) {
                            Button::Trust
                        } else {
                            Button::Reject
                        });
                        self.redraw()
                    }
                    VK_RETURN | VK_SPACE => {
                        if let Some(id @ (Button::Trust | Button::Reject)) =
                            self.tabs[self.current].view.focus
                        {
                            self.activate(id)
                        }
                    }
                    _ => {}
                }
                return true;
            }
            return self.keydown(VIRTUAL_KEY(m.wParam.0 as u16));
        }
        if m.hwnd != self.hwnd {
            return false;
        }
        let x = m.lParam.0 as i16 as f32 / self.scale;
        let y = (m.lParam.0 >> 16) as i16 as f32 / self.scale;
        if m.message == WM_LBUTTONDOWN
            && self.peer.as_ref().is_some_and(|p| p.panel.contains(x, y))
            && let Some(i) = self.other()
        {
            self.switch(i);
        }
        let hit = self.layout.hit(x, y).filter(|id| {
            !self.tabs[self.current].view.busy()
                || matches!(
                    id,
                    Button::Submit
                        | Button::Reject
                        | Button::CancelForm
                        | Button::Trust
                        | Button::Help
                        | Button::Expand
                        | Button::Directory
                        | Button::Tab(_)
                        | Button::NewTab
                        | Button::CloseTab
                        | Button::Split
                )
        });
        match m.message {
            WM_LBUTTONDOWN => {
                if let Some(id) = hit {
                    self.tabs[self.current].view.pressed = Some(id);
                } else if !self.tabs[self.current].view.expanded
                    && !self.tabs[self.current].view.busy()
                    && let Some(i) = self.layout.fields.iter().position(|r| r.contains(x, y))
                {
                    focus(self.fields.ids[i]);
                    return true;
                } else if self.layout.grid.contains(x, y)
                    && matches!(
                        self.tabs[self.current].view.phase,
                        Phase::Online | Phase::Ended
                    )
                {
                    focus(self.hwnd);
                    self.tabs[self.current].view.focus = None;
                    self.selecting = true;
                    let (x, y) = self.layout.cell(x, y);
                    self.tabs[self.current].term.select(x, y, true);
                } else {
                    return false;
                }
                unsafe {
                    SetCapture(self.hwnd);
                }
            }
            WM_LBUTTONUP => {
                let pressed = self.tabs[self.current].view.pressed.take();
                self.selecting = false;
                unsafe {
                    let _ = ReleaseCapture();
                }
                if let Some(id) = pressed
                    && hit == Some(id)
                {
                    self.activate(id)
                }
            }
            WM_MOUSEMOVE => {
                if hit.is_some() {
                    unsafe {
                        SetCursor(LoadCursorW(None, IDC_HAND).ok());
                    }
                }
                if self.selecting {
                    let (x, y) = self.layout.cell(x, y);
                    self.tabs[self.current].term.select(x, y, false);
                } else if self.tabs[self.current].view.hover == hit {
                    return true;
                }
                self.tabs[self.current].view.hover = hit;
            }
            WM_CHAR if self.tabs[self.current].view.phase == Phase::Online => {
                if let Some(c) = decode_char(&mut self.high_surrogate, m.wParam.0 as u16) {
                    self.send(c.to_string().into_bytes())
                }
            }
            _ => return false,
        }
        self.redraw();
        true
    }
    fn cycle(&mut self, back: bool) {
        use Button::*;
        let t = &mut self.tabs[self.current];
        let mut order = vec![
            Err(Protocol(false)),
            Err(Protocol(true)),
            Ok(4),
            Ok(5),
            Ok(0),
            Ok(1),
            Ok(2),
            Err(Password),
            Err(Key),
        ];
        if !t.files_only {
            order.insert(0, Err(X11));
        }
        if t.view.key {
            order.push(Err(Browse));
            if t.managed_key() {
                order.push(Err(PublicKey));
            } else if t.access.external {
                order.push(Err(ForgetPassword));
            }
            order.push(Err(Generate));
        } else {
            order.push(Err(Remember));
            if t.access.stored {
                order.push(Err(ForgetPassword));
            }
        }
        if !t.managed_key() {
            order.push(Ok(3));
        }
        if !t.view.key && !t.files_only {
            order.push(Err(Enroll));
        }
        order.extend([Err(Save), Err(Directory), Err(Submit)]);
        let current = self
            .fields
            .editing()
            .map(Ok)
            .or_else(|| t.view.focus.map(Err));
        let at = order
            .iter()
            .position(|v| Some(*v) == current)
            .unwrap_or(order.len() - 1);
        let next = (at + if back { order.len() - 1 } else { 1 }) % order.len();
        match order[next] {
            Ok(i) => {
                t.view.focus = None;
                focus(self.fields.ids[i]);
            }
            Err(id) => {
                t.view.focus = Some(id);
                focus(self.hwnd);
            }
        }
        self.redraw();
    }
    fn keydown(&mut self, k: VIRTUAL_KEY) -> bool {
        let shift = pressed(VK_SHIFT);
        let ctrl = pressed(VK_CONTROL);
        match k {
            VK_T if ctrl && shift => self.activate(Button::NewTab),
            VK_W if ctrl && shift => self.activate(Button::CloseTab),
            VK_S if ctrl && shift => self.activate(Button::Split),
            VK_TAB if ctrl => self.cycle_tab(shift),
            VK_ESCAPE if self.connecting_form() => self.activate(Button::CancelForm),
            VK_F if ctrl && self.connecting_form() && !self.tabs[self.current].view.busy() => {
                self.activate(Button::Directory);
                self.desk_action(crate::desk::Act::SearchHost);
            }
            VK_F1 if !self.tabs[self.current].term.alternate() || (ctrl && shift) => {
                self.activate(Button::Help)
            }
            VK_F11
                if !self.connecting_form()
                    && (!self.tabs[self.current].term.alternate() || (ctrl && shift)) =>
            {
                self.activate(Button::Expand)
            }
            VK_ESCAPE if self.tabs[self.current].view.phase == Phase::Connecting => {
                self.activate(Button::Submit)
            }
            VK_D if shift && ctrl && self.tabs[self.current].view.phase == Phase::Online => {
                self.activate(Button::Submit)
            }
            VK_C if ctrl && shift => {
                if let Some(s) = self.tabs[self.current].term.selected() {
                    let _ = copy(self.hwnd, &s);
                }
            }
            VK_V if ctrl && shift && self.tabs[self.current].view.phase == Phase::Online => {
                if let Some(text) = paste(self.hwnd)
                    && (!text.contains(['\n', '\r'])
                        || dialog(
                            self.hwnd,
                            tr!(
                                "Вставить несколько строк в терминал? Команды могут выполниться сразу."
                            ),
                            MB_YESNO | MB_DEFBUTTON2 | MB_ICONWARNING,
                        ) == IDYES)
                {
                    self.send(self.tabs[self.current].term.paste(&text));
                }
            }
            VK_PRIOR | VK_NEXT if shift => {
                self.tabs[self.current]
                    .term
                    .scroll(self.layout.size.rows as i32 * if k == VK_PRIOR { 1 } else { -1 });
                self.redraw()
            }
            _ if self.tabs[self.current].view.phase == Phase::Online => {
                let Some(bytes) = terminal_key(&self.tabs[self.current].term, k, shift, ctrl)
                else {
                    return false;
                };
                self.send(bytes)
            }
            VK_TAB
                if !self.tabs[self.current].view.expanded
                    && self.tabs[self.current].view.phase != Phase::Connecting =>
            {
                self.cycle(shift)
            }
            VK_RETURN | VK_SPACE if self.tabs[self.current].view.focus.is_some() => {
                self.activate(self.tabs[self.current].view.focus.unwrap())
            }
            VK_RETURN if self.tabs[self.current].view.phase != Phase::Connecting => {
                self.activate(Button::Submit)
            }
            _ => return false,
        }
        true
    }
}

pub(crate) fn decode_char(pending: &mut Option<u16>, unit: u16) -> Option<char> {
    if (0xd800..=0xdbff).contains(&unit) {
        *pending = Some(unit);
        return None;
    }
    let previous = pending.take();
    if (0xdc00..=0xdfff).contains(&unit) {
        return char::decode_utf16([previous?, unit]).next()?.ok();
    }
    char::from_u32(unit as u32)
}

fn terminal_key(
    term: &veyra_terminal::Terminal,
    k: VIRTUAL_KEY,
    shift: bool,
    ctrl: bool,
) -> Option<Vec<u8>> {
    let modifier = 1 + shift as u8 + 4 * ctrl as u8;
    let suffix = match k {
        VK_UP => 'A',
        VK_DOWN => 'B',
        VK_RIGHT => 'C',
        VK_LEFT => 'D',
        VK_HOME => 'H',
        VK_END => 'F',
        VK_F1 => 'P',
        VK_F2 => 'Q',
        VK_F3 => 'R',
        VK_F4 => 'S',
        VK_BACK => return Some(vec![if ctrl { 8 } else { 127 }]),
        VK_TAB if shift => return Some(b"\x1b[Z".to_vec()),
        _ => {
            let code = match k {
                VK_INSERT => 2,
                VK_DELETE => 3,
                VK_PRIOR => 5,
                VK_NEXT => 6,
                VK_F5 => 15,
                VK_F6 => 17,
                VK_F7 => 18,
                VK_F8 => 19,
                VK_F9 => 20,
                VK_F10 => 21,
                VK_F11 => 23,
                VK_F12 => 24,
                _ => return None,
            };
            return Some(
                if modifier == 1 {
                    format!("\x1b[{code}~")
                } else {
                    format!("\x1b[{code};{modifier}~")
                }
                .into_bytes(),
            );
        }
    };
    Some(if modifier != 1 {
        format!("\x1b[1;{modifier}{suffix}").into_bytes()
    } else if matches!(k, VK_F1 | VK_F2 | VK_F3 | VK_F4) {
        vec![27, b'O', suffix as u8]
    } else {
        term.arrow(suffix)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn one_unicode_scalar_per_input() {
        let mut unit = None;
        assert_eq!(decode_char(&mut unit, 0xd83d), None);
        assert_eq!(decode_char(&mut unit, 0xde80), Some('🚀'));
        assert_eq!(decode_char(&mut unit, 0xd83d), None);
        assert_eq!(decode_char(&mut unit, 0x416), Some('Ж'));
    }
    #[test]
    fn navigation_modifiers_and_function_keys() {
        let term = veyra_terminal::Terminal::new(veyra_terminal::Size { cols: 80, rows: 24 });
        assert_eq!(
            terminal_key(&term, VK_LEFT, false, true).unwrap(),
            b"\x1b[1;5D"
        );
        assert_eq!(terminal_key(&term, VK_F1, false, false).unwrap(), b"\x1bOP");
        assert_eq!(
            terminal_key(&term, VK_F11, false, false).unwrap(),
            b"\x1b[23~"
        );
        assert_eq!(terminal_key(&term, VK_F2, false, false).unwrap(), b"\x1bOQ");
        assert_eq!(
            terminal_key(&term, VK_F10, false, false).unwrap(),
            b"\x1b[21~"
        );
        assert_eq!(
            terminal_key(&term, VK_DELETE, true, true).unwrap(),
            b"\x1b[3;6~"
        );
    }
}
