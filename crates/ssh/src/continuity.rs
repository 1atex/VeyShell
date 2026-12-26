use crate::{Login, connection::Generate, trust::Verifier};
use anyhow::{Result, bail};
use russh::{ChannelMsg, client};
use std::{fmt, time::Duration};
use tokio::sync::oneshot;
use veyra_i18n::tr;

#[cfg(test)]
mod tests;

pub(super) enum Start {
    New(Login, Option<Generate>, Option<Tmux>, bool),
    Resume {
        load: Box<dyn FnOnce() -> Result<Login, String> + Send>,
        tmux: Option<Tmux>,
        fingerprint: String,
        delay: Duration,
    },
}

#[derive(Debug)]
pub(super) struct Transport;

impl fmt::Display for Transport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(tr!("Потеряно соединение с сервером"))
    }
}

pub(super) fn disconnected(result: Result<(), oneshot::error::RecvError>) -> Result<()> {
    if result.is_ok() {
        tr!(bail!("Сервер завершил SSH-соединение"));
    }
    Err(anyhow::anyhow!(Transport))
}

/// One unpredictable, shell-safe name per terminal, reused only by its retries.
#[derive(Clone, Copy)]
pub struct Tmux([u8; 12]);

impl Tmux {
    pub fn create() -> Result<Self> {
        let mut bytes = [0; 12];
        getrandom::fill(&mut bytes)
            .map_err(|_| tr!(anyhow::anyhow!("Не удалось создать имя tmux")))?;
        Ok(Self(bytes))
    }

    pub fn name(self) -> String {
        format!("veyra-{}", hex::encode(self.0))
    }

    pub(super) fn command(self) -> String {
        format!("exec tmux new-session -A -D -s {}", self.name())
    }

    pub(super) async fn installed(ssh: &client::Handle<Verifier>) -> Result<bool> {
        let mut probe = ssh.channel_open_session().await?;
        probe.exec(true, "command -v tmux >/dev/null 2>&1").await?;
        while let Some(msg) = probe.wait().await {
            match msg {
                ChannelMsg::ExitStatus { exit_status } => return Ok(exit_status == 0),
                ChannelMsg::Close | ChannelMsg::Failure => break,
                _ => {}
            }
        }
        Ok(false)
    }
}
