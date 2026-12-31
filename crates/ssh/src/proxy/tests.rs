use super::*;
use tokio::net::TcpListener;

#[test]
fn validates_addresses_and_rejects_credentials() {
    for s in [
        "localhost:1080",
        "host.local:7890",
        "127.0.0.1:8080",
        "[::1]:8080",
    ] {
        assert_eq!(Proxy::parse(ProxyKind::Socks5, s).unwrap().address(), s);
    }
    for s in [
        "",
        "host",
        "http://host:80",
        "me:pass@host:80",
        "::1:80",
        "10.0.0.1:0",
        "a:65536",
        "[host]:123",
        "host\r\nX:80",
        "a..b:8",
        "host:+5",
    ] {
        assert!(Proxy::parse(ProxyKind::Http, s).is_err(), "{s:?}");
    }
}

async fn listener(kind: ProxyKind) -> (TcpListener, Proxy) {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let proxy = Proxy::parse(kind, &l.local_addr().unwrap().to_string()).unwrap();
    (l, proxy)
}

#[tokio::test]
async fn response_does_not_swallow_ssh_banner() {
    for kind in [ProxyKind::Socks5, ProxyKind::Http] {
        let (l, proxy) = listener(kind).await;
        let server = tokio::spawn(async move {
            let (mut socket, _) = l.accept().await.unwrap();
            let mut answer = if kind == ProxyKind::Socks5 {
                let mut greeting = [0; 3];
                socket.read_exact(&mut greeting).await.unwrap();
                assert_eq!(greeting, [5, 1, 0]);
                socket.write_all(&[5, 0]).await.unwrap();
                let mut request = [0; 22];
                socket.read_exact(&mut request).await.unwrap();
                assert_eq!(request[..4], [5, 1, 0, 4]);
                assert_eq!(request[4..20], Ipv6Addr::LOCALHOST.octets());
                assert_eq!(request[20..], [0, 22]);
                vec![5, 0, 0, 3, 1, b'x', 0, 22]
            } else {
                let req = b"CONNECT [::1]:22 HTTP/1.1\r\nHost: [::1]:22\r\n\r\n";
                let mut received = vec![0; req.len()];
                socket.read_exact(&mut received).await.unwrap();
                assert_eq!(received, req);
                b"HTTP/1.1 200 OK\r\nX-Test: foo\r\n\r\n".to_vec()
            };
            answer.extend(b"SSH-2.0-test\r\n");
            socket.write_all(&answer).await.unwrap();
        });
        let mut socket = proxy.connect("::1", 22).await.unwrap();
        let mut banner = Vec::new();
        socket.read_to_end(&mut banner).await.unwrap();
        assert_eq!(banner, b"SSH-2.0-test\r\n");
        server.await.unwrap();
    }
}

#[tokio::test]
async fn refuses_authentication_and_malformed_replies() {
    for (kind, response) in [
        (ProxyKind::Socks5, vec![5, 2]),
        (
            ProxyKind::Http,
            b"HTTP/1.1 407 Proxy Authentication Required\r\n\r\n".to_vec(),
        ),
        (ProxyKind::Http, b"HTTP/1.1 2001 OK\r\n\r\n".to_vec()),
        (ProxyKind::Http, vec![b'a'; 8193]),
    ] {
        let (l, proxy) = listener(kind).await;
        let task = tokio::spawn(async move {
            let (mut s, _) = l.accept().await.unwrap();
            s.read_exact(&mut [0; 3]).await.unwrap();
            s.write_all(&response).await.unwrap();
        });
        assert!(proxy.connect("server.invalid", 22).await.is_err());
        task.await.unwrap();
    }
}

#[test]
fn credentials_are_validated_in_bytes_and_never_appear_in_route_data() {
    let mut proxy = Proxy::parse(ProxyKind::Http, "localhost:3128").unwrap();
    let plain = proxy.clone();
    for (user, password) in [
        ("user", ""),
        ("", "password"),
        ("user:name", "password"),
        ("bad\nname", "password"),
        ("user", "bad\r\npass"),
        (&"Я".repeat(128), "password"),
        ("user", &"x".repeat(256)),
    ] {
        assert!(proxy.set_credentials(user, password).is_err());
    }
    proxy.set_credentials("alice", "secret:123").unwrap();
    assert_eq!(
        serde_json::to_string(&proxy).unwrap(),
        serde_json::to_string(&plain).unwrap()
    );
    let dbg = format!("{proxy:?}");
    assert!(!dbg.contains("alice") && !dbg.contains("secret:123"));
    proxy.set_credentials("", "").unwrap();
    assert_eq!(proxy, plain);
}

#[tokio::test]
async fn socks_password_is_explicit_and_never_downgraded() {
    for (method, status) in [(0, 0), (2, 1), (2, 0)] {
        let (l, mut proxy) = listener(ProxyKind::Socks5).await;
        proxy.set_credentials("demo", "abc").unwrap();
        let server = tokio::spawn(async move {
            let (mut socket, _) = l.accept().await.unwrap();
            let mut hello = [0; 3];
            socket.read_exact(&mut hello).await.unwrap();
            assert_eq!(hello, [5, 1, 2]);
            socket.write_all(&[5, method]).await.unwrap();
            if method == 2 {
                let mut auth = [0; 10];
                socket.read_exact(&mut auth).await.unwrap();
                assert_eq!(&auth, b"\x01\x04demo\x03abc");
                socket.write_all(&[1, status]).await.unwrap();
            }
            if method == 2 && status == 0 {
                let mut req = [0; 10];
                socket.read_exact(&mut req).await.unwrap();
                assert_eq!(req, [5, 1, 0, 1, 192, 0, 2, 1, 0, 22]);
                socket
                    .write_all(&[5, 0, 0, 1, 127, 0, 0, 1, 0, 22])
                    .await
                    .unwrap();
            } else {
                assert_eq!(socket.read(&mut [0; 1]).await.unwrap(), 0);
            }
        });
        let result = proxy.connect("192.0.2.1", 22).await;
        assert_eq!(result.is_ok(), method == 2 && status == 0);
        server.await.unwrap();
    }
}

#[tokio::test]
async fn http_basic_auth_and_explicit_rejection() {
    for status in [200, 407] {
        let (l, mut proxy) = listener(ProxyKind::Http).await;
        proxy.set_credentials("demo", "abc").unwrap();
        let server = tokio::spawn(async move {
            let (mut s, _) = l.accept().await.unwrap();
            let expected=b"CONNECT host:22 HTTP/1.1\r\nHost: host:22\r\nProxy-Authorization: Basic ZGVtbzphYmM=\r\n\r\n";
            let mut req = vec![0; expected.len()];
            s.read_exact(&mut req).await.unwrap();
            assert_eq!(req, expected);
            s.write_all(format!("HTTP/1.1 {status} Proxy\r\n\r\n").as_bytes())
                .await
                .unwrap();
        });
        let result = proxy.connect("host", 22).await;
        if status == 407 {
            assert!(result.unwrap_err().to_string().contains("407"));
        } else {
            assert!(result.is_ok());
        }
        server.await.unwrap();
    }
}
