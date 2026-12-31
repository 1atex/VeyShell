use super::{
    Ssh, exec,
    services::{self, Action, Container, Source, Unit},
};
use anyhow::{Context, Result, bail, ensure};
use std::{collections::BTreeMap, time::Duration};
use tokio::time::{sleep, timeout};
use veyra_i18n::tr;

#[derive(Debug, PartialEq, Eq)]
enum State {
    Failed,
    Exited(u8),
    Unhealthy,
    Starting,
    Ready(&'static str),
}

#[derive(Debug)]
struct Snapshot {
    state: State,
    instance: String,
    check: String,
}

fn service(raw: &str, target: &str) -> Result<Snapshot> {
    let bad = tr!("Неполный или неоднозначный ответ systemd");
    let mut fields = BTreeMap::new();
    for line in raw.lines() {
        let (key, value) = line.split_once('=').context(bad)?;
        ensure!(fields.insert(key, value).is_none(), bad);
    }
    let get = |key: &str| fields.get(key).copied().context(bad);
    tr!(ensure!(
        get("Id")? == target && get("LoadState")? == "loaded",
        "Цель systemd изменилась"
    ));
    let kind = get("Type")?;
    tr!(ensure!(
        matches!(
            kind,
            "simple" | "exec" | "forking" | "notify" | "notify-reload" | "dbus"
        ),
        "Допустима только фоновая служба"
    ));
    tr!(ensure!(
        get("CanStart")? == "yes" && get("NeedDaemonReload")? == "no",
        "Запуск запрещён или конфигурация службы изменилась"
    ));
    tr!(ensure!(
        get("Job")?.is_empty() && get("NRestarts")? == "0",
        "У службы есть задание или автоматические перезапуски"
    ));
    let pid = get("MainPID")?.parse::<u32>().context(bad)?;
    let state = match (get("ActiveState")?, get("SubState")?, pid) {
        ("failed", "failed", 0) => State::Failed,
        ("active", "running", 1..) => State::Ready("active/running"),
        ("activating", _, _) => State::Starting,
        _ => tr!(bail!("Служба не в ожидаемом состоянии")),
    };
    Ok(Snapshot {
        state,
        instance: pid.to_string(),
        check: kind.to_owned(),
    })
}

fn docker(raw: &str, target: &str, name: &str) -> Result<Snapshot> {
    let bad = tr!("Неполный или неоднозначный ответ Docker");
    let mut lines = raw.lines();
    let fields = lines.next().context(bad)?.split(' ').collect::<Vec<_>>();
    ensure!(lines.next().is_none(), bad);
    let [
        id,
        label,
        status,
        running,
        restarting,
        code,
        started,
        count,
        health,
        check,
    ] = <[&str; 10]>::try_from(fields).ok().context(bad)?;
    tr!(ensure!(
        id == target && label.strip_prefix('/') == Some(name),
        "ID или имя контейнера изменились"
    ));
    tr!(ensure!(
        restarting == "false" && count == "0" && status != "restarting",
        "Обнаружен автоматический перезапуск Docker"
    ));
    ensure!(
        started.as_bytes().get(10) == Some(&b'T')
            && !started.starts_with("0001-")
            && started.len() >= 20
            && started
                .bytes()
                .all(|b| b.is_ascii_digit() || b"-:T.Z+".contains(&b)),
        bad
    );
    let code = code.parse::<u8>().context(bad)?;
    let state = match (status, running, code, check, health) {
        ("exited", "false", _, "NONE", "none")
        | (
            "exited",
            "false",
            _,
            "CMD" | "CMD-SHELL",
            "none" | "healthy" | "unhealthy" | "starting",
        ) => State::Exited(code),
        ("running", "true", 0, "NONE", "none") => State::Ready("running"),
        ("running", "true", 0, "CMD" | "CMD-SHELL", "healthy") => State::Ready("running · healthy"),
        ("running", "true", 0, "CMD" | "CMD-SHELL", "starting") => State::Starting,
        ("running", "true", 0, "CMD" | "CMD-SHELL", "unhealthy") => State::Unhealthy,
        _ => tr!(bail!("Контейнер не в ожидаемом состоянии")),
    };
    Ok(Snapshot {
        state,
        instance: started.into(),
        check: check.into(),
    })
}

// The caller must validate the exact source via services::control or services::logs.
pub(super) fn probe(source: &Source, evidence: bool) -> String {
    const FIELDS: &str = r#"{{.Id}} {{.Name}} {{.State.Status}} {{.State.Running}} {{.State.Restarting}} {{.State.ExitCode}} {{.State.StartedAt}} {{.RestartCount}} {{with index .State "Health"}}{{.Status}}{{else}}none{{end}} {{with index .Config "Healthcheck"}}{{index .Test 0}}{{else}}NONE{{end}}"#;
    // Keep health output separate from the exact fields accepted by preflight.
    const EXTRA: &str = r#"{{println}}{{.State.OOMKilled}} {{with index .State "Health"}}{{.FailingStreak}} {{json .Log}}{{else}}0 null{{end}}"#;
    match source {
        Source::Service(name) => format!(
            "exec env LC_ALL=C SYSTEMD_COLORS=0 systemctl show --no-pager --all --property=Id,LoadState,ActiveState,SubState,Type,CanStart,NeedDaemonReload,MainPID,NRestarts,Job -- '{name}'"
        ),
        Source::Docker(id) => format!(
            "exec {} docker inspect --type container --format '{FIELDS}{}' {id}",
            services::SOCKET_ENV,
            if evidence { EXTRA } else { "" }
        ),
        Source::Journal | Source::Rc(_) | Source::Messages | Source::Auth => unreachable!(),
    }
}

/// Only constructors that recognize a specific inventory fault can issue a step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    source: Source,
    fault: Fault,
    command: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Fault {
    Failed,
    Unhealthy(String),
    Exited(String, u8),
}

impl Fault {
    fn action(&self) -> Action {
        match self {
            Self::Failed | Self::Exited(..) => Action::Start,
            Self::Unhealthy(_) => Action::Restart,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outcome {
    pub attempted: bool,
    /// SSH reported exit code zero for the write. A timeout is ambiguous.
    pub changed: bool,
    pub verified: bool,
    pub detail: String,
}

fn plain_name(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
}

fn eligible_service(name: &str) -> bool {
    let Some(stem) = name.strip_suffix(".service") else {
        return false;
    };
    if !plain_name(stem) {
        return false;
    }
    // Exclude system, access, networking and power-management jobs, including instances.
    let lower = stem.to_ascii_lowercase();
    const BLOCKED: &str = "
        systemd dbus init udev ssh dropbear network netplan ifup ifdown dhcp resolv
        firewall ufw iptables ip6tables nftables fail2ban wg-quick openvpn tailscale
        docker containerd podman kube polkit login getty user emergency rescue
        poweroff halt shutdown reboot suspend hibernate sleep kexec fsck mount
        unmount cryptsetup lvm cloud-init apt dnf yum unattended-upgrades snapd";
    !BLOCKED
        .split_ascii_whitespace()
        .any(|prefix| lower.starts_with(prefix))
}

impl Step {
    pub fn unit(row: &Unit) -> Option<Self> {
        if row.load != "loaded"
            || row.active != "failed"
            || row.sub != "failed"
            || !eligible_service(&row.name)
        {
            return None;
        }
        Self::new(Source::Service(row.name.clone()), Fault::Failed)
    }

    pub fn container(row: &Container) -> Option<Self> {
        let name = &row.name;
        if name.len() >= 128 || !plain_name(name) {
            return None;
        }
        let fault = match row.state.as_str() {
            "running" if row.status.starts_with("Up ") && row.status.ends_with(" (unhealthy)") => {
                Fault::Unhealthy(name.clone())
            }
            "exited" => {
                let (code, age) = row.status.strip_prefix("Exited (")?.split_once(") ")?;
                let exit = code.parse::<u8>().ok()?;
                if matches!(exit, 0 | 130 | 143) || code != exit.to_string() || age.is_empty() {
                    return None;
                }
                Fault::Exited(name.clone(), exit)
            }
            _ => return None,
        };
        Self::new(Source::Docker(row.id.clone()), fault)
    }

    fn new(source: Source, fault: Fault) -> Option<Self> {
        let command = services::control(&source, fault.action()).ok()?;
        Some(Self {
            source,
            fault,
            command,
        })
    }

    pub fn source(&self) -> &Source {
        &self.source
    }

    pub fn action(&self) -> Action {
        self.fault.action()
    }

    pub fn target(&self) -> &str {
        match &self.source {
            Source::Docker(id) | Source::Service(id) => id,
            Source::Journal | Source::Rc(_) | Source::Messages | Source::Auth => unreachable!(),
        }
    }

    pub fn observed(&self) -> &'static str {
        match self.fault {
            Fault::Failed => "failed",
            Fault::Unhealthy(_) => "unhealthy",
            Fault::Exited(..) => "exited",
        }
    }

    pub fn command(&self) -> &str {
        &self.command
    }

    pub fn description(&self) -> String {
        match &self.fault {
            Fault::Failed => tr!(format!("Запустить {} после сбоя", self.target())),
            Fault::Unhealthy(name) => tr!(format!("Перезапустить {name} · unhealthy")),
            Fault::Exited(name, code) => tr!(format!("Запустить {name} · код выхода {code}")),
        }
    }

    pub fn expected(&self) -> &'static str {
        match self.fault {
            Fault::Failed => tr!("Дважды active/running с одним PID"),
            Fault::Unhealthy(_) => tr!("Дважды running и healthy без повторного запуска"),
            Fault::Exited(..) => tr!("Дважды running и, если есть проверка, healthy"),
        }
    }

    pub fn risk(&self) -> &'static str {
        match self.fault {
            Fault::Failed => tr!("Запуск может затронуть зависимости и повторить сбой."),
            Fault::Unhealthy(_) => {
                tr!("Перерыв в работе, разрыв соединений и потеря данных в памяти.")
            }
            Fault::Exited(..) => tr!("Процесс может повторно выполнить задачу и изменить данные."),
        }
    }

    pub fn rollback(&self) -> &'static str {
        match self.fault {
            Fault::Failed => {
                tr!("При необходимости остановите службу вручную. Изменения данных сохранятся.")
            }
            Fault::Unhealthy(_) => tr!("Вернуть прежний процесс после перезапуска нельзя."),
            Fault::Exited(..) => {
                tr!("Контейнер можно остановить вручную. Изменения данных сохранятся.")
            }
        }
    }

    fn probe(&self) -> String {
        probe(&self.source, false)
    }

    pub(super) fn confirmed(&self, raw: &str) -> bool {
        self.preflight(raw).is_ok()
    }

    fn snapshot(&self, raw: &str) -> Result<Snapshot> {
        tr!(ensure!(raw.len() <= 4096, "Слишком большой ответ проверки"));
        match &self.fault {
            Fault::Failed => service(raw, self.target()),
            Fault::Exited(name, _) | Fault::Unhealthy(name) => docker(raw, self.target(), name),
        }
    }

    fn preflight(&self, raw: &str) -> Result<Snapshot> {
        let current = self.snapshot(raw)?;
        let expected = match self.fault {
            Fault::Failed => State::Failed,
            Fault::Exited(_, code) => State::Exited(code),
            Fault::Unhealthy(_) => State::Unhealthy,
        };
        tr!(ensure!(
            current.state == expected,
            "Исходный сбой больше не подтверждается"
        ));
        Ok(current)
    }
}

#[derive(Default)]
struct Verification {
    instance: Option<String>,
    ready: bool,
}

impl Verification {
    fn observe(&mut self, before: &Snapshot, now: Snapshot) -> Result<Option<String>> {
        tr!(ensure!(
            before.check == now.check,
            "Изменились параметры проверки"
        ));
        match now.state {
            State::Failed => tr!(bail!("Служба снова в состоянии failed")),
            State::Exited(code) => tr!(bail!("Контейнер остановлен, код выхода {code}")),
            State::Unhealthy => tr!(bail!("Контейнер остаётся unhealthy")),
            State::Starting | State::Ready(_) => {}
        }
        tr!(ensure!(
            before.instance != now.instance,
            "Новый запуск не подтверждён"
        ));
        let previous = self.instance.get_or_insert_with(|| now.instance.clone());
        tr!(ensure!(
            *previous == now.instance,
            "Процесс повторно перезапустился"
        ));
        if let State::Ready(label) = now.state {
            if self.ready {
                return Ok(Some(tr!(format!(
                    "{label} · две проверки подряд с интервалом не менее 2 с"
                ))));
            }
            self.ready = true;
        } else {
            tr!(ensure!(
                !self.ready,
                "После готовности снова начался запуск"
            ));
        }
        Ok(None)
    }
}

pub(super) async fn run(ssh: &Ssh, step: Step) -> Outcome {
    execute(step, async |cmd: &str, seconds| {
        exec(ssh, cmd, seconds).await
    })
    .await
}

async fn execute(step: Step, mut send: impl AsyncFnMut(&str, u64) -> Result<String>) -> Outcome {
    let mut result = Outcome {
        attempted: false,
        changed: false,
        verified: false,
        detail: String::new(),
    };
    let probe = step.probe();
    let before = match send(&probe, 8).await.and_then(|raw| step.preflight(&raw)) {
        Ok(before) => before,
        Err(e) => {
            result.detail = tr!(format!("Команда не отправлена. {e:#}"));
            return result;
        }
    };
    result.attempted = true;
    if let Err(e) = send(step.command(), 35).await {
        result.detail = tr!(format!("Результат команды не подтверждён. {e:#}"));
        return result;
    }
    result.changed = true;
    let verify = async {
        let mut verification = Verification::default();
        for delay in [0, 2, 2, 4, 6, 8, 10, 4, 4] {
            if delay > 0 {
                sleep(Duration::from_secs(if verification.ready {
                    2
                } else {
                    delay
                }))
                .await;
            }
            let now = step.snapshot(&send(&probe, 8).await?)?;
            if let Some(detail) = verification.observe(&before, now)? {
                return Ok::<_, anyhow::Error>(detail);
            }
        }
        tr!(bail!(
            "Не удалось дважды подтвердить готовность за отведённое время"
        ));
    };
    result.detail = match timeout(Duration::from_secs(45), verify).await {
        Ok(Ok(detail)) => {
            result.verified = true;
            detail
        }
        Ok(Err(e)) => tr!(format!("Команда выполнена. Проверка не пройдена. {e:#}")),
        Err(_) => tr!("Команда выполнена. За 45 с не удалось подтвердить готовность.").into(),
    };
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    const FAILED: &str = "Id=demo.service\nLoadState=loaded\nActiveState=failed\nSubState=failed\n\
        Type=simple\nCanStart=yes\nNeedDaemonReload=no\nMainPID=0\nNRestarts=0\nJob=\n";

    fn service_step() -> Step {
        let rows =
            services::parse_services("demo.service loaded failed failed $(untrusted)").unwrap();
        Step::unit(&rows[0]).unwrap()
    }

    fn container(state: &str, status: &str) -> Container {
        Container {
            id: "ab".repeat(32),
            name: "site".into(),
            image: "$(untrusted)".into(),
            state: state.into(),
            status: status.into(),
            ports: String::new(),
        }
    }

    fn inspect(status: &str, day: u8, health: &str) -> String {
        format!(
            "{} /site {status} 2026-03-{day:02}T00:00:00Z 0 {health}\n",
            "ab".repeat(32)
        )
    }

    #[test]
    fn only_observed_faults_can_become_commands() {
        let service = service_step();
        assert_eq!(service.observed(), "failed");
        assert_eq!(
            service.command(),
            "exec env LC_ALL=C systemctl start --no-ask-password --no-pager -- 'demo.service'"
        );
        for name in [
            "-all",
            "a;id",
            "a@b",
            "foo*",
            "systemd-networkd",
            "sshd",
            "dbus",
            "docker",
            "reboot",
            "NetworkManager",
        ] {
            assert!(!eligible_service(&format!("{name}.service")));
        }
        for state in [
            "loaded active running",
            "masked failed failed",
            "loaded inactive dead",
        ] {
            let rows = services::parse_services(&format!("demo.service {state} Demo")).unwrap();
            assert!(Step::unit(&rows[0]).is_none());
        }
        for (state, status) in [
            ("running", "Up 3s (healthy)"),
            ("restarting", "Restarting (1) 3s ago"),
            ("exited", "Exited (0) 4s ago"),
            ("exited", "Exited (143) 4s ago"),
            ("exited", "Exited (-1) 4s ago"),
            ("exited", "Exited (abc)"),
        ] {
            assert!(Step::container(&container(state, status)).is_none());
        }
        let mut row = container("running", "Up 3s (unhealthy)");
        let restart = Step::container(&row).unwrap();
        assert_eq!(restart.action(), Action::Restart);
        assert!(
            restart
                .command()
                .ends_with(&format!("docker restart {}", row.id))
        );
        assert!(!restart.probe().contains("untrusted"));
        row.id.truncate(12);
        assert!(Step::container(&row).is_none());
    }

    #[tokio::test]
    async fn stale_unsafe_or_ambiguous_service_never_receives_write() {
        let step = service_step();
        for raw in [
            String::new(),
            FAILED.repeat(2),
            FAILED.replace("demo", "other"),
            FAILED
                .replace("failed", "active")
                .replace("SubState=active", "SubState=running")
                .replace("PID=0", "PID=23"),
            FAILED.replace("simple", "oneshot"),
            FAILED.replace("Reload=no", "Reload=yes"),
            FAILED.replace("Job=", "Job=12"),
            FAILED.replace("CanStart=yes", "CanStart=no"),
        ] {
            let result = execute(step.clone(), async |cmd: &str, _| {
                assert_eq!(cmd, step.probe());
                Ok(raw.clone())
            })
            .await;
            assert!(!result.attempted && !result.changed && !result.verified);
        }
    }

    #[test]
    fn abnormal_exit_must_match_and_restart_loops_are_rejected() -> Result<()> {
        let step = Step::container(&container("exited", "Exited (1) 4s ago")).unwrap();
        assert_eq!(step.action(), Action::Start);
        let raw = inspect("exited false false 1", 1, "none NONE");
        for wrong in [
            raw.replace(step.target(), &"a".repeat(64)),
            raw.replace("/site", "/renamed"),
            raw.replace("false 1", "false 0"),
            raw.replace("false 1", "false 2"),
            raw.replace("Z 0", "Z 3"),
            raw.replace("exited", "restarting"),
            raw.repeat(2),
        ] {
            assert!(step.preflight(&wrong).is_err());
        }
        let before = step.preflight(&raw)?;
        let mut v = Verification::default();
        let running = |day| step.snapshot(&inspect("running true false 0", day, "none NONE"));
        assert!(v.observe(&before, running(1)?).is_err());
        assert!(v.observe(&before, running(2)?)?.is_none());
        assert!(v.observe(&before, running(3)?).is_err());
        Ok(())
    }

    #[test]
    fn starting_is_not_healthy_and_health_cannot_disappear() -> Result<()> {
        let step = Step::container(&container("running", "Up 2m (unhealthy)")).unwrap();
        let before = step.preflight(&inspect("running true false 0", 1, "unhealthy CMD"))?;
        let mut v = Verification::default();
        let post = |health| step.snapshot(&inspect("running true false 0", 2, health));
        assert!(v.observe(&before, post("unhealthy CMD")?).is_err());
        assert!(v.observe(&before, post("none NONE")?).is_err());
        assert!(v.observe(&before, post("starting CMD")?)?.is_none());
        assert!(v.observe(&before, post("healthy CMD")?)?.is_none());
        assert!(v.observe(&before, post("healthy CMD")?)?.is_some());
        Ok(())
    }

    #[tokio::test]
    async fn write_is_never_retried_and_success_needs_two_fresh_reads() {
        let step = service_step();
        let ready = FAILED
            .replace("ActiveState=failed", "ActiveState=active")
            .replace("SubState=failed", "SubState=running")
            .replace("PID=0", "PID=22");
        for fail_at in [2, 3, 0] {
            let mut calls = Vec::new();
            let result = execute(step.clone(), async |cmd: &str, _| {
                calls.push(cmd.to_string());
                if calls.len() == fail_at {
                    bail!("disconnected");
                }
                Ok(match calls.len() {
                    1 => FAILED.into(),
                    2 => String::new(),
                    _ => ready.clone(),
                })
            })
            .await;
            assert!(result.attempted);
            assert_eq!(result.changed, fail_at != 2);
            assert_eq!(result.verified, fail_at == 0);
            let expected = [
                step.probe(),
                step.command().into(),
                step.probe(),
                step.probe(),
            ];
            assert_eq!(calls, &expected[..if fail_at == 0 { 4 } else { fail_at }]);
        }
    }
}
