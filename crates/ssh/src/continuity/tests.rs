mod access;
mod idle;
mod proxy;
use super::Tmux;
use crate::{Event, Input, Login, Session};
use russh::{
    Channel, ChannelId, Error, Pty,
    keys::{Algorithm, PrivateKey},
    server::{self, Msg},
};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{net::TcpListener, time::timeout};
use zeroize::Zeroizing;

#[derive(Clone, Default)]
struct Fixture(Arc<Mutex<Vec<Vec<u8>>>>);

impl server::Handler for Fixture {
    type Error = Error;

    async fn auth_password(&mut self, _: &str, _: &str) -> Result<server::Auth, Error> {
        self.0.lock().unwrap().push(b"auth".to_vec());
        Ok(server::Auth::Accept)
    }

    async fn channel_open_session(
        &mut self,
        _: Channel<Msg>,
        reply: server::ChannelOpenHandle,
        _: &mut server::Session,
    ) -> Result<(), Error> {
        reply.accept().await;
        Ok(())
    }

    async fn pty_request(
        &mut self,
        channel: ChannelId,
        _: &str,
        _: u32,
        _: u32,
        _: u32,
        _: u32,
        _: &[(Pty, u32)],
        session: &mut server::Session,
    ) -> Result<(), Error> {
        session.channel_success(channel)
    }

    async fn exec_request(
        &mut self,
        channel: ChannelId,
        command: &[u8],
        session: &mut server::Session,
    ) -> Result<(), Error> {
        session.channel_success(channel)?;
        if command == b"command -v tmux >/dev/null 2>&1" {
            session.exit_status_request(channel, 0)?;
            session.close(channel)?;
        } else {
            self.0.lock().unwrap().push(command.to_vec());
        }
        Ok(())
    }

    async fn subsystem_request(
        &mut self,
        channel: ChannelId,
        name: &str,
        session: &mut server::Session,
    ) -> Result<(), Error> {
        assert_eq!(name, "sftp");
        session.channel_success(channel)
    }

    async fn data(
        &mut self,
        channel: ChannelId,
        data: &[u8],
        session: &mut server::Session,
    ) -> Result<(), Error> {
        if data == [0, 0, 0, 5, 1, 0, 0, 0, 3] {
            return session.data(channel, vec![0, 0, 0, 5, 2, 0, 0, 0, 3]);
        }
        self.0.lock().unwrap().push(data.to_vec());
        if data == b"exit" {
            session.eof(channel)?;
            session.close(channel)
        } else {
            Err(Error::Disconnect)
        }
    }
}

async fn next(s: &Session) -> Event {
    timeout(Duration::from_secs(5), async {
        loop {
            if let Some(event) = s.next_event() {
                return event;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("SSH event")
}

fn fixture_login(
    server: &TcpListener,
    dir: &tempfile::TempDir,
    files_only: bool,
) -> impl Fn() -> Login + Clone + Send + 'static + use<> {
    let port = server.local_addr().unwrap().port();
    let pins = dir.path().join("pins");
    move || Login {
        method: Default::default(),
        proxy: None,
        jump: None,
        host: "127.0.0.1".into(),
        port,
        user: "fixture".into(),
        secret: Zeroizing::new("temporary".into()),
        key: None,
        pins: pins.clone(),
        files_only,
    }
}

fn host() -> Arc<server::Config> {
    let mut cfg = server::Config::default();
    cfg.keys = vec![PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519).unwrap()];
    Arc::new(cfg)
}

#[tokio::test(flavor = "current_thread")]
async fn reconnect_reuses_tmux_id_without_replaying_data_and_refuses_changed_host() {
    let server = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    let login = fixture_login(&server, &dir, false);
    let log = Fixture::default();
    let handler = log.clone();
    let original = host();
    let swapped = host();
    let listener = tokio::spawn(async move {
        for config in [original.clone(), original, swapped] {
            let (socket, _) = server.accept().await.unwrap();
            let _running = server::run_stream(config, socket, handler.clone())
                .await
                .unwrap();
        }
    });
    let size = (80, 24);
    let tmux = Tmux::create().unwrap();
    let first = Session::open_with(login(), size, Some(tmux), || {}).unwrap();
    let Event::Verify {
        reply, fingerprint, ..
    } = next(&first).await
    else {
        panic!("first login")
    };
    reply.send(true).unwrap();
    assert!(matches!(
        next(&first).await,
        Event::Ready { tmux: true, .. }
    ));
    assert!(first.send(Input::Data(b"once".to_vec())));
    assert!(matches!(next(&first).await, Event::Lost(_)));
    let reconnect = || {
        let login = login.clone();
        Session::resume(
            move || Ok(login()),
            size,
            Some(tmux),
            fingerprint.clone(),
            Duration::ZERO,
            || {},
        )
        .unwrap()
    };
    let second = reconnect();
    assert!(matches!(
        next(&second).await,
        Event::Ready { tmux: true, .. }
    ));
    assert!(second.send(Input::Data(b"exit".to_vec())));
    assert!(matches!(next(&second).await, Event::Closed(None)));
    let third = reconnect();
    let Event::Closed(Some(e)) = next(&third).await else {
        panic!("must refuse a changed fingerprint")
    };
    assert!(e.contains("отпечаток"), "{e}");
    listener.await.unwrap();
    let cmd = tmux.command().into_bytes();
    assert_eq!(
        *log.0.lock().unwrap(),
        [
            b"auth".to_vec(),
            cmd.clone(),
            b"once".to_vec(),
            b"auth".to_vec(),
            cmd,
            b"exit".to_vec()
        ]
    );
    let offline = reconnect();
    assert!(matches!(next(&offline).await, Event::Lost(_)));
}

#[tokio::test(flavor = "current_thread")]
async fn standalone_sftp_survives_transport_restart() {
    let server = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    let login = fixture_login(&server, &dir, true);
    let (cut, interrupted) = tokio::sync::oneshot::channel();
    let listener = tokio::spawn(async move {
        let cfg = host();
        let (socket, _) = server.accept().await.unwrap();
        let (_handle, task) = server::start_stream(cfg.clone(), socket, Fixture::default())
            .await
            .unwrap();
        tokio::select! {
            _ = interrupted => {},
            _ = task => panic!("unexpected disconnect"),
        }
        let (socket, _) = server.accept().await.unwrap();
        let _running = server::run_stream(cfg, socket, Fixture::default())
            .await
            .unwrap();
    });
    let size = (80, 24);
    let first = Session::open(login(), size, || {}).unwrap();
    let Event::Verify {
        reply, fingerprint, ..
    } = next(&first).await
    else {
        panic!("first login")
    };
    reply.send(true).unwrap();
    assert!(matches!(
        next(&first).await,
        Event::Ready { tmux: false, .. }
    ));
    cut.send(()).unwrap();
    assert!(matches!(next(&first).await, Event::Lost(_)));
    let second = Session::resume(
        move || Ok(login()),
        size,
        None,
        fingerprint,
        Duration::ZERO,
        || {},
    )
    .unwrap();
    assert!(matches!(
        next(&second).await,
        Event::Ready { tmux: false, .. }
    ));
    assert!(second.files(crate::sftp::Request::Restore));
    assert!(
        matches!(next(&second).await, Event::Files(crate::sftp::Update::Jobs(Ok(rows), true)) if rows.is_empty())
    );
    listener.await.unwrap();
}

#[test]
fn cancellation_during_backoff_drops_secret_loader_without_calling_it() {
    let (tx, rx) = std::sync::mpsc::channel();
    let pending = Session::resume(
        move || {
            tx.send(()).unwrap();
            Err("unexpected credential read".into())
        },
        (80, 24),
        None,
        "test".into(),
        Duration::from_secs(30),
        || {},
    )
    .unwrap();
    drop(pending);
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(2)),
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
    );
}
