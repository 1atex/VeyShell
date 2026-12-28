use super::*;
use crate::{
    external::{LaunchError, Protocol, hostname, valid_host},
    native::dialog,
};
use veyra_i18n::tr;
use windows::Win32::UI::WindowsAndMessaging::{IDYES, MB_DEFBUTTON2, MB_ICONWARNING, MB_YESNO};

pub(super) const LABEL: &str = "RDP · VNC · Telnet · Raw TCP";
const PROTOCOLS: [Protocol; 4] = [
    Protocol::Rdp,
    Protocol::Vnc,
    Protocol::Telnet,
    Protocol::Raw,
];

impl Desk {
    pub(super) fn open_external(&mut self, index: Option<usize>) {
        let host = match index {
            Some(i) => {
                let Some(host) = self.saved.get(i) else {
                    return;
                };
                host.ip.clone()
            }
            None => String::new(),
        };
        let protocol = PROTOCOLS[0];
        self.edit(ExternalProtocol(0), vec![host, protocol.port().to_string()]);
    }

    pub(super) fn select_external(&mut self, i: usize) {
        let ExternalProtocol(previous) = self.kind else {
            return;
        };
        let Some(&protocol) = PROTOCOLS.get(i) else {
            return;
        };
        if previous != i {
            self.edit[1] = protocol.port().to_string();
            self.kind = ExternalProtocol(i);
        }
        self.panel = Some(Panel::Editor);
    }
}

fn endpoint(host: &str, port: &str) -> Result<u16, LaunchError> {
    if !valid_host(host) {
        return Err(LaunchError::InvalidHost);
    }
    if port.len() > 5 || !port.bytes().all(|b| b.is_ascii_digit()) {
        return Err(LaunchError::InvalidPort);
    }
    port.parse()
        .ok()
        .filter(|n| *n != 0)
        .ok_or(LaunchError::InvalidPort)
}

fn error_text(error: LaunchError) -> String {
    match error {
        LaunchError::InvalidHost => tr!("Укажите IP-адрес или имя сервера без протокола").into(),
        LaunchError::InvalidPort => tr!("Введите порт от 1 до 65535.").into(),
    }
}

fn safety_note(protocol: Protocol) -> &'static str {
    match protocol {
        Protocol::Rdp => tr!("Проверьте сертификат сервера в окне RDP."),
        Protocol::Vnc => tr!("Экран и ввод без шифрования. Сервер не проверяется."),
        Protocol::Telnet | Protocol::Raw => tr!("Нет шифрования. Пароли и команды видны в сети."),
    }
}

impl Workspace {
    pub(super) fn submit_external(&mut self) {
        let d = &mut self.desk;
        let ExternalProtocol(i) = d.kind else { return };
        let protocol = PROTOCOLS[i];
        let host = d.edit[0].trim();
        d.panel = Some(Panel::Editor);
        let port = match endpoint(host, d.edit[1].trim()) {
            Ok(port) => port,
            Err(error) => {
                d.edit_idx = usize::from(error == LaunchError::InvalidPort);
                d.select_all = true;
                dialog(self.hwnd, &error_text(error), MB_ICONWARNING);
                return;
            }
        };
        let label = protocol.label();
        let host = hostname(host).unwrap().to_owned();
        let note = safety_note(protocol);
        let message = tr!(format!(
            "Открыть {label} во вкладке?\n\nСервер: {host}\nПорт: {port}\n\n{note}"
        ));
        let password = if protocol == Protocol::Vnc {
            let hint = tr!("Пароль VNC до 8 байт. Для входа без пароля оставьте поле пустым.");
            let Some(password) =
                crate::native::vnc_password(self.hwnd, &format!("{message}\n\n{hint}"))
            else {
                return;
            };
            if password.len() > 8 {
                dialog(self.hwnd, hint, MB_ICONWARNING);
                return;
            }
            password
        } else {
            if protocol != Protocol::Rdp
                && dialog(
                    self.hwnd,
                    &message,
                    MB_YESNO | MB_DEFBUTTON2 | MB_ICONWARNING,
                ) != IDYES
            {
                return;
            }
            Default::default()
        };
        if let Err(message) = self.open_embedded(protocol, &host, port, password) {
            dialog(self.hwnd, &message, MB_ICONWARNING);
        }
    }
}

impl Frame<'_> {
    pub(super) fn external_controls(&self, area: Rect, i: usize) {
        let (x, y, w) = (area.x + 22., area.y, area.w - 44.);
        self.segments(
            rect(x, y + 76., w, 42.),
            &PROTOCOLS.map(Protocol::label),
            i,
            ExternalProtocol,
        );
        let protocol = PROTOCOLS[i];
        let status = tr!("Во вкладке VeyShell · напрямую, без SSH-шлюза");
        let card = rect(x, y + 265., w, 82.);
        self.c.fill(card, 18., self.p.warm);
        self.c.label(
            rect(x + 14., card.y + 7., w - 28., 24.),
            status,
            Font::Heavy,
            self.p.fg,
        );
        self.small(
            rect(x + 14., card.y + 30., w - 28., 21.),
            tr!("Пароли и ключи SSH не используются."),
        );
        self.c.label(
            rect(x + 14., card.y + 51., w - 28., 21.),
            safety_note(protocol),
            Font::Caption,
            if protocol == Protocol::Rdp {
                self.p.sub
            } else {
                self.p.error
            },
        );
        let bottom = y + area.h - 64.;
        self.small(rect(x, bottom, 150., 43.), tr!("Ctrl+1…4 · протокол"));
        self.text_button(
            rect(x + w - 274., bottom, 108., 43.),
            Dismiss,
            tr!("Отмена"),
            "",
        );
        self.button(
            rect(x + w - 158., bottom, 158., 43.),
            SaveEdit,
            tr!("Открыть"),
            "chevron_right",
            true,
        );
    }
}

impl Desk {
    pub(crate) fn embedded_visible(&self) -> bool {
        self.page == Terminal && self.panel.is_none() && !self.strip.active()
    }

    pub(crate) fn embedded_pane(&self) -> Rect {
        let b = self.body();
        rect(b.x, b.y + 64., b.w, (b.h - 64.).max(1.))
    }

    pub(crate) fn embedded_layout(&self, layout: &mut Layout) {
        let p = self.embedded_pane();
        layout.set_grid(
            rect(p.x + 16., p.y + 14., p.w - 32., p.h - 28.),
            self.metrics,
        );
    }
}

impl Frame<'_> {
    pub(super) fn embedded(&self) {
        use crate::embedded::Connection;
        let tab = &self.app.tabs[self.app.current];
        let Some(session) = tab.embedded.as_deref() else {
            return;
        };
        let b = self.d.body();
        let pane = self.d.embedded_pane();
        let (c, p) = (self.c, &self.p);
        let text = matches!(session, Connection::Text(_));
        let icon = if text { "terminal" } else { "desktop_windows" };
        let mark = rect(b.x + 5., b.y + 9., 44., 44.);
        c.shape(mark, 3, 3, 1., p.fg);
        c.symbol(icon, mark, 22., p.on);
        let end = b.x + b.w;
        let span = (b.w - 290.).max(1.);
        c.label(
            rect(b.x + 60., b.y + 6., span, 26.),
            &tab.view.account,
            Font::Label,
            p.ink,
        );
        let status = session.status();
        let info = if text {
            format!(
                "{}  ·  {}  ·  {}",
                tab.view.endpoint,
                status,
                tr!("Без шифрования")
            )
        } else {
            format!("{}  ·  {status}", tab.view.endpoint)
        };
        c.label(
            rect(b.x + 60., b.y + 31., span, 24.),
            &info,
            Font::Caption,
            if session.finished() { p.error } else { p.sub },
        );
        self.button(
            rect(end - 217., b.y + 10., 45., 42.),
            Zoom,
            "",
            if self.d.zoom {
                "close_fullscreen"
            } else {
                "open_in_full"
            },
            self.d.zoom,
        );
        self.button(
            rect(end - 164., b.y + 10., 160., 42.),
            Disconnect,
            tr!("Закрыть вкладку"),
            "close",
            false,
        );
        if text {
            c.fill(pane, 20., p.hover);
            self.d.background.terminal(c, pane.inset(1.), 19.);
            crate::scene::draw_terminal(c, &self.app.layout, &tab.term);
        } else {
            c.fill(pane, 0., 0x101216);
            if let Connection::Vnc(client, _) = session
                && let Some(frame) = client.frame()
            {
                c.desktop(frame.fit(pane), frame.width, frame.height, &frame.bgra);
            } else {
                c.center(pane, status, Font::Label, 0xe6e7ea);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_before_showing_the_connection_prompt() {
        assert_eq!(endpoint("vpn.example", "65535"), Ok(65535));
        assert_eq!(endpoint("::1", "1"), Ok(1));
        for port in ["", "+80", "0", "65536", "22 23", "23\n"] {
            assert_eq!(endpoint("localhost", port), Err(LaunchError::InvalidPort));
        }
        assert_eq!(
            endpoint("ssh://alice:pwd@localhost", "22"),
            Err(LaunchError::InvalidHost)
        );
    }

    #[test]
    fn switching_protocol_does_not_reuse_the_ssh_port_or_replace_the_host() -> std::io::Result<()> {
        let dir = tempfile::tempdir()?;
        let mut book = crate::profiles::Book::open(dir.path().join("profiles.tsv"))?;
        book.save(vec![crate::profiles::Profile {
            host: "lab.invalid".into(),
            name: "Lab".into(),
            user: "fixture".into(),
            port: 2222,
            group: String::new(),
            badge: Default::default(),
        }])?;
        let mut d = Desk::new();
        d.sync_profiles(&book);
        d.open_external(Some(0));
        assert_eq!(d.edit, ["lab.invalid", "3389"]);
        d.edit[1] = "1234".into();
        d.select_external(0);
        assert_eq!(d.edit[1], "1234");
        for (i, port) in [(1, "5900"), (2, "23"), (3, "80"), (0, "3389")] {
            d.select_external(i);
            assert!(d.kind == ExternalProtocol(i));
            assert_eq!(d.edit, ["lab.invalid", port]);
        }
        d.open_external(None);
        assert_eq!(d.edit, ["", "3389"]);
        Ok(())
    }
}
