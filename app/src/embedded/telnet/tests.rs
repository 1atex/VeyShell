use super::*;
use std::net::TcpListener;

#[test]
fn nvt_streaming_and_local_echo() {
    let mut codec = Codec::new(dimensions(80, 24));
    assert!(codec.encode(b"login").1.is_empty());
    let mut visible = Vec::new();
    for byte in b"Hi\r\xff\xfc\x01\0!\r\n\xff\xff" {
        let (data, reply) = codec.receive(&[*byte]);
        assert!(reply.is_empty());
        visible.extend(data);
    }
    assert_eq!(visible, b"Hi\r!\r\n\xff");
    let (wire, echoed) = codec.encode(b"Hi\x7f\r\nX\rY\n\xff");
    assert_eq!(&**wire, b"Hi\x7f\r\nX\r\nY\r\n\xff\xff");
    assert_eq!(echoed, b"Hi\x08 \x08\r\nX\r\nY\r\n\xff");
    assert!(codec.encode(b"\x1b[A").1.is_empty());
    assert_eq!(&**codec.encode(b"\r\0").0, b"\r\0");
    assert_eq!(codec.receive(&[255, 251, 1]).1, [255, 253, 1]);
    assert!(codec.encode(b"login").1.is_empty());
}

#[test]
fn options_are_directional_and_idempotent() {
    let mut codec = Codec::new(dimensions(80, 24));
    assert_eq!(
        codec.receive(&[255, 253, 1, 255, 251, 32]).1,
        [255, 252, 1, 255, 254, 32]
    );
    let (_, reply) = codec.receive(&[255, 251, 0, 255, 251, 0]);
    assert_eq!(reply, [255, 253, 0]);
    assert_eq!(codec.receive(b"\r\0").0, b"\r\0");
    assert_eq!(&**codec.encode(b"\r").0, b"\r\n");
    assert_eq!(codec.receive(&[255, 253, 0]).1, [255, 251, 0]);
    assert_eq!(&**codec.encode(b"\r\xff").0, b"\r\xff\xff");
    assert_eq!(codec.receive(&[255, 254, 0, 255, 254, 0]).1, [255, 252, 0]);
    assert_eq!(&**codec.encode(b"\r").0, b"\r\n");
}

#[test]
fn subnegotiation_is_bounded_and_fragment_safe() {
    let mut codec = Codec::new(dimensions(80, 24));
    let request = [255, 250, 24, 1, 255, 240];
    assert!(codec.receive(&request).1.is_empty());
    assert!(codec.receive(&[255, 253, 24, 255, 250, 24, 1]).1.is_empty());
    for _ in 0..64 {
        assert_eq!(codec.receive(&[0; CHUNK]), (vec![], vec![]));
    }
    assert_eq!(
        codec.receive(b"\xff\xff\xf0\xff\xf0ok"),
        (b"ok".to_vec(), vec![])
    );
    let mut answer = Vec::new();
    for byte in request {
        let (data, reply) = codec.receive(&[byte]);
        assert!(data.is_empty());
        answer.extend(reply);
    }
    assert_eq!(answer, b"\xff\xfa\x18\0xterm-256color\xff\xf0");
}

fn until(mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !ready() {
        assert!(Instant::now() < deadline, "timed out waiting for loopback");
        thread::sleep(Duration::from_millis(5));
    }
}

fn loopback(raw: bool) -> (Telnet, TcpStream) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let client = Telnet::connect("127.0.0.1", port, raw, 255, 24, || {});
    until(|| client.online() || client.finished());
    assert!(client.online(), "{}", client.status());
    let (server, _) = listener.accept().unwrap();
    server
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    server
        .set_write_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    (client, server)
}

fn expect_wire(server: &mut TcpStream, expected: &[u8]) {
    let mut bytes = vec![0; expected.len()];
    server.read_exact(&mut bytes).unwrap();
    assert_eq!(bytes, expected);
}

fn expect_display(client: &Telnet, expected: &[u8]) {
    let mut received = Vec::new();
    until(|| {
        while let Some(part) = client.next_chunk() {
            received.extend(part);
        }
        received.len() >= expected.len()
    });
    assert_eq!(received, expected);
}

#[test]
fn telnet_loopback_naws_echo_and_disconnect() {
    let (client, mut server) = loopback(false);
    expect_wire(
        &mut server,
        &[
            255, 253, 1, 255, 253, 3, 255, 251, 3, 255, 251, 24, 255, 251, 31,
        ],
    );
    server
        .write_all(&[255, 252, 1, 255, 253, 31, 255, 253, 31])
        .unwrap();
    expect_wire(&mut server, &[255, 250, 31, 0, 255, 255, 0, 24, 255, 240]);
    client.resize(511, 255);
    expect_wire(
        &mut server,
        &[255, 250, 31, 1, 255, 255, 0, 255, 255, 255, 240],
    );
    assert!(client.send(b"hi\r".to_vec()));
    expect_wire(&mut server, b"hi\r\n");
    expect_display(&client, b"hi\r\n");
    server.write_all(b"\xff\xfb\x01login: ").unwrap();
    expect_wire(&mut server, &[255, 253, 1]);
    expect_display(&client, b"login: ");
    assert!(client.send(b"test\r".to_vec()));
    expect_wire(&mut server, b"test\r\n");
    server.shutdown(Shutdown::Write).unwrap();
    until(|| client.finished());
    assert!(!client.online());
    assert!(!client.send(vec![1]));
    assert!(client.next_chunk().is_none());
}

#[test]
fn raw_loopback_is_transparent_and_closes_on_drop() {
    let (client, mut server) = loopback(true);
    client.resize(120, 25);
    let bytes = b"\xff\xfd\x01\r\0\n\xff";
    assert!(!client.send(vec![0; MAX_INPUT + 1]));
    assert!(client.send(bytes.to_vec()));
    expect_wire(&mut server, bytes);
    server.write_all(bytes).unwrap();
    expect_display(&client, bytes);
    drop(client);
    assert_eq!(server.read(&mut [0]).unwrap(), 0);
}

#[test]
fn resize_follows_negotiated_window_lifetime() {
    let mut codec = Codec::new(dimensions(80, 24));
    assert!(codec.resize(dimensions(100, 40)).is_none());
    let first = codec.receive(&[255, 253, 31]).1;
    assert_eq!(first, [255, 250, 31, 0, 100, 0, 40, 255, 240]);
    assert!(codec.resize(dimensions(100, 40)).is_none());
    assert_eq!(codec.receive(&[255, 254, 31]).1, [255, 252, 31]);
    assert!(codec.resize(dimensions(120, 45)).is_none());
    assert_eq!(
        codec.receive(&[255, 253, 31]).1,
        [255, 251, 31, 255, 250, 31, 0, 120, 0, 45, 255, 240]
    );
}

#[test]
fn dropping_tab_releases_worker_even_when_display_is_full() {
    let (client, mut server) = loopback(true);
    let worker = Arc::downgrade(&client.shared);
    server.write_all(&vec![b'a'; 40 * CHUNK]).unwrap();
    // Do not drain display output. The bounded channel must not keep the
    // worker alive when the UI closes a tab in the middle of a large output.
    drop(client);
    until(|| worker.upgrade().is_none());
}
