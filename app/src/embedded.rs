//! Tab-owned remote connections. These never participate in SSH automation.
mod controls;
mod rdp;
mod telnet;
mod vnc;

use crate::{desk::Page, external::Protocol, scene::Phase, tabs::Tab, workspace::Workspace};
use controls::Controls;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use veyra_ui::{Rect, rect};
use windows::Win32::{
    Foundation::{HWND, LPARAM, RECT, WPARAM},
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};
use zeroize::Zeroizing;

pub const READY: u32 = WM_APP + 34;
pub const STATUS_TIMER: usize = 0x726470;

pub enum Connection {
    Text(telnet::Telnet),
    Vnc(vnc::Vnc, Controls),
    Rdp(rdp::Rdp, Option<&'static str>),
}

impl Connection {
    pub fn status(&self) -> &'static str {
        match self {
            Self::Text(c) => c.status(),
            Self::Vnc(c, _) => c.status(),
            Self::Rdp(c, _) => c.status(),
        }
    }

    pub fn finished(&self) -> bool {
        match self {
            Self::Text(c) => c.finished(),
            Self::Vnc(c, _) => c.finished(),
            Self::Rdp(c, _) => c.finished(),
        }
    }
}

impl Tab {
    pub fn text_connection(&self) -> Option<&telnet::Telnet> {
        match self.embedded.as_deref() {
            Some(Connection::Text(c)) => Some(c),
            _ => None,
        }
    }
    pub fn text_surface(&self) -> bool {
        self.has_terminal() || self.text_connection().is_some()
    }
}

impl vnc::Frame {
    pub fn fit(&self, area: Rect) -> Rect {
        let scale = (area.w / self.width as f32).min(area.h / self.height as f32);
        let (w, h) = (self.width as f32 * scale, self.height as f32 * scale);
        rect(
            area.x + (area.w - w) * 0.5,
            area.y + (area.h - h) * 0.5,
            w,
            h,
        )
    }
}

fn pixels(r: Rect, scale: f32) -> RECT {
    let px = |value: f32| (value * scale).round() as i32;
    RECT {
        left: px(r.x),
        top: px(r.y),
        right: px(r.x + r.w),
        bottom: px(r.y + r.h),
    }
}

// Coalesce frame and terminal wakeups per tab. A busy desktop must not poll
// SSH monitors, sync or the updater on every framebuffer update.
fn signal(hwnd: HWND, pending: Arc<AtomicBool>) -> impl Fn() + Send + 'static {
    let owner = hwnd.0 as usize;
    move || {
        if !pending.swap(true, Ordering::AcqRel)
            && unsafe { PostMessageW(Some(HWND(owner as _)), READY, WPARAM(0), LPARAM(0)) }.is_err()
        {
            pending.store(false, Ordering::Release);
        }
    }
}

impl Workspace {
    pub fn open_embedded(
        &mut self,
        protocol: Protocol,
        host: &str,
        port: u16,
        password: Zeroizing<String>,
    ) -> Result<(), String> {
        // Never replace an SSH session, a connection draft or a pinned tab.
        let previous = self.current;
        let current = &self.tabs[previous];
        let blank = current.view.phase == Phase::Idle
            && !current.pinned
            && current.selected.is_none()
            && current.key.is_none()
            && !current.access.generating()
            && current.epoch == 0
            && self.fields.text(1) == "22"
            && [0, 2, 3, 4, 5]
                .iter()
                .all(|&i| unsafe { GetWindowTextLengthW(self.fields.ids[i]) } == 0);
        if !blank {
            self.new_tab();
            if previous == self.current {
                return Ok(());
            }
        }
        self.desk.go(Page::Terminal);
        let bounds = self.desk.embedded_pane();
        let ready = Arc::new(AtomicBool::new(false));
        let wake = signal(self.hwnd, ready.clone());
        let connection = match protocol {
            Protocol::Rdp => {
                match rdp::Rdp::connect(self.hwnd, host, port, pixels(bounds, self.scale)) {
                    Ok(rdp) => Connection::Rdp(rdp, None),
                    Err(message) => {
                        if blank {
                            self.show_desk(Page::Servers);
                        } else {
                            self.close_tab();
                        }
                        return Err(message);
                    }
                }
            }
            Protocol::Vnc => Connection::Vnc(
                vnc::Vnc::connect(host, port, password, wake),
                Controls::default(),
            ),
            Protocol::Telnet | Protocol::Raw => {
                let mut layout =
                    crate::layout::Layout::new(self.desk.width, self.desk.height, false);
                self.desk.embedded_layout(&mut layout);
                Connection::Text(telnet::Telnet::connect(
                    host,
                    port,
                    protocol == Protocol::Raw,
                    layout.size.cols as u16,
                    layout.size.rows as u16,
                    wake,
                ))
            }
        };
        let tab = &mut self.tabs[self.current];
        tab.remote_ready = Some(ready);
        tab.files_only = false;
        tab.x11 = false;
        tab.view.account = format!("{} · {host}", protocol.label());
        tab.view.endpoint = if host.contains(':') {
            format!("[{host}]:{port}")
        } else {
            format!("{host}:{port}")
        };
        tab.view.phase = Phase::Online;
        tab.embedded = Some(Box::new(connection));
        self.fields.enable(false);
        self.show_desk(Page::Terminal);
        Ok(())
    }

    pub fn poll_embedded(&mut self) {
        let mut redraw = false;
        for (i, tab) in self.tabs.iter_mut().enumerate() {
            let Some(flag) = &tab.remote_ready else {
                continue;
            };
            if !flag.swap(false, Ordering::AcqRel) {
                continue;
            }
            redraw |= i == self.current;
            if let Some(Connection::Text(c)) = tab.embedded.as_deref() {
                for n in 1..=64 {
                    let Some(data) = c.next_chunk() else { break };
                    tab.view.received += data.len();
                    // Telnet protocol negotiation belongs to the worker. Don't
                    // send terminal identification or recorded shell commands.
                    let _ = tab.term.feed(&data);
                    if n == 64 {
                        signal(self.hwnd, flag.clone())();
                    }
                }
            }
        }
        if redraw && self.embedded_visible() {
            self.redraw();
        }
    }

    pub fn rdp_child(&self, msg: &MSG) -> bool {
        !msg.hwnd.is_invalid()
            && self.tabs.iter().any(
                |t| matches!(t.embedded.as_deref(),Some(Connection::Rdp(c,_)) if c.owns(msg.hwnd)),
            )
    }

    fn embedded_visible(&self) -> bool {
        self.on_desk() && self.desk.embedded_visible() && !unsafe { IsIconic(self.hwnd) }.as_bool()
    }

    pub fn poll_rdp(&self) {
        if let Some(Connection::Rdp(client, Some(status))) =
            self.tabs[self.current].embedded.as_deref()
            && *status != client.status()
        {
            self.redraw();
        }
    }

    pub fn release_vnc_input(&mut self) {
        if let Some(Connection::Vnc(client, input)) =
            self.tabs[self.current].embedded.as_deref_mut()
        {
            input.release(client, self.hwnd);
        }
    }

    pub fn leave_embedded(&mut self) {
        if let Some(connection) = self.tabs[self.current].embedded.as_deref_mut() {
            match connection {
                Connection::Rdp(client, showing) => {
                    client.place(None);
                    *showing = None;
                    unsafe {
                        let _ = KillTimer(Some(self.hwnd), STATUS_TIMER);
                    }
                }
                Connection::Vnc(client, input) => input.release(client, self.hwnd),
                _ => {}
            }
        }
    }

    pub fn sync_embedded(&mut self) {
        if self.tabs[self.current].embedded.is_none() {
            return;
        }
        if !self.embedded_visible()
            || matches!(self.tabs[self.current].embedded.as_deref(),Some(Connection::Rdp(client,_)) if client.finished())
        {
            self.leave_embedded();
            return;
        }
        match self.tabs[self.current].embedded.as_deref_mut() {
            Some(Connection::Rdp(client, showing)) => {
                client.place(Some(pixels(self.desk.embedded_pane(), self.scale)));
                if showing.replace(client.status()).is_none() {
                    unsafe {
                        SetTimer(Some(self.hwnd), STATUS_TIMER, 1000, None);
                    }
                    client.focus();
                }
            }
            Some(Connection::Vnc(client, input))
                if unsafe { GetFocus() } != self.hwnd
                    || client.finished()
                    || input.capture_lost(self.hwnd) =>
            {
                input.release(client, self.hwnd)
            }
            _ => {}
        }
    }

    pub fn vnc_input(&mut self, msg: &MSG) -> bool {
        if self.hwnd != msg.hwnd
            || self.tabs[self.current].embedded.is_none()
            || !self.embedded_visible()
        {
            return false;
        }
        let Some(Connection::Vnc(c, input)) = self.tabs[self.current].embedded.as_deref_mut()
        else {
            return false;
        };
        input.event(c, self.desk.embedded_pane(), self.scale, msg)
    }
}
