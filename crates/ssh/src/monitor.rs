use veyra_i18n::tr;
pub mod apps;
pub mod collector;
pub mod evidence;
mod feed;
pub mod fleet;
mod inventory;
pub mod metrics;
pub mod remedy;
pub mod services;
pub mod shell;

use super::{Event, Events, trust};
use anyhow::{Context, Result, bail, ensure};
use russh::{Channel, ChannelMsg, Sig, client};
use services::{Action, Source};
use std::time::Duration;
use tokio::{
    sync::{mpsc, watch},
    time::{Instant, sleep, sleep_until, timeout},
};

type Ssh = client::Handle<trust::Verifier>;
type Reply<T> = Result<T, String>;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum View {
    #[default]
    Idle,
    Summary,
    Processes,
    Docker,
    Kubernetes,
    Services,
    Diagnosis,
}
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct Plan {
    pub view: View,
    pub seconds: u64,
    pub refresh: u64,
    pub checks: apps::Checks,
}
#[derive(Clone, PartialEq, Eq)]
pub struct LogQuery {
    pub id: u64,
    pub source: Source,
    pub follow: bool,
    pub priority: Option<u8>,
}
pub enum Request {
    Ports,
    Collector(collector::Action),
    Telegram(collector::Telegram),
    Stats,
    Change(Source, Action),
    Inspect(u64, evidence::Probe),
    Remedy(u64, remedy::Step),
    /// Only after the user approves this exact command for this session.
    Shell(u64, shell::Command),
    Tool(u64, shell::Task),
}
pub enum Update {
    FreeBsd(bool),
    Ports(Reply<Vec<(u16, u64, u64)>>),
    Apps(apps::Checks, apps::Sample),
    Collector(Reply<collector::Snapshot>),
    Sample(Reply<metrics::Sample>),
    Processes(Reply<Vec<metrics::Process>>),
    Docker(Reply<Vec<services::Container>>),
    Services(Reply<Vec<services::Unit>>),
    Diagnosed(u64),
    Stats(Reply<Vec<services::Stats>>),
    Changed(Source, Reply<()>),
    Inspected(u64, Box<evidence::Finding>),
    Remedied(u64, remedy::Outcome),
    Shell(u64, shell::Output),
    Tool(u64, shell::Output),
    Lines(u64, Vec<String>, usize, tokio::sync::OwnedSemaphorePermit),
    End(u64, Reply<()>),
}

pub struct Handle {
    pub fleet: fleet::Link,
    plan: watch::Sender<Plan>,
    feed: watch::Sender<Option<LogQuery>>,
    requests: mpsc::Sender<Request>,
}
impl Handle {
    pub fn set(&self, plan: Plan, feed: Option<LogQuery>) {
        self.plan.send_if_modified(|old| replace(old, plan));
        self.feed.send_if_modified(|old| replace(old, feed));
    }
    pub fn request(&self, req: Request) -> bool {
        self.requests.try_send(req).is_ok()
    }
}
fn replace<T: PartialEq>(current: &mut T, new: T) -> bool {
    if *current == new {
        return false;
    }
    *current = new;
    true
}
pub(super) struct Worker {
    pub(super) fleet: fleet::Queue,
    plan: watch::Receiver<Plan>,
    feed: watch::Receiver<Option<LogQuery>>,
    requests: mpsc::Receiver<Request>,
}
pub(super) fn pair() -> (Handle, Worker) {
    let (link, queue) = fleet::pair();
    let (plan, a) = watch::channel(Plan::default());
    let (feed, b) = watch::channel(None);
    let (requests, c) = mpsc::channel(1);
    (
        Handle {
            fleet: link,
            plan,
            feed,
            requests,
        },
        Worker {
            fleet: queue,
            plan: a,
            feed: b,
            requests: c,
        },
    )
}

// Detect once per authenticated transport, and only on a monitoring request.
// A failed or cancelled probe is retried rather than cached as Linux.
struct Platform<'a> {
    bsd: tokio::sync::OnceCell<bool>,
    events: Option<&'a Events>,
}
impl<'a> Platform<'a> {
    fn new(events: Option<&'a Events>) -> Self {
        Self {
            bsd: Default::default(),
            events,
        }
    }
    async fn freebsd(&self, ssh: &Ssh) -> Result<bool> {
        self.bsd
            .get_or_try_init(|| async {
                let raw = exec_limit(ssh, "uname -s", 5, 1024, None).await?;
                let bsd = is_freebsd(&raw)?;
                if let Some(out) = self.events {
                    out.post(Event::Monitor(Update::FreeBsd(bsd))).await?;
                }
                Ok(bsd)
            })
            .await
            .copied()
    }
}
fn is_freebsd(raw: &str) -> Result<bool> {
    match raw.trim() {
        "FreeBSD" => Ok(true),
        "Linux" => Ok(false),
        _ => tr!(bail!("Мониторинг поддерживает Linux и FreeBSD")),
    }
}
impl Worker {
    pub async fn run(self, ssh: &Ssh, out: &Events) {
        let checks = self.plan.clone();
        let os = Platform::new(Some(out));
        tokio::select! {
            _=self.fleet.run_with_platform(ssh,&os)=>{},
            _=apps::poll(ssh,out,checks)=>{},
            _=poll(ssh,out,self.plan,&os)=>{},
            _=feed::run(ssh,out,self.feed,&os)=>{},
            _=commands(ssh,out,self.requests,&os)=>{},
        }
    }
}

async fn background(
    ssh: &Ssh,
    os: &Platform<'_>,
    action: collector::Action,
    settings: Option<collector::Telegram>,
) -> Reply<collector::Snapshot> {
    if os.freebsd(ssh).await.map_err(|e| e.to_string())? {
        return Err(tr!("Фоновый сборщик требует Linux с systemd.").into());
    }
    collector::run(ssh, action, settings).await
}

async fn commands(
    ssh: &Ssh,
    out: &Events,
    mut rx: mpsc::Receiver<Request>,
    os: &Platform<'_>,
) -> Result<()> {
    while let Some(req) = rx.recv().await {
        let update = match req {
            Request::Collector(action) => {
                Update::Collector(background(ssh, os, action, None).await)
            }
            Request::Telegram(settings) => Update::Collector(
                background(ssh, os, collector::Action::Configure, Some(settings)).await,
            ),
            Request::Ports => Update::Ports(match os.freebsd(ssh).await {
                Ok(true) => {
                    fetch_script(
                        ssh,
                        include_str!("monitor/freebsd_ports.sh"),
                        inventory::ports,
                    )
                    .await
                }
                Ok(false) => fetch(ssh, inventory::PORTS, inventory::ports).await,
                Err(e) => Err(e.to_string()),
            }),
            Request::Stats => {
                Update::Stats(fetch(ssh, services::STATS, services::parse_stats).await)
            }
            Request::Change(source, action) => {
                let result = async {
                    tr!(ensure!(
                        os.freebsd(ssh).await? == matches!(source, Source::Rc(_)),
                        "Список служб изменился. Обновите его."
                    ));
                    let cmd = services::control(&source, action)?;
                    exec(ssh, &cmd, 35).await?;
                    Ok::<_, anyhow::Error>(())
                }
                .await
                .map_err(|e| format!("{e:#}"));
                Update::Changed(source, result)
            }
            Request::Inspect(id, probe) => {
                Update::Inspected(id, Box::new(evidence::inspect(ssh, probe).await))
            }
            Request::Remedy(id, step) => Update::Remedied(id, remedy::run(ssh, step).await),
            Request::Tool(id, task) => Update::Tool(id, shell::execute(ssh, task).await),
            Request::Shell(id, command) => Update::Shell(id, shell::run(ssh, command).await),
        };
        out.post(Event::Monitor(update)).await?;
    }
    Ok(())
}

async fn fetch_script<T>(ssh: &Ssh, script: &str, parse: fn(&str) -> Result<T>) -> Reply<T> {
    // SSH runs exec via the login shell, which can be csh. Pass POSIX scripts to sh directly.
    exec_limit(
        ssh,
        "exec /bin/sh -s",
        12,
        524288,
        Some(script.replace('\r', "").as_bytes()),
    )
    .await
    .and_then(|s| parse(&s))
    .map_err(|e| format!("{e:#}"))
}
async fn read_metrics(ssh: &Ssh, os: &Platform<'_>) -> Reply<metrics::Sample> {
    if os.freebsd(ssh).await.map_err(|e| e.to_string())? {
        fetch_script(ssh, metrics::FREEBSD_METRICS, metrics::parse_metrics).await
    } else {
        fetch(ssh, metrics::METRICS, metrics::parse_metrics).await
    }
}
async fn sample(ssh: &Ssh, os: &Platform<'_>) -> Update {
    Update::Sample(read_metrics(ssh, os).await)
}

async fn detail(ssh: &Ssh, view: View, os: &Platform<'_>) -> Option<Update> {
    if matches!(view, View::Idle | View::Diagnosis | View::Summary) {
        return None;
    }
    match os.freebsd(ssh).await {
        Ok(true) => {
            return match view {
                View::Processes => Some(Update::Processes(
                    fetch_script(ssh, metrics::FREEBSD_PROCESSES, metrics::parse_processes).await,
                )),
                View::Docker | View::Kubernetes => Some(Update::Docker(
                    fetch(ssh, inventory::JAILS, inventory::jails).await,
                )),
                View::Services => Some(Update::Services(
                    exec(ssh, services::FREEBSD_SERVICES, 40)
                        .await
                        .and_then(|s| services::parse_freebsd_services(&s))
                        .map_err(|e| format!("{e:#}")),
                )),
                _ => None,
            };
        }
        Err(e) => {
            return Some(match view {
                View::Processes => Update::Processes(Err(e.to_string())),
                View::Services => Update::Services(Err(e.to_string())),
                _ => Update::Docker(Err(e.to_string())),
            });
        }
        Ok(false) => {}
    }
    match view {
        View::Processes => Some(Update::Processes(
            fetch(ssh, metrics::PROCESSES, metrics::parse_processes).await,
        )),
        View::Docker => Some(Update::Docker(inventory::local(ssh).await)),
        View::Kubernetes => Some(Update::Docker(
            fetch(ssh, inventory::CLUSTER, inventory::kube).await,
        )),
        View::Services => Some(Update::Services(
            fetch(ssh, services::SERVICES, services::parse_services).await,
        )),
        _ => None,
    }
}

async fn diagnose(
    ssh: &Ssh,
    out: &Events,
    mut rx: watch::Receiver<Plan>,
    refresh: u64,
    os: &Platform<'_>,
) -> Result<()> {
    let first = sample(ssh, os).await;
    let next = Instant::now() + Duration::from_secs(1);
    if rx.has_changed()? {
        return Ok(());
    }
    out.post(Event::Monitor(first)).await?;
    for view in [View::Docker, View::Services] {
        if rx.has_changed()? {
            return Ok(());
        }
        let rows = detail(ssh, view, os).await;
        if rx.has_changed()? {
            return Ok(());
        }
        if let Some(update) = rows {
            out.post(Event::Monitor(update)).await?;
        }
    }
    tokio::select! {
        biased;
        _ = rx.changed() => return Ok(()),
        _ = sleep_until(next) => {}
    }
    let second = sample(ssh, os).await;
    if !rx.has_changed()? {
        out.post(Event::Monitor(second)).await?;
    }
    if !rx.has_changed()? {
        out.post(Event::Monitor(Update::Diagnosed(refresh))).await?;
    }
    Ok(())
}

async fn poll(
    ssh: &Ssh,
    out: &Events,
    mut rx: watch::Receiver<Plan>,
    os: &Platform<'_>,
) -> Result<()> {
    let mut last_detail = None;
    let mut completed = (View::Idle, 0);
    loop {
        let plan = *rx.borrow_and_update();
        let key = (plan.view, plan.refresh);
        let changed = completed != key;
        if plan.view == View::Diagnosis {
            if changed {
                completed = key;
                diagnose(ssh, out, rx.clone(), plan.refresh, os).await?;
            }
            rx.changed().await?;
            continue;
        }
        if plan.seconds > 0 || (changed && plan.view == View::Summary) {
            let result = sample(ssh, os).await;
            if rx.has_changed()? {
                if plan.view == View::Summary {
                    completed = key;
                }
                continue;
            }
            out.post(Event::Monitor(result)).await?;
        }
        // service -e may enumerate hundreds of rc scripts. Manual refresh remains immediate.
        let interval = if plan.view == View::Services && os.bsd.get() == Some(&true) {
            30
        } else {
            5
        };
        let due = last_detail.is_none_or(|t: Instant| t.elapsed() >= Duration::from_secs(interval));
        if changed || (plan.seconds > 0 && due) {
            let rows = detail(ssh, plan.view, os).await;
            if rx.has_changed()? {
                continue;
            }
            completed = key;
            if let Some(update) = rows {
                out.post(Event::Monitor(update)).await?;
                last_detail = Some(Instant::now());
            }
        }
        tokio::select! {
            result=rx.changed()=>result?,
            _=sleep(Duration::from_secs(plan.seconds.clamp(2,60))), if plan.seconds>0=>{}
        }
    }
}

async fn fetch<T>(ssh: &Ssh, command: &str, parse: fn(&str) -> Result<T>) -> Reply<T> {
    exec(ssh, command, 12)
        .await
        .and_then(|s| parse(&s))
        .map_err(|e| format!("{e:#}"))
}

async fn open(ssh: &Ssh, cmd: &str) -> Result<Channel<client::Msg>> {
    timeout(Duration::from_secs(8), async {
        let ch = ssh.channel_open_session().await?;
        ch.exec(true, cmd.as_bytes()).await?;
        Ok(ch)
    })
    .await
    .context(tr!("Нет ответа при открытии канала мониторинга"))?
}

async fn stop(ch: &Channel<client::Msg>) {
    let _ = timeout(Duration::from_secs(1), async {
        let _ = ch.signal(Sig::TERM).await;
        let _ = ch.close().await;
    })
    .await;
}
fn status(code: Option<u32>, stderr: &[u8]) -> Result<()> {
    if code == Some(0) {
        return Ok(());
    }
    if code == Some(124) {
        tr!(bail!("Время потока истекло. Запустите его снова."));
    }
    if !stderr.is_empty() {
        bail!("{}", services::error(&String::from_utf8_lossy(stderr)));
    }
    match code {
        Some(n) => tr!(bail!("Команда завершилась с кодом {n}")),
        None => tr!(bail!("Сервер закрыл канал без кода завершения")),
    }
}

async fn exec(ssh: &Ssh, cmd: &str, seconds: u64) -> Result<String> {
    exec_limit(ssh, cmd, seconds, 524288, None).await
}

async fn exec_limit(
    ssh: &Ssh,
    cmd: &str,
    seconds: u64,
    limit: usize,
    input: Option<&[u8]>,
) -> Result<String> {
    let mut ch = open(ssh, cmd).await?;
    let result = timeout(Duration::from_secs(seconds), async {
        if let Some(data) = input {
            ch.data(data).await?;
            ch.eof().await?;
        }
        let mut bytes = Vec::new();
        let mut err = Vec::new();
        let mut code = None;
        while let Some(msg) = ch.wait().await {
            match msg {
                ChannelMsg::Data { data } => {
                    tr!(ensure!(
                        bytes.len() + data.len() <= limit,
                        "Ответ больше {} КиБ",
                        limit / 1024
                    ));
                    bytes.extend_from_slice(&data);
                }
                ChannelMsg::ExtendedData { data, .. } => {
                    err.extend_from_slice(&data[..data.len().min(4096 - err.len())])
                }
                ChannelMsg::Failure => tr!(bail!("Выполнение команд SSH запрещено")),
                ChannelMsg::ExitStatus { exit_status } => code = Some(exit_status),
                ChannelMsg::Close => break,
                _ => {}
            }
        }
        status(code, &err)?;
        Ok(match String::from_utf8(bytes) {
            Ok(text) => text,
            Err(e) => String::from_utf8_lossy(e.as_bytes()).into_owned(),
        })
    })
    .await
    .context(tr!(
        "Превышено время ожидания. Проверьте состояние на сервере."
    ))
    .and_then(|v| v);
    if result.is_err() {
        stop(&ch).await;
    }
    result
}

#[cfg(test)]
mod platform_tests {
    use super::*;
    #[test]
    fn detect_only_supported_kernels() {
        assert!(is_freebsd("FreeBSD\r\n").unwrap());
        assert!(!is_freebsd("Linux\n").unwrap());
        for other in ["", "OpenBSD", "FreeBSD\nLinux", "Darwin"] {
            assert!(is_freebsd(other).is_err());
        }
    }
}
