//! A loopback RFB peer exercises the same socket, framing and worker as a tab.
use super::{State, Vnc};
use std::{
    io::{ErrorKind, Read, Write},
    net::{TcpListener, TcpStream},
    sync::mpsc::{self, Receiver},
    time::{Duration, Instant},
};

const WAIT: Duration = Duration::from_secs(5);

struct Peer {
    tab: Vnc,
    socket: TcpStream,
    wake: Receiver<()>,
}

impl Peer {
    fn open(password: &str) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let (tx, wake) = mpsc::channel();
        let tab = Vnc::connect(
            "127.0.0.1",
            listener.local_addr().unwrap().port(),
            password.to_owned().into(),
            move || {
                let _ = tx.send(());
            },
        );
        let start = Instant::now();
        let socket = loop {
            match listener.accept() {
                Ok((s, _)) => break s,
                Err(e) if e.kind() == ErrorKind::WouldBlock && start.elapsed() < WAIT => {
                    std::thread::sleep(Duration::from_millis(1))
                }
                Err(e) => panic!("VNC peer never connected: {e}"),
            }
        };
        socket.set_nonblocking(false).unwrap();
        socket.set_read_timeout(Some(WAIT)).unwrap();
        socket.set_write_timeout(Some(WAIT)).unwrap();
        socket.set_nodelay(true).unwrap();
        Self { tab, socket, wake }
    }

    fn send(&mut self, data: &[u8]) {
        self.socket.write_all(data).unwrap();
    }
    fn expect(&mut self, expected: &[u8]) {
        let mut got = vec![0; expected.len()];
        self.socket.read_exact(&mut got).unwrap();
        assert_eq!(got, expected);
    }
    fn observe(&self, state: State) {
        self.wake.recv_timeout(WAIT).unwrap();
        assert_eq!(self.tab.shared.state.lock().unwrap().0, state);
        assert_eq!(self.tab.finished(), state != State::Live);
    }
    fn version(&mut self, minor: u8) {
        let banner = format!("RFB 003.{minor:03}\n");
        self.send(banner.as_bytes());
        self.expect(banner.as_bytes());
    }
    fn start(minor: u8, password: bool) -> Self {
        let mut peer = Self::open(if password { "lab123" } else { "" });
        peer.version(minor);
        let mode = if password { 2 } else { 1 };
        if minor == 3 {
            peer.send(&[0, 0, 0, mode]);
        } else {
            peer.send(&[2, 1, 2]);
            peer.expect(&[mode]);
        }
        if password {
            peer.send(&[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15]);
            peer.expect(&[
                48, 200, 69, 198, 68, 18, 3, 206, 105, 120, 118, 155, 118, 162, 225, 130,
            ]);
        }
        if password || minor == 8 {
            peer.send(&[0; 4]);
        }
        peer.expect(&[1]); // shared desktop
        peer.send(&[0, 2, 0, 1]);
        peer.send(&[32, 24, 0, 1, 0, 255, 0, 255, 0, 255, 16, 8, 0, 0, 0, 0]);
        peer.send(&[0, 0, 0, 1, b'x']);
        peer.expect(&[
            0, 0, 0, 0, 32, 24, 0, 1, 0, 255, 0, 255, 0, 255, 16, 8, 0, 0, 0, 0,
        ]);
        peer.expect(&[2, 0, 0, 2, 0, 0, 0, 0, 255, 255, 255, 33]);
        peer.expect(&[3, 0, 0, 0, 0, 0, 0, 2, 0, 1]);
        peer
    }
}

#[test]
fn handshake_and_frame_all_supported_versions() {
    for version in [3, 7, 8] {
        for password in [false, true] {
            let mut peer = Peer::start(version, password);
            peer.send(&[
                0, 0, 0, 1, 0, 0, 0, 0, 0, 2, 0, 1, 0, 0, 0, 0, 3, 2, 1, 0, 6, 5, 4, 99,
            ]);
            peer.observe(State::Live);
            peer.expect(&[3, 1, 0, 0, 0, 0, 0, 2, 0, 1]);
            assert_eq!(peer.tab.frame().unwrap().bgra, [3, 2, 1, 255, 6, 5, 4, 255]);
            peer.socket.shutdown(std::net::Shutdown::Both).unwrap();
            peer.observe(State::Closed);
            assert!(peer.tab.frame().is_none());
        }
    }
}

#[test]
fn fragmented_patch_concurrent_input_and_resize() {
    let mut peer = Peer::start(8, false);
    peer.send(&[2, 3, 0, 0, 0, 0, 0, 0, 2, 65, 66]); // bell, cut text
    peer.send(&[
        0, 0, 0, 1, 0, 0, 0, 0, 0, 2, 0, 1, 0, 0, 0, 0, 1, 2, 3, 0, 4, 5, 6, 0,
    ]);
    peer.observe(State::Live);
    peer.expect(&[3, 1, 0, 0, 0, 0, 0, 2, 0, 1]);
    let first = peer.tab.frame().unwrap();
    peer.send(&[0, 0, 0, 1, 0, 1, 0, 0, 0, 1, 0, 1, 0, 0, 0, 0, 9]);
    peer.tab.pointer(1, 0, 1);
    peer.tab.pointer(1, 0, 0);
    peer.tab.key(0xff0d, true);
    peer.tab.key(0xff0d, false);
    peer.expect(&[5, 1, 0, 1, 0, 0, 5, 0, 0, 1, 0, 0]);
    peer.expect(&[4, 1, 0, 0, 0, 0, 255, 13, 4, 0, 0, 0, 0, 0, 255, 13]);
    peer.send(&[8, 7, 0]);
    peer.observe(State::Live);
    assert_eq!(first.bgra, [1, 2, 3, 255, 4, 5, 6, 255]);
    assert_eq!(peer.tab.frame().unwrap().bgra, [1, 2, 3, 255, 9, 8, 7, 255]);
    peer.expect(&[3, 1, 0, 0, 0, 0, 0, 2, 0, 1]);
    peer.send(&[0, 0, 0, 1, 0, 0, 0, 0, 0, 1, 0, 2, 255, 255, 255, 33]);
    peer.observe(State::Live);
    peer.expect(&[3, 0, 0, 0, 0, 0, 0, 1, 0, 2]);
    let resized = peer.tab.frame().unwrap();
    assert_eq!((resized.width, resized.height), (1, 2));
    assert_eq!(resized.bgra, [0, 0, 0, 255, 0, 0, 0, 255]);
}

#[test]
fn disjoint_rectangles_apply_together_in_wire_order() {
    let mut peer = Peer::start(8, false);
    peer.send(&[0, 0, 0, 2, 0, 1, 0, 0, 0, 1, 0, 1, 0, 0, 0, 0, 4, 5, 6, 0]);
    assert!(peer.tab.frame().is_none());
    peer.send(&[0, 0, 0, 0, 0, 1, 0, 1, 0, 0, 0, 0, 1, 2, 3, 0]);
    peer.observe(State::Live);
    assert_eq!(peer.tab.frame().unwrap().bgra, [1, 2, 3, 255, 4, 5, 6, 255]);
}

#[test]
fn reject_long_password_without_truncating_it() {
    let (tx, wake) = mpsc::channel();
    let tab = Vnc::connect("127.0.0.1", 0, "123456789".to_owned().into(), move || {
        let _ = tx.send(());
    });
    wake.recv_timeout(WAIT).unwrap();
    assert_eq!(tab.shared.state.lock().unwrap().0, State::PasswordLength);
    assert!(tab.finished());
}

#[test]
fn forbid_downgrade_and_report_login_errors() {
    let mut peer = Peer::open("lab123");
    peer.version(8);
    peer.send(&[1, 1]);
    peer.observe(State::Unsupported);
    let mut peer = Peer::open("");
    peer.version(8);
    peer.send(&[1, 2]);
    peer.observe(State::NeedPassword);
    let mut peer = Peer::open("lab123");
    peer.version(3);
    peer.send(&[0, 0, 0, 2]);
    peer.send(&[0; 16]);
    peer.socket.read_exact(&mut [0; 16]).unwrap();
    peer.send(&[0, 0, 0, 1]);
    peer.observe(State::Denied);
}

#[test]
fn reject_malformed_messages_before_payload() {
    for (msg, state) in [
        (
            &[0, 0, 0, 1, 255, 255, 0, 0, 0, 2, 0, 1, 0, 0, 0, 0][..],
            State::Invalid,
        ),
        (
            &[0, 0, 0, 1, 0, 0, 0, 1, 0, 1, 0, 1, 0, 0, 0, 0],
            State::Invalid,
        ),
        (
            &[0, 0, 0, 1, 0, 0, 0, 0, 32, 0, 32, 0, 255, 255, 255, 33],
            State::TooLarge,
        ),
        (&[0, 0, 255, 255], State::Invalid),
        (&[3, 0, 0, 0, 255, 255, 255, 255], State::Invalid),
    ] {
        let mut peer = Peer::start(8, false);
        peer.send(msg);
        peer.observe(state);
        assert!(peer.tab.frame().is_none());
    }
}

#[test]
fn closing_tab_interrupts_a_stalled_handshake() {
    let mut peer = Peer::open("");
    peer.send(b"RFB");
    drop(peer.tab);
    peer.wake.recv_timeout(WAIT).unwrap();
    match peer.socket.read(&mut [0]) {
        Ok(0) => (),
        Err(e) if e.kind() == ErrorKind::ConnectionReset => (),
        other => panic!("VNC stream did not close: {other:?}"),
    }
}
