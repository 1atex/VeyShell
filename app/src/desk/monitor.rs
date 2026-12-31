use veyra_i18n::tr;
mod inventory;
mod logs;
use super::overview::Trends;
use super::*;
use crate::native::{copy, dialog};
use veyra_ssh::monitor::{
    LogQuery, Plan, Request, Update, View,
    services::{Action, Container, Source, Stats, Unit},
};
use windows::Win32::UI::WindowsAndMessaging::{
    IDYES, IsIconic, MB_DEFBUTTON2, MB_ICONQUESTION, MB_ICONWARNING, MB_YESNO,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Ports,
    Cluster,
    Run,
    Group,
    Interval,
    Refresh,
    Error,
    Scroll(isize),
    Filter,
    Apply,
    Clear,
    Pick(usize),
    Scope(usize),
    Stats,
    Details,
    Change(Action),
    ShowLogs,
    InspectLogs,
    Journal,
    Auth,
    Follow,
    Level,
    Tail,
    Line(u64),
    CopyLogs,
}
const SECONDS: [u64; 4] = [5, 10, 30, 2];

#[derive(Default)]
pub struct Monitor {
    pub(super) freebsd: bool,
    pub(super) collector: journal::Collector,
    pub(crate) history: Option<journal::Source>,
    pub(super) detector: journal::Detector,
    pub(super) apps: journal::AppState,
    pub(super) trends: Trends,
    pub(super) group: bool,
    pub(super) comparison: overview::servers::Comparison,
    pub(super) enabled: bool,
    interval: usize,
    active: bool,
    refresh: u64,
    pub(super) collecting: bool,
    metric_error: String,
    process_error: String,
    docker: inventory::List<Container>,
    cluster: bool,
    pub(super) ports_pending: bool,
    units: inventory::List<Unit>,
    stats: Vec<Stats>,
    pub(super) pending: bool,
    notice: String,
    notice_view: View,
    log: logs::Log,
}
impl Monitor {
    fn update_stats(&mut self, result: Result<Vec<Stats>, String>) {
        self.pending = false;
        match result {
            Ok(stats) => {
                self.notice = if stats.is_empty() {
                    tr!("Нет статистики запущенных контейнеров").into()
                } else {
                    tr!(format!("Снимок Docker · контейнеров {}", stats.len()))
                };
                self.stats = stats;
            }
            Err(error) => {
                self.stats = Vec::new();
                self.notice = error;
            }
        }
    }

    pub(super) fn probes(&self) -> Vec<veyra_ssh::monitor::evidence::Probe> {
        if self.freebsd {
            return vec![];
        }
        use crate::assistant::MAX_CANDIDATES;
        use veyra_ssh::monitor::evidence::Probe;
        let mut rows = self.docker.candidates().collect::<Vec<_>>();
        rows.sort_by_key(|row| match row.state.as_str() {
            "restarting" => 0,
            "running" => 1,
            "dead" => 2,
            _ => 3,
        });
        let mut containers = rows.into_iter().filter_map(Probe::container);
        let mut units = self.units.candidates().filter_map(Probe::unit);
        let mut probes = Vec::new();
        while probes.len() < MAX_CANDIDATES {
            let probe = if probes.len().is_multiple_of(2) {
                containers.next().or_else(|| units.next())
            } else {
                units.next().or_else(|| containers.next())
            };
            let Some(probe) = probe else { break };
            if !probes.iter().any(|s: &Probe| s.source() == probe.source()) {
                probes.push(probe);
            }
        }
        probes
    }
    pub(super) fn findings(&self, included: [bool; 5]) -> Vec<String> {
        let mut notes = if included[0] && self.metric_error.is_empty() {
            self.trends.warnings()
        } else {
            vec![]
        };
        for (i, page, source) in [
            (0, Overview, tr!("Метрики")),
            (
                1,
                Docker,
                if self.freebsd {
                    "Jails"
                } else {
                    tr!("Контейнеры")
                },
            ),
            (2, Services, if self.freebsd { "rc.d" } else { "systemd" }),
        ] {
            if !included[i] {
                continue;
            }
            if self.source_failed(page) {
                notes.push(tr!(format!("{source} · источник недоступен")));
                continue;
            }
            let faults = match page {
                Docker => self.docker.candidates().count(),
                Services => self.units.candidates().count(),
                _ => 0,
            };
            if faults > 0 {
                notes.push(tr!(format!(
                    "{source} · объектов с признаками сбоя {faults}"
                )));
            }
        }
        notes
    }
    pub(super) fn collect(&mut self) {
        self.collecting = true;
        self.refresh += 1;
    }
    pub(super) fn summaries(&self) -> [Option<context::Summary>; 4] {
        [
            if self.metric_error.is_empty() {
                self.trends.summary()
            } else {
                None
            },
            self.docker.summary(if self.freebsd {
                "Jails"
            } else {
                tr!("Контейнеры")
            }),
            self.units
                .summary(if self.freebsd { "rc.d" } else { "systemd" }),
            self.log.summary(),
        ]
    }
    pub(super) fn source_failed(&self, page: Page) -> bool {
        match page {
            Overview => !self.metric_error.is_empty(),
            Docker => !self.docker.error.is_empty(),
            Services => !self.units.error.is_empty(),
            Logs => !self.log.error.is_empty(),
            _ => false,
        }
    }
    fn view(page: Page) -> View {
        match page {
            Overview | History => View::Summary,
            Processes => View::Processes,
            Docker => View::Docker,
            Services => View::Services,
            _ => View::Idle,
        }
    }
    fn error(&self, page: Page) -> &str {
        match page {
            Processes => &self.process_error,
            Docker if !self.docker.error.is_empty() => &self.docker.error,
            Services if !self.units.error.is_empty() => &self.units.error,
            Logs => &self.log.error,
            Docker | Services
                if self.notice_view == Self::view(page) && !self.notice.is_empty() =>
            {
                &self.notice
            }
            Docker | Services => "",
            _ => &self.metric_error,
        }
    }
}

impl Workspace {
    pub fn sync_monitor(&mut self) {
        let page = self.desk.page;
        let foreground = self.on_desk() && !unsafe { IsIconic(self.hwnd) }.as_bool();
        let compare = foreground
            && page == Overview
            && self.tabs[self.current].has_terminal()
            && self.tabs[self.current].monitor.trends.comparing();
        let primary = &self.tabs[self.current].monitor;
        let group = compare && primary.group;
        let interval = SECONDS[primary.interval];
        if compare {
            self.sync_comparison();
        }
        for (i, t) in self.tabs.iter_mut().enumerate() {
            if !compare || i != self.current {
                t.monitor.group = false;
            }
            if !t.has_terminal() {
                continue;
            }
            let Some(s) = t.session.as_ref() else {
                continue;
            };
            let m = &mut t.monitor;
            let visible = foreground && i == self.current;
            if !visible || page != Logs {
                m.log.stop();
            }
            if !visible || page != Agent {
                t.recovery.leave();
                m.collecting = false;
            }
            let paused = page == Terminal && self.desk.custom.ssh_only;
            let active = (m.enabled && visible && !paused) || group;
            if m.active && !active {
                m.trends.gap();
            }
            m.active = active;
            if page != Docker && i == self.current && m.cluster {
                m.cluster = false;
                m.docker = Default::default();
            }
            let view = if m.collecting {
                View::Diagnosis
            } else if visible && page == Docker && m.cluster {
                View::Kubernetes
            } else if visible {
                Monitor::view(page)
            } else {
                View::Idle
            };
            let seconds = if active && !m.collecting {
                if group { interval } else { SECONDS[m.interval] }
            } else {
                0
            };
            m.trends
                .set_interval(if group { interval } else { SECONDS[m.interval] });
            let checks = if visible && page == Overview && view == View::Summary {
                m.history
                    .as_ref()
                    .map(|src| src.roles.checks)
                    .unwrap_or_default()
            } else {
                Default::default()
            };
            if !checks.active() {
                m.apps.pause();
            }
            s.monitor.set(
                Plan {
                    checks,
                    view,
                    seconds,
                    refresh: m.refresh,
                },
                m.log.query.clone(),
            );
        }
    }
    pub fn monitor_update(&mut self, i: usize, update: Update) {
        let t = &mut self.tabs[i];
        let m = &mut t.monitor;
        match update {
            Update::FreeBsd(bsd) => {
                if bsd != m.freebsd {
                    m.freebsd = bsd;
                    m.cluster = false;
                    m.docker = Default::default();
                    m.units = Default::default();
                    m.stats.clear();
                    m.log.platform(bsd);
                }
            }
            Update::Apps(checks, sample) => self.app_update(i, checks, sample),
            Update::Collector(reply) => self.collector_update(i, reply),
            Update::Diagnosed(id) => {
                if m.collecting && m.refresh == id {
                    m.collecting = false;
                    t.recovery.snapshots(std::array::from_fn({
                        let snapshots = m.summaries();
                        move |i| {
                            snapshots[i]
                                .as_ref()
                                .map_or_else(|| tr!("Нет данных").into(), |s| s.brief.clone())
                        }
                    }));
                    if t.recovery.scanning() {
                        t.recovery
                            .scanned(m.probes(), m.findings([true; 5]), t.session.as_ref());
                    }
                    self.sync_monitor();
                }
            }
            Update::Tool(id, output) => self.toolbox.finish(id, output),
            Update::Shell(id, output) => t.shell.complete(id, output),
            Update::Inspected(id, finding) => {
                t.recovery.inspected(id, *finding, t.session.as_ref())
            }
            Update::Remedied(id, outcome) => {
                if t.recovery.completed(id, outcome, t.session.as_ref())
                    && i == self.current
                    && self.desk.page == Agent
                {
                    m.collect();
                    self.sync_monitor();
                }
            }
            Update::Sample(Ok(sample)) => {
                if !m.collecting
                    && !t.files_only
                    && let Some(profile) = &t.selected
                    && t.view.account == format!("{}@{}", profile.user, profile.host)
                    && t.view.endpoint == format!("{} · {}", profile.host, profile.port)
                {
                    self.desk.observe_hardware(profile, sample);
                }
                m.metric_error.clear();
                m.trends.push(sample);
                self.record_history(i);
                if self.desk.page == Overview && self.tabs[self.current].monitor.trends.comparing()
                {
                    self.sync_comparison();
                }
            }
            Update::Sample(Err(e)) => {
                m.metric_error = e;
                m.trends.gap();
            }
            Update::Processes(Ok(rows)) => {
                m.process_error.clear();
                m.trends.processes(rows);
            }
            Update::Processes(Err(e)) => {
                m.process_error = e;
                m.trends.processes(Vec::new());
            }
            Update::Ports(reply) => {
                m.ports_pending = false;
                if self.current == i && self.desk.page == Overview && self.desk.panel.is_none() {
                    match reply {
                        Err(e) => self.desk.info(&e),
                        Ok(rows) => {
                            let mut report=tr!("TCP · Порт / соединения / уникальные IP\nОдно устройство может открыть несколько соединений. За одним IP может быть несколько пользователей.").to_owned();
                            if rows.is_empty() {
                                report.push_str(tr!("\n\nНет прослушиваемых TCP-портов."));
                            }
                            for (port, count, ips) in rows.iter().take(512) {
                                report.push_str(&format!(
                                    "\n\n:{port}     ·     {count} TCP     ·     {ips} IP"
                                ));
                            }
                            if rows.len() > 512 {
                                report.push_str(tr!("\nПоказаны первые 512 портов."))
                            }
                            self.desk.info(&report);
                        }
                    }
                }
            }
            Update::Docker(result) => m.docker.update(result),
            Update::Services(result) => m.units.update(result),
            Update::Stats(result) => m.update_stats(result),
            Update::Changed(source, result) => {
                m.pending = false;
                let id = match source {
                    Source::Docker(id) => {
                        m.stats.retain(|row| row.id != id);
                        id.chars().take(12).collect()
                    }
                    Source::Service(name) | Source::Rc(name) => name,
                    _ => return,
                };
                m.notice = match result {
                    Ok(()) => tr!(format!("{id} · Команда выполнена")),
                    Err(e) => format!("{id} · {e}"),
                };
                m.refresh += 1;
                self.sync_monitor();
            }
            Update::Lines(id, rows, skipped, _permit) => {
                if m.log.current(id) {
                    m.log.append(rows, skipped);
                }
            }
            Update::End(id, result) => {
                if m.log.current(id) {
                    m.log.stop();
                    if let Err(e) = result {
                        m.log.error = e;
                    }
                }
            }
        }
    }
    pub(super) fn monitor_action(&mut self, op: Op) {
        let t = &mut self.tabs[self.current];
        if !t.has_terminal() {
            return;
        }
        let endpoint = format!("{} · {}", t.title(), t.view.endpoint);
        let Some(s) = t.session.as_ref() else {
            return;
        };
        let m = &mut t.monitor;
        let d = &mut self.desk;
        let page = d.page;
        let area = content(d.body());
        match op {
            Op::Ports if !m.ports_pending => {
                m.ports_pending = s.monitor.request(Request::Ports);
                if !m.ports_pending {
                    d.info(tr!("Канал мониторинга занят. Повторите позже."));
                }
            }
            Op::Cluster if page == Docker && !m.freebsd => {
                if m.cluster
                    || crate::toolbox::approve(
                        self.hwnd,
                        tr!(
                            "Показать контейнеры всех пространств имён через kubectl? Будет использован текущий контекст на сервере. Он может указывать на другой кластер. Доступ только для чтения."
                        ),
                    )
                {
                    m.cluster = !m.cluster;
                    m.docker = Default::default();
                    m.refresh += 1;
                }
            }
            Op::Group => m.group = !m.group,
            Op::Run => {
                m.enabled = !m.enabled && !m.group;
                m.group = false;
            }
            Op::Interval => m.interval = (m.interval + 1) % SECONDS.len(),
            Op::Error => d.info(m.error(page)),
            Op::Refresh if page != Logs => {
                m.refresh += 1;
                m.notice.clear();
            }
            Op::Filter | Op::Apply | Op::Clear => {
                let filter = match page {
                    Docker => &mut m.docker.query,
                    Services => &mut m.units.query,
                    Logs => &mut m.log.query_text,
                    _ => return,
                };
                if op == Op::Filter {
                    d.edit(Watch(op), vec![filter.clone()]);
                    return;
                }
                *filter = if op == Op::Clear {
                    String::new()
                } else {
                    d.edit[0].trim().chars().take(100).collect()
                };
                match page {
                    Docker => m.docker.reset(),
                    Services => m.units.reset(),
                    _ => m.log.refilter(),
                }
            }
            Op::ShowLogs | Op::Journal => {
                d.go(Logs);
                if m.freebsd {
                    m.log.select(Source::Messages, "/var/log/messages".into());
                } else {
                    m.log.select(Source::Journal, tr!("Журнал системы").into());
                }
            }
            Op::Auth if m.freebsd && page == Logs => {
                m.log.select(Source::Auth, "/var/log/auth.log".into());
            }
            Op::InspectLogs => {
                if let Some((source, name)) = m.selected(page) {
                    if m.freebsd {
                        m.log.select(Source::Messages, "/var/log/messages".into());
                    } else {
                        m.log.select(source, name);
                    }
                    d.go(Logs);
                }
            }
            Op::Details => {
                if let Some(mut info) = m.details(page) {
                    if let Some((source, _)) = m.selected(page)
                        && let Some(details) = t.recovery.detail(&source)
                    {
                        info += &format!("\n\n{details}");
                    }
                    dialog(
                        self.hwnd,
                        &info,
                        windows::Win32::UI::WindowsAndMessaging::MB_ICONINFORMATION,
                    );
                }
            }
            Op::Stats | Op::Change(_)
                if !m.pending && !t.recovery.running() && !t.shell.running() =>
            {
                let req = if let Op::Change(action) = op {
                    let Some((source, name)) = m.selected(page) else {
                        return;
                    };
                    let verb = match action {
                        Action::Start => tr!("Запустить"),
                        Action::Stop => tr!("Остановить"),
                        Action::Restart => tr!("Перезапустить"),
                    };
                    let target = match &source {
                        Source::Docker(id) => tr!(format!("контейнер «{name}»\nID  {id}")),
                        _ => tr!(format!("службу «{name}»")),
                    };
                    let confirm = tr!(format!(
                        "{verb} {target}?\n\nСеанс   {endpoint}\n\nЭто изменит состояние на сервере и может прервать работу сервиса."
                    ));
                    if dialog(
                        self.hwnd,
                        &confirm,
                        MB_YESNO | MB_DEFBUTTON2 | MB_ICONWARNING,
                    ) != IDYES
                    {
                        return;
                    }
                    Request::Change(source, action)
                } else {
                    if m.freebsd {
                        return;
                    }
                    Request::Stats
                };
                m.notice_view = Monitor::view(page);
                m.pending = s.monitor.request(req);
                m.notice = if m.pending {
                    tr!("Ожидание ответа…")
                } else {
                    tr!("Канал занят. Повторите действие.")
                }
                .into();
            }
            _ if page == Logs => m.log.action(op, self.hwnd, logs::layout(area, d.compact).1),
            _ if page == Docker => m.docker.action(op, inventory::layout(area, true).2),
            _ if page == Services => m.units.action(op, inventory::layout(area, false).2),
            _ => {}
        }
    }
}

fn panel(b: Rect) -> Rect {
    b.inset(if b.h > 700. { 18. } else { 10. })
}
fn content(b: Rect) -> Rect {
    let r = panel(b);
    rect(r.x, r.y + 122., r.w, r.h - 122.)
}
impl Frame<'_> {
    pub(super) fn monitor(&self, b: Rect) {
        let t = &self.app.tabs[self.app.current];
        let m = &t.monitor;
        let (c, p) = (self.c, &self.p);
        let r = panel(b);
        let (x, y, w) = (r.x, r.y, r.w);
        let end = x + w;
        let page = self.d.page;
        if !t.has_terminal() {
            c.center(
                rect(x, y + r.h * 0.4, w, 44.),
                tr!("Для мониторинга нужен сеанс SSH"),
                Font::Title,
                p.ink,
            );
            self.button(
                rect(x + w / 2. - 99., y + r.h * 0.4 + 60., 198., 45.),
                Go(Terminal),
                tr!("Открыть терминал"),
                "terminal",
                true,
            );
            return;
        }
        let icon = rect(x, y + 3., 50., 50.);
        c.shape(icon, 3, 3, 1., p.fg);
        self.session_mark(icon, "space_dashboard", 25.);
        let projects = w > 940.;
        let setup_w = if m.freebsd {
            0.
        } else if w > 690. {
            165.
        } else {
            72.
        };
        let width = 326. + setup_w + if projects { 122. } else { 0. };
        let title = if page == History {
            tr!("История")
        } else if m.freebsd {
            "FreeBSD"
        } else {
            tr!("Мониторинг")
        };
        c.label(
            rect(x + 62., y, w - width - 64., 31.),
            title,
            Font::Heading,
            p.ink,
        );
        let error = m.error(page);
        let host = if error.is_empty() {
            tr!(format!(
                "{}   ·   {}",
                t.title(),
                if m.enabled || m.group {
                    "Опрос включён"
                } else {
                    "По запросу"
                }
            ))
        } else {
            error.into()
        };
        c.label(
            rect(x + 62., y + 31., w - width - 64., 26.),
            &host,
            Font::Caption,
            if error.is_empty() { p.sub } else { p.fg },
        );
        if !error.is_empty() {
            self.bind(
                rect(x + 62., y + 30., w - width - 64., 27.),
                Watch(Op::Error),
            );
        }
        let top = y + 9.;
        if !m.freebsd {
            self.button(
                rect(end - 319. - setup_w, top, setup_w - 6., 39.),
                Journal(journal::Command::Setup),
                if w > 690. { "24/7 · Telegram" } else { "24/7" },
                "",
                false,
            );
        }
        if projects {
            self.button(
                rect(end - 441. - setup_w, top, 115., 39.),
                Go(Projects),
                tr!("Проекты"),
                "folder",
                false,
            );
        }
        self.button(
            rect(end - 312., top, 42., 39.),
            Go(Terminal),
            "",
            "terminal",
            false,
        );
        self.button(
            rect(end - 264., top, 42., 39.),
            Watch(Op::Refresh),
            "",
            "sync",
            false,
        );
        self.button(
            rect(end - 215., top, 70., 39.),
            Watch(Op::Interval),
            &tr!(format!("{} с", SECONDS[m.interval])),
            "",
            false,
        );
        self.button(
            rect(end - 139., top, 139., 39.),
            Watch(Op::Run),
            if m.enabled || m.group {
                tr!("Пауза")
            } else {
                tr!("Автоопрос")
            },
            if m.enabled || m.group {
                "pause"
            } else {
                "play_arrow"
            },
            !m.enabled && !m.group,
        );
        let tabs = [Overview, Processes, Docker, Services, Logs, History];
        let selected = tabs.iter().position(|v| *v == page).unwrap_or_default();
        self.segments(
            rect(x, y + 70., w, 39.),
            &[
                tr!("Обзор"),
                tr!("Процессы"),
                if m.freebsd {
                    "Jails"
                } else {
                    tr!("Контейнеры")
                },
                if m.freebsd {
                    "rc.d"
                } else {
                    tr!("Службы")
                },
                tr!("Логи"),
                tr!("История"),
            ],
            selected,
            |i| Go([Overview, Processes, Docker, Services, Logs, History][i]),
        );
        let area = content(b);
        match page {
            Docker | Services => self.inventory(area, m, page),
            Logs => self.logs(area, &m.log),
            _ => self.overview(area),
        }
    }
    fn filter(&self, r: Rect, text: &str, hint: &str) {
        self.c.fill(r, 19., self.p.high);
        self.c
            .symbol("search", rect(r.x + 8., r.y, 26., r.h), 19., self.p.sub);
        self.c.label(
            rect(r.x + 40., r.y, r.w - 82., r.h),
            if text.is_empty() { hint } else { text },
            Font::Heavy,
            if text.is_empty() {
                self.p.sub
            } else {
                self.p.ink
            },
        );
        self.bind(r, Watch(Op::Filter));
        if !text.is_empty() {
            self.ib(
                r.x + r.w - 38.,
                r.y + (r.h - 36.) / 2.,
                Watch(Op::Clear),
                "close",
            );
        }
    }
}
