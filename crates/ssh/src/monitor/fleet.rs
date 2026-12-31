//! One-shot, read-only collection. No terminal, shell profile, or enrollment.
use super::{Events, Platform, Ssh, collector, metrics, mpsc, read_metrics, sleep, timeout};
use crate::{Login, Method, authentication, connection, sftp::publish::pin};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, SystemTime},
};
use tokio::sync::oneshot;
use veyra_i18n::tr;

const SECOND: Duration = Duration::from_secs(1);
type Reply = Result<Snapshot, &'static str>;

pub struct Snapshot {
    pub previous: metrics::Sample,
    pub current: metrics::Sample,
    pub taken: SystemTime,
    pub history: Option<Result<Vec<collector::Reading>, ()>>,
}

async fn read(ssh: &Ssh, since: Option<u64>, os: &Platform<'_>) -> Reply {
    let metric = || read_metrics(ssh, os);
    let previous = metric().await.map_err(|_| tr!("Нет данных мониторинга"))?;
    sleep(SECOND).await;
    let current = metric().await.map_err(|_| tr!("Нет второго замера"))?;
    let taken = SystemTime::now();
    let history = if let Some(ms) = since
        && os.bsd.get() == Some(&false)
    {
        let sync = collector::run(ssh, collector::Action::Sync(ms), None);
        Some(match timeout(SECOND * 7, sync).await {
            Ok(Ok(snapshot)) => Ok(snapshot.rows),
            _ => Err(()),
        })
    } else {
        None
    };
    Ok(Snapshot {
        previous,
        current,
        taken,
        history,
    })
}

// Independent from the interactive monitor's plan, queue and business events.
struct Request {
    since: Option<u64>,
    reply: oneshot::Sender<Reply>,
}
#[derive(Clone)]
pub struct Link(mpsc::Sender<Request>);
pub(crate) struct Queue(mpsc::Receiver<Request>);

pub(super) fn pair() -> (Link, Queue) {
    let (tx, rx) = mpsc::channel(1);
    (Link(tx), Queue(rx))
}
impl Queue {
    pub(crate) async fn run(self, ssh: &Ssh) {
        self.run_with_platform(ssh, &Platform::new(None)).await;
    }
    pub(super) async fn run_with_platform(mut self, ssh: &Ssh, os: &Platform<'_>) {
        while let Some(mut req) = self.0.recv().await {
            tokio::select! {
                biased;
                _ = req.reply.closed() => {},
                value = read(ssh, req.since,os) => {let _ = req.reply.send(value);}
            }
        }
    }
}

async fn temporary(mut login: Login, since: Option<u64>) -> Reply {
    login.validate().map_err(|_| tr!("Проверьте профиль SSH"))?;
    let expected = pin(&login).map_err(|_| tr!("Подтвердите ключ в SSH"))?;
    if let Some(jump) = &mut login.jump {
        jump.fingerprint = Some(pin(&jump.login).map_err(|_| tr!("Проверьте ключ шлюза"))?);
    }
    if login.method == Method::Interactive
        || login
            .jump
            .as_ref()
            .is_some_and(|j| j.login.method == Method::Interactive)
    {
        return Err(tr!("Нужен ручной вход"));
    }
    // Never approve a new host key or an interactive challenge in the background.
    let events = Events {
        tx: std::sync::mpsc::sync_channel(0).0,
        wake: Arc::new(|| {}),
        pending: Default::default(),
    };
    let mut conn = connection::dial(&mut login, &events, Some(expected))
        .await
        .map_err(|_| tr!("Проверьте SSH и ключ хоста"))?;
    authentication::authenticate(&mut login, &mut conn.ssh, &events, false)
        .await
        .map_err(|_| tr!("Ошибка входа по SSH"))?;
    drop(login);
    let result = read(&conn.ssh, since, &Platform::new(None)).await;
    let _ = timeout(
        SECOND,
        conn.ssh
            .disconnect(russh::Disconnect::ByApplication, "", ""),
    )
    .await;
    result
}

pub enum Target {
    Open(Link),
    Temporary(Box<Login>),
}

impl Target {
    /// Called only on a background worker. Dropping this private runtime also
    /// releases the temporary transport and jump tunnel on timeout or cancel.
    pub fn collect(self, since: Option<u64>, stop: &AtomicBool) -> Reply {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|_| tr!("Нет ресурсов для SSH"))?;
        let task = async {
            match self {
                Self::Open(link) => {
                    let (reply, rx) = oneshot::channel();
                    link.0
                        .try_send(Request { since, reply })
                        .map_err(|_| tr!("Сеанс занят или закрыт"))?;
                    rx.await.map_err(|_| tr!("Сеанс завершён"))?
                }
                Self::Temporary(login) => temporary(*login, since).await,
            }
        };
        let result = runtime.block_on(async {
            tokio::select! {
                biased;
                _ = async { while !stop.load(Ordering::Relaxed) { sleep(Duration::from_millis(150)).await; } } => Err(tr!("Сбор остановлен")),
                result = timeout(SECOND * 25, task) => result.unwrap_or(Err(tr!("Время ожидания истекло"))),
            }
        });
        runtime.shutdown_timeout(Duration::from_millis(100));
        result
    }
}
