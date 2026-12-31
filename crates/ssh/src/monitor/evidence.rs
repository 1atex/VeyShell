use super::{
    Ssh, exec,
    remedy::{self, Step},
    services::{self, Container, Source, Unit},
};
use serde::Deserialize;
use veyra_i18n::tr;

// A probe can exist without any command that changes the server.
#[derive(Clone)]
pub struct Probe {
    source: Source,
    name: String,
    fault: &'static str,
    candidate: Option<Step>,
}

impl Probe {
    pub fn container(c: &Container) -> Option<Self> {
        if c.kubernetes() {
            return None;
        }
        let fault = match c.state.as_str() {
            "restarting" => "restarting",
            "dead" => "dead",
            "running" if c.status.contains("unhealthy") => "running · unhealthy",
            "exited" if !c.status.starts_with("Exited (0)") => "exited",
            _ => return None,
        };
        Self::new(
            Source::Docker(c.id.clone()),
            &c.name,
            fault,
            Step::container(c),
        )
    }
    pub fn unit(u: &Unit) -> Option<Self> {
        let fault = if u.load == "error" {
            "load error"
        } else if u.active == "failed" {
            "failed"
        } else {
            return None;
        };
        Self::new(
            Source::Service(u.name.clone()),
            &u.name,
            fault,
            Step::unit(u),
        )
    }
    fn new(
        source: Source,
        name: &str,
        fault: &'static str,
        candidate: Option<Step>,
    ) -> Option<Self> {
        services::logs(&source, false, None).ok()?;
        Some(Self {
            source,
            name: name.into(),
            fault,
            candidate,
        })
    }
    pub fn source(&self) -> &Source {
        &self.source
    }
    pub fn fault(&self) -> &'static str {
        self.fault
    }
    pub fn name(&self) -> &str {
        &self.name
    }
}

struct Sign {
    review_first: bool,
    label: &'static str,
    words: &'static [&'static str],
    check: &'static str,
}

static SIGNS: veyra_i18n::Pair<[Sign; 12]> = veyra_i18n::pair!([
    Sign {
        label: "устарел клиент Docker API",
        review_first: true,
        words: &["is too old. minimum supported api version is"],
        check: "Сверьте версию клиента внутри контейнера с минимумом Docker Engine и проверьте, не задана ли версия API вручную.",
    },
    Sign {
        label: "не разрешается имя upstream",
        review_first: true,
        words: &["host not found in upstream", "could not resolve upstream"],
        check: "Сверьте имя upstream с именем сервиса, общую сеть контейнеров и доступность DNS в ней.",
    },
    Sign {
        label: "HTTP 400 Bad Request",
        review_first: true,
        words: &[
            "400 bad request",
            "http/1.1 400",
            "http/1.0 400",
            "http/2 400",
            "http 400",
            "returned error: 400",
            "status code 400",
            "status code: 400",
        ],
        check: "Сверьте схему HTTP/HTTPS, путь, порт и заголовок Host в запросе. Ответ 400 означает, что сервер отклонил запрос.",
    },
    Sign {
        label: "сбой продления сертификата",
        review_first: true,
        words: &[
            "failed to renew a certificate",
            "renew failure(s)",
            "failed to renew cert",
            "all renewals failed",
            "renewal failure",
            "renewal attempts failed",
            "certbot failed to authenticate",
        ],
        check: "Сверьте срок сертификата и причину отказа ACME в журнале продления. Проверьте DNS и доступность выбранного способа подтверждения домена.",
    },
    Sign {
        label: "не хватает места или квоты",
        review_first: true,
        words: &["no space left on device", "disk quota exceeded"],
        check: "Проверьте свободное место, inode и квоты на томе приложения.",
    },
    Sign {
        label: "не хватает памяти",
        review_first: false,
        words: &[
            "out of memory",
            "oom-kill",
            "oomkilled",
            "cannot allocate memory",
        ],
        check: "Сверьте лимит памяти приложения с потреблением и проверьте события OOM в журнале ядра.",
    },
    Sign {
        label: "занят порт",
        review_first: true,
        words: &["address already in use", "port is already allocated"],
        check: "Сверьте слушающие процессы и привязки опубликованных портов.",
    },
    Sign {
        label: "отказ в доступе",
        review_first: false,
        words: &[
            "permission denied",
            "operation not permitted",
            "access denied",
        ],
        check: "Проверьте пользователя процесса и права на необходимые файлы и сокеты.",
    },
    Sign {
        label: "ошибка конфигурации",
        review_first: true,
        words: &[
            "invalid configuration",
            "syntax error",
            "unknown directive",
            "configuration error",
        ],
        check: "Сопоставьте время сбоя с изменениями конфигурации и версией приложения.",
    },
    Sign {
        label: "ошибка DNS",
        review_first: false,
        words: &[
            "temporary failure in name resolution",
            "name or service not known",
            "no such host",
            "could not resolve host",
        ],
        check: "Проверьте разрешение имени зависимости из сети приложения.",
    },
    Sign {
        label: "сбой соединения",
        review_first: false,
        words: &[
            "connection refused",
            "connection timed out",
            "connection reset",
        ],
        check: "Проверьте доступность зависимости, её порт и сетевой маршрут.",
    },
    Sign {
        label: "ошибка проверки сертификата",
        review_first: true,
        words: &[
            "certificate has expired",
            "certificate verify failed",
            "certificate signed by unknown authority",
            "certificate is not yet valid",
        ],
        check: "Сверьте время сервера, срок действия и цепочку доверия сертификата.",
    },
]);

#[derive(Default, Debug)]
struct Signals {
    lines: usize,
    hits: [u16; SIGNS.ru.len()],
    versions: Option<(u8, u8)>,
}

fn api_versions(line: &str) -> Option<(u8, u8)> {
    let (_, text) = line.split_once("client version 1.")?;
    let (client, rest) = text.split_once(" is too old. minimum supported api version is 1.")?;
    let minimum = rest.split(|c: char| !c.is_ascii_digit()).next()?;
    Some((client.parse().ok()?, minimum.parse().ok()?))
}

impl Signals {
    fn parse(&mut self, mut text: String) {
        text.make_ascii_lowercase();
        for line in text.lines().rev().take(150 - self.lines) {
            self.lines += 1;
            for (count, sign) in self.hits.iter_mut().zip(SIGNS.iter()) {
                if sign.words.iter().any(|w| {
                    if w.ends_with("400") {
                        line.match_indices(w).any(|(i, _)| {
                            !line[i + w.len()..].starts_with(|ch: char| ch.is_ascii_digit())
                        })
                    } else {
                        line.contains(w)
                    }
                }) {
                    *count += 1;
                }
            }
            if self.versions.is_none() {
                self.versions = api_versions(line);
            }
        }
    }
    fn needs_review(&self) -> bool {
        self.hits
            .iter()
            .zip(SIGNS.iter())
            .any(|(&n, sign)| n > 0 && sign.review_first)
    }
    fn first(&self) -> Option<&'static Sign> {
        self.hits.iter().position(|&n| n != 0).map(|i| &SIGNS[i])
    }
    fn summary(&self) -> String {
        if self.first().is_none() {
            return tr!(format!("строк {}, известных признаков нет", self.lines));
        }
        let mut signs = self
            .hits
            .iter()
            .zip(SIGNS.iter())
            .filter(|(count, _)| **count > 0)
            .take(2)
            .map(|(count, sign)| tr!(format!("{} · строк {count}", sign.label)))
            .collect::<Vec<_>>();
        if let Some((client, min)) = self.versions
            && let Some(first) = signs.first_mut()
        {
            *first = tr!(format!("{first} (1.{client}, минимум 1.{min})"));
        }
        tr!(format!(
            "{} из {} просмотренных",
            signs.join(", "),
            self.lines
        ))
    }
}

#[derive(Deserialize)]
struct Check {
    #[serde(rename = "ExitCode")]
    exit: i32,
    #[serde(rename = "Output")]
    output: String,
}

#[derive(Debug)]
struct Docker {
    restarts: u32,
    code: u8,
    oom: bool,
    streak: u32,
    health: Signals,
}

impl Docker {
    fn parse(state: &str, extra: &str, id: &str, name: &str) -> Option<Self> {
        let [target, label, _, _, _, code, _, restarts, _, _] =
            <[&str; 10]>::try_from(state.split(' ').collect::<Vec<_>>()).ok()?;
        if target != id || label.strip_prefix('/') != Some(name) {
            return None;
        }
        let mut fields = extra.splitn(3, ' ');
        let oom = fields.next()?.parse().ok()?;
        let streak = fields.next()?.parse().ok()?;
        let json = fields.next()?.trim_end();
        if json.len() > 128 * 1024 {
            return None;
        }
        let mut health = Signals::default();
        if json != "null" {
            let entries: Vec<Check> = serde_json::from_str(json).ok()?;
            for entry in entries
                .into_iter()
                .rev()
                .take(5)
                .take_while(|c| c.exit != 0)
            {
                health.parse(entry.output);
            }
        }
        Some(Self {
            restarts: restarts.parse().ok()?,
            code: code.parse().ok()?,
            oom,
            streak,
            health,
        })
    }
}

#[derive(Default, Debug)]
pub struct Finding {
    log: Option<Signals>,
    docker: Option<Docker>,
    blocked: Option<&'static str>,
    step: Option<Step>,
}

impl Finding {
    fn classify(probe: Probe, raw: &str, log: Option<String>) -> Self {
        let mut result = Self::default();
        if let Some(text) = log {
            let mut signals = Signals::default();
            signals.parse(text);
            result.log = Some(signals);
        }
        let (state, oneshot) = match &probe.source {
            Source::Docker(id) => {
                let (state, extra) = raw.split_once('\n').unwrap_or_default();
                result.docker = Docker::parse(state, extra, id, &probe.name);
                (state, false)
            }
            Source::Service(_) => (raw, raw.lines().any(|s| s == "Type=oneshot")),
            Source::Journal | Source::Rc(_) | Source::Messages | Source::Auth => unreachable!(),
        };
        result.blocked = if oneshot {
            Some(tr!("oneshot · разовая задача"))
        } else if probe.fault == "restarting" {
            Some(tr!("автоперезапуск Docker"))
        } else if probe.candidate.is_none() {
            Some(tr!("цель исключена из плана запуска"))
        } else if result.docker.as_ref().is_some_and(|d| d.restarts > 0) {
            Some(tr!("обнаружены автоперезапуски"))
        } else if (matches!(probe.source, Source::Docker(_)) && result.docker.is_none())
            || !probe.candidate.as_ref().is_some_and(|s| s.confirmed(state))
        {
            Some(tr!("условия запуска не подтверждены"))
        } else if result
            .docker
            .as_ref()
            .is_some_and(|d| d.health.needs_review())
            || result.log.as_ref().is_some_and(Signals::needs_review)
        {
            Some(tr!("сначала проверьте причину сбоя"))
        } else {
            result.step = probe.candidate;
            None
        };
        result
    }
    pub fn step(&self) -> Option<&Step> {
        self.step.as_ref()
    }
    pub fn hint(&self) -> &'static str {
        self.docker.as_ref().and_then(|d| d.health.first())
            .or_else(|| self.log.as_ref()?.first())
            .map_or_else(|| {
                if self.docker.as_ref().is_some_and(|d| d.oom) {
                    tr!("Сверьте лимит памяти приложения с потреблением и проверьте события OOM в журнале ядра.")
                } else {
                    tr!("Проверьте время сбоя и журнал. Совпадения в строках могут относиться к прошлым запускам.")
                }
            }, |s| s.check)
    }
    pub fn summary(&self) -> String {
        let mut parts = Vec::new();
        if let Some(d) = &self.docker {
            if d.health.first().is_some() {
                parts.push(format!("Healthcheck · {}", d.health.summary()));
            }
            if d.oom {
                parts.push("Docker · OOMKilled".into());
            }
        }
        parts.push(self.log.as_ref().map_or_else(
            || tr!("Журнал недоступен").into(),
            |log| tr!(format!("Журнал · {}", log.summary())),
        ));
        if let Some(d) = &self.docker {
            parts.push(tr!(format!(
                "Docker · перезапусков {}, код выхода {}",
                d.restarts, d.code
            )));
            if d.streak > 0 {
                parts.push(tr!(format!(
                    "Healthcheck · неудачных проверок подряд {}",
                    d.streak
                )));
            }
        }
        if let Some(reason) = self.blocked {
            parts.push(tr!(format!("Только чтение · {reason}")));
        }
        parts.join(" / ")
    }
}

pub(super) async fn inspect(ssh: &Ssh, probe: Probe) -> Finding {
    let Ok(cmd) = services::logs(probe.source(), false, None) else {
        return Finding::default();
    };
    let log = exec(ssh, &format!("{cmd} 2>&1"), 6).await.ok();
    let raw = exec(ssh, &remedy::probe(probe.source(), true), 6)
        .await
        .unwrap_or_default();
    Finding::classify(probe, &raw, log)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn container(state: &str, status: &str) -> Probe {
        Probe::container(&Container {
            id: "ab".repeat(32),
            name: "private".into(),
            image: "private-image".into(),
            state: state.into(),
            status: status.into(),
            ports: String::new(),
        })
        .unwrap()
    }
    fn health(extra: &str) -> String {
        format!(
            "{} /private running true false 0 2026-03-01T00:00:00Z 0 unhealthy CMD\nfalse 3 {extra}\n",
            "ab".repeat(32)
        )
    }
    #[test]
    fn only_fixed_signals_escape_the_probe() {
        let text = format!(
            "no space left on device\n{}",
            "private token=demo CONNECTION REFUSED\n".repeat(150)
        );
        let mut f = Signals::default();
        f.parse(text);
        assert_eq!(
            f.summary(),
            "сбой соединения · строк 150 из 150 просмотренных"
        );
        assert!(!format!("{f:?}").contains("demo"));
    }
    #[test]
    fn unrelated_numbers_do_not_become_health_failures() {
        let mut f = Signals::default();
        f.parse("status code: 4000, HTTP 4002".into());
        assert!(f.first().is_none());
    }
    #[test]
    fn restarting_containers_have_diagnostics_without_actions() {
        for (text, label) in [
            (
                "client version 1.25 is too old. Minimum supported API version is 1.40, private",
                "1.25, минимум 1.40",
            ),
            (
                "host not found in upstream private:8080",
                "не разрешается имя upstream",
            ),
        ] {
            let probe = container("restarting", "Restarting (1)");
            assert!(!remedy::probe(probe.source(), true).contains("private"));
            let f = Finding::classify(probe, "", Some(text.into()));
            assert!(f.step().is_none());
            assert!(f.summary().contains(label) && !f.summary().contains("private"));
            assert!(f.summary().contains("автоперезапуск"));
        }
    }
    #[test]
    fn health_is_a_separate_source_even_with_no_application_log() {
        let probe = container("running", "Up 1h (unhealthy)");
        let raw = health(
            r#"[{"ExitCode":1,"Output":"permission denied"},{"ExitCode":0,"Output":"ok"},{"ExitCode":1,"Output":"private curl: (22) The requested URL returned error: 400\n"}]"#,
        );
        let f = Finding::classify(probe.clone(), &raw, None);
        assert!(f.step().is_none());
        let summary = f.summary();
        assert!(summary.contains("Healthcheck · HTTP 400") && summary.contains("подряд 3"));
        assert!(!summary.contains("private") && !summary.contains("отказ в доступе"));
        assert!(f.hint().contains("Host"));
        let ok = health("[]");
        assert!(Finding::classify(probe.clone(), &ok, None).step().is_some());
        for malformed in [
            String::new(),
            health("invalid"),
            ok.replace("/private", "/other"),
            ok.replace("Z 0", "Z 1"),
            ok.replace("unhealthy", "healthy"),
        ] {
            assert!(
                Finding::classify(probe.clone(), &malformed, None)
                    .step()
                    .is_none()
            );
        }
    }
    #[test]
    fn failed_jobs_and_excluded_units_keep_signals_but_have_no_choice() {
        for (name, kind, allowed) in [
            ("certbot", "oneshot", false),
            ("sshd", "simple", false),
            ("app", "simple", true),
        ] {
            let raw = format!(
                "Id={name}.service\nLoadState=loaded\nActiveState=failed\nSubState=failed\nType={kind}\nCanStart=yes\nNeedDaemonReload=no\nMainPID=0\nNRestarts=0\nJob=\n"
            );
            let rows =
                services::parse_services(&format!("{name}.service loaded failed failed test"))
                    .unwrap();
            let probe = Probe::unit(&rows[0]).unwrap();
            let f = Finding::classify(probe.clone(), &raw, Some("private".into()));
            assert_eq!(f.step().is_some(), allowed);
            assert!(!f.summary().contains("private"));
            if kind == "oneshot" {
                assert!(f.summary().contains("oneshot"));
            }
            let f = Finding::classify(
                probe,
                &raw,
                Some("Failed to renew certificate private".into()),
            );
            assert!(f.step().is_none() && f.summary().contains("продления сертификата"));
            assert!(!f.summary().contains("private"));
        }
    }
}
