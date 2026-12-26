use veyra_i18n::tr;
mod alerts;
mod applications;
pub(super) use applications::AppState;
mod collector;
pub(super) use collector::Collector;
mod report;
pub(super) fn fleet_stamp(ms: u64) -> String {
    report::stamp(ms)
}
mod view;

use super::*;
use crate::{profiles::Profile, toolbox::approve};
use overview::{
    NAMES,
    archive::{Archive, Bucket, RETENTION_MS, STEP_MS},
    value,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::Arc,
    sync::mpsc::{self, Receiver, SyncSender, TryRecvError},
    thread,
    time::{SystemTime, UNIX_EPOCH},
};
use windows::Win32::{
    Foundation::HWND,
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

pub(super) use alerts::Detector;
use report::Report;
use veyra_ssh::monitor::collector::Policy;
pub(crate) const ALERT_TIMER: usize = crate::motion::TIMER + 4;
const PAGE: usize = 6;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Settings {
    pub(super) recording: bool,
    mode: Mode,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
enum Mode {
    Silent,
    Local,
    Windows,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            recording: true,
            mode: Mode::Local,
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Profile(usize),
    Current,
    Setup,
    Period(usize),
    Metric(usize),
    Inspect(usize),
    Refresh,
    Erase,
    Recording,
    Manage,
    Telegram,
    Rules(Policy),
    Service(veyra_ssh::monitor::collector::Action),
    Events,
    Hide,
    Mode(usize),
    Scroll(isize),
    Entry(usize),
    Clear,
}
use Command as C;

#[derive(Clone)]
pub(crate) struct Source {
    pub(super) profile: Arc<Profile>,
    pub(super) roles: Arc<crate::roles::Assignment>,
    role_error: bool,
    file: Archive,
    policy: Policy,
    label: String,
}
impl Source {
    fn from_profile(p: &Profile) -> Option<Self> {
        let dir = PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("Veyra/history");
        let file = Archive::new(&dir, &p.user, &p.host, p.port);
        let assignment = crate::roles::load(&p.user, &p.host, p.port);
        let role_error = assignment.is_err();
        let roles = assignment.unwrap_or_default();
        Some(Self {
            policy: effective(&roles, &file),
            profile: Arc::new(p.clone()),
            role_error,
            roles: Arc::new(roles),
            file,
            label: if p.name.is_empty() {
                p.host.clone()
            } else {
                p.name.clone()
            },
        })
    }
}
pub(super) fn effective(roles: &crate::roles::Assignment, file: &Archive) -> Policy {
    if roles.render {
        Policy::Render
    } else {
        file.alert_policy()
    }
}

impl Monitor {
    pub(crate) fn bind_history(&mut self, profile: &Profile) {
        self.history = Source::from_profile(profile);
        self.apps = Default::default();
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Signal {
    Host(usize),
    Http { port: u16, down: bool },
    Job { stalled: bool },
}

struct Event {
    source: Source,
    ms: u64,
    signal: Signal,
    title: String,
}
struct Sheet {
    managing: bool,
    target: Option<(usize, u64)>,
    source: Source,
    pending: Option<Receiver<std::io::Result<Vec<Bucket>>>>,
    rows: Vec<Bucket>,
    report: Report,
    period: usize,
    metric: usize,
    at: u64,
    error: bool,
}
impl Sheet {
    fn calculate(&mut self) {
        self.report = Report::build(&self.rows, self.at, self.period, self.metric)
    }
}
enum Job {
    Import(collector::Import),
    Sample(Archive, u64, [Option<f32>; 7]),
    Read(
        Archive,
        u64,
        bool,
        mpsc::Sender<std::io::Result<Vec<Bucket>>>,
    ),
}

struct Worker {
    tx: Option<SyncSender<Job>>,
    task: Option<thread::JoinHandle<()>>,
    failed: Receiver<()>,
}
impl Worker {
    fn start(wake: impl Fn() + Send + 'static) -> std::io::Result<Self> {
        let (send, recv) = mpsc::sync_channel(64);
        let (errors, failed) = mpsc::sync_channel(1);
        let task = thread::Builder::new()
            .name("history".into())
            .stack_size(512 * 1024)
            .spawn(move || {
                for job in recv {
                    match job {
                        Job::Import(import) => {
                            import.finish();
                            wake();
                        }
                        Job::Sample(file, ms, values) => {
                            if file.record(ms, values).is_err() && errors.try_send(()).is_ok() {
                                wake();
                            }
                        }
                        Job::Read(file, at, clear, reply) => {
                            let result = if clear {
                                file.clear().and_then(|_| {
                                    if file.cursor().is_some() {
                                        file.set_cursor(Some(at))?;
                                    }
                                    Ok(vec![])
                                })
                            } else {
                                file.read(at, RETENTION_MS)
                            };
                            if reply.send(result).is_ok() {
                                wake();
                            }
                        }
                    }
                }
            })?;
        Ok(Self {
            tx: Some(send),
            task: Some(task),
            failed,
        })
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.tx.take();
        if let Some(task) = self.task.take() {
            let _ = task.join();
        }
    }
}

#[derive(Default)]
pub(crate) struct Center {
    worker: Option<Worker>,
    sheet: Option<Box<Sheet>>,
    events: VecDeque<Event>,
    unread: bool,
    banner: bool,
    offset: usize,
    failed: bool,
    native_icon: bool,
}
impl Center {
    pub(super) fn fleet_events(&self) -> impl Iterator<Item = (&Profile, u64, Signal)> {
        self.events
            .iter()
            .map(|e| (e.source.profile.as_ref(), e.ms, e.signal))
    }

    pub(super) fn unread(&self) -> bool {
        self.unread || self.failed
    }
    pub(super) fn close_archive(&mut self) {
        self.sheet = None;
    }
    pub(super) fn key(&self, k: VIRTUAL_KEY, archive: bool) -> Option<C> {
        if archive {
            let s = self.sheet.as_ref()?;
            return Some(match k {
                VK_RIGHT => C::Period((s.period + 1) % 3),
                VK_LEFT => C::Period((s.period + 2) % 3),
                VK_F5 => C::Refresh,
                _ if (VK_1.0..=VK_7.0).contains(&k.0) => C::Metric((k.0 - VK_1.0) as usize),
                _ => return None,
            });
        }
        match k {
            VK_PRIOR => Some(C::Scroll(-(PAGE as isize))),
            VK_NEXT => Some(C::Scroll(PAGE as isize)),
            _ => None,
        }
    }
}

pub(super) fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

impl Workspace {
    fn submit_history(&mut self, job: Job) -> bool {
        if self.alerts.worker.is_none() {
            self.alerts.worker = Worker::start(self.wake_network()).ok();
        }
        let sent = self
            .alerts
            .worker
            .as_ref()
            .and_then(|w| w.tx.as_ref())
            .is_some_and(|tx| tx.try_send(job).is_ok());
        if !sent {
            self.alerts.failed = true;
        }
        sent
    }
    pub(super) fn record_history(&mut self, i: usize) {
        let t = &mut self.tabs[i];
        let m = &mut t.monitor;
        if t.files_only || m.collecting {
            return;
        }
        let Some(mut source) = m.history.clone() else {
            return;
        };
        if let Some(p) = &t.selected
            && t.view.account == format!("{}@{}", p.user, p.host)
            && t.view.endpoint == format!("{} · {}", p.host, p.port)
        {
            source.label.clone_from(&p.name);
        }
        let Some((ms, gap, values)) = m.trends.reading() else {
            return;
        };
        let settings = self.desk.notifications;
        let signals = m.detector.push(source.policy, gap, values);
        if settings.recording {
            self.submit_history(Job::Sample(source.file.clone(), ms, values));
        }
        if settings.mode != Mode::Silent {
            for (metric, title) in signals {
                let event = Event {
                    source: source.clone(),
                    ms,
                    signal: Signal::Host(metric),
                    title,
                };
                if self.alerts.post(event, self.hwnd, settings.mode)
                    && self.desk.panel == Some(Panel::Events)
                {
                    self.alerts.unread = false;
                }
            }
        }
    }
    fn show_archive(&mut self, mut source: Source, metric: usize) {
        if let Some(current) = Source::from_profile(&source.profile) {
            source.roles = current.roles;
            source.role_error = current.role_error;
        }
        source.policy = effective(&source.roles, &source.file);
        self.alerts.sheet = Some(Box::new(Sheet {
            managing: false,
            target: None,
            source,
            pending: None,
            rows: Vec::new(),
            report: Report::default(),
            period: 0,
            metric,
            at: 0,
            error: false,
        }));
        self.refresh_history();
    }
    fn refresh_history(&mut self) {
        self.read_archive(false);
        if let Some(i) = self.collector_tab() {
            self.sync_collector(i);
        }
    }
    fn read_archive(&mut self, clear: bool) {
        let Some(s) = self.alerts.sheet.as_mut() else {
            return;
        };
        self.desk.panel = Some(Panel::Archive);
        if s.pending.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        s.pending = Some(rx);
        s.at = now();
        s.error = false;
        let job = Job::Read(s.source.file.clone(), s.at, clear, tx);
        if !self.submit_history(job) {
            self.poll_archive();
        }
    }
    pub(crate) fn poll_archive(&mut self) {
        self.poll_imports();
        if self
            .alerts
            .worker
            .as_ref()
            .is_some_and(|w| w.failed.try_recv().is_ok())
        {
            self.alerts.failed = true;
            self.redraw();
        }
        if self.desk.panel == Some(Panel::Editor) && self.desk.kind == Journal(C::Telegram) {
            return;
        }
        if self.desk.panel != Some(Panel::Archive) {
            self.alerts.close_archive();
            return;
        }
        let Some(s) = self.alerts.sheet.as_mut() else {
            return;
        };
        let Some(rx) = &s.pending else { return };
        match rx.try_recv() {
            Err(TryRecvError::Empty) => return,
            Ok(Ok(rows)) => {
                s.rows = rows;
                s.calculate();
            }
            _ => s.error = true,
        }
        s.pending = None;
        self.redraw()
    }
    pub(super) fn journal_command(&mut self, cmd: C) {
        match cmd {
            C::Profile(i) => {
                if let Some(source) = self.book.entries.get(i).and_then(Source::from_profile) {
                    self.show_archive(source, 0)
                }
            }
            C::Current | C::Setup => {
                let t = &self.tabs[self.current];
                if let Some(src) = t.monitor.history.clone() {
                    self.show_archive(src, t.monitor.trends.selected_metric());
                    if cmd == C::Setup {
                        self.manage_collector(C::Manage);
                    }
                } else {
                    self.desk.info(tr!("Выберите историю в карточке сервера."))
                }
            }
            C::Hide => self.clear_banner(),
            C::Telegram | C::Manage | C::Service(_) => self.manage_collector(cmd),
            C::Rules(policy) => {
                let Some(sheet) = self.alerts.sheet.as_mut().filter(|s| s.managing) else {
                    return;
                };
                self.desk.panel = Some(Panel::Archive);
                if sheet.source.roles.render {
                    return;
                }
                if sheet.source.file.set_alert_policy(policy).is_err() {
                    self.desk
                        .info(tr!("Не удалось сохранить правила уведомлений на этом ПК."));
                    return;
                }
                sheet.source.policy = policy;
                for t in &mut self.tabs {
                    if let Some(src) = &mut t.monitor.history
                        && src.file == sheet.source.file
                    {
                        src.policy = policy;
                    }
                }
            }
            C::Refresh => self.refresh_history(),
            C::Erase => {
                self.desk.panel = Some(Panel::Archive);
                if let Some(s) = self.alerts.sheet.as_ref()
                    && s.pending.is_none()
                    && approve(
                        self.hwnd,
                        &tr!(format!(
                            "Очистить локальную историю «{}» для всех профилей с этим логином, адресом и портом? На сервере данные сохранятся. Полная синхронизация может вернуть их.",
                            s.source.label
                        )),
                    )
                {
                    self.read_archive(true);
                }
            }
            C::Period(_) | C::Metric(_) | C::Inspect(_) | C::Recording => {
                let Some(s) = self.alerts.sheet.as_mut() else {
                    return;
                };
                self.desk.panel = Some(Panel::Archive);
                match cmd {
                    C::Period(k) => s.period = k,
                    C::Metric(k) => s.metric = k,
                    C::Recording => {
                        self.desk.notifications.recording = !self.desk.notifications.recording;
                        self.save_preferences();
                        return;
                    }
                    _ => return,
                }
                s.calculate()
            }
            C::Entry(i) => {
                if let Some(e) = self.alerts.events.get(i) {
                    match e.signal {
                        Signal::Host(metric) => self.show_archive(e.source.clone(), metric),
                        _ => self.desk.info(&format!("{} · {}", e.source.label, e.title)),
                    }
                }
            }
            C::Events | C::Clear | C::Scroll(_) | C::Mode(_) => {
                self.desk.panel = Some(Panel::Events);
                self.clear_banner();
                let a = &mut self.alerts;
                a.unread = false;
                match cmd {
                    C::Scroll(step) => {
                        a.offset = a
                            .offset
                            .saturating_add_signed(step)
                            .min(a.events.len().saturating_sub(PAGE))
                    }
                    C::Mode(index) => {
                        self.desk.notifications.mode =
                            [Mode::Silent, Mode::Local, Mode::Windows][index];
                        self.save_preferences()
                    }
                    C::Clear => {
                        a.failed = false;
                        a.events.clear();
                        a.offset = 0;
                    }
                    _ => a.offset = 0,
                }
            }
        }
    }
}
