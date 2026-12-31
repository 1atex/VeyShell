use super::*;
use tokio::sync::oneshot;

async fn stalled_peer(silent: bool) {
    let server = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    let login = fixture_login(&server, &dir, false);
    let (cut, interrupted) = oneshot::channel();
    let listener = tokio::spawn(async move {
        let mut cfg = host();
        // Never allow any terminal data to be written. The client must
        // keep processing the transport even while waiting for window credit.
        Arc::get_mut(&mut cfg).unwrap().window_size = 0;
        let (socket, _) = server.accept().await.unwrap();
        let (_handle, task) = server::start_stream(cfg, socket, Fixture::default())
            .await
            .unwrap();
        tokio::pin!(task);
        tokio::select! {
            _ = interrupted => {},
            _ = &mut task => panic!("unexpected disconnect"),
        }
        if silent {
            // Hold the socket open without polling SSH or answering keepalives.
            std::future::pending::<()>().await;
        }
    });
    let client =
        Session::open_with(login(), (80, 24), Some(Tmux::create().unwrap()), || {}).unwrap();
    let Event::Verify { reply, .. } = next(&client).await else {
        panic!("first login")
    };
    reply.send(true).unwrap();
    assert!(matches!(next(&client).await, Event::Ready { .. }));
    if !silent {
        assert!(client.send(Input::Data(b"test".to_vec())));
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    cut.send(()).unwrap();
    if silent {
        tokio::time::sleep(Duration::from_secs(88)).await;
    }
    assert!(matches!(next(&client).await, Event::Lost(_)));
    assert!(client.ended());
    listener.abort();
}

#[tokio::test]
async fn transport_loss_interrupts_blocked_terminal_write() {
    stalled_peer(false).await;
}

#[tokio::test]
#[ignore = "uses the production keepalive interval, takes 90 seconds"]
async fn silent_peer_times_out_without_user_input() {
    stalled_peer(true).await;
}
