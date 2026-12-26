use super::*;
use crate::{browser, native};
use veyra_i18n::tr;
use veyra_ssh::routes::{MAX_ROUTES, Request, Target, Update};
use windows::Win32::UI::WindowsAndMessaging::{IDYES, MB_DEFBUTTON2, MB_ICONWARNING, MB_YESNO};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum RouteAction {
    Forward,
    Proxy,
    Browse,
    Linux,
    Stop(u64),
    Open(u64),
    CopyAddr(u64),
    Notice,
}
use RouteAction::*;

impl RouteAction {
    pub(super) fn title(self) -> &'static str {
        match self {
            Forward => tr!("Проброс порта"),
            Proxy => tr!("Прокси SOCKS5"),
            Browse => tr!("Браузер через SSH"),
            Linux => tr!("Firefox на Linux"),
            _ => tr!("Туннель"),
        }
    }
    pub(super) fn fields(self) -> Vec<&'static str> {
        let local = tr!("Локальный порт · 0 для автовыбора");
        match self {
            Forward => vec![
                tr!("Адрес назначения со стороны сервера"),
                tr!("Порт назначения"),
                local,
            ],
            Browse => vec![
                tr!("Стартовая страница · HTTP или HTTPS, необязательно"),
                local,
            ],
            _ => vec![local],
        }
    }
}

struct Tunnel {
    id: u64,
    local: u16,
    target: Target,
    opening_url: Option<String>,
    window: Option<browser::Window>,
    closing: bool,
}
impl Tunnel {
    fn close(&mut self, send: impl FnOnce(Request) -> bool) -> bool {
        if !self.closing && send(Request::Close(self.id)) {
            self.closing = true;
            self.opening_url = None;
            self.window = None;
        }
        self.closing
    }

    fn open(&mut self) -> Result<(), String> {
        if self.local == 0 || self.closing {
            return Ok(());
        }
        if self.target == Target::Socks {
            if self.window.as_ref().is_some_and(browser::Window::running) {
                return Err(tr!(
                    "Отдельное окно уже открыто. Переключитесь на него через Alt+Tab."
                )
                .into());
            }
            self.window = Some(browser::Window::start(
                self.local,
                self.opening_url.take().as_deref().unwrap_or_default(),
            )?);
            Ok(())
        } else {
            browser::open_local(self.local)
        }
    }
}
#[derive(Default)]
pub struct Routes {
    next: u64,
    entries: Vec<Tunnel>,
    error: String,
}
fn parse_route(action: RouteAction, fields: &[String]) -> Option<(Target, u16, Option<String>)> {
    let local = fields.last()?.trim().parse().ok()?;
    match action {
        Forward => {
            let host = fields.first()?.trim();
            let port = fields.get(1)?.trim().parse().ok()?;
            if host.is_empty() || port == 0 {
                return None;
            }
            Some((
                Target::Direct {
                    host: host.into(),
                    port,
                },
                local,
                None,
            ))
        }
        Browse => {
            let url = fields.first()?.trim();
            browser::valid_url(url).then(|| (Target::Socks, local, Some(url.into())))
        }
        Proxy => Some((Target::Socks, local, None)),
        _ => None,
    }
}
impl Workspace {
    pub(super) fn route_action(&mut self, action: RouteAction) {
        let t = &mut self.tabs[self.current];
        if self.desk.page != Tunnels || !t.is_online() {
            return;
        }
        let routes = &mut t.routes;
        match action {
            Forward => self.desk.edit(
                Route(action),
                vec!["127.0.0.1".into(), "8080".into(), "0".into()],
            ),
            Browse => self
                .desk
                .edit(Route(action), vec![String::new(), "0".into()]),
            Proxy => self.desk.edit(Route(action), vec!["0".into()]),
            Linux => {
                if native::dialog(
                    self.hwnd,
                    &tr!(format!(
                        "Запустить Firefox на {} через Xpra?\n\nНа Linux нужны Python 3, Firefox и Xpra с HTML5. Будет создан временный профиль. При закрытии туннеля сеанс Firefox завершится.",
                        t.title()
                    )),
                    MB_YESNO | MB_DEFBUTTON2 | MB_ICONWARNING,
                ) == IDYES
                {
                    self.start_route(Target::Firefox, 0, None)
                }
            }
            Stop(id) | Open(id) | CopyAddr(id) => {
                let Some(item) = routes.entries.iter_mut().find(|r| r.id == id) else {
                    return;
                };
                match action {
                    Stop(_) => {
                        let closed =
                            item.close(|req| t.session.as_ref().is_some_and(|s| s.route(req)));
                        if !closed {
                            self.desk
                                .info(tr!("Канал управления занят. Повторите закрытие."));
                        }
                    }
                    Open(_) => {
                        if let Err(e) = item.open() {
                            self.desk.info(&e)
                        }
                    }
                    CopyAddr(_) if item.local != 0 && !item.closing => {
                        let address = format!("127.0.0.1:{}", item.local);
                        if native::copy(self.hwnd, &address).is_err() {
                            self.desk.info(tr!("Не удалось открыть буфер обмена."));
                        }
                    }
                    _ => {}
                }
            }
            Notice => self.desk.info(&std::mem::take(&mut routes.error)),
        }
    }
    pub(super) fn save_route(&mut self) {
        let d = &mut self.desk;
        let Route(action) = d.kind else {
            return;
        };
        let Some((target, local, url)) = parse_route(action, &d.edit) else {
            d.info(tr!("Проверьте адрес и порты. Для браузера укажите полный адрес http:// или https:// либо оставьте поле пустым."));
            return;
        };
        d.edit.clear();
        self.start_route(target, local, url)
    }
    fn start_route(&mut self, target: Target, local: u16, url: Option<String>) {
        let t = &mut self.tabs[self.current];
        if self.desk.page != Tunnels || !t.is_online() {
            return;
        }
        let routes = &mut t.routes;
        if routes.entries.len() >= MAX_ROUTES {
            self.desk.info(tr!(
                "Открыто восемь туннелей. Сначала закройте один из них."
            ));
            return;
        }
        routes.next += 1;
        let id = routes.next;
        if !t.session.as_ref().is_some_and(|s| {
            s.route(Request::Open {
                id,
                local,
                target: target.clone(),
            })
        }) {
            self.desk.info(tr!("Не удалось отправить запрос SSH."));
            return;
        }
        routes.error.clear();
        routes.entries.push(Tunnel {
            id,
            local: 0,
            target,
            opening_url: url,
            window: None,
            closing: false,
        });
    }
    pub fn route_update(&mut self, i: usize, event: Update) {
        let tab = &mut self.tabs[i];
        let routes = &mut tab.routes;
        match event {
            Update::Opened { id, local } => {
                let Some(item) = routes.entries.iter_mut().find(|r| r.id == id) else {
                    return;
                };
                if item.closing || item.local != 0 {
                    return;
                }
                item.local = local;
                if (item.opening_url.is_some() || item.target == Target::Firefox)
                    && let Err(e) = item.open()
                {
                    routes.error =
                        if item.close(|req| tab.session.as_ref().is_some_and(|s| s.route(req))) {
                            tr!(format!("{e} · Закрываю туннель."))
                        } else {
                            tr!(format!("{e} · Закройте туннель вручную."))
                        };
                }
            }
            Update::Closed { id, error } => {
                routes.entries.retain(|r| r.id != id);
                if let Some(e) = error {
                    routes.error = e;
                }
            }
        }
    }
}
impl Frame<'_> {
    pub(super) fn routes(&self, b: Rect) {
        let (p, c) = (&self.p, self.c);
        let t = &self.app.tabs[self.app.current];
        let r = b.inset(if b.h > 700. { 22. } else { 12. });
        let (x, y, w) = (r.x, r.y, r.w);
        c.shape(rect(x, y, 56., 56.), 3, 3, 1., p.fg);
        c.symbol("conversion_path", rect(x, y, 56., 56.), 28., p.on);
        c.label(
            rect(x + 70., y, w - 220., 33.),
            tr!("Туннели"),
            Font::Heading,
            p.ink,
        );
        if !t.is_online() {
            self.small(
                rect(x + 70., y + 33., w - 96., 24.),
                tr!("Для маршрутизации откройте сеанс SSH или SFTP."),
            );
            self.button(
                rect(x, y + 88., 181., 45.),
                Go(Servers),
                tr!("Мои серверы"),
                "dns",
                true,
            );
            self.button(
                rect(x + 188., y + 88., 169., 45.),
                Login,
                tr!("Подключиться"),
                "add",
                false,
            );
            return;
        }
        self.small(
            rect(x + 70., y + 33., w - 220., 24.),
            &tr!(format!(
                "{}   ·   порт {}",
                t.title(),
                t.view
                    .endpoint
                    .rsplit_once(" · ")
                    .map_or("—", |(_, port)| port)
            )),
        );
        self.button(
            rect(x + w - 146., y + 7., 146., 42.),
            Go(t.home()),
            if t.files_only {
                tr!("Файлы")
            } else {
                tr!("Терминал")
            },
            if t.files_only {
                "folder_open"
            } else {
                "terminal"
            },
            false,
        );
        let routes = &t.routes;
        let compact = r.h < 650.;
        let height = if compact { 88. } else { 113. };
        let width = (w - 10.) / 3.;
        for (i, (a, icon, copy, bg, color)) in [
            (
                Forward,
                "conversion_path",
                tr!("Внутренняя панель или TCP"),
                p.sel,
                p.fg,
            ),
            (
                Browse,
                "language",
                tr!("Временный профиль · SOCKS5"),
                p.sage,
                p.green,
            ),
            (
                Linux,
                "desktop_windows",
                tr!("Окно сервера через Xpra"),
                p.warm,
                p.ink,
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let action = Route(a);
            let block = rect(x + (width + 5.) * i as f32, y + 77., width, height);
            let down = self.d.down == Some(action);
            let dx = if down { 2. } else { 1. - self.fade(action) };
            let radius = if down { 14. } else { 24. };
            c.fill(
                block.inset(dx),
                radius,
                if self.d.hover == Some(action) {
                    mix(bg, p.ink, 0.065)
                } else {
                    bg
                },
            );
            c.symbol(
                icon,
                rect(block.x + 14., block.y + 10., 32., 32.),
                24.,
                color,
            );
            c.symbol(
                "arrow_outward",
                rect(block.x + width - 44., block.y + 10., 32., 32.),
                19.,
                color,
            );
            let top = block.y + if compact { 42. } else { 48. };
            c.label(
                rect(block.x + 18., top, width - 28., 27.),
                a.title(),
                if width < 240. {
                    Font::Heavy
                } else {
                    Font::Title
                },
                color,
            );
            if !compact {
                self.small(rect(block.x + 18., top + 28., width - 25., 24.), copy);
            }
            self.bind(block, action);
        }
        let top = y + 77. + height + 13.;
        self.title(
            rect(x, top, w - 210., 40.),
            &tr!(format!("Открытые порты   ·   {}", routes.entries.len())),
        );
        self.button(
            rect(x + w - 173., top, 173., 39.),
            Route(Proxy),
            tr!("Только SOCKS5"),
            "add",
            false,
        );
        let top = top + 50.;
        let bottom = y + r.h - 40.;
        if routes.entries.is_empty() {
            let empty = rect(x, top, w, bottom - top);
            c.fill(empty, 26., p.card);
            let mid = top + empty.h * 0.48;
            c.symbol("conversion_path", rect(x, mid - 62., w, 44.), 36., p.fg);
            c.center(
                rect(x, mid - 8., w, 33.),
                tr!("Нет открытых портов"),
                Font::Title,
                p.ink,
            );
            c.center(
                rect(x, mid + 28., w, 26.),
                tr!("Выберите способ подключения для этой вкладки"),
                Font::Body,
                p.sub,
            );
        }
        let row_h = ((bottom - top) / routes.entries.len().max(1) as f32).min(76.);
        for (i, item) in routes.entries.iter().enumerate() {
            let id = item.id;
            let y = top + row_h * i as f32;
            let h = row_h - 3.;
            let cy = y + h / 2.;
            c.fill(rect(x, y, w, h), 14., p.card);
            let (icon, label) = match &item.target {
                Target::Socks if item.window.as_ref().is_some_and(browser::Window::running) => {
                    ("language", tr!("SOCKS5 · Браузер открыт").to_string())
                }
                Target::Socks => ("language", "SOCKS5".to_string()),
                Target::Firefox => ("desktop_windows", "Firefox · Xpra".to_string()),
                Target::Direct { host, port } => (
                    "conversion_path",
                    if host.contains(':') {
                        format!("[{host}]:{port}")
                    } else {
                        format!("{host}:{port}")
                    },
                ),
            };
            let ready = item.local != 0 && !item.closing;
            c.symbol(
                icon,
                rect(x + 12., y, 34., h),
                22.,
                if ready { p.green } else { p.sub },
            );
            let addr = if item.closing {
                tr!("Закрытие…").into()
            } else if ready {
                format!("127.0.0.1:{}", item.local)
            } else {
                tr!("Запуск…").into()
            };
            c.label(rect(x + 55., y, 157., h), &addr, Font::Mono, p.ink);
            c.symbol("arrow_forward", rect(x + 216., y, 26., h), 17., p.sub);
            self.text(rect(x + 252., y, w - 467., h), &label);
            let icon_button = |left, action, icon| {
                if h >= 36. {
                    self.ib(left, cy - 18., action, icon);
                } else {
                    self.button(rect(left, y, 36., h), action, "", icon, false);
                }
            };
            if ready {
                icon_button(x + w - 210., Route(CopyAddr(id)), "content_copy");
                let open_h = h.min(34.);
                self.button(
                    rect(x + w - 168., cy - open_h * 0.5, 115., open_h),
                    Route(Open(id)),
                    if item.target == Target::Socks {
                        tr!("Браузер")
                    } else {
                        "HTTP"
                    },
                    "arrow_outward",
                    false,
                );
            }
            if !item.closing {
                icon_button(x + w - 44., Route(Stop(id)), "close");
            }
        }
        if !routes.error.is_empty() {
            c.label(
                rect(x + 7., bottom + 4., w - 52., 35.),
                &routes.error,
                Font::Heavy,
                p.fg,
            );
            self.ib(x + w - 40., bottom + 3., Route(Notice), "arrow_outward");
            self.bind(rect(x, bottom, w, 40.), Route(Notice));
        } else {
            self.small(
                rect(x + 4., bottom + 4., w - 4., 35.),
                tr!("Только 127.0.0.1   ·   При отключении SSH закроются туннели и временный браузер"),
            );
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn closing_pending_browser_is_retryable_and_suppresses_late_launch() {
        let mut tunnel = Tunnel {
            id: 17,
            local: 0,
            target: Target::Socks,
            opening_url: Some("https://example.test/".into()),
            window: None,
            closing: false,
        };
        assert!(!tunnel.close(|_| false));
        assert!(tunnel.opening_url.is_some());
        assert!(tunnel.close(|req| matches!(req, Request::Close(17))));
        assert!(tunnel.opening_url.is_none());
        assert!(tunnel.close(|_| panic!("duplicate close")));
    }
    #[test]
    fn forward_and_proxy_are_separate_from_browser_launch() {
        let fields = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let (to, port, url) = parse_route(Forward, &fields(&["localhost", "3000", "0"])).unwrap();
        assert_eq!(
            to,
            Target::Direct {
                host: "localhost".into(),
                port: 3000
            }
        );
        assert_eq!((port, url), (0, None));
        assert!(parse_route(Forward, &fields(&["localhost", "0", "3000"])).is_none());
        assert_eq!(
            parse_route(Proxy, &fields(&["1080"])),
            Some((Target::Socks, 1080, None))
        );
        assert_eq!(
            parse_route(Browse, &fields(&["", "0"])),
            Some((Target::Socks, 0, Some(String::new())))
        );
    }
}
