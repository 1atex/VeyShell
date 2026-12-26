use super::Ssh;
use anyhow::{Context, Result, ensure};
use russh::{ChannelStream, client};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::TcpStream,
};
use veyra_i18n::tr;

// No user input crosses the shell. EOF on the exec channel ends the temporary display.
const START: &str = r#"exec python3 -c '
import os, select, signal, subprocess, sys, tempfile, time
def shutdown(*args):
    raise SystemExit
signal.signal(signal.SIGHUP, shutdown)
signal.signal(signal.SIGTERM, shutdown)
os.umask(0o077)
with tempfile.TemporaryDirectory(prefix="veyra-", dir="/tmp") as work:
    socket = work + "/web"
    profile = work + "/profile"
    os.mkdir(profile)
    args = ["xpra", "start", "--daemon=no", "--start-via-proxy=no", "--systemd-run=no",
            "--bind=" + socket, "--html=on", "--mdns=no", "--server-idle-timeout=60",
            "--exit-with-children=yes", "--terminate-children=yes", "--start-new-commands=no",
            "--clipboard=no", "--file-transfer=no", "--printing=no",
            "--start-child=firefox --no-remote --profile " + profile]
    null = subprocess.DEVNULL
    child = subprocess.Popen(args, stdin=null, stdout=null, stderr=null, start_new_session=True)
    try:
        ready = False
        while child.poll() is None:
            if select.select([sys.stdin], [], [], 1 if ready else 0.1)[0]:
                break
            if not ready and os.path.exists(socket):
                print(socket, flush=True)
                ready = True
    finally:
        if child.poll() is None:
            child.terminate()
            try:
                child.wait(8)
            except subprocess.TimeoutExpired:
                os.killpg(child.pid, signal.SIGKILL)
                child.wait()
'"#;

pub(super) struct Gui {
    pub(super) control: ChannelStream<client::Msg>,
    pub(super) path: String,
}

fn private_socket(path: &str) -> bool {
    path.strip_prefix("/tmp/veyra-")
        .and_then(|s| s.strip_suffix("/web"))
        .is_some_and(|s| {
            (6..=32).contains(&s.len()) && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
        })
}

pub(super) async fn start(ssh: &Ssh) -> Result<Gui> {
    let channel = ssh.channel_open_session().await?;
    channel.exec(true, START).await?;
    let mut control = channel.into_stream();
    let mut line = String::new();
    BufReader::new((&mut control).take(100))
        .read_line(&mut line)
        .await?;
    let path = line.trim_end().to_owned();
    tr!(ensure!(
        private_socket(&path),
        "Не удалось запустить Firefox. Проверьте python3, Xpra и Firefox на сервере."
    ));
    let mut probe = ssh
        .channel_open_direct_streamlocal(&path)
        .await
        .context(tr!(
            "Нет доступа к сокету Xpra. Проверьте AllowStreamLocalForwarding."
        ))?
        .into_stream();
    probe
        .write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        .await?;
    let mut status = String::new();
    BufReader::new(probe.take(512))
        .read_line(&mut status)
        .await?;
    tr!(ensure!(
        status.split_ascii_whitespace().nth(1) == Some("200"),
        "Сервер Xpra не вернул страницу. Проверьте установку xpra-html5."
    ));
    Ok(Gui { control, path })
}

fn same_site(headers: &str, host: &str) -> bool {
    let mut found = false;
    for line in headers.lines().skip(1) {
        let Some((name, value)) = line.split_once(':') else {
            return false;
        };
        let value = value.trim();
        if name.eq_ignore_ascii_case("host") {
            if found || value != host {
                return false;
            }
            found = true;
        }
        if name.eq_ignore_ascii_case("origin") && value.strip_prefix("http://") != Some(host) {
            return false;
        }
        if name.eq_ignore_ascii_case("sec-fetch-site") && !matches!(value, "none" | "same-origin") {
            return false;
        }
    }
    found
}

fn header_end(data: &[u8], previous: usize) -> Option<usize> {
    let start = previous.saturating_sub(3);
    data[start..]
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map(|offset| start + offset)
}

pub(super) async fn open(
    ssh: &Ssh,
    client: &mut TcpStream,
    path: &str,
) -> Result<ChannelStream<client::Msg>> {
    let local = client.local_addr()?;
    let host = if local.port() == 80 {
        local.ip().to_string()
    } else {
        local.to_string()
    };
    let mut req = vec![0; 16384];
    let mut used = 0;
    loop {
        let n = client.read(&mut req[used..]).await?;
        tr!(ensure!(n != 0, "Некорректный запрос Xpra"));
        let previous = used;
        used += n;
        if let Some(end) = header_end(&req[..used], previous) {
            tr!(ensure!(
                same_site(std::str::from_utf8(&req[..end])?, &host),
                "Недопустимый источник"
            ));
            let mut stream = ssh
                .channel_open_direct_streamlocal(path)
                .await?
                .into_stream();
            stream.write_all(&req[..used]).await?;
            return Ok(stream);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fragmented_headers_find_delimiter_across_reads() {
        let head = b"GET / HTTP/1.1\r\nHost: localhost";
        let request = [head.as_slice(), b"\r\n\r\nbody"].concat();
        for split in 0..head.len() + 4 {
            assert_eq!(header_end(&request[..split], 0), None);
            assert_eq!(header_end(&request, split), Some(head.len()));
        }
    }

    #[test]
    fn only_private_socket_paths() {
        assert!(private_socket("/tmp/veyra-ha913_pb/web"));
        for bad in [
            "/tmp/veyra-/web",
            "/tmp/veyra-../../x/web",
            "/run/other/web",
        ] {
            assert!(!private_socket(bad));
        }
    }

    #[test]
    fn reject_other_origins_and_rebinding() {
        let host = "127.0.0.1:8000";
        let base = "GET / HTTP/1.1\r\nHost: 127.0.0.1:8000";
        assert!(same_site(base, host));
        assert!(same_site(&format!("{base}\r\nOrigin: http://{host}"), host));
        assert!(!same_site(
            &format!("{base}\r\nOrigin: http://localhost:9000"),
            host
        ));
        assert!(!same_site(
            &format!("{base}\r\nSec-Fetch-Site: cross-site"),
            host
        ));
        assert!(!same_site("GET / HTTP/1.1\r\nHost: foo.invalid", host));
    }
}
