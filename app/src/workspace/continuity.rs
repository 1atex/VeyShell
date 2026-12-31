use super::{Phase, Session, Tab, Workspace};
use crate::{access::Access, auth, desk::Page, native::dialog};
use crate::{desk::access_route, profiles::Profile};
use std::{
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};
use veyra_i18n::tr;
use veyra_ssh::{Login, Method, Tmux};
use windows::Win32::UI::WindowsAndMessaging::MB_ICONWARNING;
use zeroize::Zeroizing;

const DELAYS: [u64; 6] = [1, 2, 4, 8, 15, 30];

#[derive(Clone)]
enum Source {
    Agent,
    Password,
    Managed(PathBuf),
    Bound(PathBuf),
    External(PathBuf),
}

#[derive(Clone)]
struct Account {
    host: String,
    port: u16,
    user: String,
    pins: PathBuf,
    files_only: bool,
    source: Source,
    proxy: Option<veyra_ssh::Proxy>,
    jump: Option<(Profile, Method, Option<String>)>,
}

impl Account {
    fn login(self) -> Result<Login, String> {
        let Self {
            host,
            port,
            user,
            pins,
            files_only,
            source,
            jump,
            proxy,
        } = self;
        let method = if matches!(source, Source::Agent) {
            Method::Agent
        } else {
            Method::Form
        };
        let jump = if let Some((p, method, pin)) = jump {
            Some(access_route::saved_gateway(&p, method, pins.clone(), pin)?)
        } else {
            None
        };
        let (key, secret) = match source {
            Source::Agent => (None, Zeroizing::default()),
            Source::Password => (
                None,
                auth::load(&user, &host, port)?.ok_or(tr!("Сохранённый пароль удалён"))?,
            ),
            Source::Managed(path) => {
                if auth::bound(&user, &host, port)?.as_ref() != Some(&path) {
                    return Err(tr!("Привязка ключа изменилась. Подключитесь вручную.").into());
                }
                let secret = auth::unlock(&path)?.ok_or(tr!("Ключ VeyShell недоступен"))?;
                (Some(path), secret)
            }
            Source::Bound(path) => {
                auth::check_external(&user, &host, port, &path)?;
                (Some(path), Zeroizing::default())
            }
            Source::External(path) => (Some(path), Zeroizing::default()),
        };
        Ok(Login {
            proxy,
            jump,
            method,
            host,
            port,
            user,
            key,
            secret,
            pins,
            files_only,
        })
    }
}

#[derive(Default)]
pub(crate) struct Continuity {
    account: Option<Account>,
    fingerprint: Option<String>,
    pub(super) tmux: Option<Tmux>,
    pub(super) typed: bool,
    attempts: usize,
    online_since: Option<Instant>,
}

impl Continuity {
    pub(super) fn new(login: &Login, access: &Access, persistent: bool) -> Result<Self, String> {
        let jump = login.jump.as_ref().map(|jump| {
            let g = &jump.login;
            (
                Profile {
                    name: String::new(),
                    group: String::new(),
                    badge: Default::default(),
                    user: g.user.clone(),
                    host: g.host.clone(),
                    port: g.port,
                },
                g.method,
                None,
            )
        });
        let source = match &login.key {
            _ if login.method == Method::Interactive
                || jump
                    .as_ref()
                    .is_some_and(|(_, mode, _)| *mode == Method::Interactive) =>
            {
                None
            }
            _ if login.method == Method::Agent => Some(Source::Agent),
            Some(path) if access.generated => Some(Source::Managed(path.clone())),
            Some(path) if access.external && login.secret.is_empty() => {
                Some(Source::Bound(path.clone()))
            }
            Some(path) if login.secret.is_empty() => Some(Source::External(path.clone())),
            Some(_) => None,
            None => Some(Source::Password),
        };
        Ok(Self {
            tmux: persistent
                .then(Tmux::create)
                .transpose()
                .map_err(|e| e.to_string())?,
            account: source.map(|source| Account {
                proxy: login.proxy.clone(),
                jump,
                host: login.host.clone(),
                port: login.port,
                user: login.user.clone(),
                pins: login.pins.clone(),
                files_only: login.files_only,
                source,
            }),
            ..Default::default()
        })
    }

    pub(super) fn set_gateway_pin(&mut self, fingerprint: Option<String>) {
        if let Some(account) = &mut self.account
            && let Some((_, _, pin)) = &mut account.jump
        {
            *pin = fingerprint;
        }
    }

    fn next_delay(&mut self, now: Instant) -> Option<Duration> {
        if self
            .online_since
            .take()
            .is_some_and(|t| now.duration_since(t) >= Duration::from_secs(60))
        {
            self.attempts = 0;
        }
        let delay = DELAYS.get(self.attempts)?;
        self.attempts += 1;
        Some(Duration::from_secs(*delay))
    }
}

impl Tab {
    pub(super) fn attach(&mut self, session: Session) {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        self.epoch = NEXT.fetch_add(1, Ordering::Relaxed);
        self.session = Some(session);
    }

    pub(super) fn connected(&mut self, fingerprint: String, tmux: bool) {
        self.assistant = Default::default();
        self.assistant.question = crate::assistant::msg_first_question().into();
        let c = &mut self.continuity;
        self.preset_pending = c.attempts == 0 && !self.files_only;
        if c.attempts > 0 && !self.files_only {
            let mark = if tmux {
                tr!("[VeyShell] Связь прервалась. Повторный вход в tmux.\r\n")
            } else {
                tr!("[VeyShell] Связь прервалась. Открыта новая оболочка.\r\n")
            };
            self.term.feed(mark.as_bytes());
            if c.typed {
                self.term.feed(
                    tr!("[VeyShell] Ввод не повторён. Проверьте результат команды.\r\n").as_bytes(),
                );
            }
        }
        c.typed = false;
        if !tmux {
            c.tmux = None;
        }
        if let Some(account) = &mut c.account
            && matches!(account.source, Source::Password)
        {
            if self.view.key
                && self.access.generated
                && let Some(path) = self.key.clone()
            {
                account.source = Source::Managed(path);
            } else if !self.access.remember || !self.access.stored {
                c.account = None;
            }
        }
        c.fingerprint = Some(fingerprint);
        c.online_since = Some(Instant::now());
    }

    pub fn tmux_session(&self) -> Option<String> {
        self.continuity.tmux.map(Tmux::name)
    }

    pub fn retry_status(&self) -> Option<String> {
        let n = self.continuity.attempts;
        (self.view.phase == Phase::Connecting && n > 0)
            .then(|| tr!(format!("Повторное подключение · {n} из {}", DELAYS.len())))
    }
}

impl Workspace {
    fn retry(&mut self, i: usize) -> Result<(), String> {
        if !self.desk.reconnect {
            return Err(tr!("Автоподключение выключено.").into());
        }
        let wake = self.wake_network();
        let t = &mut self.tabs[i];
        let c = &mut t.continuity;
        let account = c
            .account
            .clone()
            .ok_or(tr!("Введите данные для входа заново."))?;
        let target = Profile {
            name: String::new(),
            group: String::new(),
            badge: Default::default(),
            user: account.user.clone(),
            host: account.host.clone(),
            port: account.port,
        };
        let options = access_route::Options::read(&target)?;
        if options.connection_proxy(&target)? != account.proxy
            || (account.jump.is_none() && options.has_gateway())
        {
            return Err(tr!("Маршрут SSH изменился. Подключитесь вручную.").into());
        }
        if let Some((gateway, method, _)) = &account.jump {
            let route = access_route::Options::read(gateway)?;
            if !self.book.entries.iter().any(|p| p.same_endpoint(gateway))
                || !route.direct()
                || route.method != *method
                || !options.via(gateway)
            {
                return Err(tr!("Параметры шлюза изменились. Подключитесь вручную.").into());
            }
        }
        let fingerprint = c.fingerprint.clone().ok_or(tr!("Подключитесь вручную."))?;
        let delay = c
            .next_delay(Instant::now())
            .ok_or(tr!("Попытки подключения исчерпаны."))?;
        let size = t.term.size();
        let session = Session::resume(
            move || account.login(),
            (size.cols as u32, size.rows as u32),
            c.tmux,
            fingerprint,
            delay,
            wake,
        )
        .map_err(|e| e.to_string())?;
        let source = t.monitor.history.take();
        self.reset_session(i);
        let t = &mut self.tabs[i];
        t.monitor.history = source;
        if !t.files_only {
            t.term.restart();
        }
        t.view.phase = Phase::Connecting;
        t.attach(session);
        let paired = self.split.is_some_and(|pair| pair.contains(&i));
        if paired {
            self.split = None;
        }
        if i == self.current {
            self.fields.enable(false);
            self.desk.panel = None;
            self.show_desk(Page::Connect);
        } else if paired {
            self.layout();
        } else {
            self.desk.sync_online(&self.book, &self.tabs);
        }
        Ok(())
    }

    pub(super) fn connection_lost(&mut self, i: usize, reason: String) {
        let t = &self.tabs[i];
        let account = t.view.account.clone();
        let warning = t.interrupted();
        if let Err(error) = self.retry(i) {
            self.stop_with_notice(i, Some(error));
        }
        // Only interrupt the user for an outstanding command with unknown
        // outcome. A routine network loss must not disable the entire window.
        if let Some(text) = warning {
            dialog(
                self.hwnd,
                &format!("{account}\n{reason}\n{text}"),
                MB_ICONWARNING,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn brief_flaps_do_not_restart_the_budget() {
        let mut c = Continuity::default();
        let now = Instant::now();
        for delay in DELAYS {
            c.online_since = Some(now);
            assert_eq!(
                c.next_delay(now + Duration::from_secs(5)),
                Some(Duration::from_secs(delay))
            );
        }
        assert_eq!(c.next_delay(now), None);
        c.online_since = Some(now);
        assert_eq!(
            c.next_delay(now + Duration::from_secs(60)),
            Some(Duration::from_secs(1))
        );
    }

    #[test]
    fn no_reconnect_for_manual_secrets_or_presets_on_resume() {
        let mut login = Login {
            method: Method::Form,
            proxy: None,
            jump: None,
            host: "example.invalid".into(),
            port: 22,
            user: "test".into(),
            key: Some("key".into()),
            secret: Zeroizing::new("temporary".into()),
            pins: "pins".into(),
            files_only: false,
        };
        let mut access = Access::default();
        assert!(
            Continuity::new(&login, &access, false)
                .unwrap()
                .account
                .is_none()
        );
        access.external = true;
        assert!(
            Continuity::new(&login, &access, false)
                .unwrap()
                .account
                .is_none()
        );
        login.secret.clear();
        assert!(matches!(
            Continuity::new(&login, &access, false)
                .unwrap()
                .account
                .unwrap()
                .source,
            Source::Bound(_)
        ));
        login.key = None;
        let mut tab = Tab::new(&crate::layout::Layout::new(1100., 700., false));
        assert!(tab.assistant.question.is_empty());
        tab.assistant.question = "Standalone question".into();
        tab.assistant.answer = "Previous answer".into();
        tab.continuity = Continuity::new(&login, &tab.access, false).unwrap();
        tab.connected("test".into(), false);
        assert_eq!(
            tab.assistant.question,
            crate::assistant::msg_first_question()
        );
        assert!(tab.assistant.answer.is_empty());
        assert!(tab.continuity.account.is_none());
        assert!(tab.preset_pending);
        tab.continuity.attempts = 1;
        tab.continuity.typed = true;
        tab.connected("test".into(), false);
        assert!(!tab.continuity.typed);
        assert!(!tab.preset_pending);
    }
}
