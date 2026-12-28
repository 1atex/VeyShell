//! RFB 3.3/3.7/3.8. The GUI only ever borrows one complete desktop.
//! Network reads and backpressure stay on the tab's worker thread.
use std::{
    io,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    sync::{Notify, mpsc},
    time::{Instant, sleep_until, timeout, timeout_at},
};
use zeroize::Zeroizing;

#[cfg(test)]
mod tests;
mod wire;

#[derive(Clone)]
pub struct Frame {
    pub width: u16,
    pub height: u16,
    pub bgra: Vec<u8>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum State {
    Connecting,
    Live,
    Closed,
    ConnectFailed,
    Timeout,
    Unsupported,
    NeedPassword,
    PasswordLength,
    Denied,
    Invalid,
    TooLarge,
    Congested,
}
impl State {
    fn label(self) -> &'static str {
        let (ru, en) = match self {
            Self::Connecting => ("Подключение к VNC…", "Connecting to VNC…"),
            Self::Live => ("VNC · без шифрования", "VNC · unencrypted"),
            Self::Closed => ("VNC отключён", "VNC disconnected"),
            Self::ConnectFailed => ("Нет подключения к VNC", "Could not connect to VNC"),
            Self::Timeout => ("Время ожидания VNC истекло", "VNC timed out"),
            Self::Unsupported => (
                "Неподдерживаемый режим защиты VNC",
                "Unsupported VNC security mode",
            ),
            Self::NeedPassword => ("Нужен пароль VNC", "VNC password required"),
            Self::PasswordLength => (
                "Пароль VNC должен содержать до 8 байт",
                "VNC passwords must fit in 8 bytes",
            ),
            Self::Denied => ("Сервер VNC отклонил вход", "VNC login rejected"),
            Self::Invalid => ("Неверные данные VNC", "Invalid VNC data"),
            Self::TooLarge => (
                "Превышен лимит размера экрана VNC",
                "VNC desktop exceeds size limit",
            ),
            Self::Congested => ("Переполнена очередь ввода VNC", "VNC input queue full"),
        };
        if veyra_i18n::english() { en } else { ru }
    }
}
impl From<io::Error> for State {
    fn from(_: io::Error) -> Self {
        Self::Closed
    }
}

struct Shared {
    state: Mutex<(State, Option<Arc<Frame>>)>,
    stop: Notify,
}

pub struct Vnc {
    shared: Arc<Shared>,
    tx: mpsc::Sender<[u8; 8]>,
}

impl Vnc {
    pub fn connect(
        host: &str,
        port: u16,
        password: Zeroizing<String>,
        wake: impl Fn() + Send + 'static,
    ) -> Self {
        let (tx, mut rx) = mpsc::channel(512);
        let shared = Arc::new(Shared {
            state: Mutex::new((State::Connecting, None)),
            stop: Notify::new(),
        });
        let worker = shared.clone();
        let host = host.to_owned();
        let result = std::thread::Builder::new().name("vnc".into()).spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_io().enable_time().build();
            let state = match runtime {
                Ok(rt) => {
                    let result = rt.block_on(async {
                        tokio::select! {
                            biased;
                            _ = worker.stop.notified() => State::Closed,
                            end = session(&host, port, password, &worker, &mut rx, &wake) => end.err().unwrap_or(State::Closed),
                        }
                    });
                    rt.shutdown_background();
                    result
                }
                Err(_) => State::ConnectFailed,
            };
            let mut view = worker.state.lock().unwrap();
            if view.0 != State::Congested {
                *view = (state, None);
            }
            drop(view);
            wake();
        });
        if result.is_err() {
            shared.state.lock().unwrap().0 = State::ConnectFailed;
        }
        Self { shared, tx }
    }
    pub fn frame(&self) -> Option<Arc<Frame>> {
        self.shared.state.lock().unwrap().1.clone()
    }
    pub fn status(&self) -> &'static str {
        self.shared.state.lock().unwrap().0.label()
    }
    pub fn finished(&self) -> bool {
        !matches!(
            self.shared.state.lock().unwrap().0,
            State::Connecting | State::Live
        )
    }
    fn send(&self, bytes: [u8; 8]) {
        if self.shared.state.lock().unwrap().0 == State::Live
            && matches!(
                self.tx.try_send(bytes),
                Err(mpsc::error::TrySendError::Full(_))
            )
        {
            // Dropping key-up or button-up events can leave a remote modifier stuck.
            *self.shared.state.lock().unwrap() = (State::Congested, None);
            self.shared.stop.notify_one();
        }
    }
    pub fn key(&self, keysym: u32, down: bool) {
        let [a, b, c, d] = keysym.to_be_bytes();
        self.send([4, down.into(), 0, 0, a, b, c, d]);
    }
    pub fn pointer(&self, x: u16, y: u16, buttons: u8) {
        let [xh, xl] = x.to_be_bytes();
        let [yh, yl] = y.to_be_bytes();
        self.send([5, buttons, xh, xl, yh, yl, 0, 0]);
    }
}

impl Drop for Vnc {
    fn drop(&mut self) {
        self.shared.stop.notify_one();
    }
}

async fn session(
    host: &str,
    port: u16,
    password: Zeroizing<String>,
    shared: &Shared,
    input: &mut mpsc::Receiver<[u8; 8]>,
    wake: &impl Fn(),
) -> Result<(), State> {
    if password.len() > 8 || password.contains('\0') {
        return Err(State::PasswordLength);
    }
    let (mut socket, mut size) = timeout(Duration::from_secs(20), async {
        let mut socket = TcpStream::connect((host, port))
            .await
            .map_err(|_| State::ConnectFailed)?;
        socket.set_nodelay(true)?;
        let size = wire::start(&mut socket, password).await?;
        Ok::<_, State>((socket, size))
    })
    .await
    .map_err(|_| State::Timeout)??;
    let (mut reader, mut writer) = socket.split();
    let mut scratch = Vec::new();
    let mut next = Instant::now();
    let mut first_frame = Some(next + Duration::from_secs(60));
    loop {
        // Keep this future alive while sending input. Restarting a partial
        // read_exact after an input event would desynchronize the stream.
        let (new_size, refresh) = {
            let update = async {
                // Idle desktops may legitimately stay silent indefinitely, but
                // the first non-incremental request requires a response.
                let event = match first_frame {
                    Some(deadline) => timeout_at(deadline, reader.read_u8())
                        .await
                        .map_err(|_| State::Timeout)??,
                    None => reader.read_u8().await?,
                };
                timeout(
                    Duration::from_secs(60),
                    wire::update(&mut reader, event, size, &mut scratch, shared),
                )
                .await
                .map_err(|_| State::Timeout)?
            };
            tokio::pin!(update);
            loop {
                tokio::select! {
                    state = &mut update => break state?,
                    input = input.recv() => {
                        let packet = input.ok_or(State::Closed)?;
                        let len = if packet[0] == 5 { 6 } else { 8 };
                        timeout(Duration::from_secs(10), writer.write_all(&packet[..len]))
                            .await.map_err(|_| State::Timeout)??;
                    }
                }
            }
        };
        if let Some(new_size) = new_size {
            first_frame = None;
            size = new_size;
            wake();
            sleep_until(next).await;
            next = Instant::now() + Duration::from_millis(16);
            timeout(
                Duration::from_secs(10),
                writer.write_all(&wire::request(size, !refresh)),
            )
            .await
            .map_err(|_| State::Timeout)??;
        }
    }
}
