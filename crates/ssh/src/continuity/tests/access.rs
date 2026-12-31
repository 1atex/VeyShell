use super::*;
use crate::{Jump, Method};
use std::borrow::Cow;

mod pam;

struct Gateway(Option<russh::keys::PublicKey>);
impl server::Handler for Gateway {
    type Error = Error;

    async fn auth_publickey(
        &mut self,
        user: &str,
        key: server::VerifiedPublicKey<'_>,
    ) -> Result<server::Auth, Error> {
        assert_eq!(user, "fixture");
        assert_eq!(self.0.as_ref(), Some(key.public_key));
        Ok(server::Auth::Accept)
    }
    async fn auth_keyboard_interactive<'a>(
        &'a mut self,
        user: &str,
        _: &str,
        response: Option<server::Response<'a>>,
    ) -> Result<server::Auth, Error> {
        assert!(self.0.is_none());
        assert_eq!(user, "fixture");
        if let Some(mut pending) = response {
            assert_eq!(pending.next().unwrap().as_ref(), b"fixture-answer");
            assert_eq!(pending.next().unwrap().as_ref(), b"another-answer");
            assert!(pending.next().is_none());
            return Ok(server::Auth::Accept);
        }
        Ok(server::Auth::Partial {
            name: "Interactive".into(),
            instructions: "Test".into(),
            prompts: Cow::Owned(vec![("First".into(), false), ("Second".into(), true)]),
        })
    }

    async fn channel_open_direct_tcpip(
        &mut self,
        stream: Channel<Msg>,
        target: &str,
        port: u32,
        _: &str,
        _: u32,
        reply: server::ChannelOpenHandle,
        _: &mut server::Session,
    ) -> Result<(), Error> {
        assert_eq!((target, port), ("internal.invalid", 2022));
        reply.accept().await;
        tokio::spawn(async move {
            let session = server::run_stream(host(), stream.into_stream(), Fixture::default())
                .await
                .unwrap();
            let _ = session.await;
        });
        Ok(())
    }
}

async fn via_gateway(identity: Option<russh::keys::PublicKey>) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    let make = fixture_login(&listener, &dir, true);
    let mut target = make();
    target.host = "internal.invalid".into();
    target.port = 2022;
    let mut gateway = make();
    gateway.secret.clear();
    let interactive = identity.is_none();
    gateway.method = if interactive {
        Method::Interactive
    } else {
        Method::Agent
    };
    target.jump = Some(Jump {
        login: Box::new(gateway),
        fingerprint: None,
    });
    let pins = target.pins.clone();
    tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        let server = server::run_stream(host(), socket, Gateway(identity))
            .await
            .unwrap();
        let _ = server.await;
    });
    let session = Session::open(target, (80, 24), || {}).unwrap();
    let Event::Verify {
        reply,
        gateway: true,
        fingerprint: hop,
        ..
    } = next(&session).await
    else {
        panic!("gateway pin")
    };
    reply.send(true).unwrap();
    if interactive {
        for (question, value) in [("First", "fixture-answer"), ("Second", "another-answer")] {
            let Event::Challenge { message, reply } = next(&session).await else {
                panic!("interactive challenge")
            };
            assert!(message.contains("Шлюз") && message.ends_with(question));
            reply.send(Some(Zeroizing::new(value.into()))).unwrap();
        }
    }
    let pin = match next(&session).await {
        Event::Verify {
            gateway: false,
            address,
            reply,
            fingerprint,
        } => {
            assert_eq!(address, "[internal.invalid]:2022");
            reply.send(true).unwrap();
            fingerprint
        }
        Event::Closed(err) => panic!("{err:?}"),
        _ => panic!("target pin"),
    };
    let Event::Ready {
        fingerprint,
        gateway: Some(actual),
        ..
    } = next(&session).await
    else {
        panic!("SFTP not ready")
    };
    assert_eq!(fingerprint, pin);
    assert_eq!(actual, hop);
    assert_ne!(pin, hop);
    assert_eq!(std::fs::read_to_string(pins).unwrap().lines().count(), 2);
}

#[tokio::test(flavor = "current_thread")]
async fn interactive_gateway_prompts_after_trust_and_pins_target() {
    via_gateway(None).await;
}

#[cfg(windows)]
#[tokio::test(flavor = "current_thread")]
async fn isolated_windows_agent_signs_gateway_auth() {
    use russh::keys::agent::{client::AgentClient, server::serve};
    use tokio::net::windows::named_pipe::ServerOptions;
    let path = crate::authentication::pipe_name();
    let first = ServerOptions::new()
        .first_pipe_instance(true)
        .create(path)
        .unwrap();
    let mut seed = AgentClient::connect_named_pipe(path).await.unwrap();

    let next = ServerOptions::new().create(path).unwrap();
    let streams = futures_util::stream::iter([first, next]);
    use futures_util::StreamExt;
    tokio::spawn(serve(
        Box::pin(streams.then(|s| async move {
            s.connect().await?;
            Ok(s)
        })),
        (),
    ));
    let key = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519).unwrap();
    seed.add_identity(&key, &[]).await.unwrap();
    via_gateway(Some(key.public_key().clone())).await;
}
