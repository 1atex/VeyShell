use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use std::{
    net::{IpAddr, Ipv6Addr},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    time::timeout,
};
use veyra_i18n::tr;
use zeroize::Zeroizing;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProxyKind {
    Socks5,
    Http,
}

impl ProxyKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Socks5 => "SOCKS5",
            Self::Http => "HTTP CONNECT",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Proxy {
    pub kind: ProxyKind,
    host: String,
    port: u16,
    #[serde(skip)]
    credentials: Option<Box<Credentials>>,
}

#[derive(Clone, PartialEq, Eq)]
struct Credentials {
    user: Zeroizing<String>,
    password: Zeroizing<String>,
}

impl std::fmt::Debug for Credentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("<redacted>")
    }
}

fn valid_host(host: &str) -> bool {
    host.parse::<IpAddr>().is_ok()
        || (host.len() <= 254
            && host.trim_end_matches('.').split('.').all(|label| {
                (1..=63).contains(&label.len())
                    && label
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
            })
            && !host.ends_with(".."))
}

fn authority(host: &str, port: u16) -> String {
    if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

impl Proxy {
    pub fn parse(kind: ProxyKind, input: &str) -> Result<Self> {
        let invalid =
            tr!("Укажите прокси в формате хост:порт или [IPv6]:порт без логина и пароля.");
        let (host, port) = input.trim().rsplit_once(':').context(invalid)?;
        let host = if let Some(ip) = host.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            ensure!(ip.parse::<Ipv6Addr>().is_ok(), invalid);
            ip
        } else {
            ensure!(!host.contains(':'), invalid);
            host
        };
        ensure!(port.bytes().all(|b| b.is_ascii_digit()), invalid);
        let proxy = Self {
            kind,
            host: host.to_owned(),
            port: port.parse().context(invalid)?,
            credentials: None,
        };
        ensure!(proxy.valid(), invalid);
        Ok(proxy)
    }
    /// Runtime only. Proxy credentials must never be serialized into route metadata.
    pub fn set_credentials(&mut self, user: &str, password: &str) -> Result<()> {
        if user.is_empty() && password.is_empty() {
            self.credentials = None;
            return Ok(());
        }
        ensure!(
            [user, password]
                .iter()
                .all(|field| (1..=255).contains(&field.len()) && !field.contains(char::is_control)),
            tr!("Для прокси нужны логин и пароль от 1 до 255 байт без управляющих символов.")
        );
        ensure!(
            self.kind != ProxyKind::Http || !user.contains(':'),
            tr!("Логин HTTP-прокси не должен содержать двоеточие.")
        );
        self.credentials = Some(Box::new(Credentials {
            user: Zeroizing::new(user.to_owned()),
            password: Zeroizing::new(password.to_owned()),
        }));
        Ok(())
    }

    pub fn valid(&self) -> bool {
        self.port != 0 && valid_host(&self.host)
    }
    pub fn address(&self) -> String {
        authority(&self.host, self.port)
    }
    pub(super) async fn connect(&self, host: &str, port: u16) -> Result<TcpStream> {
        ensure!(
            self.valid() && valid_host(host) && port != 0,
            tr!("Проверьте адрес сервера и параметры прокси.")
        );
        timeout(Duration::from_secs(12), async {
            let mut socket = TcpStream::connect((self.host.as_str(), self.port))
                .await
                .context(tr!("Не удалось подключиться к прокси"))?;
            socket.set_nodelay(true)?;
            let auth = self.credentials.as_deref();
            match self.kind {
                ProxyKind::Socks5 => socks(&mut socket, host, port, auth).await?,
                ProxyKind::Http => http(&mut socket, host, port, auth).await?,
            }
            Ok(socket)
        })
        .await
        .context(tr!("Истекло время ожидания прокси"))?
    }
}

async fn socks(
    socket: &mut TcpStream,
    host: &str,
    port: u16,
    auth: Option<&Credentials>,
) -> Result<()> {
    // Advertise only the selected method. Never downgrade a protected route.
    let method = if auth.is_some() { 2 } else { 0 };
    socket.write_all(&[5, 1, method]).await?;
    let mut choice = [0; 2];
    socket.read_exact(&mut choice).await?;
    ensure!(
        choice == [5, method],
        tr!("Прокси SOCKS5 не принимает выбранный способ входа. Проверьте логин и пароль.")
    );
    if let Some(auth) = auth {
        let mut frame = Zeroizing::new(Vec::with_capacity(
            3 + auth.user.len() + auth.password.len(),
        ));
        frame.extend([1, auth.user.len() as u8]);
        frame.extend_from_slice(auth.user.as_bytes());
        frame.push(auth.password.len() as u8);
        frame.extend_from_slice(auth.password.as_bytes());
        socket.write_all(&frame).await?;
        ensure!(
            socket.read_u16().await? == 0x0100,
            tr!("Прокси отклонил логин или пароль.")
        );
    }
    let mut request = vec![5, 1, 0];
    match host.parse::<IpAddr>() {
        Ok(IpAddr::V4(ip)) => {
            request.push(1);
            request.extend(ip.octets());
        }
        Ok(IpAddr::V6(ip)) => {
            request.push(4);
            request.extend(ip.octets());
        }
        Err(_) => {
            request.extend([3, host.len() as u8]);
            request.extend(host.as_bytes());
        }
    }
    request.extend(port.to_be_bytes());
    socket.write_all(&request).await?;
    let error = tr!("SOCKS5 не открыл туннель к серверу");
    let mut header = [0; 4];
    socket.read_exact(&mut header).await?;
    ensure!(header[..3] == [5, 0, 0], "{error} ({})", header[1]);
    let len = match header[3] {
        1 => 4,
        4 => 16,
        3 => socket.read_u8().await? as usize,
        _ => 0,
    };
    ensure!(len != 0, error);
    socket.read_exact(&mut [0u8; 257][..len + 2]).await?;
    Ok(())
}

async fn http(
    socket: &mut TcpStream,
    host: &str,
    port: u16,
    auth: Option<&Credentials>,
) -> Result<()> {
    let addr = authority(host, port);
    let mut request = Zeroizing::new(format!("CONNECT {addr} HTTP/1.1\r\nHost: {addr}\r\n"));
    if let Some(auth) = auth {
        let mut raw = Zeroizing::new(Vec::with_capacity(
            auth.user.len() + auth.password.len() + 1,
        ));
        raw.extend_from_slice(auth.user.as_bytes());
        raw.push(b':');
        raw.extend_from_slice(auth.password.as_bytes());
        // Reserve before encoding to avoid leaving a copy in a previous allocation.
        request.reserve(64 + raw.len().div_ceil(3) * 4);
        request.push_str("Proxy-Authorization: Basic ");
        STANDARD.encode_string(raw.as_slice(), &mut request);
        request.push_str("\r\n");
    }
    request.push_str("\r\n");
    socket.write_all(request.as_bytes()).await?;
    drop(request);
    // Consume exactly the headers. The same packet may contain the SSH banner.
    let mut buf = Vec::with_capacity(512);
    let error = tr!("Прокси отклонил HTTP CONNECT или вернул неверный ответ");
    while !buf.ends_with(b"\r\n\r\n") {
        ensure!(buf.len() < 8192, error);
        buf.push(socket.read_u8().await?);
    }
    let line = buf.split(|&b| b == b'\r').next().unwrap_or_default();
    let mut parts = line.split(|&b| b == b' ');
    ensure!(
        matches!(parts.next(), Some(b"HTTP/1.1" | b"HTTP/1.0")),
        error
    );
    let code = parts.next().unwrap_or_default();
    ensure!(
        code.len() == 3 && code.iter().all(u8::is_ascii_digit),
        error
    );
    ensure!(
        code != b"407",
        tr!("HTTP-прокси требует авторизацию. Проверьте логин и пароль (407).")
    );
    ensure!(
        code[0] == b'2',
        "{error} ({})",
        String::from_utf8_lossy(code)
    );
    Ok(())
}

#[cfg(test)]
mod tests;
