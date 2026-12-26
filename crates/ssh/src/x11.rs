//! RFC 4254 §6.3. Never send the Windows display cookie to the SSH server.
use anyhow::{Context, Result, ensure};
use russh::{Channel, ChannelMsg, client};
use std::{
    env,
    net::Ipv4Addr,
    path::PathBuf,
    sync::{Arc, Mutex, Weak},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    sync::{Semaphore, watch},
    time::timeout,
};
use veyra_i18n::tr;
use zeroize::Zeroizing;

#[cfg(windows)]
pub(crate) mod bundled;

#[derive(Clone)]
enum Display {
    External(u16),
    #[cfg(windows)]
    Bundled(Arc<bundled::Server>),
}

const PROTOCOL: &[u8] = b"MIT-MAGIC-COOKIE-1";
type Cookie = Zeroizing<[u8; 16]>;
#[derive(Clone, Default)]
pub(super) struct Gate(Arc<Mutex<Weak<Grant>>>);
pub(super) struct Grant {
    display: Display,
    local: Cookie,
    proxy: Cookie,
    slots: Arc<Semaphore>,
    stop: watch::Sender<()>,
}

fn display(s: &str) -> Option<(u16, u32)> {
    let (host, value) = s.rsplit_once(':')?;
    if !matches!(host, "" | "localhost" | "127.0.0.1" | "unix") {
        return None;
    }
    let (id, screen) = value.split_once('.').unwrap_or((value, "0"));
    let id = id.parse::<u16>().ok()?;
    let screen = screen.parse::<u32>().ok()?;
    (id < 100 && screen < 256).then_some((id, screen))
}

fn field<'a>(input: &mut &'a [u8]) -> Option<&'a [u8]> {
    let n = u16::from_be_bytes(input.get(..2)?.try_into().ok()?) as usize;
    let (f, rest) = input[2..].split_at_checked(n)?;
    *input = rest;
    Some(f)
}

fn cookie(mut data: &[u8], id: u16) -> Option<Cookie> {
    let number = id.to_string();
    while !data.is_empty() {
        let family = u16::from_be_bytes(data.get(..2)?.try_into().ok()?);
        data = &data[2..];
        let address = field(&mut data)?;
        let d = field(&mut data)?;
        let kind = field(&mut data)?;
        let value = field(&mut data)?;
        let local = match family {
            0 => address == [127, 0, 0, 1],
            256 => {
                address.is_empty()
                    || env::var("COMPUTERNAME")
                        .is_ok_and(|s| address.eq_ignore_ascii_case(s.as_bytes()))
                    || address.eq_ignore_ascii_case(b"localhost")
            }
            65535 => true,
            _ => false,
        };
        if local
            && (d == number.as_bytes() || d.is_empty())
            && kind == PROTOCOL
            && value.len() == 16
        {
            return Some(Zeroizing::new(value.try_into().ok()?));
        }
    }
    None
}

async fn authority(id: u16) -> Result<Cookie> {
    let path = env::var_os("XAUTHORITY")
        .map(PathBuf::from)
        .or_else(|| env::var_os("USERPROFILE").map(|h| PathBuf::from(h).join(".Xauthority")))
        .context("XAUTHORITY")?;
    let mut data = Zeroizing::new(Vec::new());
    let file = tokio::fs::File::open(path).await.context(tr!(
        "X11 требует файл XAUTHORITY или .Xauthority в папке пользователя."
    ))?;
    file.take(1024 * 1024).read_to_end(&mut data).await?;
    cookie(&data, id).context(tr!("Нет локальной записи MIT-MAGIC-COOKIE-1 для DISPLAY."))
}

fn substitute(buf: &mut [u8; 48], proxy: &Cookie, local: &Cookie) -> bool {
    let n = |i: usize| match buf[0] {
        b'l' => u16::from_le_bytes([buf[i], buf[i + 1]]),
        b'B' => u16::from_be_bytes([buf[i], buf[i + 1]]),
        _ => 0,
    };
    if n(2) != 11 || n(4) != 0 || n(6) != 18 || n(8) != 16 || &buf[12..30] != PROTOCOL {
        return false;
    }
    let diff = buf[32..]
        .iter()
        .zip(proxy.iter())
        .fold(0u8, |d, (a, b)| d | (a ^ b));
    if diff != 0 {
        return false;
    }
    buf[32..].copy_from_slice(local.as_ref());
    true
}

fn random_cookie() -> Result<Cookie> {
    let mut value = Zeroizing::new([0u8; 16]);
    getrandom::fill(value.as_mut()).map_err(|e| anyhow::anyhow!("{e}"))?;
    Ok(value)
}

async fn open_display() -> Result<(Display, Cookie, u32)> {
    #[cfg(windows)]
    if env::var_os("XAUTHORITY").is_none() && env::var_os("DISPLAY").is_none() {
        let local = random_cookie()?;
        let server = bundled::Server::start(&local).await.context(tr!(
            "Не удалось запустить встроенный X-сервер. Проверьте X11.tar рядом с Veyra.exe."
        ))?;
        return Ok((Display::Bundled(Arc::new(server)), local, 0));
    }
    let (id, screen) = display(&env::var("DISPLAY").unwrap_or_else(|_| ":0".into())).context(
        tr!("Поддерживается только локальный DISPLAY, например :0.0."),
    )?;
    Ok((Display::External(6000 + id), authority(id).await?, screen))
}

impl Gate {
    pub(super) async fn request(&self, ch: &mut Channel<client::Msg>) -> Result<Arc<Grant>> {
        let (display, local, screen) = open_display().await?;
        let grant = Arc::new(Grant {
            display,
            local,
            proxy: random_cookie()?,
            slots: Arc::new(Semaphore::new(16)),
            stop: watch::channel(()).0,
        });
        {
            let mut active = self.0.lock().unwrap();
            ensure!(active.upgrade().is_none(), "X11 busy");
            *active = Arc::downgrade(&grant);
        }
        ch.request_x11(
            true,
            false,
            "MIT-MAGIC-COOKIE-1",
            hex::encode(grant.proxy.as_ref()),
            screen,
        )
        .await?;
        tr!(ensure!(
            matches!(ch.wait().await, Some(ChannelMsg::Success)),
            "Сервер отклонил X11. Проверьте X11Forwarding и xauth."
        ));
        Ok(grant)
    }

    pub(super) async fn incoming(
        &self,
        channel: Channel<client::Msg>,
        reply: client::ChannelOpenHandle,
    ) {
        let Some(g) = self.0.lock().unwrap().upgrade() else {
            return;
        };
        let Ok(permit) = g.slots.clone().try_acquire_owned() else {
            return;
        };
        let (endpoint, local, proxy, mut cancel) = (
            g.display.clone(),
            g.local.clone(),
            g.proxy.clone(),
            g.stop.subscribe(),
        );
        drop(g);
        reply.accept().await;
        tokio::spawn(async move {
            let _slot = permit;
            let mut stream = channel.into_stream();
            let bridge = async {
                let setup = async {
                    let mut data = Zeroizing::new([0u8; 48]);
                    stream.read_exact(data.as_mut()).await?;
                    ensure!(substitute(&mut data, &proxy, &local), "X11 setup");
                    Ok::<_, anyhow::Error>(data)
                };
                let Ok(Ok(data)) = timeout(Duration::from_secs(8), setup).await else {
                    return;
                };
                match endpoint {
                    Display::External(port) => {
                        let connect = async {
                            let mut socket =
                                TcpStream::connect((Ipv4Addr::LOCALHOST, port)).await?;
                            socket.write_all(data.as_ref()).await?;
                            Ok::<_, std::io::Error>(socket)
                        };
                        if let Ok(Ok(mut socket)) = timeout(Duration::from_secs(8), connect).await {
                            let _ = tokio::io::copy_bidirectional(&mut stream, &mut socket).await;
                        }
                    }
                    #[cfg(windows)]
                    Display::Bundled(server) => {
                        let _ = server.forward(&mut stream, data.as_ref()).await;
                    }
                }
            };
            tokio::select! {biased; _=cancel.changed()=>{}, _=bridge=>{}}
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_local_displays() {
        assert_eq!(display(":0"), Some((0, 0)));
        assert_eq!(display("127.0.0.1:12.3"), Some((12, 3)));
        for s in ["remote:0", "localhost:100", "1", "::1:2", ":1.2.3"] {
            assert!(display(s).is_none())
        }
    }
    #[test]
    fn select_local_display() {
        let mut b = vec![0, 0];
        for v in [&[127, 0, 0, 1][..], b"3", PROTOCOL, &[99; 16]] {
            b.extend((v.len() as u16).to_be_bytes());
            b.extend(v)
        }
        assert_eq!(cookie(&b, 3).unwrap().as_ref(), &[99; 16]);
        assert!(cookie(&b, 2).is_none());
        for i in 0..b.len() {
            assert!(cookie(&b[..i], 3).is_none())
        }
        b[4] = 10;
        assert!(cookie(&b, 3).is_none());
    }
    #[test]
    fn authenticate_before_forwarding() {
        for order in [b'l', b'B'] {
            let mut b = [0; 48];
            b[0] = order;
            let i = usize::from(order == b'B');
            b[2 + i] = 11;
            b[6 + i] = 18;
            b[8 + i] = 16;
            b[12..30].copy_from_slice(PROTOCOL);
            let proxy = Zeroizing::new([7; 16]);
            let local = Zeroizing::new([5; 16]);
            assert!(!substitute(&mut b, &proxy, &local));
            b[32..].fill(7);
            assert!(substitute(&mut b, &proxy, &local));
            assert_eq!(b[32..], [5; 16]);
        }
    }
}
