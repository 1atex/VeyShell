use std::{
    io::{self, Read, Write},
    net::{Shutdown, TcpStream, ToSocketAddrs},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicUsize, Ordering},
        mpsc::{Receiver, SyncSender, sync_channel},
    },
    thread,
    time::{Duration, Instant},
};
use veyra_i18n::tr;
use zeroize::Zeroizing;

mod codec;
use codec::Codec;

const CONNECTING: u8 = 0;
const ONLINE: u8 = 1;
const CLOSED: u8 = 2;
const FAILED: u8 = 3;
const LOST: u8 = 4;
const MAX_INPUT: usize = 1024 * 1024;
const CHUNK: usize = 8192;

enum Event {
    Read(Vec<u8>),
    Input(Zeroizing<Vec<u8>>),
    Resize,
    End(io::Result<()>),
}

struct Shared {
    state: AtomicU8,
    size: AtomicU32,
    queued: AtomicUsize,
    cancelled: AtomicBool,
    socket: Mutex<Option<TcpStream>>,
}

impl Shared {
    fn close(&self) {
        if let Some(socket) = self.socket.lock().unwrap().take() {
            let _ = socket.shutdown(Shutdown::Both);
        }
    }
}

pub struct Telnet {
    shared: Arc<Shared>,
    tx: SyncSender<Event>,
    rx: Receiver<Vec<u8>>,
}

impl Telnet {
    pub fn connect(
        host: &str,
        port: u16,
        raw: bool,
        cols: u16,
        rows: u16,
        wake: impl Fn() + Send + 'static,
    ) -> Self {
        let shared = Arc::new(Shared {
            state: AtomicU8::new(CONNECTING),
            size: AtomicU32::new(dimensions(cols, rows)),
            queued: AtomicUsize::new(0),
            cancelled: AtomicBool::new(false),
            socket: Mutex::new(None),
        });
        let (tx, events) = sync_channel(64);
        let (output, rx) = sync_channel(32);
        let reader = tx.clone();
        let state = shared.clone();
        let host = host.to_owned();
        let worker = thread::Builder::new()
            .name("terminal-tcp".into())
            .spawn(move || {
                let result = dial(&host, port, &state).and_then(|stream| {
                    let read = stream.try_clone()?;
                    *state.socket.lock().unwrap() = Some(stream.try_clone()?);
                    if state.cancelled.load(Ordering::Acquire) {
                        return Ok(());
                    }
                    thread::Builder::new()
                        .name("terminal-read".into())
                        .spawn(move || read_socket(read, reader))?;
                    let mut wire = (!raw).then(|| Codec::new(state.size.load(Ordering::Relaxed)));
                    let mut stream = stream;
                    if let Some(codec) = &wire {
                        stream.write_all(codec.hello())?;
                    }
                    state.state.store(ONLINE, Ordering::Release);
                    wake();
                    session(&mut stream, &mut wire, &state, events, output, &wake)
                });
                state.close();
                if !state.cancelled.load(Ordering::Acquire) {
                    let status = match result {
                        Ok(()) => CLOSED,
                        Err(_) if state.state.load(Ordering::Acquire) == ONLINE => LOST,
                        Err(_) => FAILED,
                    };
                    state.state.store(status, Ordering::Release);
                    wake();
                }
            });
        if worker.is_err() {
            shared.state.store(FAILED, Ordering::Release);
        }
        Self { shared, tx, rx }
    }

    pub fn send(&self, bytes: Vec<u8>) -> bool {
        let input = Zeroizing::new(bytes);
        let n = input.len();
        if !self.online()
            || n > MAX_INPUT
            || self
                .shared
                .queued
                .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |used| {
                    (used + n <= MAX_INPUT).then_some(used + n)
                })
                .is_err()
        {
            return false;
        }
        if self.tx.try_send(Event::Input(input)).is_err() {
            self.shared.queued.fetch_sub(n, Ordering::Relaxed);
            return false;
        }
        true
    }

    pub fn resize(&self, cols: u16, rows: u16) {
        let size = dimensions(cols, rows);
        if self.shared.size.swap(size, Ordering::Relaxed) != size {
            // A full queue is fine. The worker also samples size on the next event.
            let _ = self.tx.try_send(Event::Resize);
        }
    }

    pub fn next_chunk(&self) -> Option<Vec<u8>> {
        self.rx.try_recv().ok()
    }

    pub fn status(&self) -> &'static str {
        match self.shared.state.load(Ordering::Acquire) {
            CONNECTING => tr!("Установка соединения…"),
            ONLINE => tr!("В сети"),
            CLOSED => tr!("Сеанс завершён"),
            LOST => tr!("Соединение прервано"),
            _ => tr!("Не удалось подключиться к серверу"),
        }
    }

    pub fn online(&self) -> bool {
        self.shared.state.load(Ordering::Acquire) == ONLINE
    }

    pub fn finished(&self) -> bool {
        self.shared.state.load(Ordering::Acquire) >= CLOSED
    }
}

impl Drop for Telnet {
    fn drop(&mut self) {
        self.shared.cancelled.store(true, Ordering::Release);
        self.shared.close();
        let _ = self.tx.try_send(Event::End(Ok(())));
    }
}

fn dimensions(cols: u16, rows: u16) -> u32 {
    (u32::from(cols.max(1)) << 16) | u32::from(rows.max(1))
}

fn dial(host: &str, port: u16, state: &Shared) -> io::Result<TcpStream> {
    let host = host
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(host);
    let deadline = Instant::now() + Duration::from_secs(12);
    for addr in (host, port).to_socket_addrs()?.take(8) {
        let left = deadline.saturating_duration_since(Instant::now());
        if state.cancelled.load(Ordering::Acquire) || left.is_zero() {
            break;
        }
        if let Ok(stream) = TcpStream::connect_timeout(&addr, left.min(Duration::from_secs(5))) {
            stream.set_nodelay(true)?;
            stream.set_write_timeout(Some(Duration::from_secs(5)))?;
            return Ok(stream);
        }
    }
    Err(io::ErrorKind::NotConnected.into())
}

// Only the reader blocks in read(). All negotiation, keyboard input and writes
// share one ordered queue. There are no periodic wake-ups on idle connections.
fn read_socket(mut stream: TcpStream, tx: SyncSender<Event>) {
    let mut buffer = [0; CHUNK];
    let end = loop {
        match stream.read(&mut buffer) {
            Ok(0) => break Ok(()),
            Ok(n) => {
                if tx.send(Event::Read(buffer[..n].to_vec())).is_err() {
                    return;
                }
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => break Err(e),
        }
    };
    let _ = tx.send(Event::End(end));
}

fn session(
    stream: &mut TcpStream,
    wire: &mut Option<Codec>,
    state: &Shared,
    events: Receiver<Event>,
    output: SyncSender<Vec<u8>>,
    wake: &impl Fn(),
) -> io::Result<()> {
    for event in events {
        if state.cancelled.load(Ordering::Acquire) {
            break;
        }
        if let Some(codec) = wire.as_mut()
            && let Some(naws) = codec.resize(state.size.load(Ordering::Relaxed))
        {
            stream.write_all(&naws)?;
        }
        let visible = match event {
            Event::End(end) => return end,
            Event::Resize => continue,
            Event::Read(bytes) => {
                if let Some(codec) = wire.as_mut() {
                    let (data, reply) = codec.receive(&bytes);
                    stream.write_all(&reply)?;
                    data
                } else {
                    bytes
                }
            }
            Event::Input(input) => {
                state.queued.fetch_sub(input.len(), Ordering::Relaxed);
                if let Some(codec) = wire.as_ref() {
                    let (data, echo) = codec.encode(&input);
                    stream.write_all(&data)?;
                    echo
                } else {
                    stream.write_all(&input)?;
                    continue;
                }
            }
        };
        if visible.is_empty() {
            continue;
        }
        // Network reads already fit the display queue. Only a large local
        // echo (for example a paste) needs to be split across multiple slots.
        if visible.len() <= CHUNK {
            if output.send(visible).is_err() {
                return Ok(());
            }
            wake();
            continue;
        }
        for part in visible.chunks(CHUNK) {
            if output.send(part.to_vec()).is_err() {
                return Ok(());
            }
            wake();
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
