//! Direct SSH transfers. Only the plan and progress travel over the desktop session.
use super::*;
use serde::Serialize;
use std::time::Instant;
use veyra_i18n::tr;

#[derive(Clone, Serialize)]
pub struct Peer {
    host: String,
    port: u16,
    user: String,
    key: String,
}

impl Peer {
    pub(super) fn new(login: &crate::Login, key: String) -> Self {
        Self {
            host: login.host.clone(),
            port: login.port,
            user: login.user.clone(),
            key,
        }
    }

    pub fn label(&self) -> String {
        format!("{}@[{}]:{}", self.user, self.host, self.port)
    }
}

#[derive(Serialize)]
pub struct Plan {
    pub peer: Peer,
    pub source: String,
    pub dest: String,
    pub files: Vec<(String, u64)>,
}

pub enum Notice {
    Listed(Result<(Peer, Directory), String>),
    Progress(u64),
    Done(Result<(), String>),
}

impl Plan {
    pub fn validate(&self) -> Result<u64> {
        let p = &self.peer;
        tr!(ensure!(
            !p.host.is_empty()
                && p.host.len() <= 255
                && !p.host.starts_with('-')
                && p.host
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"-_.:".contains(&c))
                && p.port > 0
                && !p.user.is_empty()
                && p.user.len() <= 128
                && p.user
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
                && !p.key.is_empty()
                && p.key.is_ascii()
                && !p.key.chars().any(char::is_control),
            "Неподдерживаемый адрес, логин или ключ получателя"
        ));
        for path in [&self.source, &self.dest] {
            check_remote(path)?;
            tr!(ensure!(
                path == "/" || path[1..].split('/').all(valid_leaf),
                "Недопустимый путь"
            ));
        }
        tr!(ensure!(
            (1..=32).contains(&self.files.len()),
            "Выберите до 32 обычных файлов"
        ));
        let mut total = 0u64;
        for (i, (name, n)) in self.files.iter().enumerate() {
            tr!(ensure!(
                valid_leaf(name)
                    && name.len() <= 255
                    && self.files[..i].iter().all(|(s, _)| s != name),
                "Недопустимое или повторное имя"
            ));
            total = total
                .checked_add(*n)
                .context(tr!("Слишком большой объём"))?;
        }
        Ok(total)
    }
}

fn command() -> Result<String> {
    let common = include_str!("direct_common.py");
    let receiver = format!("{common}{}", include_str!("direct_receive.py"));
    let sender = format!(
        "{common}\nRECEIVER = {}\n{}",
        serde_json::to_string(&receiver)?,
        include_str!("direct_send.py")
    );
    Ok(format!(
        "exec python3 -I -c '{}'",
        sender.replace('\r', "").replace('\'', "'\"'\"'")
    ))
}

pub(super) async fn start(
    ssh: &client::Handle<trust::Verifier>,
    out: Events,
    id: u64,
    plan: Plan,
    stop: Arc<AtomicBool>,
) -> Result<tokio::task::JoinHandle<()>> {
    let total = plan.validate()?;
    let mut payload = serde_json::to_vec(&plan)?;
    tr!(ensure!(payload.len() < 65536, "Слишком длинные пути"));
    payload.push(b'\n');
    let mut ch = timeout(Duration::from_secs(12), ssh.channel_open_session())
        .await
        .context(tr!("Нет ответа SSH"))??;
    Ok(tokio::spawn(async move {
        let result = run(&mut ch, &out, id, &stop, &payload, total).await;
        if result.is_err() {
            let _ = ch.signal(russh::Sig::TERM).await;
        }
        let _ = ch.close().await;
        let _ = out
            .post(Event::Files(Update::Peer(
                id,
                Notice::Done(result.map_err(|e| e.to_string())),
            )))
            .await;
    }))
}

async fn run(
    ch: &mut russh::Channel<client::Msg>,
    out: &Events,
    id: u64,
    stop: &AtomicBool,
    payload: &[u8],
    total: u64,
) -> Result<()> {
    tr!(ensure!(!stop.load(Ordering::Acquire), "Передача отменена"));
    timeout(Duration::from_secs(15), async {
        ch.exec(true, command()?).await?;
        ch.data(payload).await?;
        ch.eof().await?;
        Ok::<_, anyhow::Error>(())
    })
    .await
    .context(tr!("Нет ответа от источника"))??;
    let mut line = Vec::new();
    let mut complete = false;
    let mut last = Instant::now();
    let mut notify = last;
    loop {
        tr!(ensure!(
            !stop.load(Ordering::Acquire),
            "Передача остановлена. Проверьте папку назначения"
        ));
        tr!(ensure!(
            last.elapsed() < Duration::from_secs(180),
            "Долго нет прогресса. Проверьте папку назначения"
        ));
        match timeout(Duration::from_millis(200), ch.wait()).await {
            Err(_) => continue,
            Ok(Some(ChannelMsg::Data { data })) => {
                for &c in data.iter() {
                    if c != b'\n' {
                        if line.len() < 64 {
                            line.push(c);
                        }
                        continue;
                    }
                    // Ignore banners and startup messages. Bound even unterminated lines.
                    if line == b"VS1 complete" {
                        complete = true;
                    } else if let Some(value) = line.strip_prefix(b"VS1 ") {
                        let n = std::str::from_utf8(value)?.parse::<u64>()?;
                        tr!(ensure!(n <= total, "Некорректный счётчик"));
                        if notify.elapsed() >= Duration::from_millis(200) {
                            out.post(Event::Files(Update::Peer(id, Notice::Progress(n))))
                                .await?;
                            notify = Instant::now();
                        }
                    } else {
                        line.clear();
                        continue;
                    }
                    last = Instant::now();
                    line.clear();
                }
            }
            Ok(Some(ChannelMsg::ExitStatus { exit_status })) => match exit_status {
                0 if complete => return Ok(()),
                22 => tr!(bail!(
                    "Проверьте доступ по ключу с источника и адрес получателя"
                )),
                23 => tr!(bail!(
                    "Источник недоступен, файл изменился или нет /usr/bin/ssh"
                )),
                24 => tr!(bail!("Недопустимое имя или путь")),
                25 => tr!(bail!("Имя занято. Существующий файл сохранён")),
                26 => tr!(bail!("Контрольная сумма не совпала")),
                27 => tr!(bail!("Поток прерван")),
                28 => tr!(bail!("Проверьте права и свободное место на получателе")),
                127 => tr!(bail!(
                    "Для прямой передачи нужен Python 3 на обоих серверах"
                )),
                _ => tr!(bail!(
                    "Не удалось подтвердить передачу. Проверьте папку назначения"
                )),
            },
            Ok(
                None
                | Some(ChannelMsg::Failure | ChannelMsg::Close | ChannelMsg::ExitSignal { .. }),
            ) => tr!(bail!("Канал SSH закрыт. Проверьте папку назначения")),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn plan() -> Plan {
        Plan {
            peer: Peer {
                host: "server.example".into(),
                port: 22,
                user: "deploy".into(),
                key: "ssh-ed25519 test".into(),
            },
            source: "/var/www".into(),
            dest: "/srv/проект".into(),
            files: vec![("foo ' ; $var".into(), 42)],
        }
    }
    #[test]
    fn direct_paths_are_data() {
        let p = plan();
        assert_eq!(p.validate().unwrap(), 42);
        let cmd = command().unwrap();
        assert!(!cmd.contains(&p.files[0].0));
        assert!(cmd.contains("StrictHostKeyChecking=yes"));
        assert!(cmd.contains("IdentityAgent=none"));
    }
    #[test]
    fn direct_rejects_bad_endpoints_and_paths() {
        let mut p = plan();
        p.peer.host = "-oProxyCommand".into();
        assert!(p.validate().is_err());
        p = plan();
        p.dest = "/srv/../etc".into();
        assert!(p.validate().is_err());
        p = plan();
        p.peer.key.push('\n');
        assert!(p.validate().is_err());
        p = plan();
        p.files.push(("../etc".into(), 0));
        assert!(p.validate().is_err());
        p = plan();
        p.files.push(p.files[0].clone());
        assert!(p.validate().is_err());
    }
}
