use super::*;
use crate::{layout::Button, scene::Phase, tabs::Tab};
use veyra_i18n::tr;
use veyra_ssh::Event;

const CONTENT: f32 = 480.;
const PAD: f32 = 24.;

impl Workspace {
    pub fn connecting_form(&self) -> bool {
        self.desk.page == Connect && self.split.is_none() && !self.tabs[self.current].view.expanded
    }
    pub fn form_layout(&self, l: &mut Layout) {
        place_form(
            l,
            &self.tabs[self.current],
            self.desk.width,
            self.desk.height,
        );
    }
}

fn place_form(l: &mut Layout, t: &Tab, width: f32, height: f32) {
    use Button::*;
    let verify = t.verification.is_some();
    let h = if verify {
        384.
    } else if t.view.busy() {
        244.
    } else {
        (height - 32.).min(646.)
    };
    let w = CONTENT + 2. * PAD;
    let r = rect(
        ((width - w) / 2.).floor(),
        ((height - h) / 2.).floor(),
        w,
        h,
    );
    l.panel = r;
    let x = r.x + PAD;
    let y = r.y + h - 64.;
    l.buttons.clear();
    l.buttons
        .push((CancelForm, rect(x + CONTENT - 36., r.y + 21., 36., 36.)));
    if t.view.busy() {
        l.fields = [Rect::default(); 6];
        if verify {
            l.buttons
                .push((Trust, rect(x + CONTENT - 164., y, 164., 42.)));
        }
        let end = if verify { CONTENT - 172. } else { CONTENT };
        l.buttons.push((Reject, rect(x + end - 104., y, 104., 42.)));
        return;
    }

    // Keep the EDIT children on whole DIPs even when the window height is fractional.
    let notice = if t.view.interruption.is_some() {
        20.
    } else {
        0.
    };
    let step = ((h - 294. - notice) / 4.).floor().clamp(68., 84.);
    let row = |i: f32| r.y + 94. + notice + i * step;
    let secret = row(4.) + 7.;
    l.fields = [
        rect(x, row(1.), 360., 42.),
        rect(x + 372., row(1.), 108., 42.),
        rect(x, row(2.), CONTENT, 42.),
        rect(x, secret, if t.managed_key() { 0. } else { CONTENT }, 42.),
        rect(x, row(0.), 268., 42.),
        rect(x + 280., row(0.), 200., 42.),
    ];
    if !t.files_only {
        l.buttons.push((X11, rect(x + 246., r.y + 21., 62., 36.)));
    }
    let auth = row(3.);
    let segment = if t.view.key { 116. } else { 238. };
    l.buttons.extend([
        (Protocol(false), rect(x + 316., r.y + 21., 54., 36.)),
        (Protocol(true), rect(x + 374., r.y + 21., 58., 36.)),
        (Password, rect(x, auth, segment, 42.)),
        (Key, rect(x + segment + 4., auth, segment, 42.)),
        (Save, rect(x, y, 128., 42.)),
        (Directory, rect(x + 186., y, 104., 42.)),
        (Submit, rect(x + 298., y, 182., 42.)),
    ]);
    let options = secret - 32.;
    if t.view.key {
        l.buttons.push((Browse, rect(x + 248., auth, 232., 42.)));
        l.buttons
            .push((Generate, rect(x + 336., options, 144., 26.)));
        if t.access.generated || t.access.external {
            let action = if t.access.generated {
                PublicKey
            } else {
                ForgetPassword
            };
            l.buttons.push((action, rect(x + 226., options, 104., 26.)));
        }
    } else {
        l.buttons.push((
            Remember,
            rect(
                x + if t.access.stored { 208. } else { 300. },
                options,
                180.,
                26.,
            ),
        ));
        if !t.files_only {
            l.buttons
                .push((Enroll, rect(x, secret + 54., CONTENT, 64.)));
        }
        if t.access.stored {
            l.buttons
                .push((ForgetPassword, rect(x + 394., options, 86., 26.)));
        }
    }
}

impl Frame<'_> {
    pub fn connect(&self) {
        use Button::*;
        let (c, l) = (self.c, &self.app.layout);
        let t = &self.app.tabs[self.app.current];
        let v = &t.view;
        let retry = t.retry_status();
        let r = l.panel;
        let (x, y) = (r.x + PAD, r.y);
        let progress = self.app.spring(if t.verification.is_some() {
            Trust
        } else {
            NewProfile
        });
        c.scrim_at(
            rect(0., 0., self.d.width, self.d.height),
            self.app.effect(NewProfile),
        );
        // Moving the content would leave the native EDIT windows behind.
        self.dialog_surface(r.inset(8. * (1. - progress)));
        let (title, icon) = if t.verification.is_some() {
            (tr!("Проверка ключа сервера"), "lock")
        } else if v.busy() {
            if retry.is_some() {
                (
                    tr!("Восстановление связи"),
                    if t.files_only {
                        "folder_open"
                    } else {
                        "terminal"
                    },
                )
            } else if t.access.enrollment.is_some() {
                (tr!("Настройка входа по ключу"), "key")
            } else if t.files_only {
                (tr!("Подключение по SFTP"), "folder_open")
            } else {
                (tr!("Подключение по SSH"), "terminal")
            }
        } else if v.interruption.is_some() {
            (tr!("Связь потеряна"), "terminal")
        } else if t.selected.is_some() {
            (tr!("Параметры сервера"), "dns")
        } else if v.phase == Phase::Ended {
            (tr!("Сеанс завершён"), "terminal")
        } else {
            (tr!("Новый сервер"), "dns")
        };
        let header = rect(x, y + 16., if v.busy() { CONTENT - 48. } else { 242. }, 46.);
        self.dialog_heading(header, title, icon);
        if let Some(Event::Verify {
            gateway,
            address,
            fingerprint,
            ..
        }) = &t.verification
        {
            self.verify_host(
                x,
                y,
                if *gateway {
                    tr!("Шлюз · ProxyJump")
                } else {
                    &v.account
                },
                address,
                fingerprint,
            );
        } else if v.busy() {
            let status = retry.as_deref().unwrap_or_else(|| {
                t.access
                    .enrollment
                    .as_ref()
                    .map_or(tr!("Ожидание ответа сервера…"), |e| e.status)
            });
            let body = rect(x, y + 80., CONTENT, 82.);
            c.fill(body, 20., self.p.warm);
            let tile = rect(x + 16., body.y + 17., 48., 48.);
            c.shape(tile, 2, 3, self.app.spring(Submit), self.p.fg);
            c.symbol("dns", tile, 23., self.p.on);
            self.text(rect(x + 80., body.y + 16., CONTENT - 96., 25.), &v.account);
            self.small(rect(x + 80., body.y + 41., CONTENT - 96., 23.), status);
        } else {
            if let Some(detail) = &v.interruption {
                self.small(rect(x + 4., y + 63., CONTENT - 8., 21.), detail);
            }
            self.login_fields(t, l);
        }
        self.login_actions(t, l);
    }

    fn verify_host(&self, x: f32, y: f32, account: &str, address: &str, fingerprint: &str) {
        let (c, p) = (self.c, &self.p);
        self.text(
            rect(x, y + 75., CONTENT, 22.),
            tr!("Перед первым входом сверьте отпечаток ключа с данными"),
        );
        self.text(
            rect(x, y + 97., CONTENT, 22.),
            tr!("хостинга или администратора."),
        );
        c.stacked(rect(x, y + 134., CONTENT, 66.), 20., 6., p.high);
        c.symbol("dns", rect(x + 14., y + 134., 28., 66.), 23., p.fg);
        self.text(rect(x + 54., y + 144., CONTENT - 70., 23.), account);
        self.small(rect(x + 54., y + 167., CONTENT - 70., 22.), address);
        c.stacked(rect(x, y + 204., CONTENT, 68.), 6., 20., p.warm);
        c.label(
            rect(x + 16., y + 213., CONTENT - 32., 22.),
            tr!("Отпечаток ключа хоста"),
            Font::Heavy,
            p.fg,
        );
        c.label(
            rect(x + 16., y + 235., CONTENT - 32., 26.),
            fingerprint,
            Font::SmallMono,
            p.ink,
        );
        self.small(
            rect(x, y + 282., CONTENT, 22.),
            tr!("При подтверждении VeyShell запомнит этот ключ."),
        );
    }

    fn login_fields(&self, t: &Tab, l: &Layout) {
        let (c, p, v) = (self.c, &self.p, &t.view);
        let password = if t.managed_key() {
            tr!("Автовход")
        } else if v.key {
            tr!("Пароль ключа (если задан)")
        } else if t.access.stored {
            tr!("Пароль · сохранён")
        } else {
            tr!("Пароль")
        };
        let labels = [
            tr!("Адрес"),
            tr!("Порт"),
            tr!("Пользователь"),
            password,
            tr!("Имя"),
            tr!("Группа"),
        ];
        for (i, (field, label)) in l.fields.iter().zip(labels).enumerate() {
            let focused = v.editing == Some(i);
            c.label(
                rect(
                    field.x + 4.,
                    field.y - 26.,
                    if i == 3 { 200. } else { field.w - 8. },
                    22.,
                ),
                label,
                Font::Heavy,
                if focused { p.fg } else { p.sub },
            );
            if i == 3 && t.managed_key() {
                let b = rect(field.x, field.y, CONTENT, field.h);
                c.fill(b, 14., p.high);
                c.symbol("check", rect(b.x + 12., b.y, 20., b.h), 18., p.fg);
                c.label(
                    rect(b.x + 40., b.y, b.w - 48., b.h),
                    tr!("Парольная фраза хранится в Windows"),
                    Font::Heavy,
                    p.sub,
                );
                continue;
            }
            if focused {
                c.fill(field.inset(-2.), 16., p.fg);
            }
            c.fill(*field, 14., p.high);
        }
        if v.key || t.files_only {
            let b = l.fields[3];
            let (title, detail) = if t.managed_key() {
                (
                    tr!("Ключ VeyShell"),
                    tr!("На сервере нужен соответствующий открытый ключ."),
                )
            } else if v.key {
                (
                    tr!("Закрытый ключ"),
                    tr!("Выберите файл ключа или создайте пару Ed25519."),
                )
            } else {
                (
                    tr!("Доступ к файлам"),
                    tr!("Откроется SFTP без запуска терминала."),
                )
            };
            let info = rect(b.x, b.y + 54., CONTENT, 64.);
            c.fill(info, 18., p.warm);
            self.login_note(
                info,
                if v.key { "key" } else { "folder_open" },
                title,
                detail,
            );
        }
    }

    fn login_note(&self, r: Rect, icon: &'static str, title: &str, detail: &str) {
        let (c, p) = (self.c, &self.p);
        c.symbol(icon, rect(r.x + 14., r.y, 28., r.h), 22., p.fg);
        c.label(
            rect(r.x + 54., r.y + 10., r.w - 94., 22.),
            title,
            Font::Heavy,
            p.ink,
        );
        self.small(rect(r.x + 54., r.y + 32., r.w - 94., 22.), detail);
    }

    fn login_actions(&self, t: &Tab, l: &Layout) {
        use Button::*;
        let (c, p, v) = (self.c, &self.p, &t.view);
        let protocol = self.choice(Protocol(t.files_only), t.files_only as usize);
        let credentials = self.choice(if v.key { Key } else { Password }, v.key as usize);
        for &(id, b) in &l.buttons {
            let active = v.pressed == Some(id);
            let r = if active { b.inset(1.) } else { b };
            let hover = v.hover == Some(id);
            let focused = v.focus == Some(id);
            let radius = if id == Enroll { 18. } else { r.h / 2. };
            if focused {
                c.fill(r.inset(-3.), radius + 3., p.fg);
                c.fill(r.inset(-1.), radius + 1., p.card);
            }
            if id == CancelForm {
                if hover || active {
                    c.fill(r, if active { 11. } else { radius }, p.hover);
                }
                c.symbol("close", r, 20., p.sub);
                continue;
            }
            if id == Password {
                c.label(
                    rect(b.x + 4., b.y - 26., 200., 22.),
                    tr!("Авторизация"),
                    Font::Heavy,
                    p.sub,
                );
            }
            let label = match id {
                X11 => "X11",
                Protocol(false) => "SSH",
                Protocol(true) => "SFTP",
                Password => tr!("Пароль"),
                Key => tr!("SSH-ключ"),
                Browse => v.filename.as_deref().unwrap_or(tr!("Выбрать файл…")),
                Generate if t.access.generating() => tr!("Создаём ключ…"),
                Generate => tr!("Создать Ed25519"),
                PublicKey => tr!("Копия .pub"),
                Remember => tr!("Запомнить в Windows"),
                Enroll => tr!("Установить ключ и войти"),
                ForgetPassword if v.key => tr!("Отвязать"),
                ForgetPassword => tr!("Забыть"),
                Save => tr!("Сохранить"),
                Submit if v.interruption.is_some() => tr!("Переподключиться"),
                Submit if t.files_only => tr!("Открыть SFTP"),
                Submit => tr!("Подключиться"),
                Trust => tr!("Подтвердить"),
                _ => tr!("Отмена"),
            };
            let high = if hover || active { p.hover } else { p.high };
            let amount = if active {
                0.13
            } else if hover {
                0.07
            } else {
                0.
            };
            let tonal = mix(p.sel, p.fg, amount);
            let bg = match id {
                Key | Password | Protocol(_) => {
                    let (choice, index, selected) = match id {
                        Protocol(files) => (&protocol, files as usize, files == t.files_only),
                        _ => (&credentials, (id == Key) as usize, (id == Key) == v.key),
                    };
                    let bg = choice.tint(index, high, tonal);
                    let fg = choice.tint(index, p.ink, p.fg);
                    let curve = if active { 10. } else { radius };
                    let inner = 5. + (curve - 5.) * choice.shape(index).clamp(0., 1.);
                    c.fill(r, curve, bg);
                    if !focused && inner < curve {
                        let offset = if index == 0 { curve } else { 0. };
                        c.fill(rect(r.x + offset, r.y, r.w - curve, r.h), inner, bg);
                    }
                    if selected && !matches!(id, Protocol(_)) {
                        c.icon_label(r, "check", label, 16., fg);
                    } else {
                        c.center(r, label, Font::Heavy, fg);
                    }
                    continue;
                }
                X11 if t.x11 => tonal,
                Enroll | Save => tonal,
                Remember if t.access.remember => tonal,
                Reject | Directory if !hover && !active => p.card,
                Submit | Trust => mix(p.fg, p.on, amount),
                _ => high,
            };
            c.fill(r, if active { 11. } else { radius }, bg);
            match id {
                X11 if t.x11 => c.icon_label(r, "check", "X11", 14., p.fg),
                Submit | Trust | Browse => {
                    let (icon, fg) = match id {
                        Browse => ("folder_open", p.ink),
                        Trust => ("check", p.on),
                        Submit if t.files_only => ("folder_open", p.on),
                        _ => ("terminal", p.on),
                    };
                    c.icon_label(r, icon, label, 19., fg);
                }
                Enroll => {
                    self.login_note(
                        r,
                        "key",
                        label,
                        tr!("После проверки ключа можно будет входить без пароля."),
                    );
                    c.symbol(
                        "chevron_right",
                        rect(r.x + r.w - 36., r.y, 24., r.h),
                        20.,
                        p.fg,
                    );
                }
                Remember => {
                    let mark = rect(r.x + 10., r.y + (r.h - 14.) / 2., 14., 14.);
                    c.fill(mark, 4., p.fg);
                    if t.access.remember {
                        c.symbol("check", mark, 13., p.on);
                    } else {
                        c.fill(mark.inset(1.5), 3., bg);
                    }
                    c.center(
                        rect(r.x + 23., r.y, r.w - 28., r.h),
                        label,
                        Font::Caption,
                        p.fg,
                    );
                }
                Generate | PublicKey | ForgetPassword => c.center(r, label, Font::Caption, p.fg),
                _ => c.center(r, label, Font::Heavy, p.fg),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_fields_and_form_actions_fit_without_overlap() {
        for (width, height) in [(864., 616.), (864.8, 620.8), (1280., 800.)] {
            let mut l = Layout::new(width, height, false);
            let mut t = Tab::new(&l);
            for (key, generated, external) in [
                (false, false, false),
                (true, false, false),
                (true, true, false),
                (true, false, true),
            ] {
                t.view.key = key;
                t.access.generated = generated;
                t.access.external = external;
                t.access.stored = !key;
                for (files, interrupted) in
                    [(false, false), (true, false), (false, true), (true, true)]
                {
                    t.view.interruption = interrupted.then(|| "Disconnected".to_owned());
                    t.files_only = files;
                    place_form(&mut l, &t, width, height);
                    let has = |id| l.buttons.iter().any(|(b, _)| *b == id);
                    assert_eq!(has(Button::X11), !files);
                    assert_eq!(has(Button::Enroll), !key && !files);
                    assert_eq!(has(Button::PublicKey), generated);
                    assert_eq!(has(Button::ForgetPassword), external || !key);
                    assert_eq!(l.fields[3].w == 0., generated);
                    let controls: Vec<_> = l
                        .fields
                        .iter()
                        .filter(|r| r.w > 0.)
                        .chain(l.buttons.iter().map(|(_, r)| r))
                        .collect();
                    for (i, a) in controls.iter().enumerate() {
                        assert!(l.panel.contains(a.x, a.y));
                        assert!(l.panel.contains(a.x + a.w, a.y + a.h));
                        for b in &controls[..i] {
                            assert!(
                                a.x + a.w <= b.x
                                    || b.x + b.w <= a.x
                                    || a.y + a.h <= b.y
                                    || b.y + b.h <= a.y,
                                "{a:?} overlaps {b:?}"
                            );
                        }
                    }
                }
            }
        }
    }
}
