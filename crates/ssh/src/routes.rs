use veyra_i18n::tr;
mod firefox;
mod socks;

use super::{Event, Events, trust};
use anyhow::{Context, Result, bail, ensure};
use futures_util::{StreamExt, stream::FuturesUnordered};
use russh::client;
use std::{
    collections::HashMap,
    net::{Ipv4Addr, SocketAddr},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, copy_bidirectional},
    net::{TcpListener, TcpStream},
    sync::{Semaphore, mpsc, oneshot},
    time::timeout,
};

type Ssh = client::Handle<trust::Verifier>;
pub const MAX_ROUTES: usize = 8;
const MAX_STREAMS: usize = 32;
const HANDSHAKE: Duration = Duration::from_secs(15);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Direct { host: String, port: u16 },
    Socks,
    Firefox,
}
pub enum Request {
    Open { id: u64, local: u16, target: Target },
    Close(u64),
}
#[derive(Debug)]
pub enum Update {
    Opened { id: u64, local: u16 },
    Closed { id: u64, error: Option<String> },
}

pub(super) async fn serve(ssh: &Ssh, mut inbox: mpsc::Receiver<Request>, events: &Events) {
    let slots = Semaphore::new(MAX_STREAMS);
    let mut listeners = FuturesUnordered::new();
    let mut stops = HashMap::new();
    let finish = |id, result: Result<()>| {
        events.post(Event::Route(Update::Closed {
            id,
            error: result.err().map(|e| format!("{e:#}")),
        }))
    };
    loop {
        tokio::select! {
            Some((id, result)) = listeners.next(), if !listeners.is_empty() => {
                stops.remove(&id);
                if finish(id, result).await.is_err() { break }
            }
            req = inbox.recv() => match req {
                Some(Request::Open { id, local, target }) => {
                    if stops.contains_key(&id) { continue }
                    if stops.len() == MAX_ROUTES {
                        if finish(id, Err(tr!(anyhow::anyhow!("До {MAX_ROUTES} туннелей в одной вкладке")))).await.is_err() { break }
                        continue;
                    }
                    let (stop, cancelled) = oneshot::channel();
                    stops.insert(id, Some(stop));
                    let pool = &slots;
                    listeners.push(async move {
                        let result = tokio::select! {
                            biased;
                            _ = cancelled => Ok(()),
                            r = listen(ssh, events, pool, id, local, target) => r,
                        };
                        (id, result)
                    });
                }
                Some(Request::Close(id)) => {
                    if let Some(stop) = stops.get_mut(&id).and_then(Option::take) {
                        let _ = stop.send(());
                    }
                }
                None => break,
            }
        }
    }
}

fn valid_destination(host: &str, port: u16) -> bool {
    port > 0
        && !host.is_empty()
        && host.len() <= 254
        && (host.parse::<std::net::Ipv6Addr>().is_ok()
            || host
                .strip_suffix('.')
                .unwrap_or(host)
                .split('.')
                .all(|label| {
                    !label.is_empty()
                        && label.len() <= 63
                        && label
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
                }))
}

async fn listen(
    ssh: &Ssh,
    events: &Events,
    slots: &Semaphore,
    id: u64,
    local: u16,
    target: Target,
) -> Result<()> {
    if let Target::Direct { host, port } = &target {
        tr!(ensure!(
            valid_destination(host, *port),
            "Проверьте адрес и порт назначения"
        ));
    }
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, local))
        .await
        .context(tr!("Не удалось открыть локальный порт"))?;
    let local = listener.local_addr()?.port();
    let mut gui = if target == Target::Firefox {
        Some(
            timeout(Duration::from_secs(30), firefox::start(ssh))
                .await
                .context(tr!("Истекло время запуска Xpra"))??,
        )
    } else {
        None
    };
    let socket = gui.as_ref().map(|g| g.path.clone());
    events
        .post(Event::Route(Update::Opened { id, local }))
        .await?;
    let mut connections = FuturesUnordered::new();
    loop {
        tokio::select! {
            result = listener.accept() => {
                let (client, from) = result.context(tr!("Туннель закрыт"))?;
                let Ok(permit) = slots.try_acquire() else { continue };
                let tunnel = forward(ssh, client, from, &target, socket.as_deref());
                connections.push(async move {
                    let _permit = permit;
                    let _ = tunnel.await;
                });
            }
            Some(()) = connections.next(), if !connections.is_empty() => {}
            _ = async { gui.as_mut().unwrap().control.read_u8().await }, if gui.is_some() => return Ok(()),
        }
    }
}

async fn forward(
    ssh: &Ssh,
    mut client: TcpStream,
    from: SocketAddr,
    target: &Target,
    socket: Option<&str>,
) -> Result<()> {
    client.set_nodelay(true)?;
    let mut remote = timeout(HANDSHAKE, async {
        if let Some(path) = socket {
            return firefox::open(ssh, &mut client, path).await;
        }
        let (host, port) = match target {
            Target::Direct { host, port } => (host.clone(), *port),
            Target::Socks => socks::connect(&mut client).await?,
            Target::Firefox => tr!(bail!("Нет сокета Xpra")),
        };
        let channel = ssh
            .channel_open_direct_tcpip(host, port.into(), from.ip().to_string(), from.port().into())
            .await;
        let stream = channel.map(|c| c.into_stream());
        if *target == Target::Socks {
            socks::reply(&mut client, if stream.is_ok() { 0 } else { 5 }).await?;
        }
        Ok::<_, anyhow::Error>(stream?)
    })
    .await??;
    copy_bidirectional(&mut client, &mut remote).await?;
    Ok(())
}
