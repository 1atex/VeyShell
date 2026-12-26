use super::{Event, Events, Tmux, trust::Verifier};
use russh::{ChannelMsg, client};
use tokio::{
    sync::watch,
    time::{Duration, sleep, timeout},
};

#[derive(Debug, PartialEq, Eq)]
pub enum Directory {
    Path(String),
    Busy,
    Unavailable,
}

fn parse(output: &[u8]) -> Directory {
    let Some(data) = output.strip_suffix(b"\n") else {
        return Directory::Unavailable;
    };
    let Some(line) = data.split(|b| *b == b'\n').next_back() else {
        return Directory::Unavailable;
    };
    if line == b"VCD_BUSY" {
        return Directory::Busy;
    }
    let Some(path) = line
        .strip_prefix(b"VCD1 ")
        .and_then(|b| std::str::from_utf8(b).ok())
    else {
        return Directory::Unavailable;
    };
    if path.len() > 4096
        || !path.starts_with('/')
        || path.starts_with("//")
        || path.contains(char::is_control)
        || path.split('/').any(|s| matches!(s, "." | ".."))
    {
        return Directory::Unavailable;
    }
    Directory::Path(path.into())
}

async fn read(ssh: &client::Handle<Verifier>, tmux: Option<Tmux>) -> anyhow::Result<Directory> {
    let mut ch = ssh.channel_open_session().await?;
    if let Some(id) = tmux {
        ch.exec(
            true,
            format!(
                "tmux display-message -p -t '={}:' 'VCD1 #{{pane_current_path}}'",
                id.name()
            ),
        )
        .await?;
    } else {
        ch.exec(true, include_str!("directory.sh").replace('\r', ""))
            .await?;
    }
    let mut output = Vec::new();
    let mut success = false;
    while let Some(msg) = ch.wait().await {
        match msg {
            ChannelMsg::Data { data } if data.len() + output.len() <= 16384 => {
                output.extend_from_slice(&data)
            }
            ChannelMsg::Failure | ChannelMsg::Data { .. } => return Ok(Directory::Unavailable),
            ChannelMsg::ExitStatus { exit_status } => success = exit_status == 0,
            ChannelMsg::Close => break,
            _ => {}
        }
    }
    Ok(if success {
        parse(&output)
    } else {
        Directory::Unavailable
    })
}

// A watch slot keeps only the last pending request, with no idle polling.
pub(super) async fn serve(
    ssh: &client::Handle<Verifier>,
    tmux: Option<Tmux>,
    mut requests: watch::Receiver<u64>,
    out: &Events,
) {
    while requests.changed().await.is_ok() {
        let id = *requests.borrow_and_update();
        if id == 0 {
            continue;
        }
        sleep(Duration::from_millis(180)).await;
        if *requests.borrow() != id {
            continue;
        }
        let result = timeout(Duration::from_secs(5), read(ssh, tmux))
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or(Directory::Unavailable);
        if *requests.borrow() == id && out.post(Event::Directory(id, result)).await.is_err() {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_tagged_absolute_cwd_is_accepted() {
        assert_eq!(
            parse("banner\nVCD1 /a/б в\n".as_bytes()),
            Directory::Path("/a/б в".into())
        );
        assert_eq!(parse(b"VCD_BUSY\n"), Directory::Busy);
        for src in [
            "VCD1 //server/share\n",
            "VCD1 /a/../b\n",
            "VCD1 /unsafe\nx\n",
            "VCD1 /x\t\n",
            "VCD1 relative\n",
            "VCD1 /partial",
        ] {
            assert_eq!(parse(src.as_bytes()), Directory::Unavailable);
        }
    }
}
