use super::*;
use russh::MethodKind::{KeyboardInteractive, Password};

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Pam,
    SecondFactor,
    Reject,
    Manual,
}

struct Pam {
    mode: Mode,
    calls: Arc<Mutex<Vec<&'static str>>>,
    prompted: bool,
}

impl server::Handler for Pam {
    type Error = Error;

    async fn auth_none(&mut self, _: &str) -> Result<server::Auth, Error> {
        self.calls.lock().unwrap().push("discover");
        let methods: &[russh::MethodKind] = if self.mode == Mode::Pam {
            &[KeyboardInteractive]
        } else {
            &[Password, KeyboardInteractive]
        };
        Ok(server::Auth::Reject {
            proceed_with_methods: Some(methods.into()),
            partial_success: false,
        })
    }

    async fn auth_password(&mut self, _: &str, password: &str) -> Result<server::Auth, Error> {
        self.calls.lock().unwrap().push("password");
        assert_eq!(password, "temporary");
        Ok(server::Auth::Reject {
            proceed_with_methods: Some([KeyboardInteractive].as_slice().into()),
            partial_success: self.mode == Mode::SecondFactor,
        })
    }

    async fn auth_keyboard_interactive<'a>(
        &'a mut self,
        _: &str,
        _: &str,
        response: Option<server::Response<'a>>,
    ) -> Result<server::Auth, Error> {
        if let Some(mut pending) = response {
            let value = pending.next().unwrap();
            assert!(pending.next().is_none());
            if self.mode != Mode::Pam || self.prompted {
                assert_eq!(value.as_ref(), b"manual");
                return Ok(server::Auth::Accept);
            }
            assert_eq!(value.as_ref(), b"temporary");
            self.prompted = true;
        }
        self.calls.lock().unwrap().push("challenge");
        let text = if self.prompted {
            "Password:"
        } else {
            "Password for fixture@bsd.local: "
        };
        Ok(server::Auth::Partial {
            name: "".into(),
            instructions: "".into(),
            prompts: Cow::Owned(vec![(text.into(), false)]),
        })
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

    async fn subsystem_request(
        &mut self,
        channel: ChannelId,
        name: &str,
        session: &mut server::Session,
    ) -> Result<(), Error> {
        Fixture::default()
            .subsystem_request(channel, name, session)
            .await
    }

    async fn data(
        &mut self,
        channel: ChannelId,
        data: &[u8],
        session: &mut server::Session,
    ) -> Result<(), Error> {
        Fixture::default().data(channel, data, session).await
    }
}

async fn login(mode: Mode, trust: bool) {
    let server = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    let mut login = fixture_login(&server, &dir, true)();
    if mode == Mode::Manual {
        login.method = Method::Interactive;
        login.secret.clear();
    }
    let calls = Arc::new(Mutex::new(Vec::new()));
    let handler = Pam {
        mode,
        calls: calls.clone(),
        prompted: false,
    };
    tokio::spawn(async move {
        let mut cfg = host();
        Arc::get_mut(&mut cfg).unwrap().auth_rejection_time = Duration::ZERO;
        let (socket, _) = server.accept().await.unwrap();
        if let Ok(server) = server::run_stream(cfg, socket, handler).await {
            let _ = server.await;
        }
    });
    let client = Session::open(login, (80, 24), || {}).unwrap();
    let Event::Verify { reply, .. } = next(&client).await else {
        panic!("host verification")
    };
    assert!(calls.lock().unwrap().is_empty());
    reply.send(trust).unwrap();
    if !trust || mode == Mode::Reject {
        assert!(matches!(next(&client).await, Event::Closed(_)));
        let expected: &[&str] = if trust {
            &["discover", "password"]
        } else {
            &[]
        };
        assert_eq!(*calls.lock().unwrap(), expected);
        return;
    }
    let Event::Challenge { message, reply } = next(&client).await else {
        panic!("manual challenge")
    };
    let expected: &[&str] = match mode {
        Mode::Pam => {
            assert!(message.ends_with("Password:"));
            &["discover", "challenge", "challenge"]
        }
        Mode::SecondFactor => &["discover", "password", "challenge"],
        Mode::Manual => &["challenge"],
        Mode::Reject => unreachable!(),
    };
    assert_eq!(*calls.lock().unwrap(), expected);
    reply.send(Some(Zeroizing::new("manual".into()))).unwrap();
    assert!(matches!(next(&client).await, Event::Ready { .. }));
}

#[tokio::test]
async fn openpam_uses_password_once_and_only_after_trust() {
    login(Mode::Pam, false).await;
    login(Mode::Pam, true).await;
}

#[tokio::test]
async fn password_rejection_does_not_retry_pam() {
    login(Mode::Reject, true).await;
}

#[tokio::test]
async fn mfa_and_interactive_login_never_autofill() {
    login(Mode::SecondFactor, true).await;
    login(Mode::Manual, true).await;
}
