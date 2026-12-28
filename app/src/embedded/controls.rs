use super::vnc::Vnc;
use veyra_ui::Rect;
use windows::Win32::{
    Foundation::{HWND, POINT},
    Graphics::Gdi::ScreenToClient,
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

#[derive(Default)]
pub struct Controls {
    held: Vec<(u32, u32)>,
    buttons: u8,
    position: (u16, u16),
    wheel: i32,
}

impl Controls {
    pub fn capture_lost(&self, hwnd: HWND) -> bool {
        self.buttons != 0 && unsafe { GetCapture() } != hwnd
    }

    pub fn release(&mut self, c: &Vnc, hwnd: HWND) {
        for (_, sym) in self.held.drain(..).rev() {
            c.key(sym, false);
        }
        if self.buttons != 0 {
            self.buttons = 0;
            c.pointer(self.position.0, self.position.1, 0);
            if unsafe { GetCapture() } == hwnd {
                unsafe {
                    let _ = ReleaseCapture();
                }
            }
        }
        self.wheel = 0;
    }

    pub fn event(&mut self, c: &Vnc, area: Rect, scale: f32, m: &MSG) -> bool {
        if self.capture_lost(m.hwnd) {
            self.release(c, m.hwnd);
        }
        let Some(frame) = c.frame() else {
            return false;
        };
        match m.message {
            WM_KEYDOWN | WM_SYSKEYDOWN | WM_KEYUP | WM_SYSKEYUP => {
                let key = VIRTUAL_KEY(m.wParam.0 as u16);
                let down = matches!(m.message, WM_KEYDOWN | WM_SYSKEYDOWN);
                let scan = ((m.lParam.0 >> 16) & 0x1ff) as u32;
                let id = (scan << 16) | key.0 as u32;
                if down
                    && crate::native::pressed(VK_CONTROL)
                    && (key == VK_TAB || (crate::native::pressed(VK_SHIFT) && key == VK_W))
                {
                    return false;
                }
                if let Some(i) = self.held.iter().position(|(k, _)| *k == id) {
                    c.key(self.held[i].1, down);
                    if !down {
                        self.held.remove(i);
                    }
                } else if down && let Some(sym) = keysym(key, scan) {
                    c.key(sym, true);
                    self.held.push((id, sym));
                }
                return true;
            }
            WM_CHAR | WM_SYSCHAR => return true,
            WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONDOWN | WM_RBUTTONUP
            | WM_MBUTTONDOWN | WM_MBUTTONUP | WM_MOUSEWHEEL => {}
            _ => return false,
        }
        let mut pt = POINT {
            x: m.lParam.0 as i16 as i32,
            y: (m.lParam.0 >> 16) as i16 as i32,
        };
        if m.message == WM_MOUSEWHEEL && !unsafe { ScreenToClient(m.hwnd, &mut pt) }.as_bool() {
            return false;
        }
        let r = frame.fit(area);
        let (x, y) = (pt.x as f32 / scale, pt.y as f32 / scale);
        if self.buttons == 0 && !r.contains(x, y) {
            return false;
        }
        let coord = |f: f32, n: u16| ((f * n as f32) as u16).min(n - 1);
        let (x, y) = (
            coord((x - r.x) / r.w, frame.width),
            coord((y - r.y) / r.h, frame.height),
        );
        if m.message == WM_MOUSEMOVE && self.position == (x, y) {
            return true;
        }
        self.position = (x, y);
        let old = self.buttons;
        match m.message {
            WM_LBUTTONDOWN => self.buttons |= 1,
            WM_LBUTTONUP => self.buttons &= !1,
            WM_MBUTTONDOWN => self.buttons |= 2,
            WM_MBUTTONUP => self.buttons &= !2,
            WM_RBUTTONDOWN => self.buttons |= 4,
            WM_RBUTTONUP => self.buttons &= !4,
            WM_MOUSEWHEEL => {
                self.wheel += (m.wParam.0 >> 16) as i16 as i32;
                while self.wheel.abs() >= 120 {
                    let step = self.wheel.signum();
                    c.pointer(x, y, self.buttons | if step > 0 { 8 } else { 16 });
                    c.pointer(x, y, self.buttons);
                    self.wheel -= step * 120;
                }
                return true;
            }
            _ => {}
        }
        if old == 0 && self.buttons != 0 {
            crate::native::focus(m.hwnd);
            unsafe {
                SetCapture(m.hwnd);
            }
        } else if old != 0 && self.buttons == 0 && unsafe { GetCapture() } == m.hwnd {
            unsafe {
                let _ = ReleaseCapture();
            }
        }
        c.pointer(x, y, self.buttons);
        true
    }
}

fn character(c: char) -> Option<u32> {
    if c.is_control() {
        None
    } else if c as u32 <= 255 {
        Some(c as u32)
    } else {
        Some(0x01000000 | c as u32)
    }
}

// RFB key events carry X keysyms. Remember the translated symbol until key-up
// so a layout or Shift change during the press cannot strand a remote key.
fn keysym(k: VIRTUAL_KEY, scan: u32) -> Option<u32> {
    let extended = scan & 256 != 0;
    Some(match k {
        VK_BACK => 0xff08,
        VK_TAB => 0xff09,
        VK_RETURN if extended => 0xff8d,
        VK_RETURN => 0xff0d,
        VK_PAUSE => 0xff13,
        VK_SCROLL => 0xff14,
        VK_ESCAPE => 0xff1b,
        VK_HOME => 0xff50,
        VK_LEFT => 0xff51,
        VK_UP => 0xff52,
        VK_RIGHT => 0xff53,
        VK_DOWN => 0xff54,
        VK_PRIOR => 0xff55,
        VK_NEXT => 0xff56,
        VK_END => 0xff57,
        VK_INSERT => 0xff63,
        VK_DELETE => 0xffff,
        VK_APPS => 0xff67,
        VK_NUMLOCK => 0xff7f,
        VK_SNAPSHOT => 0xff61,
        VK_SHIFT => {
            if scan == 0x36 {
                0xffe2
            } else {
                0xffe1
            }
        }
        VK_CONTROL => {
            if extended {
                0xffe4
            } else {
                0xffe3
            }
        }
        VK_CAPITAL => 0xffe5,
        VK_MENU => {
            if extended {
                0xffea
            } else {
                0xffe9
            }
        }
        VK_LWIN => 0xffeb,
        VK_RWIN => 0xffec,
        _ if (VK_F1.0..=VK_F24.0).contains(&k.0) => 0xffbe + u32::from(k.0 - VK_F1.0),
        _ => {
            let mut keys = [0; 256];
            unsafe { GetKeyboardState(&mut keys) }.ok()?;
            if keys[VK_RMENU.0 as usize] & 128 == 0 {
                for key in [VK_CONTROL, VK_LCONTROL, VK_RCONTROL, VK_MENU, VK_LMENU] {
                    keys[key.0 as usize] = 0;
                }
            }
            let mut buffer = [0; 8];
            let n = unsafe { ToUnicode(k.0.into(), scan & 255, Some(&keys), &mut buffer, 4) };
            if n <= 0 {
                return None;
            }
            return character(
                char::decode_utf16(buffer[..n as usize].iter().copied())
                    .next()?
                    .ok()?,
            );
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn layout_independent_keys() {
        assert_eq!(keysym(VK_CONTROL, 0x11d), Some(0xffe4));
        assert_eq!(keysym(VK_F12, 0), Some(0xffc9));
        assert_eq!(character('Я'), Some(0x0100042f));
        assert_eq!(character('a'), Some(97));
    }
}
