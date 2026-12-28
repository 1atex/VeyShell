//! Non-interactive SSH for one explicitly authorised MCP binding.
use crate::{
    Events, Login, Method, authentication,
    connection::{self, Connection},
    sftp,
};
use anyhow::{Context, Result, bail, ensure};
use russh::{ChannelMsg, Sig};
use serde::Serialize;
use std::{sync::Arc, time::Duration};
use tokio::{runtime::Runtime, time::timeout};
use veyra_i18n::tr;

pub use crate::sftp::publish::pin;

/// The SSH peer may have run the command. Do not retry without checking.
#[derive(Debug)]
pub struct UnknownOutcome(&'static str);

impl std::fmt::Display for UnknownOutcome {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}
impl std::error::Error for UnknownOutcome {}

pub struct Session {
    conn: Connection,
    runtime: Runtime,
}

#[derive(Serialize)]
pub struct Output {
    pub exit_code: u32,
    pub stdout: String,
    pub stderr: String,
    pub truncated: bool,
}

fn append(dst: &mut Vec<u8>, data: &[u8]) -> bool {
    let n = data.len().min(32768 - dst.len());
    dst.extend_from_slice(&data[..n]);
    n != data.len()
}

impl Session {
    pub fn connect(mut login: Login, fingerprint: String) -> Result<Self> {
        login.validate()?;
        tr!(ensure!(
            !login.files_only
                && login.method != Method::Interactive
                && login.jump.as_ref().is_none_or(
                    |j| j.login.method != Method::Interactive && j.fingerprint.is_some()
                ),
            "Нужен неинтерактивный вход SSH с проверенным ключом"
        ));
        let events = Events {
            tx: std::sync::mpsc::sync_channel(0).0,
            wake: Arc::new(|| {}),
            pending: Default::default(),
        };
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()?;
        let conn = runtime.block_on(async {
            timeout(Duration::from_secs(20), async {
                let mut conn = connection::dial(&mut login, &events, Some(fingerprint)).await?;
                authentication::authenticate(&mut login, &mut conn.ssh, &events, false).await?;
                Ok::<_, anyhow::Error>(conn)
            })
            .await
            .context(tr!("Истекло время входа по SSH"))?
        })?;
        Ok(Self { conn, runtime })
    }

    pub fn closed(&self) -> bool {
        self.conn.ssh.is_closed()
    }

    pub fn execute(&self, command: &str, seconds: u64) -> Result<Output> {
        self.execute_with_x11(command, seconds, false)
    }

    pub fn execute_with_x11(&self, command: &str, seconds: u64, x11: bool) -> Result<Output> {
        tr!(ensure!(
            !command.trim().is_empty()
                && !command.contains('\0')
                && command.len() <= 32768
                && (1..=300).contains(&seconds),
            "Проверьте команду и тайм-аут"
        ));
        let ssh = &self.conn.ssh;
        self.runtime.block_on(async {
            let mut ch = timeout(Duration::from_secs(8), ssh.channel_open_session()).await??;
            let mut attempted = false;
            let response = timeout(Duration::from_secs(seconds), async {
                let _display=if x11{Some(self.conn.x11.request(&mut ch).await?)}else{None};
                attempted = true;
                let missing = || UnknownOutcome(tr!("Нет кода завершения. Проверьте состояние перед повтором."));
                ch.exec(true, command.as_bytes()).await.map_err(|_| missing())?;
                ch.eof().await.map_err(|_| missing())?;
                let (mut out, mut err, mut code, mut truncated) = (Vec::new(),Vec::new(),None,false);
                while let Some(msg) = ch.wait().await {
                    match msg {
                        ChannelMsg::Data { data } => truncated |= append(&mut out,&data),
                        ChannelMsg::ExtendedData { data, .. } => truncated |= append(&mut err,&data),
                        ChannelMsg::ExitStatus { exit_status } => code = Some(exit_status),
                        ChannelMsg::Failure => tr!(bail!("Сервер отклонил выполнение команды")),
                        ChannelMsg::Close => break,
                        _ => {}
                    }
                }
                let exit_code = code.ok_or_else(missing)?;
                Ok(Output {
                    exit_code,
                    stdout: String::from_utf8_lossy(&out).into_owned(),
                    stderr: String::from_utf8_lossy(&err).into_owned(),
                    truncated,
                })
            }).await;
            if let Ok(result) = response { return result; }
            let _ = timeout(Duration::from_secs(1), async {
                let _ = ch.signal(Sig::TERM).await;
                let _ = ch.close().await;
            }).await;
            if attempted {
                return Err(UnknownOutcome(tr!("Тайм-аут. Команда могла продолжить работу на сервере. Проверьте состояние перед повтором.")).into());
            }
            tr!(bail!("Истекло время входа по SSH"))
        })
    }

    pub fn upload_new(&self, path: &str, data: &[u8]) -> Result<()> {
        tr!(ensure!(
            path.starts_with('/')
                && path.matches('/').count() >= 2
                && path[1..].split('/').all(|s| !matches!(s, "" | "." | ".."))
                && !path.chars().any(char::is_control),
            "Укажите полный путь к новому файлу в существующей папке"
        ));
        self.runtime.block_on(async {
            timeout(Duration::from_secs(300), async {
                let s = sftp::subsystem(&self.conn.ssh).await?;
                sftp::publish::upload(&s, path, data, 0o600).await
            })
            .await
            .context(tr!("Тайм-аут SFTP. Возможен неполный файл."))?
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn output_is_bounded() {
        let mut v = vec![];
        assert!(!append(&mut v, &[0; 32767]));
        assert!(append(&mut v, b"ab"));
        assert_eq!(v.len(), 32768);
        assert_eq!(v.last(), Some(&b'a'));
    }
}
