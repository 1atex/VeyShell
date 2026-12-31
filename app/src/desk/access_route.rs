use super::*;
use crate::{auth, native::dialog, profiles::Profile};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};
use veyra_i18n::tr;
use veyra_ssh::{Jump, Login, Method, Proxy, ProxyKind};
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
    Proxy(ProxyKind),
    Direct,
    Save,
}
use Action as A;

#[derive(Default, Serialize, Deserialize, PartialEq, Eq, Clone)]
#[serde(deny_unknown_fields)]
pub(crate) struct Options {
    pub method: Method,
    gateway: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy: Option<Proxy>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) proxy_credential: Option<String>,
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
    fn credential_key(&self, p: &Profile) -> Option<String> {
        Some(auth::proxy::name(
            &id(p),
            self.proxy.as_ref()?,
            self.proxy_credential.as_deref()?,
        ))
    }

    pub fn connection_proxy(&self, p: &Profile) -> Result<Option<Proxy>, String> {
        let mut proxy = self.proxy.clone();
        if let Some(key) = self.credential_key(p) {
            let pair = auth::proxy::load(&key)?;
            let (user, password) = pair
                .split_once('\n')
                .filter(|(u, s)| !u.is_empty() && !s.is_empty())
                .ok_or(tr!("Проверьте параметры SSH"))?;
            proxy
                .as_mut()
                .ok_or(tr!("Проверьте параметры SSH"))?
                .set_credentials(user, password)
                .map_err(|e| e.to_string())?;
        }
        Ok(proxy)
    }
    pub fn direct(&self) -> bool {
        self.gateway.is_none() && self.proxy.is_none()
    }
    pub fn has_gateway(&self) -> bool {
        self.gateway.is_some()
    }
    pub fn via(&self, p: &Profile) -> bool {
        self.gateway.as_ref() == Some(&id(p))
    }
    pub fn read(p: &Profile) -> Result<Self, String> {
        Self::from_path(&path(p)?)
    }
    fn from_path(path: &Path) -> Result<Self, String> {
        match fs::File::open(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Ok(f) if f.metadata().is_ok_and(|m| m.len() <= 1024) => {
                let err = tr!("Повреждены параметры SSH. Подключение остановлено.");
                let options: Self = serde_json::from_reader(f).map_err(|_| err)?;
                if options.proxy_credential.as_ref().is_some_and(|id| {
                    options.proxy.is_none()
                        || id.len() != 32
                        || !id.bytes().all(|b| b.is_ascii_hexdigit())
                }) || options
                    .proxy
                    .as_ref()
                    .is_some_and(|p| !p.valid() || options.gateway.is_some())
                {
                    return Err(err.into());
                }
                Ok(options)
            }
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
        if !options.direct() {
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
        proxy: None,
        jump: None,
    })
}

pub(super) struct Editor {
    target: Profile,
    initial: Options,
    pending: Option<Zeroizing<String>>,
    options: Options,
    search: String,
    matches: Vec<usize>,
    page: usize,
    gateway: Option<Profile>,
}
impl Editor {
    pub(super) fn has_password(&self, act: Act) -> bool {
        self.options.proxy_credential.is_some()
            && self
                .options
                .proxy
                .as_ref()
                .is_some_and(|p| act == SshRoute(A::Proxy(p.kind)))
    }
    fn pair(&self) -> Result<Option<Zeroizing<String>>, String> {
        if let Some(pair) = &self.pending {
            return Ok(Some(pair.clone()));
        }
        self.options
            .credential_key(&self.target)
            .map(|key| auth::proxy::load(&key))
            .transpose()
    }

    fn set_proxy(&mut self, kind: ProxyKind, fields: &[String]) -> Result<(), String> {
        let mut proxy = Proxy::parse(kind, &fields[0]).map_err(|e| e.to_string())?;
        let (user, password) = (fields[1].as_str(), fields[2].as_str());
        if user.is_empty() && password.is_empty() {
            self.pending = None;
            self.options.proxy_credential = None;
        } else if password.is_empty() {
            // Never move a saved password across hosts, protocols or accounts.
            if self.options.proxy.as_ref() != Some(&proxy)
                || self
                    .pair()?
                    .as_ref()
                    .is_none_or(|v| v.split_once('\n').is_none_or(|(u, _)| u != user))
            {
                return Err(tr!("Введите пароль для этого прокси и логина.").into());
            }
        } else {
            proxy
                .set_credentials(user, password)
                .map_err(|e| e.to_string())?;
            proxy.set_credentials("", "").map_err(|e| e.to_string())?;
            self.options.proxy_credential = Some(auth::proxy::new_id()?);
            self.pending = Some(Zeroizing::new(format!("{user}\n{password}")));
        }
        self.gateway = None;
        self.options.gateway = None;
        self.options.proxy = Some(proxy);
        Ok(())
    }

    fn clear_proxy(&mut self) {
        self.options.proxy = None;
        self.options.proxy_credential = None;
        self.pending = None;
    }

    fn persist(&self, file: &Path) -> Result<(), String> {
        if Options::from_path(file)? != self.initial {
            return Err(tr!("Профиль изменился. Откройте настройки заново.").into());
        }
        auth::proxy::commit(
            file,
            self.initial.credential_key(&self.target).as_deref(),
            self.options.credential_key(&self.target).as_deref(),
            self.pending.as_ref().map(|s| s.as_str()),
            |file| self.options.write(file),
        )
    }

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

// Accept the four-field format used by proxy providers without displaying
// the password in the unmasked address field. Bracketed IPv6 is supported.
fn split_paste(value: &str) -> Option<(&str, &str, &str)> {
    let end = if value.starts_with('[') {
        value.find(']')? + 1
    } else {
        value.find(':')?
    };
    let fields = value.get(end..)?.strip_prefix(':')?;
    let (port, auth) = fields.split_once(':')?;
    let (user, password) = auth.split_once(':')?;
    Some((&value[..end + 1 + port.len()], user, password))
}

impl Desk {
    pub(super) fn proxy_paste(&mut self, value: &str) -> Result<bool, String> {
        let SshRoute(A::Proxy(kind)) = self.kind else {
            return Ok(false);
        };
        if value.chars().any(char::is_control) {
            return Err(tr!("Введите значение в одну строку без управляющих знаков.").into());
        }
        if self.edit_idx != 0 {
            return Ok(false);
        }
        let Some((address, user, password)) = split_paste(value) else {
            if value.contains('@') || value.contains("://") {
                return Err(tr!("Вставьте хост:порт или хост:порт:логин:пароль.").into());
            }
            return Ok(false);
        };
        let mut proxy = Proxy::parse(kind, address).map_err(|e| e.to_string())?;
        proxy
            .set_credentials(user, password)
            .map_err(|e| e.to_string())?;
        self.edit(
            SshRoute(A::Proxy(kind)),
            vec![address.to_string(), user.to_string(), password.to_string()],
        );
        Ok(true)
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
                pending: None,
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
                    e.clear_proxy();
                    e.gateway = Some(p.clone());
                    e.options.gateway = Some(id(p));
                }
            }
            A::Proxy(kind) => {
                let addr = e
                    .options
                    .proxy
                    .as_ref()
                    .filter(|p| p.kind == kind)
                    .map(Proxy::address)
                    .unwrap_or_else(|| match kind {
                        ProxyKind::Socks5 => "127.0.0.1:1080".into(),
                        ProxyKind::Http => "127.0.0.1:8080".into(),
                    });
                let login = if e.options.proxy.as_ref().is_some_and(|p| p.kind == kind) {
                    e.pair()?
                        .and_then(|v| v.split_once('\n').map(|(u, _)| u.to_string()))
                        .unwrap_or_default()
                } else {
                    String::new()
                };
                d.edit(SshRoute(a), vec![addr, login, String::new()]);
                d.select_all = true;
            }
            A::Direct => {
                e.clear_proxy();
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
                    if !profiles.iter().any(|v| v.same_endpoint(p)) || !Options::read(p)?.direct() {
                        return Err(tr!("Шлюз недоступен или использует другой шлюз.").into());
                    }
                    tr!(format!("через {}", p.endpoint()))
                } else if let Some(proxy) = &e.options.proxy {
                    format!("{} · {}", proxy.kind.label(), proxy.address())
                } else {
                    tr!("напрямую").into()
                };
                let via = if e.options.proxy_credential.is_some() {
                    format!(
                        "{via}\n{}",
                        tr!(
                            "Логин и пароль прокси сохранятся в диспетчере учётных данных Windows."
                        )
                    )
                } else {
                    via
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
                    e.persist(&path(&e.target)?)?;
                    d.ssh_route = None;
                    d.panel = None;
                }
            }
        }
        Ok(())
    }
    pub(super) fn ssh_filter(&mut self) {
        if let Some(e) = &mut self.desk.ssh_route {
            if let SshRoute(A::Proxy(kind)) = self.desk.kind {
                if let Err(error) = e.set_proxy(kind, &self.desk.edit) {
                    self.desk.panel = Some(Panel::Editor);
                    dialog(self.hwnd, &error, MB_ICONWARNING);
                    return;
                }
                self.desk.clear_api_key();
            } else {
                e.search = self.desk.edit[0].trim().to_owned();
                e.filter(&self.book.entries);
            }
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
            tr!("Прокси и вход SSH"),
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
        for (i, kind) in [ProxyKind::Socks5, ProxyKind::Http].into_iter().enumerate() {
            self.button(
                rect(x + 20. + 176. * i as f32, y + 162., 168., 36.),
                SshRoute(A::Proxy(kind)),
                kind.label(),
                "",
                e.options.proxy.as_ref().is_some_and(|p| p.kind == kind),
            );
        }
        self.button(
            rect(x + 372., y + 162., 160., 36.),
            SshRoute(A::Direct),
            tr!("Напрямую"),
            "",
            e.options.direct(),
        );
        let via = match &e.gateway {
            Some(p) => format!("ProxyJump · {}", p.endpoint()),
            None if e.options.gateway.is_some() => tr!("Шлюз не найден").into(),
            None => e
                .options
                .proxy
                .as_ref()
                .map(|p| format!("{} · {}", p.kind.label(), p.address()))
                .unwrap_or_else(|| tr!("Прямое соединение").into()),
        };
        c.label(rect(x + 24., y + 202., 504., 25.), &via, Font::Heavy, p.fg);
        self.button(
            rect(x + 20., y + 239., 512., 40.),
            SshRoute(A::Find),
            if e.search.is_empty() {
                tr!("ProxyJump · Найти SSH-шлюз")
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_paste_preserves_colons_in_secrets() {
        assert_eq!(
            split_paste("my.host:1080:user:one:two"),
            Some(("my.host:1080", "user", "one:two"))
        );
        assert_eq!(
            split_paste("[::1]:8080:test:abc"),
            Some(("[::1]:8080", "test", "abc"))
        );
        assert_eq!(split_paste("[::1]:8080"), None);
    }

    #[test]
    fn proxy_credentials_are_bound_to_a_route_and_removed_on_direct() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("route.json");
        let target = Profile {
            name: "Test".into(),
            group: String::new(),
            badge: Default::default(),
            host: "ssh.invalid".into(),
            user: "fixture".into(),
            port: 22,
        };
        let mut e = Editor {
            target,
            initial: Options::default(),
            pending: None,
            options: Options::default(),
            gateway: None,
            search: String::new(),
            matches: vec![],
            page: 0,
        };
        let kind = ProxyKind::Socks5;
        let mut fields = [
            "proxy.invalid:1080".into(),
            "demo-user".into(),
            "demo-secret".into(),
        ];
        e.set_proxy(kind, &fields).unwrap();
        let key = e.options.credential_key(&e.target).unwrap();
        let blocked = dir.path().join("not-a-directory");
        fs::write(&blocked, b"fixture").unwrap();
        assert!(
            auth::proxy::commit(&blocked, None, Some(&key), Some("fake"), |_| Err(
                std::io::Error::other("no write")
            ))
            .is_err()
        );
        assert!(auth::proxy::load(&key).is_err());
        e.persist(&path).unwrap();
        let raw = fs::read_to_string(&path).unwrap();
        assert!(!raw.contains("demo-user") && !raw.contains("demo-secret"));
        e.initial = Options::from_path(&path).unwrap();
        e.pending = None;
        let mut expected = Proxy::parse(kind, &fields[0]).unwrap();
        expected.set_credentials(&fields[1], &fields[2]).unwrap();
        assert_eq!(
            e.initial.connection_proxy(&e.target).unwrap(),
            Some(expected)
        );
        fields[2].clear();
        e.set_proxy(kind, &fields).unwrap();
        assert!(e.set_proxy(ProxyKind::Http, &fields).is_err());
        fields[0] = "changed.invalid:1080".into();
        assert!(e.set_proxy(kind, &fields).is_err());
        let mut changed = e.initial.clone();
        changed.proxy = Some(Proxy::parse(kind, &fields[0]).unwrap());
        assert!(changed.connection_proxy(&e.target).is_err());
        e.clear_proxy();
        e.persist(&path).unwrap();
        assert!(auth::proxy::load(&key).is_err());
        assert!(Options::from_path(&path).unwrap().direct());
    }

    #[test]
    fn old_profiles_load_and_invalid_routes_never_default_to_direct() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("route.json");
        fs::write(&path, br#"{"method":"Agent","gateway":null}"#).unwrap();
        let mut opts = Options::from_path(&path).unwrap();
        assert!(opts.direct());
        opts.proxy = Some(Proxy::parse(ProxyKind::Http, "[::1]:3128").unwrap());
        opts.write(&path).unwrap();
        assert!(opts == Options::from_path(&path).unwrap());
        opts.gateway = Some("other".into());
        opts.write(&path).unwrap();
        assert!(Options::from_path(&path).is_err());
        fs::write(
            &path,
            br#"{"method":"Form","proxy":{"kind":"Http","host":"a","port":0}}"#,
        )
        .unwrap();
        assert!(Options::from_path(&path).is_err());
    }
}
