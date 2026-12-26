use super::*;
use crate::{auth, native::dialog, profiles::Profile};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};
use veyra_i18n::tr;
use veyra_ssh::{Jump, Login, Method};
use windows::Win32::UI::WindowsAndMessaging::MB_ICONWARNING;
use zeroize::Zeroizing;

const METHODS: [Method; 3] = [Method::Form, Method::Agent, Method::Interactive];
const PAGE: usize = 4;
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Open(usize),
    Choose(usize),
    Find,
    Page(isize),
    Use(usize),
    Direct,
    Save,
}
use Action as A;

#[derive(Default, Serialize, Deserialize, PartialEq, Eq, Clone)]
#[serde(deny_unknown_fields)]
pub(crate) struct Options {
    pub method: Method,
    gateway: Option<String>,
}

fn id(p: &Profile) -> String {
    auth::endpoint(&p.user, &p.host, p.port)
}
fn path(p: &Profile) -> Result<PathBuf, String> {
    Ok(
        PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or(tr!("Нет папки настроек"))?)
            .join("Veyra/ssh")
            .join(format!("{}.json", id(p))),
    )
}

impl Options {
    pub fn via(&self, p: &Profile) -> bool {
        self.gateway.as_ref() == Some(&id(p))
    }
    pub fn read(p: &Profile) -> Result<Self, String> {
        Self::from_path(&path(p)?)
    }
    fn from_path(path: &Path) -> Result<Self, String> {
        match fs::File::open(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Ok(f) if f.metadata().is_ok_and(|m| m.len() <= 1024) => serde_json::from_reader(f)
                .map_err(|_| tr!("Повреждены параметры SSH. Подключение остановлено.").into()),
            _ => Err(tr!("Не удалось прочитать параметры SSH").into()),
        }
    }
    fn write(&self, file: &Path) -> std::io::Result<()> {
        if self == &Self::default() {
            match fs::remove_file(file) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                other => other,
            }
        } else {
            let parent = file
                .parent()
                .ok_or_else(|| std::io::Error::other(tr!("Нет пути")))?;
            fs::create_dir_all(parent)?;
            let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
            tmp.write_all(&serde_json::to_vec(self)?)?;
            tmp.persist(file)?;
            Ok(())
        }
    }
    pub fn jump(&self, profiles: &[Profile], pins: &Path) -> Result<Option<Jump>, String> {
        let Some(gate) = &self.gateway else {
            return Ok(None);
        };
        let p = profiles
            .iter()
            .find(|p| &id(p) == gate)
            .ok_or(tr!("Шлюз не найден. Проверьте параметры SSH по F8."))?;
        let options = Self::read(p)?;
        if options.gateway.is_some() {
            return Err(tr!("У шлюза уже есть свой шлюз. Поддерживается один переход.").into());
        }
        Ok(Some(saved_gateway(
            p,
            options.method,
            pins.to_owned(),
            None,
        )?))
    }
}

pub(crate) fn saved_gateway(
    p: &Profile,
    method: Method,
    pins: PathBuf,
    fingerprint: Option<String>,
) -> Result<Jump, String> {
    Ok(Jump {
        login: Box::new(saved_login(p, method, pins)?),
        fingerprint,
    })
}

pub(crate) fn saved_login(p: &Profile, method: Method, pins: PathBuf) -> Result<Login, String> {
    let (u, h, n) = (&p.user, &p.host, p.port);
    let mut secret = Zeroizing::default();
    let mut key = None;
    if method == Method::Form {
        if let Some(path) = auth::external(u, h, n)? {
            auth::check_external(u, h, n, &path)?;
            key = Some(path);
        } else if let Some(path) = auth::bound(u, h, n)? {
            secret = auth::unlock(&path)?.ok_or(tr!("Сохранённый ключ недоступен"))?;
            key = Some(path);
        } else {
            secret = auth::load(u, h, n)?.ok_or(tr!(
                "Сохраните пароль, привяжите ключ или выберите SSH Agent для входа."
            ))?;
        }
    }
    Ok(Login {
        host: h.clone(),
        user: u.clone(),
        port: n,
        secret,
        key,
        pins,
        files_only: false,
        method,
        jump: None,
    })
}

pub(super) struct Editor {
    target: Profile,
    initial: Options,
    options: Options,
    search: String,
    matches: Vec<usize>,
    page: usize,
    gateway: Option<Profile>,
}
impl Editor {
    fn filter(&mut self, profiles: &[Profile]) {
        self.page = 0;
        let query = self.search.to_lowercase();
        self.matches = profiles
            .iter()
            .enumerate()
            .filter(|(_, p)| {
                !p.user.is_empty()
                    && (p.port != self.target.port
                        || !p.host.eq_ignore_ascii_case(&self.target.host))
                    && (query.is_empty()
                        || [&p.name, &p.group, &p.user, &p.host]
                            .iter()
                            .any(|s| s.to_lowercase().contains(&query)))
            })
            .map(|(i, _)| i)
            .collect();
    }
}

impl Workspace {
    pub(super) fn ssh_route(&mut self, a: A) {
        if let Err(e) = self.do_ssh_route(a) {
            dialog(self.hwnd, &e, MB_ICONWARNING);
        }
    }
    fn do_ssh_route(&mut self, a: A) -> Result<(), String> {
        let d = &mut self.desk;
        if d.page != Servers {
            return Ok(());
        }
        let profiles = &self.book.entries;
        if let A::Open(i) = a {
            let Some(p) = profiles.get(i) else {
                return Ok(());
            };
            if p.user.is_empty() {
                return Err(tr!("Сначала укажите логин профиля.").into());
            }
            let options = Options::read(p)?;
            let gateway = options
                .gateway
                .as_ref()
                .and_then(|g| profiles.iter().find(|p| &id(p) == g))
                .cloned();
            let mut editor = Editor {
                target: p.clone(),
                initial: options.clone(),
                options,
                search: String::new(),
                matches: vec![],
                page: 0,
                gateway,
            };
            editor.filter(profiles);
            d.ssh_route = Some(Box::new(editor));
        }
        let Some(e) = &mut d.ssh_route else {
            return Ok(());
        };
        d.panel = Some(Panel::SshRoute);
        match a {
            A::Open(_) => {}
            A::Choose(i) => {
                if let Some(mode) = METHODS.get(i) {
                    e.options.method = *mode
                }
            }
            A::Page(delta) => {
                e.page = e
                    .page
                    .saturating_add_signed(delta)
                    .min(e.matches.len().saturating_sub(1) / PAGE)
            }
            A::Use(row) => {
                if let Some(p) = e
                    .matches
                    .get(row + e.page * PAGE)
                    .and_then(|&i| profiles.get(i))
                {
                    e.gateway = Some(p.clone());
                    e.options.gateway = Some(id(p));
                }
            }
            A::Direct => {
                e.gateway = None;
                e.options.gateway = None;
            }
            A::Find => {
                let search = e.search.clone();
                d.edit(SshRoute(A::Find), vec![search]);
            }
            A::Save => {
                if !profiles.iter().any(|p| p.same_endpoint(&e.target))
                    || Options::read(&e.target)? != e.initial
                {
                    return Err(tr!("Профиль изменился. Откройте настройки заново.").into());
                }
                let via = if e.options.gateway.is_some() {
                    let p = e
                        .gateway
                        .as_ref()
                        .ok_or(tr!("Выберите доступный шлюз или прямое соединение."))?;
                    if !profiles.iter().any(|v| v.same_endpoint(p))
                        || Options::read(p)?.gateway.is_some()
                    {
                        return Err(tr!("Шлюз недоступен или использует другой шлюз.").into());
                    }
                    tr!(format!("через {}", p.endpoint()))
                } else {
                    tr!("напрямую").into()
                };
                let label = match e.options.method {
                    Method::Form => tr!("Пароль или ключ"),
                    Method::Agent => "SSH Agent",
                    Method::Interactive => "Keyboard-interactive",
                };
                if crate::toolbox::approve(
                    self.hwnd,
                    &tr!(format!(
                        "Изменить подключение к {}?\n{label} · {via}\n\nВсе профили с этим логином, адресом и портом будут использовать эти параметры при следующем входе.",
                        e.target.endpoint()
                    )),
                ) {
                    e.options
                        .write(&path(&e.target)?)
                        .map_err(|e| e.to_string())?;
                    d.ssh_route = None;
                    d.panel = None;
                }
            }
        }
        Ok(())
    }
    pub(super) fn ssh_filter(&mut self) {
        if let Some(e) = &mut self.desk.ssh_route {
            e.search = self.desk.edit[0].trim().to_owned();
            e.filter(&self.book.entries);
            self.desk.panel = Some(Panel::SshRoute);
        }
    }
}

impl Frame<'_> {
    pub(super) fn ssh_panel(&self) {
        let Some(e) = &self.d.ssh_route else { return };
        let (c, p) = (self.c, &self.p);
        let x = (self.d.width - 552.) / 2.;
        let y = (self.d.height - 562.) / 2.;
        let b = rect(x, y, 552., 562.);
        self.dialog_surface(b);
        self.bind(b, Surface);
        self.dialog_heading(
            rect(x + 24., y + 6., 470., 46.),
            tr!("Вход по SSH и шлюз"),
            "key",
        );
        self.small(rect(x + 79., y + 46., 440., 25.), &e.target.endpoint());
        self.ib(x + 495., y + 16., Dismiss, "close");
        self.segments(
            rect(x + 20., y + 81., 512., 43.),
            &[tr!("Пароль / ключ"), "SSH Agent", tr!("Интерактивный")],
            METHODS
                .iter()
                .position(|m| *m == e.options.method)
                .unwrap_or_default(),
            |n| SshRoute(A::Choose(n)),
        );
        let note = match e.options.method {
            Method::Form => tr!("Пароль или файл ключа. Второй фактор запрашивается отдельно."),
            Method::Agent => {
                tr!("Служба OpenSSH в Windows · до пяти ключей · без пересылки агента.")
            }
            Method::Interactive => {
                tr!("Вопросы и коды MFA запрашивает сервер. Ответы не сохраняются.")
            }
        };
        self.small(rect(x + 23., y + 130., 506., 25.), note);
        self.text(
            rect(x + 24., y + 169., 320., 30.),
            tr!("Промежуточный сервер · ProxyJump"),
        );
        self.text_button(
            rect(x + 385., y + 165., 145., 38.),
            SshRoute(A::Direct),
            tr!("Напрямую"),
            "sync",
        );
        let via = match &e.gateway {
            Some(p) => p.endpoint(),
            None if e.options.gateway.is_some() => tr!("Шлюз не найден").into(),
            None => tr!("Прямое соединение").into(),
        };
        c.label(rect(x + 24., y + 202., 504., 25.), &via, Font::Heavy, p.fg);
        self.button(
            rect(x + 20., y + 239., 512., 40.),
            SshRoute(A::Find),
            if e.search.is_empty() {
                tr!("Найти шлюз в списке серверов")
            } else {
                &e.search
            },
            "search",
            false,
        );
        for (row, &i) in e.matches.iter().skip(e.page * PAGE).take(PAGE).enumerate() {
            let Some(profile) = self.app.book.entries.get(i) else {
                continue;
            };
            let on = e.gateway.as_ref().is_some_and(|p| p.same_endpoint(profile));
            let hit = SshRoute(A::Use(row));
            let r = rect(x + 20., y + 289. + 39. * row as f32, 512., 36.);
            c.fill(
                r,
                12.,
                if on {
                    p.sel
                } else if self.d.hover == Some(hit) {
                    p.hover
                } else {
                    p.high
                },
            );
            c.symbol(
                if on { "check" } else { "dns" },
                rect(r.x + 5., r.y, 32., 36.),
                18.,
                p.fg,
            );
            self.text(rect(r.x + 41., r.y, 146., 36.), &profile.name);
            self.small(rect(r.x + 194., r.y, 307., 36.), &profile.endpoint());
            self.bind(r, hit);
        }
        if e.matches.is_empty() {
            self.small(
                rect(x + 26., y + 307., 495., 36.),
                tr!("Нет подходящих профилей с логином."),
            );
        }
        let pages = e.matches.len().div_ceil(PAGE).max(1);
        self.small(
            rect(x + 25., y + 449., 295., 31.),
            &tr!(format!("Страница {} из {pages}", e.page + 1)),
        );
        if e.page > 0 {
            self.ib(x + 447., y + 446., SshRoute(A::Page(-1)), "chevron_left");
        }
        if e.page + 1 < pages {
            self.ib(x + 494., y + 446., SshRoute(A::Page(1)), "chevron_right");
        }
        self.text_button(
            rect(x + 18., y + 497., 126., 43.),
            Dismiss,
            tr!("Отмена"),
            "",
        );
        self.button(
            rect(x + 361., y + 497., 171., 43.),
            SshRoute(A::Save),
            tr!("Сохранить"),
            "check",
            true,
        );
    }
}
