use super::{Reply, Ssh, apps::Checks, exec_limit};
use anyhow::{Result, ensure};
use veyra_i18n::tr;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Status,
    Install,
    Sync(u64),
    Remove,
    Configure,
    Test,
    Disable,
    Rules(Policy, Checks),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Delivery {
    Off,
    On,
    Error,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[repr(u8)]
pub enum Policy {
    #[default]
    Server = 0,
    Render = 1,
    Detailed = 2,
}
impl Policy {
    pub const ALL: [Self; 3] = [Self::Server, Self::Render, Self::Detailed];
    pub fn from_code(code: u8) -> Option<Self> {
        Self::ALL.get(code as usize).copied()
    }
}

pub struct Telegram(zeroize::Zeroizing<String>, Policy, Checks);
impl Telegram {
    pub fn new(
        policy: Policy,
        checks: Checks,
        label: &str,
        chat: &str,
        token: &str,
    ) -> Result<Self, &'static str> {
        if label.is_empty()
            || label.chars().count() > 48
            || label.contains(['"', '\\'])
            || label.chars().any(char::is_control)
        {
            return Err(tr!(
                "Имя · от 1 до 48 знаков без кавычек, обратной косой черты и управляющих символов."
            ));
        }
        let number = |s: &str| {
            !s.is_empty()
                && s.len() <= 16
                && !s.starts_with('0')
                && s.bytes().all(|c| c.is_ascii_digit())
        };
        if !number(chat.strip_prefix('-').unwrap_or(chat)) {
            return Err(tr!(
                "Нужен числовой ID чата. Для группы сохраните начальный минус."
            ));
        }
        if !token.split_once(':').is_some_and(|(id, key)| {
            number(id)
                && (20..=128).contains(&key.len())
                && key
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
        }) {
            return Err(tr!("Проверьте токен Telegram-бота из BotFather."));
        }
        Ok(Self(
            zeroize::Zeroizing::new(format!("{token}\n{chat}\n{label}\n")),
            policy,
            checks,
        ))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Active,
    Inactive,
    Absent,
}

pub type Reading = (u64, [Option<f32>; 7]);

pub struct Snapshot {
    pub state: State,
    pub delivery: Delivery,
    pub policy: Option<Policy>,
    pub checks: Option<Checks>,
    pub system: bool,
    pub latest: u64,
    pub rows: Vec<Reading>,
}

fn command(action: Action, settings: Option<&Telegram>) -> String {
    let (policy, checks) = match action {
        Action::Rules(policy, checks) => (policy, checks),
        _ => settings.map(|t| (t.1, t.2)).unwrap_or_default(),
    };
    let (verb, since) = match action {
        Action::Status => ("status", 0),
        Action::Install => ("install", 0),
        Action::Sync(time) => ("sync", time),
        Action::Remove => ("remove", 0),
        Action::Configure => ("telegram", policy as u64),
        Action::Rules(..) => ("tgrules", policy as u64),
        Action::Test => ("tgtest", 0),
        Action::Disable => ("tgoff", 0),
    };
    let mut script = include_str!("../collector/manage.sh").to_owned();
    if action == Action::Install {
        let sample = include_str!("../collector/sample.sh")
            .replace("#@VEYRA_METRICS@", include_str!("metrics.sh").trim_end());
        script = script.replace("#@VEYRA_SAMPLE@", sample.trim_end());
    } else {
        script = script.replace("#@VEYRA_SAMPLE@", "");
    }
    if matches!(action, Action::Configure | Action::Rules(..)) {
        let notify = include_str!("../collector/telegram.sh")
            .replace("#@VEYRA_PORT@", &checks.port.to_string())
            .replace("#@VEYRA_JOB@", &u8::from(checks.job).to_string())
            .replace("#@VEYRA_EN@", if veyra_i18n::english() { "1" } else { "0" })
            .replace("#@VEYRA_APPS@", include_str!("apps.sh").trim_end());
        script = script.replace("#@VEYRA_TELEGRAM@", notify.trim_end());
    } else {
        script = script.replace("#@VEYRA_TELEGRAM@", "");
    }
    let fd = if action == Action::Configure {
        " 3<&0"
    } else {
        ""
    };
    format!(
        "sh -s -- {verb} {since}{fd} <<'VEYRA_EOF'\n{}\nVEYRA_EOF\n",
        script.replace('\r', "")
    )
}

fn parse(text: &str, action: Action) -> Result<Snapshot> {
    let mut lines = text.lines();
    let mut header = lines.next().unwrap_or("").split_ascii_whitespace();
    ensure!(header.next() == Some("VC1"));
    let state = match header.next() {
        Some("active") => State::Active,
        Some("inactive") => State::Inactive,
        Some("absent") => State::Absent,
        _ => anyhow::bail!("state"),
    };
    let system = match header.next() {
        Some("system") => true,
        Some("user") => false,
        _ => anyhow::bail!("scope"),
    };
    let latest = header.next().unwrap_or("").parse::<u64>()?;
    let delivery = match header.next() {
        None => Delivery::Off,
        Some("on") => Delivery::On,
        Some("error") => Delivery::Error,
        _ => anyhow::bail!("delivery"),
    };
    let policy = match header.next() {
        Some(id) if delivery != Delivery::Off => {
            Some(Policy::from_code(id.parse()?).ok_or_else(|| anyhow::anyhow!("policy"))?)
        }
        Some(_) => anyhow::bail!("policy"),
        None => None,
    };
    let checks = match header.next() {
        None => None,
        Some(port) if policy.is_some() && port.bytes().all(|c| c.is_ascii_digit()) => {
            let job = match header.next() {
                Some("0") => false,
                Some("1") => true,
                _ => anyhow::bail!("job"),
            };
            Some(Checks {
                port: port.parse()?,
                job,
            })
        }
        Some(_) => anyhow::bail!("checks"),
    };
    ensure!(header.next().is_none() && (state != State::Absent || latest == 0));
    let mut rows = vec![];
    let mut last = match action {
        Action::Sync(since) => since,
        _ => u64::MAX,
    };
    for line in lines.by_ref() {
        if line == "END" {
            ensure!(lines.next().is_none() && last >= latest);
            return Ok(Snapshot {
                state,
                delivery,
                policy,
                checks,
                system,
                latest,
                rows,
            });
        }
        let mut fields = line.split_ascii_whitespace();
        let ms = fields.next().unwrap_or("").parse::<u64>()?;
        ensure!(ms > last && ms <= latest && rows.len() < 8640);
        let mut values = [None; 7];
        for (i, v) in values.iter_mut().enumerate() {
            let word = fields.next().unwrap_or("");
            if word != "-" {
                let x = word.parse::<f32>()?;
                ensure!(x.is_finite() && x >= 0. && (i >= 3 || x <= 100.));
                *v = Some(x);
            }
        }
        ensure!(fields.next().is_none() && values.iter().any(Option::is_some));
        rows.push((ms, values));
        last = ms;
    }
    anyhow::bail!("incomplete")
}

pub(super) async fn run(ssh: &Ssh, action: Action, settings: Option<Telegram>) -> Reply<Snapshot> {
    if (action == Action::Configure) != settings.is_some() {
        return Err(tr!("Нет настроек Telegram").into());
    }
    let text = exec_limit(
        ssh,
        &command(action, settings.as_ref()),
        35,
        1536 * 1024,
        settings.as_ref().map(|t| t.0.as_bytes()),
    )
    .await
    .map_err(|e| {
        let reason = format!("{e:#}");
        for (tag, hint) in [
            ("curl", tr!("Для Telegram установите curl на сервере.")),
            (
                "missing",
                tr!("Сначала установите сборщик и настройте Telegram."),
            ),
            ("format", tr!("Проверьте данные для Telegram.")),
            (
                "send",
                tr!("Ошибка доставки. Проверьте токен, ID чата, права бота и сеть."),
            ),
            (
                "linger",
                tr!("Для работы без входа нужен Linger или системная установка от root."),
            ),
            (
                "unsupported",
                tr!("Нужны Linux с systemd и стандартные утилиты."),
            ),
            ("conflict", tr!("Путь уже занят. Чужие файлы не изменены.")),
            (
                "busy",
                tr!("Сборщик занят. Повторите через несколько секунд."),
            ),
        ] {
            if reason.contains(&format!("VCERR {tag}")) {
                return hint.to_owned();
            }
        }
        tr!("Запрос не выполнен. Проверьте права и состояние systemd.").to_owned()
    })?;
    parse(&text, action).map_err(|_| tr!("Неполный или некорректный ответ сборщика.").into())
}

#[cfg(test)]
mod tests {
    use super::*;
    const GOOD: &str = "VC1 active system 42\n42 - 12.5 22 - 99 0 0\nEND\n";
    #[test]
    fn telegram_payload_is_confined_to_stdin() {
        let token = format!("123:{}", "x".repeat(32));
        let checks = Checks {
            port: 9999,
            job: false,
        };
        let data = Telegram::new(Policy::Server, checks, "Стенд", "-100", &token).unwrap();
        let script = command(Action::Configure, Some(&data));
        assert!(script.contains("\nhttp_port=9999\njob_check=0\n"));
        assert!(script.starts_with("sh -s -- telegram 0 3<&0 <<'VEYRA_EOF'"));
        assert!(!script.contains(&token) && !script.contains("#@VEYRA_"));
        assert!(script.len() < 32000 && !script.contains('\r'));
        assert_eq!(*data.0, format!("{token}\n-100\nСтенд\n"));
        for bad in ["", "chat", "0", "012", "-", "10\n", "9 0", "--99"] {
            assert!(Telegram::new(Policy::Server, checks, "server", bad, &token).is_err());
        }
        for bad in ["", "abc", "0123:bad", "1:1234", &format!("{token}\n")] {
            assert!(Telegram::new(Policy::Server, checks, "server", "123", bad).is_err());
        }
        for bad in ["", "bad\nname", "a\\b", "te\"st"] {
            assert!(Telegram::new(Policy::Server, checks, bad, "123", &token).is_err());
        }
    }

    #[test]
    fn compatibility_with_existing_collectors() -> Result<()> {
        for (tag, mode) in [
            ("", Delivery::Off),
            (" on", Delivery::On),
            (" error", Delivery::Error),
        ] {
            let text = GOOD.replacen("system 42", &format!("system 42{tag}"), 1);
            let report = parse(&text, Action::Sync(41))?;
            assert!(report.delivery == mode && report.rows.len() == 1);
        }
        let rules = command(Action::Rules(Policy::Render, Checks::default()), None);
        assert!(
            rules.starts_with("sh -s -- tgrules 1 <<") && rules.contains("# Veyra Telegram v1")
        );
        assert!(!rules.contains("#@VEYRA_") && rules.len() < 32000);
        assert_eq!(
            parse("VC1 active user 42 on 1\nEND", Action::Status)?.policy,
            Some(Policy::Render)
        );
        assert!(parse("VC1 active user 42 on 9\nEND", Action::Status).is_err());
        assert!(parse("VC1 active user 42 unknown\nEND", Action::Status).is_err());
        Ok(())
    }

    #[test]
    fn app_settings_roundtrip_and_reject_partial_flags() -> Result<()> {
        let checks = Checks {
            port: 65535,
            job: true,
        };
        let rules = command(Action::Rules(Policy::Render, checks), None);
        assert!(rules.contains("\nhttp_port=65535\njob_check=1\n"));
        let status = |flags: &str| {
            parse(
                &format!("VC1 active user 42 on 1{flags}\nEND"),
                Action::Status,
            )
        };
        assert_eq!(status("")?.checks, None);
        assert_eq!(status(" 0 0")?.checks, Some(Checks::default()));
        assert_eq!(status(" 65535 1")?.checks, Some(checks));
        for invalid in [" 1", " 65536 0", " -1 0", " 80 2", " 0 0 1"] {
            assert!(status(invalid).is_err());
        }
        Ok(())
    }

    #[test]
    fn bounded_numeric_series() -> Result<()> {
        let report = parse(GOOD, Action::Sync(41))?;
        assert_eq!(report.rows[0].1[1], Some(12.5));
        assert_eq!(report.rows[0].1[0], None);
        assert!(parse(GOOD, Action::Sync(42)).is_err());
        for case in ["101", "NaN", "inf", "-10", "1 0", ""] {
            assert!(parse(&GOOD.replace("12.5", case), Action::Sync(0)).is_err());
        }
        assert!(parse(GOOD, Action::Status).is_err());
        assert!(parse("VC1 absent user 0\nEND", Action::Status).is_ok());
        assert!(parse("VC1 inactive system 42\nEND", Action::Sync(42)).is_ok());
        Ok(())
    }
    #[test]
    fn reject_partial_or_ambiguous_snapshot() {
        for case in [
            GOOD.replace("END", ""),
            GOOD.replace("END", "END\n0"),
            GOOD.replace("END", "42 1 1 1 1 1 1 1\nEND"),
            GOOD.replace("system 42", "system 50"),
            GOOD.replace("active", "absent"),
        ] {
            assert!(parse(&case, Action::Sync(0)).is_err());
        }
    }
    #[test]
    fn install_inlines_sampler_only_for_explicit_install() {
        let script = command(Action::Install, None);
        assert!(script.contains("/proc/meminfo") && !script.contains("#@VEYRA_"));
        assert!(!command(Action::Sync(2), None).contains("/proc/meminfo"));
        assert!(script.len() < 32000 && !script.contains('\r'));
    }
}
