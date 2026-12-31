use veyra_i18n::tr;
pub mod agent;
mod authentication;
pub mod authkey;
mod connection;
mod proxy;
pub use proxy::{Proxy, ProxyKind};
mod continuity;
mod directory;
pub use directory::Directory;
mod enroll;
pub mod monitor;
pub mod routes;
pub mod sftp;
pub use sftp::publish_site;
mod trust;
mod x11;
pub use continuity::Tmux;
use continuity::{Start, Transport};
#[cfg(windows)]
pub use x11::bundled::finish_x11;

use anyhow::{Context, Result, bail, ensure};
use russh::ChannelMsg;
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc as stdq,
    },
    time::Duration,
};
use tokio::{
    sync::{mpsc, oneshot},
    time::timeout,
};
use zeroize::Zeroizing;

#[derive(Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize, Debug)]
pub enum Method {
    #[default]
    Form,
    Agent,
    Interactive,
}

pub struct Jump {
    pub login: Box<Login>,
    pub fingerprint: Option<String>,
}

pub struct Login {
    pub method: Method,
    pub jump: Option<Jump>,
    pub proxy: Option<Proxy>,
    pub host: String,
    pub port: u16,
    pub user: String,
    pub secret: Zeroizing<String>,
    pub key: Option<PathBuf>,
    pub pins: PathBuf,
    pub files_only: bool,
}

impl Login {
    pub fn validate(&self) -> Result<()> {
        tr!(ensure!(
            !self.host.is_empty()
                && self
                    .host
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || ".-_:".contains(c)),
            "Укажите IP-адрес или имя сервера без протокола"
        ));
        tr!(ensure!(self.port > 0, "Порт должен быть от 1 до 65535"));
        tr!(ensure!(
            !self.user.is_empty() && !self.user.contains(char::is_whitespace),
            "Укажите пользователя"
        ));
        tr!(ensure!(
            self.method != Method::Form || self.key.is_some() || !self.secret.is_empty(),
            "Введите пароль"
        ));
        tr!(ensure!(
            self.method == Method::Form || (self.key.is_none() && self.secret.is_empty()),
            "Лишние данные для выбранного способа входа"
        ));
        if let Some(proxy) = &self.proxy {
            ensure!(
                proxy.valid() && self.jump.is_none(),
                tr!("Проверьте адрес сервера и параметры прокси.")
            );
        }
        if let Some(jump) = &self.jump {
            let gateway = &jump.login;
            tr!(ensure!(
                gateway.jump.is_none() && gateway.proxy.is_none(),
                "Вложенные шлюзы не поддерживаются"
            ));
            tr!(ensure!(
                self.port != gateway.port || !self.host.eq_ignore_ascii_case(&gateway.host),
                "Шлюз не может совпадать с сервером"
            ));
            gateway.validate()?;
        }
        Ok(())
    }
}

pub enum Event {
    Challenge {
        message: String,
        reply: oneshot::Sender<Option<Zeroizing<String>>>,
    },
    Verify {
        gateway: bool,
        address: String,
        fingerprint: String,
        reply: oneshot::Sender<bool>,
    },
    Enrollment(&'static str),
    ConfirmKey {
        path: PathBuf,
        reply: oneshot::Sender<bool>,
    },
    Ready {
        gateway: Option<String>,
        fingerprint: String,
        tmux: bool,
    },
    Monitor(monitor::Update),
    Route(routes::Update),
    Files(sftp::Update),
    Output(Vec<u8>),
    Directory(u64, Directory),
    Lost(String),
    Closed(Option<String>),
}
pub enum Input {
    Data(Vec<u8>),
    Resize(u32, u32),
}

#[derive(Clone)]
struct Events {
    tx: stdq::SyncSender<Event>,
    wake: Arc<dyn Fn() + Send + Sync>,
    pending: Arc<AtomicBool>,
}
impl Events {
    fn send(&self, event: Event) -> Result<()> {
        self.tx
            .send(event)
            .map_err(|_| tr!(anyhow::anyhow!("Клиент закрыт")))?;
        self.notify();
        Ok(())
    }
    fn notify(&self) {
        if !self.pending.swap(true, Ordering::AcqRel) {
            (self.wake)();
        }
    }
    async fn post(&self, mut event: Event) -> Result<()> {
        loop {
            match self.tx.try_send(event) {
                Ok(()) => {
                    self.notify();
                    return Ok(());
                }
                Err(stdq::TrySendError::Disconnected(_)) => tr!(bail!("Клиент закрыт")),
                Err(stdq::TrySendError::Full(value)) => event = value,
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }
}
pub struct Session {
    pub monitor: monitor::Handle,
    input: mpsc::Sender<Input>,
    files: mpsc::Sender<sftp::Request>,
    directory: tokio::sync::watch::Sender<u64>,
    routes: mpsc::Sender<routes::Request>,
    events: stdq::Receiver<Event>,
    _cancel: oneshot::Sender<()>,
    pending: Arc<AtomicBool>,
}
impl Session {
    pub fn open(
        login: Login,
        size: (u32, u32),
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Result<Self> {
        Self::open_with(login, size, None, wake)
    }

    pub fn open_with(
        login: Login,
        size: (u32, u32),
        tmux: Option<Tmux>,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Result<Self> {
        login.validate()?;
        Self::start(Start::New(login, None, tmux, false), size, wake)
    }

    pub fn open_x11(
        login: Login,
        size: (u32, u32),
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Result<Self> {
        login.validate()?;
        ensure!(!login.files_only, "X11 requires SSH");
        Self::start(Start::New(login, None, None, true), size, wake)
    }

    pub fn resume(
        load: impl FnOnce() -> Result<Login, String> + Send + 'static,
        size: (u32, u32),
        tmux: Option<Tmux>,
        fingerprint: String,
        delay: Duration,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Result<Self> {
        tr!(ensure!(
            !fingerprint.is_empty(),
            "Нет отпечатка исходного сервера"
        ));
        Self::start(
            Start::Resume {
                load: Box::new(load),
                tmux,
                fingerprint,
                delay,
            },
            size,
            wake,
        )
    }

    pub fn open_enrolling(
        login: Login,
        size: (u32, u32),
        generate: impl FnOnce() -> Result<(PathBuf, Zeroizing<String>, String), String> + Send + 'static,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Result<Self> {
        tr!(ensure!(
            login.method == Method::Form
                && login.jump.is_none()
                && login.proxy.is_none()
                && login.key.is_none()
                && !login.files_only,
            "Установить ключ можно только при входе в терминал по паролю"
        ));
        login.validate()?;
        Self::start(
            Start::New(login, Some(Box::new(generate)), None, false),
            size,
            wake,
        )
    }

    fn start(
        start: Start,
        size: (u32, u32),
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Result<Self> {
        let tmux_name = match &start {
            Start::New(_, _, id, _) | Start::Resume { tmux: id, .. } => *id,
        };
        let (directory, dir_rx) = tokio::sync::watch::channel(0);
        let (monitor, watch) = monitor::pair();
        let (tx, events) = stdq::sync_channel(64);
        let (input, rx) = mpsc::channel(256);
        let (files, file_rx) = mpsc::channel(8);
        let (routes, route_rx) = mpsc::channel(16);
        let (stop, mut cancel) = oneshot::channel();
        let pending = Arc::new(AtomicBool::new(false));
        let out = Events {
            pending: pending.clone(),
            tx,
            wake: Arc::new(wake),
        };
        std::thread::Builder::new()
            .name("ssh".into())
            .spawn(move || {
                let result = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(anyhow::Error::from)
                    .and_then(|rt| {
                        rt.block_on(Box::pin(async {
                            let connected = Box::pin(connection::open(
                                start, size, &out, &mut cancel,
                            ))
                            .await?;
                            tokio::select! {
                                _=cancel=>Ok(()),
                                result=Box::pin(serve(connected,rx,file_rx,route_rx,watch,(tmux_name,dir_rx),&out))=>result,
                            }
                        }))
                    });
                let event = match result {
                    Err(e) if e.is::<Transport>() => Event::Lost(format!("{e:#}")),
                    Err(e) => Event::Closed(Some(format!("{e:#}"))),
                    Ok(()) => Event::Closed(None),
                };
                let _ = out.send(event);
            })?;
        Ok(Self {
            monitor,
            input,
            files,
            routes,
            directory,
            events,
            _cancel: stop,
            pending,
        })
    }
    pub fn next_event(&self) -> Option<Event> {
        self.pending.store(false, Ordering::Release);
        self.events.try_recv().ok()
    }
    pub fn files(&self, req: sftp::Request) -> bool {
        self.files.try_send(req).is_ok()
    }
    pub fn route(&self, req: routes::Request) -> bool {
        self.routes.try_send(req).is_ok()
    }
    pub fn send(&self, input: Input) -> bool {
        self.input.try_send(input).is_ok()
    }
    pub fn directory(&self, sequence: u64) {
        self.directory.send_replace(sequence);
    }
    pub fn ended(&self) -> bool {
        self.input.is_closed()
    }
}

async fn serve(
    connected: connection::Connection,
    mut input: mpsc::Receiver<Input>,
    files: mpsc::Receiver<sftp::Request>,
    routes: mpsc::Receiver<routes::Request>,
    watch: monitor::Worker,
    (tmux_name, dir_rx): (Option<Tmux>, tokio::sync::watch::Receiver<u64>),
    out: &Events,
) -> Result<()> {
    let connection::Connection {
        ssh,
        channel,
        gateway,
        mut disconnected,
        store,
        fingerprint,
        tmux,
        grant: _x11_session,
        ..
    } = connected;
    let jump_pin = gateway.as_ref().map(|(_, pin)| pin.clone());
    let routing = routes::serve(&ssh, routes, out);
    tokio::pin!(routing);
    let Some(channel) = channel else {
        let session = timeout(Duration::from_secs(15), sftp::subsystem(&ssh))
            .await
            .context(tr!("Нет ответа SFTP"))??;
        out.post(Event::Ready {
            gateway: jump_pin,
            fingerprint,
            tmux: false,
        })
        .await?;
        tokio::select! {
            result = &mut disconnected => return continuity::disconnected(result),
            _ = &mut routing => {},
            _ = watch.fleet.run(&ssh) => {},
            _ = sftp::serve(&ssh, files, out, store, Some(Arc::new(session))) => {
                if ssh.is_closed() {
                    return continuity::disconnected(disconnected.await);
                }
            }
        }
        return Ok(());
    };
    out.post(Event::Ready {
        gateway: jump_pin,
        fingerprint,
        tmux,
    })
    .await?;
    let tracking = directory::serve(&ssh, tmux_name.filter(|_| tmux), dir_rx, out);
    tokio::pin!(tracking);
    let observing = watch.run(&ssh, out);
    tokio::pin!(observing);
    let worker = sftp::serve(&ssh, files, out, store, None);
    tokio::pin!(worker);
    // A write can be waiting for remote channel window credit even after
    // the socket dies. Poll reads and disconnects independently. Keep the
    // writer alive across reads so a partial paste is never retried.
    let (mut reader, writer) = channel.split();
    let writing = async {
        while let Some(cmd) = input.recv().await {
            timeout(Duration::from_secs(90), async {
                match cmd {
                    Input::Data(bytes) => writer.data_bytes(bytes).await,
                    Input::Resize(w, h) => writer.window_change(w, h, 0, 0).await,
                }
            })
            .await
            .context(Transport)?
            .context(Transport)?;
        }
        Ok(())
    };
    let reading = async {
        while let Some(msg) = reader.wait().await {
            match msg {
                ChannelMsg::Data { data } | ChannelMsg::ExtendedData { data, .. } => {
                    out.post(Event::Output(data.to_vec())).await?;
                }
                ChannelMsg::Close | ChannelMsg::Eof => return Ok(true),
                _ => {}
            }
        }
        Ok::<_, anyhow::Error>(false)
    };
    tokio::select! {
        // A queued EOF wins over a simultaneous socket close. An intentional
        // logout must not start a fresh shell.
        biased;
        result = reading => {
            if !result? {
                return continuity::disconnected(disconnected.await);
            }
        }
        result = &mut disconnected => return continuity::disconnected(result),
        result = writing => return result,
        _ = &mut worker => {
            if ssh.is_closed() {
                return continuity::disconnected(disconnected.await);
            }
        }
        _ = &mut routing => {},
        _ = &mut observing => {},
        _ = &mut tracking => {},
    }
    Ok(())
}
