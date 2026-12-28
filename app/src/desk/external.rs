use super::*;
use crate::{
    external::{LaunchError, Protocol, available, launch, valid_host},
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
        self.external_available = available(protocol);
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
        self.external_available = available(protocol);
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

fn error_text(client: &str, error: LaunchError) -> String {
    match error {
        LaunchError::InvalidHost => tr!("Укажите IP-адрес или имя сервера без протокола").into(),
        LaunchError::InvalidPort => tr!("Введите порт от 1 до 65535.").into(),
        LaunchError::NotInstalled => tr!(format!(
            "Не найден {client}. Установите клиент в стандартную папку и повторите попытку."
        )),
        LaunchError::StartFailed => tr!(format!(
            "Не удалось открыть {client}. Проверьте установку и права на запуск."
        )),
    }
}

fn safety_note(protocol: Protocol) -> &'static str {
    match protocol {
        Protocol::Rdp => tr!("Проверьте сертификат сервера в окне RDP."),
        Protocol::Vnc => tr!("VNC может работать без шифрования. Проверьте настройки TLS."),
        Protocol::Telnet | Protocol::Raw => tr!("Нет шифрования. Пароли и команды видны в сети."),
    }
}

impl Workspace {
    pub(super) fn submit_external(&mut self) {
        let d = &mut self.desk;
        let ExternalProtocol(i) = d.kind else { return };
        let protocol = PROTOCOLS[i];
        let client = protocol.client();
        let host = d.edit[0].trim();
        d.panel = Some(Panel::Editor);
        let port = match endpoint(host, d.edit[1].trim()) {
            Ok(port) => port,
            Err(error) => {
                d.edit_idx = usize::from(error == LaunchError::InvalidPort);
                d.select_all = true;
                dialog(self.hwnd, &error_text(client, error), MB_ICONWARNING);
                return;
            }
        };
        d.external_available = available(protocol);
        if !d.external_available {
            dialog(
                self.hwnd,
                &error_text(client, LaunchError::NotInstalled),
                MB_ICONWARNING,
            );
            return;
        }
        let label = protocol.label();
        let note = safety_note(protocol);
        let message = tr!(format!(
            "Открыть {label} через {client}?\n\nСервер: {host}\nПорт: {port}\n\nКлиент подключится напрямую, без SSH-шлюза. VeyShell передаст только адрес и порт.\n\n{note}"
        ));
        if dialog(
            self.hwnd,
            &message,
            MB_YESNO | MB_DEFBUTTON2 | MB_ICONWARNING,
        ) != IDYES
        {
            return;
        }
        match launch(protocol, host, port) {
            Ok(()) => d.panel = None,
            Err(error) => {
                dialog(self.hwnd, &error_text(client, error), MB_ICONWARNING);
            }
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
        let client = protocol.client();
        let status = if self.d.external_available {
            tr!(format!("{client} · напрямую, без SSH-шлюза"))
        } else {
            tr!(format!("{client} не найден · установите клиент"))
        };
        let card = rect(x, y + 265., w, 82.);
        self.c.fill(card, 18., self.p.warm);
        self.c.label(
            rect(x + 14., card.y + 7., w - 28., 24.),
            &status,
            Font::Heavy,
            if self.d.external_available {
                self.p.fg
            } else {
                self.p.error
            },
        );
        self.small(
            rect(x + 14., card.y + 30., w - 28., 21.),
            tr!("VeyShell передаст только адрес и порт."),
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
