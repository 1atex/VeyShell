use anyhow::{Result, bail};
use russh::{
    Channel, ChannelMsg, client,
    keys::{Algorithm, PublicKey},
};
use std::time::Duration;
use tokio::time::timeout;
use veyra_i18n::tr;

const COMMAND: &str = concat!("python3 -I -S -c '", include_str!("enroll.py"), "'");
fn msg_stage_error() -> &'static str {
    tr!(
        "Установка не подтверждена. Проверьте Python 3, права, дубликаты и содержимое ~/.ssh/authorized_keys."
    )
}
fn msg_commit_error() -> &'static str {
    tr!("Сервер не подтвердил сохранение ключа. Проверьте ~/.ssh/authorized_keys.")
}
fn msg_rollback_error() -> &'static str {
    tr!("Откат не подтверждён. Проверьте ~/.ssh/authorized_keys вручную, ключ мог остаться.")
}

type Session = Channel<client::Msg>;

pub(super) struct Staged {
    channel: Option<Session>,
}

// A cancelled future must not keep the provisional grant alive for the lifetime
// of the SSH connection. The server also expires it if the runtime shuts down.
impl Drop for Staged {
    fn drop(&mut self) {
        if let Some(ch) = self.channel.take()
            && let Ok(runtime) = tokio::runtime::Handle::try_current()
        {
            runtime.spawn(async move {
                let _ = timeout(Duration::from_secs(1), async {
                    let _ = ch.eof().await;
                    let _ = ch.close().await;
                })
                .await;
            });
        }
    }
}

fn record(public: &str) -> Option<String> {
    let line = public.strip_suffix('\n').unwrap_or(public);
    if line.len() != 86 || !line.ends_with(" Veyra") {
        return None;
    }
    let key = PublicKey::from_openssh(line).ok()?;
    (key.algorithm() == Algorithm::Ed25519 && key.to_openssh().ok()? == line)
        .then(|| format!("{line}\n"))
}

// Never surface remote stderr, signal text or untrusted protocol bytes.
async fn bounded<T>(error: &'static str, work: impl Future<Output = Result<T>>) -> Result<T> {
    match timeout(Duration::from_secs(10), work).await {
        Ok(Ok(value)) => Ok(value),
        _ => bail!("{error}"),
    }
}

async fn reply(ch: &mut Session, mut remaining: &[u8], final_reply: bool) -> Result<()> {
    let mut exited = false;
    for _ in 0..64 {
        match ch.wait().await {
            Some(ChannelMsg::Success) if remaining.is_empty() && !final_reply => return Ok(()),
            Some(ChannelMsg::Data { data }) if !data.is_empty() => {
                let Some(rest) = remaining.strip_prefix(data.as_ref()) else {
                    bail!("unexpected response")
                };
                remaining = rest;
                if remaining.is_empty() && !final_reply {
                    return Ok(());
                }
            }
            Some(ChannelMsg::WindowAdjusted { .. }) => {}
            Some(ChannelMsg::Eof) if final_reply && remaining.is_empty() => {}
            Some(ChannelMsg::ExitStatus { exit_status: 0 }) if final_reply && !exited => {
                exited = true;
            }
            Some(ChannelMsg::Close) if exited && remaining.is_empty() => return Ok(()),
            _ => break,
        }
    }
    bail!("incomplete response")
}

pub(super) async fn stage(
    ssh: &client::Handle<crate::trust::Verifier>,
    public: &str,
) -> Result<Staged> {
    let line =
        record(public).ok_or_else(|| tr!(anyhow::anyhow!("Нужен открытый ключ Ed25519 Veyra.")))?;
    bounded(msg_stage_error(), async {
        let mut staged = Staged {
            channel: Some(ssh.channel_open_session().await?),
        };
        let ch = staged.channel.as_mut().unwrap();
        ch.exec(true, COMMAND).await?;
        // OpenSSH can adjust the channel window before acknowledging exec.
        reply(ch, b"", false).await?;
        ch.data_bytes(line).await?;
        reply(ch, b"READY\n", false).await?;
        Ok(staged)
    })
    .await
}

impl Staged {
    async fn finish(mut self, action: &'static [u8], expected: &[u8]) -> Result<()> {
        let ch = self.channel.as_mut().unwrap();
        ch.data_bytes(action).await?;
        ch.eof().await?;
        reply(ch, expected, true).await?;
        self.channel = None;
        Ok(())
    }

    pub(super) async fn commit(self) -> Result<()> {
        bounded(msg_commit_error(), self.finish(b"COMMIT\n", b"COMMITTED\n")).await
    }

    pub(super) async fn rollback(self) -> Result<()> {
        bounded(
            msg_rollback_error(),
            self.finish(b"ROLLBACK\n", b"ROLLED_BACK\n"),
        )
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_canonical_generated_record_reaches_stdin() {
        let pair = crate::authkey::generate("test only").unwrap();
        let line = pair.public.trim_end();
        assert_eq!(record(line).unwrap(), pair.public);
        assert_eq!(record(&pair.public).unwrap(), pair.public);
        for bad in [
            line.replace("Veyra", "Other"),
            line.replace("ssh-ed25519", "ssh-invalid"),
            line.replacen("AAAA", "!!!!", 1),
            format!("{line}\r\n"),
            format!("{line}\nCOMMIT\n"),
            format!("{line}\n{line}\n"),
            format!("restrict {line}"),
        ] {
            assert!(record(&bad).is_none());
        }
        assert!(!include_str!("enroll.py").contains('\''));
        assert!(!COMMAND.contains(line));
    }
}
