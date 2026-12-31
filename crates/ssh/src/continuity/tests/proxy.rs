use super::*;
use crate::{Proxy, ProxyKind};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[tokio::test]
async fn verifies_destination_before_authentication_over_either_proxy() {
    for kind in [ProxyKind::Http, ProxyKind::Socks5] {
        let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let dir = tempfile::tempdir().unwrap();
        let mut login = fixture_login(&server, &dir, true)();
        login.host = "ssh.invalid".into();
        login.port = 2222;
        login.proxy = Some(Proxy::parse(kind, &server.local_addr().unwrap().to_string()).unwrap());
        let log = Fixture::default();
        let handler = log.clone();
        let task = tokio::spawn(async move {
            let (mut sock, _) = server.accept().await.unwrap();
            let expected: &[u8] = if kind == ProxyKind::Http {
                b"CONNECT ssh.invalid:2222 HTTP/1.1\r\nHost: ssh.invalid:2222\r\n\r\n"
            } else {
                sock.read_exact(&mut [0; 3]).await.unwrap();
                sock.write_all(&[5, 0]).await.unwrap();
                b"\x05\x01\x00\x03\x0bssh.invalid\x08\xae"
            };
            let mut got = vec![0; expected.len()];
            sock.read_exact(&mut got).await.unwrap();
            assert_eq!(got, expected);
            if kind == ProxyKind::Http {
                sock.write_all(b"HTTP/1.1 200 OK\r\n\r\n").await.unwrap();
            } else {
                sock.write_all(&[5, 0, 0, 1, 127, 0, 0, 1, 0, 22])
                    .await
                    .unwrap();
            }
            let _running = server::run_stream(host(), sock, handler).await.unwrap();
        });
        let s = Session::open_with(login, (80, 24), None, || {}).unwrap();
        let Event::Verify { reply, .. } = next(&s).await else {
            panic!("expected host key verification")
        };
        assert!(log.0.lock().unwrap().is_empty());
        reply.send(true).unwrap();
        assert!(matches!(next(&s).await, Event::Ready { .. }));
        assert_eq!(log.0.lock().unwrap()[0], b"auth");
        task.await.unwrap();
    }
}

#[tokio::test]
async fn denied_proxy_never_retries_directly() {
    let dest = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let proxy = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    let mut login = fixture_login(&dest, &dir, true)();
    login.proxy =
        Some(Proxy::parse(ProxyKind::Http, &proxy.local_addr().unwrap().to_string()).unwrap());
    let s = Session::open_with(login, (80, 24), None, || {}).unwrap();
    let (mut sock, _) = timeout(Duration::from_secs(3), proxy.accept())
        .await
        .unwrap()
        .unwrap();
    sock.write_all(b"HTTP/1.1 403 Forbidden\r\n\r\n")
        .await
        .unwrap();
    assert!(matches!(next(&s).await, Event::Closed(Some(_))));
    assert!(
        timeout(Duration::from_millis(100), dest.accept())
            .await
            .is_err()
    );
}
