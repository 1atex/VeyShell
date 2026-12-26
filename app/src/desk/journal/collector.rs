use super::*;
use crate::toolbox::endpoint;
use veyra_i18n::tr;
use veyra_ssh::monitor::{
    Request,
    apps::Checks,
    collector::{Action, Delivery, Reading, Snapshot, State, Telegram},
};

fn apps_label(checks: Checks) -> String {
    let mut items = Vec::new();
    if checks.port != 0 {
        items.push(format!("HTTP 127.0.0.1:{}/health", checks.port));
    }
    if checks.job {
        items.push(tr!("прогресс задачи").to_string());
    }
    if items.is_empty() {
        tr!("без проверок приложений").to_string()
    } else {
        items.join(tr!(" и "))
    }
}

static LABELS: veyra_i18n::Pair<[&str; 3]> = veyra_i18n::pair!(["Сервер", "Монтаж", "Все события"]);
fn scope(policy: Policy) -> &'static str {
    match policy {
        Policy::Server => {
            tr!("CPU, память и диск от 90% три замера подряд. Одиночные всплески пропускаются.")
        }
        Policy::Render => {
            tr!("Только память и диск от 90% три замера подряд. Загрузка CPU может достигать 100%.")
        }
        Policy::Detailed => {
            tr!(
                "CPU, память и диск от 90% три замера подряд, а также резкие изменения всех метрик."
            )
        }
    }
}

pub(super) struct Import {
    file: Archive,
    rows: Vec<Reading>,
    latest: u64,
    reply: mpsc::Sender<std::io::Result<usize>>,
}
impl Import {
    pub(super) fn finish(self) {
        let at = now();
        let result = self.file.backfill(&self.rows, at).and_then(|n| {
            self.file.set_cursor(Some(self.latest.min(at)))?;
            Ok(n)
        });
        let _ = self.reply.send(result);
    }
}

#[derive(Default)]
pub(in crate::desk) struct Collector {
    action: Option<Action>,
    state: Option<State>,
    system: bool,
    latest: u64,
    delivery: Option<Delivery>,
    policy: Option<Policy>,
    checks: Option<Checks>,
    import: Option<Receiver<std::io::Result<usize>>>,
    message: String,
}

impl Collector {
    fn busy(&self) -> bool {
        self.action.is_some() || self.import.is_some()
    }
    fn describe(&self) -> String {
        let state = match self.state {
            None => return tr!("Состояние неизвестно").into(),
            Some(State::Absent) => return tr!("Сборщик не установлен").into(),
            Some(State::Active) => tr!("Таймер включён"),
            Some(State::Inactive) => tr!("Таймер остановлен или есть ошибка"),
        };
        let scope = if self.system {
            tr!("система")
        } else {
            tr!("пользователь")
        };
        let last = if self.latest == 0 {
            tr!("нет замеров").to_owned()
        } else {
            format!("{} UTC", report::stamp(self.latest))
        };
        format!("{state}   ·   {scope}   ·   {last}")
    }
}

impl Workspace {
    pub(super) fn collector_tab(&self) -> Option<usize> {
        let file = &self.alerts.sheet.as_ref()?.source.file;
        std::iter::once(self.current)
            .chain(0..self.tabs.len())
            .find(|&i| {
                self.tabs.get(i).is_some_and(|t| {
                    t.has_terminal() && t.monitor.history.as_ref().is_some_and(|h| h.file == *file)
                })
            })
    }

    pub(crate) fn sync_collector(&mut self, i: usize) {
        let tab = &self.tabs[i];
        if tab.has_terminal()
            && self.desk.notifications.recording
            && let Some(since) = tab
                .monitor
                .history
                .as_ref()
                .and_then(|src| src.file.cursor())
        {
            self.request_collector(i, Action::Sync(since.min(now())));
        }
    }

    pub(in crate::desk) fn save_telegram(&mut self) {
        let fields = zeroize::Zeroizing::new(std::mem::take(&mut self.desk.edit));
        let target = self.alerts.sheet.as_mut().and_then(|s| s.target.take());
        let Some((i, epoch)) = target else { return };
        if self.collector_tab() != Some(i) || self.tabs[i].epoch != epoch {
            self.desk
                .info(tr!("SSH-сеанс изменился. Откройте настройки заново."));
            return;
        }
        self.desk.panel = Some(Panel::Archive);
        let [label, chat, token] = fields.as_slice() else {
            return;
        };
        let Some((policy, checks)) = self
            .alerts
            .sheet
            .as_ref()
            .map(|s| (s.source.policy, s.source.roles.checks))
        else {
            return;
        };
        let settings = match Telegram::new(policy, checks, label.trim(), chat.trim(), token.trim())
        {
            Ok(t) => t,
            Err(e) => {
                self.tabs[i].monitor.collector.message = e.to_owned();
                return;
            }
        };
        let question = tr!(format!(
            "Включить уведомления Telegram на {}?\n\nПравила «{}». {}\n\nТокен будет сохранён на сервере в файле с правами 0600. Будет включён отдельный таймер systemd. В чат {} будут отправляться имя «{}», метрики и события восстановления. Текущие настройки бота будут заменены.",
            endpoint(&self.tabs[i]),
            LABELS[policy as usize],
            format_args!(
                "{} Проверки каждые 5 минут · {}",
                scope(policy),
                apps_label(checks)
            ),
            chat.trim(),
            label.trim()
        ));
        if approve(self.hwnd, &question) {
            self.dispatch_collector(i, Action::Configure, Request::Telegram(settings));
        }
    }

    fn request_collector(&mut self, i: usize, action: Action) {
        self.dispatch_collector(i, action, Request::Collector(action));
    }

    fn dispatch_collector(&mut self, i: usize, action: Action, request: Request) {
        let t = &mut self.tabs[i];
        let svc = &mut t.monitor.collector;
        if svc.busy() {
            return;
        }
        if t.session
            .as_ref()
            .is_some_and(|s| s.monitor.request(request))
        {
            svc.action = Some(action);
            svc.message = match action {
                Action::Configure => tr!("Настраиваем Telegram…"),
                Action::Rules(..) => tr!("Обновляем правила Telegram…"),
                Action::Test => tr!("Отправляем тест…"),
                Action::Disable => tr!("Отключаем Telegram…"),
                Action::Status => tr!("Проверяем состояние…"),
                Action::Install => tr!("Устанавливаем таймер…"),
                Action::Remove => tr!("Удаляем сборщик…"),
                Action::Sync(_) => tr!("Получаем замеры…"),
            }
            .to_owned();
        } else {
            svc.message = tr!("Канал занят. Повторите запрос.").into();
        }
    }

    pub(super) fn manage_collector(&mut self, cmd: C) {
        self.desk.panel = Some(Panel::Archive);
        let Some(s) = self.alerts.sheet.as_mut() else {
            return;
        };
        if s.source.role_error && matches!(cmd, C::Telegram | C::Service(Action::Rules(..))) {
            self.desk.info(tr!(
                "Не удалось загрузить роли. Настройки Telegram не изменены."
            ));
            return;
        }
        let action = match cmd {
            C::Manage => {
                s.managing = !s.managing;
                if !s.managing {
                    return;
                }
                Action::Status
            }
            C::Telegram if s.managing => {
                let Some(i) = self.collector_tab() else {
                    return;
                };
                let t = &self.tabs[i];
                let Some(s) = self.alerts.sheet.as_mut() else {
                    return;
                };
                s.target = Some((i, t.epoch));
                self.desk.edit(
                    Journal(C::Telegram),
                    vec![
                        s.source.label.chars().take(48).collect(),
                        String::new(),
                        String::new(),
                    ],
                );
                return;
            }
            C::Service(a) if s.managing => a,
            _ => return,
        };
        let Some(i) = self.collector_tab() else {
            return;
        };
        let t = &self.tabs[i];
        if t.monitor.collector.busy() {
            return;
        }
        let server = endpoint(t);
        let question = match action {
            Action::Install => tr!(format!(
                "Установить сборщик на {server}?\n\nVeyShell создаст службу и таймер systemd veyra-collector, включит автозапуск и сделает первый замер. От root установка системная, иначе в профиле пользователя с Linger. На сервере останется 30 дней метрик. При включённой локальной записи VeyShell будет забирать историю через SSH."
            )),
            Action::Rules(policy, checks) => tr!(format!(
                "Применить правила «{}» к боту на {server}?\n\n{}\n\nVeyShell обновит скрипт уведомлений для этого сборщика. Токен, чат и история сохранятся.",
                LABELS[policy as usize],
                format_args!(
                    "{} Проверки каждые 5 минут · {}",
                    scope(policy),
                    apps_label(checks)
                )
            )),
            Action::Test => {
                tr!(format!(
                    "Отправить тестовое сообщение с {server} в настроенный чат Telegram?"
                ))
            }
            Action::Disable => tr!(format!(
                "Отключить Telegram на {server}? Таймер уведомлений и токен будут удалены. Сбор метрик продолжится."
            )),
            Action::Remove => tr!(format!(
                "Удалить сборщик с {server}?\n\nОба таймера и уведомления Telegram будут отключены, токен удалён. Служба, скрипт и история на сервере будут удалены для всех клиентов этого подключения. Локальный архив сохранится."
            )),
            Action::Sync(_) if !self.desk.notifications.recording => return,
            _ => String::new(),
        };
        if question.is_empty() || approve(self.hwnd, &question) {
            self.request_collector(i, action);
        }
    }

    pub(in crate::desk) fn collector_update(&mut self, i: usize, result: Result<Snapshot, String>) {
        let t = &mut self.tabs[i];
        let Some(source) = t.monitor.history.clone() else {
            return;
        };
        let svc = &mut t.monitor.collector;
        let Some(action) = svc.action.take() else {
            return;
        };
        let snap = match result {
            Ok(data) => data,
            Err(e) => {
                if !matches!(
                    action,
                    Action::Test | Action::Configure | Action::Disable | Action::Rules(..)
                ) {
                    svc.state = None;
                }
                svc.message = e;
                return;
            }
        };
        svc.state = Some(snap.state);
        svc.latest = snap.latest;
        svc.system = snap.system;
        svc.delivery = Some(snap.delivery);
        svc.policy = snap.policy;
        svc.checks = snap.checks;
        svc.message = match action {
            Action::Rules(p, checks) if snap.policy == Some(p) && snap.checks == Some(checks) => {
                tr!("Правила Telegram обновлены.")
            }
            Action::Rules(..) => tr!("Не удалось подтвердить смену правил. Проверьте состояние."),
            Action::Test => tr!("Тест отправлен в Telegram."),
            Action::Configure if snap.delivery == Delivery::On => {
                tr!("Telegram настроен. Проверьте доставку тестовым сообщением.")
            }
            Action::Disable if snap.delivery == Delivery::Off => {
                tr!("Уведомления отключены. Токен удалён.")
            }
            _ => "",
        }
        .into();
        if snap.state == State::Absent {
            if source.file.set_cursor(None).is_err() {
                svc.message = tr!("Не удалось отключить синхронизацию на ПК.").into();
            }
            return;
        }
        let recording = self.desk.notifications.recording;
        match action {
            Action::Install => {
                if source.file.set_cursor(Some(0)).is_err() {
                    svc.message = tr!("Не удалось запомнить синхронизацию.").into();
                } else if recording {
                    self.request_collector(i, Action::Sync(0));
                }
            }
            Action::Sync(_) if recording => {
                if snap.latest > now() + 60_000 {
                    svc.message = tr!("Время сервера опережает часы ПК. Проверьте часы.").into();
                    return;
                }
                let (reply, rx) = mpsc::channel();
                svc.import = Some(rx);
                svc.message = tr!("Обновляем архив…").into();
                self.submit_history(Job::Import(Import {
                    file: source.file,
                    rows: snap.rows,
                    latest: snap.latest,
                    reply,
                }));
            }
            _ => {}
        }
    }

    pub(super) fn poll_imports(&mut self) {
        let mut refresh = false;
        for t in &mut self.tabs {
            let svc = &mut t.monitor.collector;
            let Some(rx) = &svc.import else { continue };
            svc.message = match rx.try_recv() {
                Err(TryRecvError::Empty) => continue,
                Ok(Ok(n)) => {
                    if let Some(s) = self.alerts.sheet.as_ref()
                        && t.monitor
                            .history
                            .as_ref()
                            .is_some_and(|h| h.file == s.source.file)
                    {
                        refresh = true;
                    }
                    if n == 0 {
                        tr!("Архив актуален").into()
                    } else {
                        tr!(format!("Дополнено интервалов в архиве · {n}"))
                    }
                }
                _ => tr!("Ошибка записи в локальный архив. Повторите синхронизацию.").into(),
            };
            svc.import = None;
        }
        if refresh && self.desk.panel == Some(Panel::Archive) {
            if let Some(s) = self.alerts.sheet.as_mut() {
                s.pending = None;
            }
            self.read_archive(false);
        }
    }
}

impl Frame<'_> {
    pub(super) fn collector_panel(&self, b: Rect) {
        let p = &self.p;
        let c = self.c;
        let y = b.y + 59.;
        let left = b.x + 26.;
        let w = b.w - 52.;
        let bottom = b.y + b.h;
        let block = rect(b.x, y, b.w, 175.);
        c.fill(block, 25., p.high);
        c.label(
            rect(left, y + 13., w, 36.),
            tr!("Круглосуточный мониторинг"),
            Font::Title,
            p.ink,
        );
        let Some(sheet) = self.app.alerts.sheet.as_ref() else {
            return;
        };
        let policy = sheet.source.policy;
        let checks = sheet.source.roles.checks;
        c.label(
            rect(left, y + 48., w, 27.),
            &tr!(format!(
                "Каждые 5 минут   ·   30 дней   ·   {}",
                apps_label(checks)
            )),
            Font::Body,
            p.sub,
        );
        c.label(
            rect(left, y + 85., 190., 36.),
            tr!("Правила на этом ПК"),
            Font::Heavy,
            p.ink,
        );
        let rules = rect(left + 196., y + 84., (w - 196.).min(480.), 38.);
        if sheet.source.roles.render {
            c.fill(rules, 18., p.sel);
            c.center(
                rules,
                tr!("Без тревог CPU   ·   задано ролями сервера"),
                Font::Heavy,
                p.fg,
            );
        } else {
            self.segments(rules, LABELS.as_slice(), policy as usize, |i| {
                Journal(C::Rules(Policy::ALL[i]))
            });
        }
        c.label(
            rect(left, y + 129., w, 30.),
            scope(policy),
            Font::Body,
            p.sub,
        );
        let y = y + 194.;
        if let Some(i) = self.app.collector_tab() {
            let t = &self.app.tabs[i];
            let svc = &t.monitor.collector;
            c.label(rect(left, y, w, 32.), &endpoint(t), Font::Label, p.fg);
            c.label(
                rect(left, y + 36., w, 34.),
                &svc.describe(),
                Font::Heavy,
                p.ink,
            );
            let line = if svc.message.is_empty() && !self.d.notifications.recording {
                tr!("Локальная запись выключена. Таймер на сервере работает независимо.")
            } else {
                &svc.message
            };
            c.label(rect(left, y + 74., w, 30.), line, Font::Body, p.sub);
            if !svc.busy() {
                let mut x = left;
                let mut button = |a, label, width, main| {
                    self.button(
                        rect(x, y + 119., width, 43.),
                        Journal(C::Service(a)),
                        label,
                        "",
                        main,
                    );
                    x += width + 9.;
                };
                if matches!(svc.state, Some(State::Absent | State::Inactive)) {
                    button(
                        Action::Install,
                        if svc.state == Some(State::Absent) {
                            tr!("Установить")
                        } else {
                            tr!("Запустить")
                        },
                        140.,
                        true,
                    );
                }
                let installed = matches!(svc.state, Some(State::Active | State::Inactive));
                if installed && self.d.notifications.recording {
                    button(Action::Sync(0), tr!("Синхронизировать"), 190., true);
                }
                button(Action::Status, tr!("Проверить"), 132., false);
                if svc.state == Some(State::Absent) {
                    self.small(
                        rect(left, y + 176., w, 30.),
                        tr!("Для Telegram установите сборщик, затем выберите «Настроить бота»."),
                    );
                    self.small(
                        rect(left, y + 207., w, 30.),
                        tr!("Без установки история пополняется при опросе с этого ПК."),
                    );
                }
                if installed {
                    button(Action::Remove, tr!("Удалить"), 116., false);
                    let tg = y + 174.;
                    let delivery = svc.delivery.unwrap_or(Delivery::Off);
                    let remote = svc
                        .policy
                        .map(|p| LABELS[p as usize])
                        .unwrap_or(tr!("правила 1.7"));
                    let remote = if let Some(current) = svc.checks {
                        format!("{remote}   ·   {}", apps_label(current))
                    } else {
                        remote.to_owned()
                    };
                    let desc = match delivery {
                        Delivery::Off => {
                            tr!("Telegram · при настройке бот получит выбранные правила").to_owned()
                        }
                        Delivery::On => tr!(format!("Telegram включён   ·   {remote}")),
                        Delivery::Error => {
                            tr!(format!(
                                "Telegram   ·   {remote}   ·   сбой отправки или таймера"
                            ))
                        }
                    };
                    c.label(
                        rect(left, tg, w, 32.),
                        &desc,
                        Font::Label,
                        if delivery == Delivery::Error {
                            p.error
                        } else {
                            p.ink
                        },
                    );
                    let y = tg + 37.;
                    self.button(
                        rect(left, y, 178., 41.),
                        Journal(C::Telegram),
                        if delivery == Delivery::Off {
                            tr!("Настроить бота")
                        } else {
                            tr!("Изменить бота")
                        },
                        "",
                        false,
                    );
                    if delivery != Delivery::Off {
                        if svc.policy != Some(policy) || svc.checks != Some(checks) {
                            self.button(
                                rect(left + 533., y, 190., 41.),
                                Journal(C::Service(Action::Rules(policy, checks))),
                                tr!("Применить к боту"),
                                "",
                                true,
                            );
                        }
                        self.button(
                            rect(left + 187., y, 183., 41.),
                            Journal(C::Service(Action::Test)),
                            tr!("Отправить тест"),
                            "",
                            false,
                        );
                        self.button(
                            rect(left + 379., y, 145., 41.),
                            Journal(C::Service(Action::Disable)),
                            tr!("Отключить"),
                            "",
                            false,
                        );
                    }
                }
            }
        } else {
            c.label(
                rect(left, y, w, 40.),
                tr!("Откройте SSH-сеанс этого сервера для управления сборщиком."),
                Font::Body,
                p.ink,
            );
        }
        self.button(
            rect(b.x, bottom - 45., 168., 41.),
            Journal(C::Manage),
            tr!("К графику"),
            "arrow_back",
            false,
        );
        self.button(
            rect(b.x + b.w - 124., bottom - 45., 124., 41.),
            Dismiss,
            tr!("Готово"),
            "",
            false,
        );
    }
}
