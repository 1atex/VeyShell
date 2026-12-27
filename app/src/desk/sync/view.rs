use super::*;
use std::time::{Duration, Instant};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, IsIconic, KillTimer, SetTimer};

pub(super) struct Code {
    size: usize,
    bits: Zeroizing<Vec<u8>>,
    until: Instant,
}
impl Workspace {
    pub(super) fn show_code(&mut self, key: &str) -> Result<(), String> {
        let payload = Zeroizing::new(format!("veyshell:link:{key}"));
        let qr =
            qrcode::QrCode::with_error_correction_level(payload.as_bytes(), qrcode::EcLevel::M)
                .map_err(|_| conflict())?;
        let size = qr.width();
        let bits = Zeroizing::new(
            qr.to_colors()
                .into_iter()
                .map(|c| u8::from(c == qrcode::Color::Dark))
                .collect(),
        );
        if unsafe { SetTimer(Some(self.hwnd), QR_TIMER, 60000, None) } == 0 {
            return Err(conflict());
        }
        self.desk.vault.code = Some(Code {
            size,
            bits,
            until: Instant::now() + Duration::from_secs(60),
        });
        Ok(())
    }
    pub(crate) fn hide_code(&mut self) {
        if self.desk.vault.code.take().is_some() {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), QR_TIMER);
            }
            self.redraw();
        }
    }
    pub(crate) fn check_code(&mut self) {
        if self.desk.vault.code.as_ref().is_some_and(|q| {
            Instant::now() >= q.until
                || self.desk.panel != Some(Panel::Sync)
                || unsafe { GetForegroundWindow() != self.hwnd || IsIconic(self.hwnd).as_bool() }
        }) {
            self.hide_code()
        }
    }
}
impl Frame<'_> {
    pub(in crate::desk) fn sync_panel(&self) {
        use Command::*;
        let (p, d, c) = (&self.p, self.d, self.c);
        let v = &d.vault;
        let runtime = &self.app.vault_sync;
        let version = v.current.as_ref().map(|(_, r)| *r);
        let linked = version.is_some();
        let h = if v.code.is_some() {
            374.
        } else if v.manage {
            368.
        } else {
            410.
        };
        let (x, y) = (
            ((d.width - 532.) / 2.).round(),
            ((d.height - h) / 2.).round(),
        );
        let area = rect(x, y, 532., h);
        self.dialog_surface(area);
        self.bind(area, Surface);
        let title = if v.code.is_some() {
            tr!("Подключить телефон")
        } else if v.manage {
            tr!("Управление хранилищем")
        } else {
            tr!("Синхронизация серверов")
        };
        self.dialog_header(rect(x + 22., y + 12., 488., 46.), title, "sync");
        let left = x + 22.;
        if let Some(q) = &v.code {
            let unit = (244. / (q.size + 8) as f32).floor();
            let side = q.size as f32 * unit;
            let qx = left + 122. - side / 2.;
            let qy = y + 194. - side / 2.;
            c.fill(rect(left, y + 72., 244., 244.), 18., 0xffffff);
            for (j, row) in q.bits.chunks(q.size).enumerate() {
                let mut i = 0;
                while i < row.len() {
                    if row[i] == 0 {
                        i += 1;
                        continue;
                    }
                    let first = i;
                    while i < row.len() && row[i] != 0 {
                        i += 1;
                    }
                    c.fill(
                        rect(
                            qx + first as f32 * unit,
                            qy + j as f32 * unit,
                            (i - first) as f32 * unit,
                            unit,
                        ),
                        0.,
                        0x000000,
                    );
                }
            }
            let sx = x + 286.;
            for (dy, label, desc) in [
                (
                    82.,
                    tr!("1   Откройте VeyShell"),
                    tr!("На iPhone → Синхронизация"),
                ),
                (
                    151.,
                    tr!("2   Сканируйте код"),
                    tr!("Разрешите доступ к камере"),
                ),
                (220., tr!("3   Проверьте список"), tr!("Подтвердите импорт")),
            ] {
                c.label(rect(sx, y + dy, 224., 26.), label, Font::Heavy, p.ink);
                self.small(rect(sx, y + dy + 25., 224., 22.), desc);
            }
            self.button(
                rect(sx, y + 276., 222., 40.),
                Cloud(Open),
                tr!("Скрыть код"),
                "close",
                false,
            );
            c.center(
                rect(left, y + 325., 488., 30.),
                tr!("Код скроется через минуту. Его копия сохранит доступ."),
                Font::Caption,
                p.amber,
            );
            return;
        }
        let num = self.app.book.entries.len();
        let chip = rect(x + 364., y + 82., 130., 28.);
        c.fill(rect(left, y + 68., 488., 82.), 20., p.sel);
        c.fill(chip, 14., p.card);
        let status = match version {
            Some(r) if r > 0 => tr!(format!("Версия · {r}")),
            Some(_) => tr!("Не отправлено").to_owned(),
            None => tr!("Не подключено").to_owned(),
        };
        c.center(chip, &status, Font::Caption, p.fg);
        c.label(
            rect(x + 40., y + 80., 310., 30.),
            &tr!(format!("На этом ПК · {num}")),
            Font::Heavy,
            p.ink,
        );
        let warning = runtime.warning.as_deref().filter(|_| linked);
        let note = if warning.is_some() {
            tr!("Требуется внимание · нажмите для подробностей")
        } else if runtime.busy() {
            tr!("Проверяем изменения…")
        } else if !linked {
            tr!("Сквозное шифрование  ·  veyshell.tech")
        } else if runtime.checked.is_some() {
            tr!("Синхронизировано  ·  сквозное шифрование")
        } else {
            tr!("Список серверов  ·  сквозное шифрование")
        };
        c.label(
            rect(x + 40., y + 111., 450., 25.),
            note,
            Font::Caption,
            if warning.is_some() { p.amber } else { p.fg },
        );
        if warning.is_some() {
            self.bind(rect(left, y + 68., 488., 82.), Cloud(Details));
        }
        if v.manage {
            for (dx, dy, op, text, icon) in [
                (0., 166., Pull, tr!("Скачать на ПК"), "download"),
                (248., 166., Push, tr!("Отправить с ПК"), "arrow_upward"),
                (0., 216., CopyKey, tr!("Скопировать ключ"), "key"),
                (248., 216., Forget, tr!("Отключить ПК"), "close"),
            ] {
                self.button(
                    rect(left + dx, y + dy, 240., 42.),
                    Cloud(op),
                    text,
                    icon,
                    false,
                );
            }
            if version != Some(0) {
                self.text_button(
                    rect(left, y + 266., 488., 36.),
                    Cloud(Delete),
                    tr!("Удалить хранилище"),
                    "delete",
                );
            }
            self.button(
                rect(left, y + 309., 488., 40.),
                Cloud(Manage),
                tr!("Назад"),
                "",
                true,
            );
            return;
        }
        for (dy, label, desc, on, op) in [
            (
                162.,
                tr!("Автосинхронизация"),
                tr!("Каждые 30 секунд, пока VeyShell открыт"),
                v.auto,
                ToggleAuto,
            ),
            (
                226.,
                tr!("Пароли и ключи SSH"),
                tr!("Включая сохранённые парольные фразы"),
                v.secrets,
                ToggleSecrets,
            ),
        ] {
            let r = rect(left, y + dy, 488., 60.);
            let a = Cloud(op);
            c.fill(
                r,
                if dy < 200. { 18. } else { 14. },
                if d.hover == Some(a) { p.hover } else { p.high },
            );
            self.bind(r, a);
            c.label(
                rect(x + 40., y + dy + 6., 372., 24.),
                label,
                Font::Heavy,
                p.ink,
            );
            self.small(rect(x + 40., y + dy + 30., 372., 22.), desc);
            self.toggle(x + 442., y + dy + 15., a, on);
        }
        let (action, label, icon) = match version {
            None => (Create, tr!("Создать хранилище"), "add"),
            Some(0) => (Push, tr!("Отправить с ПК"), "arrow_upward"),
            Some(_) => (ShowCode, tr!("Подключить телефон по QR-коду"), "link"),
        };
        self.button(
            rect(left, y + 302., 488., 46.),
            Cloud(action),
            label,
            icon,
            true,
        );
        if linked {
            self.text_button(
                rect(left, y + 354., 488., 38.),
                Cloud(Manage),
                tr!("Управление и ручной обмен"),
                "settings",
            );
        } else {
            self.text_button(
                rect(left, y + 354., 488., 38.),
                Cloud(LinkDevice),
                tr!("Подключить по ключу"),
                "key",
            );
        }
    }
}
