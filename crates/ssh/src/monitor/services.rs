use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use std::fmt::Write;
use veyra_i18n::tr;

mod freebsd;
pub use freebsd::{FREEBSD_SERVICES, parse_freebsd_services};

pub const MAX_ROWS: usize = 512;

pub(super) const SOCKET_ENV: &str = "env -u DOCKER_CONTEXT -u DOCKER_TLS_VERIFY -u DOCKER_TLS -u DOCKER_CERT_PATH DOCKER_HOST=unix:///var/run/docker.sock LC_ALL=C";
pub const DOCKER: &str = r#"exec sh -c '
if command -v curl >/dev/null 2>&1; then
    curl -q --unix-socket /var/run/docker.sock --noproxy "*" --proto "=http" --max-filesize 524288 --max-time 6 --silent --fail "http://localhost/containers/json?all=1&limit=512"
    rc=$?
    case $rc in
        0) exit 0 ;;
        2|4|22) ;;
        63) echo "Docker response too large" >&2; exit 63 ;;
        *) echo "Docker socket unavailable (curl $rc)" >&2; exit "$rc" ;;
    esac
fi
exec env -u DOCKER_CONTEXT -u DOCKER_TLS_VERIFY -u DOCKER_TLS -u DOCKER_CERT_PATH DOCKER_HOST=unix:///var/run/docker.sock LC_ALL=C docker ps -a --last 512 --no-trunc --format "{{.ID}}\t{{.Names}}\t{{.Image}}\t{{.State}}\t{{.Status}}\t{{.Ports}}"
'"#;
pub const STATS: &str = r#"exec env -u DOCKER_CONTEXT -u DOCKER_TLS_VERIFY -u DOCKER_TLS -u DOCKER_CERT_PATH DOCKER_HOST=unix:///var/run/docker.sock LC_ALL=C docker stats --no-stream --no-trunc --format '{{.ID}}\t{{.CPUPerc}}\t{{.MemUsage}}\t{{.NetIO}}\t{{.BlockIO}}\t{{.PIDs}}'"#;
pub const SERVICES: &str = "exec env LC_ALL=C SYSTEMD_COLORS=0 systemctl list-units --plain --type=service --all --no-pager --no-legend --full";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Container {
    pub id: String,
    pub name: String,
    pub image: String,
    pub state: String,
    pub status: String,
    pub ports: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stats {
    pub id: String,
    pub cpu: String,
    pub memory: String,
    pub net: String,
    pub io: String,
    pub pids: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unit {
    pub name: String,
    pub load: String,
    pub active: String,
    pub sub: String,
    pub description: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    Journal,
    Docker(String),
    Service(String),
    Rc(String),
    Messages,
    Auth,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Start,
    Stop,
    Restart,
}

fn docker_id(id: &str) -> Result<&str> {
    tr!(ensure!(
        id.len() == 64
            && id
                .bytes()
                .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f')),
        "Некорректный ID контейнера"
    ));
    Ok(id)
}

fn unit_name(name: &str) -> Result<&str> {
    let bad = tr!("Ожидается точное имя службы systemd");
    let stem = name.strip_suffix(".service").context(bad)?;
    ensure!(
        name.len() <= 255
            && !stem.is_empty()
            && !stem.starts_with(['-', '@'])
            && !stem.ends_with('@'),
        bad
    );
    let mut bytes = stem.bytes();
    while let Some(b) = bytes.next() {
        if b == b'\\' {
            ensure!(
                bytes.next() == Some(b'x')
                    && (0..2).all(|_| bytes.next().is_some_and(|c| c.is_ascii_hexdigit())),
                bad
            );
        } else {
            ensure!(b.is_ascii_alphanumeric() || b"_.@:-".contains(&b), bad);
        }
    }
    Ok(name)
}

pub fn control(source: &Source, action: Action) -> Result<String> {
    let command = match action {
        Action::Start => "start",
        Action::Stop => "stop",
        Action::Restart => "restart",
    };
    Ok(match source {
        Source::Journal | Source::Messages | Source::Auth => {
            tr!(bail!("Выберите контейнер или службу"))
        }
        Source::Rc(name) => format!(
            "exec /usr/bin/env PATH=/sbin:/bin:/usr/sbin:/usr/bin LC_ALL=C /usr/sbin/service '{}' {command}",
            freebsd::rc_name(name)?
        ),
        Source::Docker(id) => format!("exec {SOCKET_ENV} docker {command} {}", docker_id(id)?),
        Source::Service(name) => format!(
            "exec env LC_ALL=C systemctl {command} --no-ask-password --no-pager -- '{}'",
            unit_name(name)?
        ),
    })
}

pub fn logs(source: &Source, follow: bool, priority: Option<u8>) -> Result<String> {
    let timeout = if follow { "timeout -k 3s 600s " } else { "" };
    let mut cmd = match source {
        Source::Rc(_) => tr!(bail!("Выберите системный журнал или журнал авторизации")),
        Source::Messages | Source::Auth => {
            tr!(ensure!(
                priority.is_none(),
                "Приоритет доступен для журнала systemd"
            ));
            let file = if matches!(source, Source::Auth) {
                "/var/log/auth.log"
            } else {
                "/var/log/messages"
            };
            // FreeBSD tail -F retries missing files. Verify readability before
            // following so a denied auth.log reports an error immediately.
            let tail = if follow {
                "/usr/bin/timeout -k 3 600 /usr/bin/tail -F -n 200"
            } else {
                "/usr/bin/tail -n 200"
            };
            return Ok(format!(
                "exec /bin/sh -c 'export LC_ALL=C; : < {file} && exec {tail} {file}'"
            ));
        }
        Source::Docker(id) => {
            tr!(ensure!(
                priority.is_none(),
                "Приоритет доступен для журнала systemd"
            ));
            return Ok(format!(
                "exec {SOCKET_ENV} {timeout}docker logs --tail 150 --timestamps {}{}",
                if follow { "--follow " } else { "" },
                docker_id(id)?
            ));
        }
        Source::Journal | Source::Service(_) => format!(
            "exec env SYSTEMD_COLORS=0 LC_ALL=C {timeout}journalctl --no-pager --quiet --utc --output=short-iso --lines=150"
        ),
    };
    if let Source::Service(name) = source {
        write!(cmd, " --unit='{}'", unit_name(name)?)?;
    }
    if let Some(level) = priority {
        tr!(ensure!(
            level < 8,
            "Приоритет журнала должен быть от 0 до 7"
        ));
        write!(cmd, " --priority={level}")?;
    }
    if follow {
        cmd.push_str(" --follow");
    }
    Ok(cmd)
}

pub fn clean(text: &str, limit: usize) -> String {
    let mut output = String::new();
    let mut chars = text.chars();
    let mut left = limit;
    while left > 0
        && let Some(ch) = chars.next()
    {
        match ch {
            '\x1b' => match chars.next() {
                Some('[') => {
                    chars.find(|c| ('@'..='~').contains(c));
                }
                Some(']' | 'P' | '^' | '_') => {
                    let mut esc = false;
                    for c in chars.by_ref() {
                        if c == '\x07' || (esc && c == '\\') {
                            break;
                        }
                        esc = c == '\x1b';
                    }
                }
                _ => {}
            },
            '\t' | '\n' | '\r' => output.push(' '),
            '\u{061c}'
            | '\u{200b}'..='\u{200f}'
            | '\u{2028}'..='\u{202e}'
            | '\u{2066}'..='\u{2069}'
            | '\u{feff}' => continue,
            c if c.is_control() => continue,
            c => output.push(c),
        }
        if ch != '\x1b' {
            left -= 1;
        }
    }
    output
}

pub fn error(stderr: &str) -> String {
    let detail = clean(stderr.trim(), 240);
    let lower = detail.to_ascii_lowercase();
    let message = if lower.contains("permission denied")
        || lower.contains("access denied")
        || lower.contains("authentication required")
    {
        tr!("У пользователя нет доступа к операции")
    } else if lower.contains("docker socket unavailable")
        || lower.contains("cannot connect to the docker daemon")
    {
        tr!("Проверьте Docker и доступ к /var/run/docker.sock")
    } else if lower.contains("docker response too large") {
        tr!("Ответ Docker больше 512 КиБ")
    } else if lower.contains("not been booted with systemd")
        || lower.contains("failed to connect to bus")
    {
        tr!("Системный диспетчер systemd недоступен")
    } else if lower.contains("no such container") {
        tr!("Контейнер больше не существует")
    } else if lower.contains("not found") || lower.contains("no such file or directory") {
        tr!("Команда или объект не найдены")
    } else if detail.is_empty() {
        tr!("Сервер не выполнил команду")
    } else {
        return detail;
    };
    if detail.is_empty() {
        message.to_string()
    } else {
        format!("{message} · {detail}")
    }
}

fn docker_rows<T>(raw: &str, parse: impl Fn([&str; 6]) -> T) -> Result<Vec<T>> {
    raw.lines()
        .filter(|l| !l.trim().is_empty())
        .take(MAX_ROWS)
        .map(|line| {
            let mut parts = line.split('\t');
            let mut fields = [""; 6];
            for field in &mut fields {
                *field = parts.next().context(tr!("Неполная строка Docker"))?;
            }
            tr!(ensure!(parts.next().is_none(), "Неизвестный формат Docker"));
            docker_id(fields[0])?;
            Ok(parse(fields))
        })
        .collect()
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct DockerRow {
    id: String,
    names: Vec<String>,
    image: String,
    state: String,
    status: String,
    ports: Option<Vec<Port>>,
}

#[derive(Deserialize)]
struct Port {
    #[serde(rename = "IP")]
    ip: Option<String>,
    #[serde(rename = "PrivatePort")]
    private: u16,
    #[serde(rename = "PublicPort")]
    public: Option<u16>,
    #[serde(rename = "Type")]
    protocol: String,
}

fn port_summary(ports: Vec<Port>) -> Result<String> {
    let mut output = String::new();
    for port in ports {
        if output.len() >= 240 {
            output.push('…');
            break;
        }
        if !output.is_empty() {
            output.push_str(", ");
        }
        if let Some(public) = port.public {
            if let Some(ip) = port.ip.filter(|ip| !ip.is_empty()) {
                let ip: std::net::IpAddr = ip.parse().context(tr!("Некорректный IP привязки"))?;
                write!(output, "{}->", std::net::SocketAddr::new(ip, public))?;
            } else {
                write!(output, "{public}->")?;
            }
        }
        write!(output, "{}/{}", port.private, clean(&port.protocol, 8))?;
    }
    Ok(output)
}

pub fn parse_docker(raw: &str) -> Result<Vec<Container>> {
    tr!(ensure!(raw.len() <= 524288, "Ответ Docker больше 512 КиБ"));
    if raw.trim_start().starts_with('[') {
        let rows: Vec<DockerRow> = serde_json::from_str(raw)
            .map_err(|_| tr!(anyhow::anyhow!("Неизвестный формат Docker Engine")))?;
        return rows
            .into_iter()
            .take(MAX_ROWS)
            .map(|row| {
                docker_id(&row.id)?;
                let name = row
                    .names
                    .first()
                    .map_or(&row.id[..12], |s| s.trim_start_matches('/'));
                Ok(Container {
                    name: clean(name, 128),
                    id: row.id,
                    image: clean(&row.image, 192),
                    state: clean(&row.state, 32),
                    status: clean(&row.status, 128),
                    ports: port_summary(row.ports.unwrap_or_default())?,
                })
            })
            .collect();
    }
    docker_rows(raw, |[id, name, image, state, status, ports]| Container {
        id: id.into(),
        name: clean(name, 128),
        image: clean(image, 192),
        state: clean(state, 32),
        status: clean(status, 128),
        ports: clean(ports, 256),
    })
}

pub fn parse_stats(raw: &str) -> Result<Vec<Stats>> {
    docker_rows(raw, |[id, cpu, memory, net, io, pids]| Stats {
        id: id.into(),
        cpu: clean(cpu, 20),
        memory: clean(memory, 64),
        net: clean(net, 64),
        io: clean(io, 64),
        pids: clean(pids, 16),
    })
}

pub fn parse_services(raw: &str) -> Result<Vec<Unit>> {
    let mut units = Vec::new();
    for line in raw.lines().filter(|l| !l.trim().is_empty()) {
        let mut rest = line.trim();
        let mut field = || {
            let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
            let current = &rest[..end];
            rest = rest[end..].trim_start();
            current
        };
        let name = field();
        if unit_name(name).is_err() {
            continue;
        }
        let (load, active, sub) = (field(), field(), field());
        if sub.is_empty() {
            continue;
        }
        units.push(Unit {
            name: name.into(),
            load: clean(load, 24),
            active: clean(active, 24),
            sub: clean(sub, 32),
            description: clean(rest, 192),
        });
        if units.len() == MAX_ROWS {
            break;
        }
    }
    tr!(ensure!(
        !units.is_empty() || raw.trim().is_empty(),
        "Неизвестный формат списка systemd"
    ));
    Ok(units)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn docker_transports_match_and_only_use_display_fields() -> Result<()> {
        let id = "ad".repeat(32);
        let ports = "127.0.0.1:8080->80/tcp, [::]:443->443/tcp, 53/udp";
        let api = json!([{
            "Id": id, "Names": ["/site"], "Image":"web:1", "State":"running",
            "Status":"Up 20 minutes (healthy)", "Command":"token",
            "Labels":{"skip":"sensitive"},
            "Ports":[
                {"IP":"127.0.0.1","PublicPort":8080,"PrivatePort":80,"Type":"tcp"},
                {"IP":"::","PublicPort":443,"PrivatePort":443,"Type":"tcp"},
                {"PrivatePort":53,"Type":"udp"}
            ]
        }]);
        let cli = format!("{id}\tsite\tweb:1\trunning\tUp 20 minutes (healthy)\t{ports}\n");
        assert_eq!(parse_docker(&api.to_string())?, parse_docker(&cli)?);
        assert!(parse_docker("[]")?.is_empty());
        assert!(parse_docker("[{\"Labels\":{\"sensitive\":1}}]").is_err());
        let stopped = format!("{id}\tcache\tredis\texited\tExited (0) 4s ago\t\n");
        assert_eq!(parse_docker(&stopped.repeat(520))?.len(), MAX_ROWS);
        let row = format!("{id}\t1.24%\t18MiB / 4GiB\t1kB / 4kB\t0B / 0B\t12\n");
        let stats = parse_stats(&row)?;
        assert_eq!(stats[0].id, id);
        assert_eq!(stats[0].memory, "18MiB / 4GiB");
        assert_eq!(stats[0].pids, "12");
        Ok(())
    }

    #[test]
    fn system_units_keep_descriptions_and_reject_patterns() -> Result<()> {
        let list = "   ssh.service   loaded  active  running  OpenSSH Server\n\
                    app@one.service loaded failed failed   Проверка\n\
                    other.*.service loaded active running unsafe\n";
        let rows = parse_services(list)?;
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].description, "OpenSSH Server");
        assert_eq!(rows[1].active, "failed");
        assert_eq!(rows[1].description, "Проверка");
        assert!(parse_services("not a service list").is_err());
        assert!(parse_services("")?.is_empty());
        Ok(())
    }

    #[test]
    fn operations_require_full_id_or_exact_unit() -> Result<()> {
        let id = "ab".repeat(32);
        for bad in [
            "cache",
            "0123456789ab",
            "",
            &"G".repeat(64),
            &format!("{id};x"),
        ] {
            let item = Source::Docker(bad.into());
            assert!(control(&item, Action::Start).is_err());
            assert!(logs(&item, false, None).is_err());
        }
        for bad in [
            ".service",
            "-f.service",
            "a.service b.service",
            "a*.service",
            "a.service\n",
            "a'.service",
            "$(id).service",
            "a;.service",
            "a/.service",
            r"a\x.service",
            "a.timer",
        ] {
            let item = Source::Service(bad.into());
            assert!(control(&item, Action::Restart).is_err());
            assert!(logs(&item, true, Some(3)).is_err());
        }
        let unit = Source::Service(r"demo@v\x2d1.service".into());
        assert!(control(&unit, Action::Stop)?.contains("systemctl stop --no-ask-password"));
        assert!(control(&Source::Journal, Action::Stop).is_err());
        let item = Source::Docker(id.clone());
        assert!(control(&item, Action::Restart)?.ends_with(&format!("docker restart {id}")));
        assert!(logs(&item, true, Some(3)).is_err());
        assert!(logs(&item, false, None)?.ends_with(&format!("--timestamps {id}")));
        assert!(logs(&Source::Journal, false, Some(8)).is_err());
        let cmd = logs(&unit, true, Some(3))?;
        assert!(cmd.contains("timeout -k 3s 600s"));
        assert!(cmd.contains("--lines=150"));
        assert!(cmd.ends_with("--priority=3 --follow"));
        Ok(())
    }

    #[test]
    fn control_characters_never_reach_labels() {
        assert_eq!(
            clean("\x1b[31mred\x1b[0m\x1b]8;;private\x07\tOK\u{202e}", 32),
            "red OK"
        );
        assert_eq!(clean("\x1b[1mПример", 3), "При");
        assert_eq!(clean("a\x1b]52;hidden\x1b\\b", 2), "ab");
        assert!(error("permission denied").contains("нет доступа"));
    }
}
