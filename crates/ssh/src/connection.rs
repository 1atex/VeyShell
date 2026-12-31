use super::{Event, Events, Login, Start, Tmux, Transport, authkey, enroll, sftp, trust};
use anyhow::{Context, Result, bail, ensure};
use russh::{
    Channel, ChannelMsg, client,
    keys::{PrivateKeyWithHashAlg, decode_secret_key},
};
use std::{fs::File, io::Read, path::PathBuf, sync::Arc, time::Duration};
use tokio::{sync::oneshot, time::timeout};
use veyra_i18n::tr;
use zeroize::Zeroizing;

pub(super) type Generate =
    Box<dyn FnOnce() -> Result<(PathBuf, Zeroizing<String>, String), String> + Send>;

pub(super) struct Connection {
    pub(super) x11: super::x11::Gate,
    pub(super) grant: Option<Arc<super::x11::Grant>>,
    pub(super) gateway: Option<(Handle, String)>,
    pub(super) ssh: client::Handle<trust::Verifier>,
    pub(super) disconnected: oneshot::Receiver<()>,
    pub(super) channel: Option<Channel<client::Msg>>,
    pub(super) store: sftp::Store,
    pub(super) fingerprint: String,
    pub(super) tmux: bool,
}

type Handle = client::Handle<trust::Verifier>;

pub(super) async fn connect(
    login: &Login,
    out: &Events,
    expected: Option<String>,
    gateway: bool,
    via: Option<&Handle>,
) -> Result<(
    Handle,
    (String, String),
    oneshot::Receiver<()>,
    super::x11::Gate,
)> {
    let (lifetime, disconnected) = oneshot::channel();
    let (fingerprint, key_id) = oneshot::channel();
    let address = format!("[{}]:{}", login.host.to_ascii_lowercase(), login.port);
    let x11 = super::x11::Gate::default();
    let verifier = trust::Verifier {
        x11: x11.clone(),
        gateway,
        expected,
        fingerprint: Some(fingerprint),
        lifetime: Some(lifetime),
        address: address.clone(),
        pins: login.pins.clone(),
        events: out.clone(),
    };
    let mut config = client::Config::default();
    config.nodelay = true;
    config.window_size = 8 * 1024 * 1024;
    // russh clears its unanswered count on incoming traffic. With two
    // unanswered probes it stops a silent connection on the third tick.
    config.keepalive_interval = Some(Duration::from_secs(30));
    config.keepalive_max = 2;
    if let Some(pin) = &verifier.expected {
        tr!(ensure!(
            trust::verify(&login.pins, &address, pin, false)?,
            "Ключ сервера больше не сохранён"
        ));
    }
    let config = Arc::new(config);
    let ssh = if let Some(hop) = via {
        let channel = hop
            .channel_open_direct_tcpip(login.host.as_str(), login.port.into(), "127.0.0.1", 0)
            .await
            .context(tr!("Шлюз не открыл туннель к серверу"))?;
        client::connect_stream(config, channel.into_stream(), verifier).await?
    } else if let Some(proxy) = &login.proxy {
        let socket = proxy.connect(&login.host, login.port).await?;
        client::connect_stream(config, socket, verifier).await?
    } else {
        client::connect(config, (login.host.as_str(), login.port), verifier).await?
    };
    Ok((ssh, key_id.await?, disconnected, x11))
}

pub(super) async fn dial(
    login: &mut Login,
    out: &Events,
    expected: Option<String>,
) -> Result<Connection> {
    let gateway = if let Some(jump) = &mut login.jump {
        tr!(ensure!(
            expected.is_none() || jump.fingerprint.is_some(),
            "Нет отпечатка исходного шлюза"
        ));
        let (mut client, (pin, _), _, _) = Box::pin(connect(
            &jump.login,
            out,
            jump.fingerprint.clone(),
            true,
            None,
        ))
        .await
        .context(tr!("Не удалось подключиться к шлюзу"))?;
        Box::pin(super::authentication::authenticate(
            &mut jump.login,
            &mut client,
            out,
            true,
        ))
        .await
        .context(tr!("Вход на шлюз не удался"))?;
        Some((client, pin))
    } else {
        None
    };
    let (ssh, (fingerprint, public_key), disconnected, x11) = Box::pin(connect(
        login,
        out,
        expected,
        false,
        gateway.as_ref().map(|(h, _)| h),
    ))
    .await?;
    let address = format!("[{}]:{}", login.host.to_ascii_lowercase(), login.port);
    let store = sftp::Store::new(
        login.pins.with_file_name("transfers"),
        &address,
        &login.user,
        &fingerprint,
    )
    .with_peer(login, public_key);
    Ok(Connection {
        x11,
        grant: None,
        gateway,
        ssh,
        disconnected,
        channel: None,
        store,
        fingerprint,
        tmux: false,
    })
}

async fn check_reply(channel: &mut Channel<client::Msg>, out: &Events) -> Result<()> {
    loop {
        match channel.wait().await {
            Some(ChannelMsg::Success) => return Ok(()),
            Some(ChannelMsg::Failure | ChannelMsg::Close | ChannelMsg::Eof) | None => {
                tr!(bail!("Сервер отклонил запрос"))
            }
            Some(ChannelMsg::Data { data } | ChannelMsg::ExtendedData { data, .. }) => {
                out.post(Event::Output(data.to_vec())).await?
            }
            _ => {}
        }
    }
}

impl Connection {
    async fn shell(
        &mut self,
        (cols, rows): (u32, u32),
        out: &Events,
        tmux: Option<Tmux>,
        x11: bool,
    ) -> Result<()> {
        let tmux = if tmux.is_some() && !Tmux::installed(&self.ssh).await? {
            out.post(Event::Output(
                tr!("[Veyra] tmux недоступен. Открыта обычная оболочка.\r\n")
                    .as_bytes()
                    .to_vec(),
            ))
            .await?;
            None
        } else {
            tmux
        };
        let mut channel = self.ssh.channel_open_session().await?;
        channel
            .request_pty(true, "xterm-256color", cols, rows, 0, 0, &[])
            .await?;
        check_reply(&mut channel, out)
            .await
            .context(tr!("Не удалось открыть PTY"))?;
        if x11 {
            self.grant = Some(self.x11.request(&mut channel).await?);
        }
        if let Some(id) = tmux {
            channel.exec(true, id.command()).await?;
            self.tmux = true;
        } else {
            channel.request_shell(true).await?;
        }
        check_reply(&mut channel, out)
            .await
            .context(tr!("Не удалось открыть shell"))?;
        self.channel = Some(channel);
        Ok(())
    }
}

async fn initial(
    login: &mut Login,
    size: (u32, u32),
    enrolling: bool,
    out: &Events,
    expected: Option<String>,
    tmux: Option<Tmux>,
    x11: bool,
) -> Result<Connection> {
    let reconnect = expected.is_some();
    let deadline = Duration::from_secs(if reconnect {
        15
    } else if login.jump.is_some() {
        300
    } else {
        120
    });
    let mut first = match timeout(deadline, Box::pin(dial(login, out, expected))).await {
        Err(e) if reconnect => return Err(e).context(Transport),
        Err(e) => return Err(e).context(tr!("Истекло время подключения")),
        Ok(Err(e))
            if reconnect
                && ((login.proxy.is_some()
                    && (e.is::<std::io::Error>() || e.is::<tokio::time::error::Elapsed>()))
                    || matches!(
                        e.downcast_ref::<russh::Error>(),
                        Some(
                            russh::Error::IO(_)
                                | russh::Error::Disconnect
                                | russh::Error::KeepaliveTimeout
                        )
                    )) =>
        {
            return Err(e.context(Transport));
        }
        Ok(result) => result?,
    };
    timeout(
        Duration::from_secs(180),
        Box::pin(super::authentication::authenticate(
            login,
            &mut first.ssh,
            out,
            false,
        )),
    )
    .await
    .context(tr!("Истекло время входа"))??;
    timeout(Duration::from_secs(30), async {
        if !enrolling && !login.files_only {
            first.shell(size, out, tmux, x11).await?;
        }
        Ok(first)
    })
    .await
    .context(tr!("Сервер не ответил при входе"))?
}

struct Generated {
    path: PathBuf,
    key: PrivateKeyWithHashAlg,
    public: String,
}

fn generate_key(generate: Generate) -> Result<Generated> {
    let (path, passphrase, public) = generate().map_err(anyhow::Error::msg)?;
    let mut encrypted = Zeroizing::new(String::new());
    File::open(&path)
        .and_then(|file| file.take(4097).read_to_string(&mut encrypted))
        .context(tr!("Не удалось прочитать новый ключ"))?;
    tr!(ensure!(
        encrypted.len() <= 4096 && !passphrase.is_empty(),
        "Неверный формат ключа Veyra"
    ));
    let canonical = authkey::public(encrypted.as_bytes()).map_err(anyhow::Error::msg)?;
    tr!(ensure!(
        public.strip_suffix('\n').unwrap_or(&public) == canonical,
        "Открытый ключ не соответствует файлу Veyra"
    ));
    let key = decode_secret_key(&encrypted, Some(&passphrase))
        .context(tr!("Не удалось открыть новый ключ"))?;
    tr!(ensure!(
        key.public_key().to_openssh()? == canonical,
        "Проверка пары ключей не прошла"
    ));
    Ok(Generated {
        path,
        key: PrivateKeyWithHashAlg::new(Arc::new(key), None),
        public: canonical,
    })
}

async fn verify_login(
    login: &mut Login,
    size: (u32, u32),
    out: &Events,
    expected: String,
    generated: Generated,
) -> Result<Connection> {
    out.post(Event::Enrollment(tr!("Проверяем вход по ключу…")))
        .await?;
    let mut second = Box::pin(dial(login, out, Some(expected))).await?;
    let result = second
        .ssh
        .authenticate_publickey_direct(login.user.as_str(), generated.key)
        .await?;
    tr!(ensure!(
        result.success(),
        "Сервер отклонил вход по ключу Veyra"
    ));
    second.shell(size, out, None, false).await?;
    out.post(Event::Enrollment(tr!("Сохраняем ключ в профиле…")))
        .await?;
    let (reply, accepted) = oneshot::channel();
    out.post(Event::ConfirmKey {
        path: generated.path,
        reply,
    })
    .await?;
    tokio::select! {
        biased;
        _ = &mut second.disconnected => tr!(bail!("Сервер закрыл подключение по ключу")),
        result = accepted => tr!(ensure!(result.unwrap_or(false), "Не удалось привязать ключ к профилю")),
    }
    out.post(Event::Enrollment(tr!("Сохраняем ключ на сервере…")))
        .await?;
    Ok(second)
}

pub(super) async fn open(
    start: Start,
    size: (u32, u32),
    out: &Events,
    cancel: &mut oneshot::Receiver<()>,
) -> Result<Connection> {
    let (mut login, generate, expected, tmux, x11) = match start {
        Start::New(login, generate, tmux, x11) => (login, generate, None, tmux, x11),
        Start::Resume {
            load,
            tmux,
            fingerprint,
            delay,
        } => {
            tokio::select! {
                biased;
                _ = &mut *cancel => tr!(bail!("Повторный вход отменён")),
                _ = tokio::time::sleep(delay) => {}
            }
            let login = load().map_err(anyhow::Error::msg)?;
            login.validate()?;
            (login, None, Some(fingerprint), tmux, false)
        }
    };
    let first = tokio::select! {
        biased;
        _ = &mut *cancel => tr!(bail!("Вход отменён")),
        result = Box::pin(initial(&mut login, size, generate.is_some(), out, expected, tmux,x11)) => result?,
    };
    let Some(generate) = generate else {
        return Ok(first);
    };

    out.send(Event::Enrollment(tr!("Подготавливаем ключ Ed25519…")))?;
    let generated = tokio::task::spawn_blocking(move || generate_key(generate))
        .await
        .context(tr!("Ошибка создания ключа"))??;
    out.send(Event::Enrollment(tr!("Добавляем открытый ключ на сервер…")))?;
    // Let the bounded write finish even on cancellation so we can request rollback.
    let staged = Box::pin(enroll::stage(&first.ssh, &generated.public)).await?;
    let verify = verify_login(&mut login, size, out, first.fingerprint, generated);
    let result = tokio::select! {
        biased;
        _ = &mut *cancel => Err(tr!(anyhow::anyhow!("Установка ключа отменена"))),
        _ = first.disconnected => Err(tr!(anyhow::anyhow!("Сервер прервал установку ключа"))),
        result = timeout(Duration::from_secs(30), Box::pin(verify)) =>
            result.context(tr!("Истекло время проверки ключа")).and_then(|r| r),
    };
    match result {
        Ok(second) => {
            Box::pin(staged.commit()).await?;
            Ok(second)
        }
        Err(error) => {
            if let Err(rollback) = Box::pin(staged.rollback()).await {
                bail!("{error:#}. {rollback:#}");
            }
            Err(error.context(tr!("Установка отменена, сервер подтвердил откат")))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enrollment_requires_password_terminal_login() {
        for (files_only, key, password) in [
            (true, None, "test"),
            (false, Some(PathBuf::from("key")), "test"),
            (false, None, ""),
        ] {
            let login = Login {
                method: Default::default(),
                proxy: None,
                jump: None,
                host: "127.0.0.1".into(),
                port: 1,
                user: "test".into(),
                secret: Zeroizing::new(password.into()),
                key,
                pins: PathBuf::new(),
                files_only,
            };
            assert!(
                crate::Session::open_enrolling(login, (80, 24), || unreachable!(), || {}).is_err()
            );
        }
    }

    #[test]
    fn only_the_generated_encrypted_key_can_be_staged() {
        let pair = authkey::generate("test").unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("key");
        std::fs::write(&path, pair.encrypted.as_bytes()).unwrap();
        let prepare = |public: String| {
            let path = path.clone();
            generate_key(Box::new(move || {
                Ok((path, Zeroizing::new("test".into()), public))
            }))
        };
        assert!(prepare(format!("{}another line", pair.public)).is_err());
        let generated = prepare(pair.public.clone()).unwrap();
        assert_eq!(generated.path, path);
        assert_eq!(generated.public, pair.public.trim_end());
    }
}
