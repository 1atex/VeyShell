use super::{Event, Events, Plan, Ssh, Update, View, exec_limit};
use anyhow::Result;
use std::time::Duration;
use tokio::{
    sync::watch,
    time::{Instant, sleep_until},
};

const INTERVAL: Duration = Duration::from_secs(30);
const STALE: u64 = 600;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Checks {
    pub port: u16,
    pub job: bool,
}

impl Checks {
    pub fn active(self) -> bool {
        self.port != 0 || self.job
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Http {
    #[default]
    Unknown,
    Response(u16, u32),
    Down,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Job {
    #[default]
    Unknown,
    Idle,
    Active(u64),
    Stale(u64),
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Sample {
    pub http: Http,
    pub job: Job,
}

fn parse(checks: Checks, raw: &str) -> Sample {
    let mut fields = raw.split_ascii_whitespace();
    let (Some(code), Some(ms), Some(age), None) =
        (fields.next(), fields.next(), fields.next(), fields.next())
    else {
        return Sample::default();
    };
    let http = match (checks.port, code.parse::<u16>(), ms.parse::<u32>()) {
        (0, _, _) => Http::Unknown,
        (_, Ok(0), Ok(0)) => Http::Down,
        (_, Ok(status @ 100..=599), Ok(time @ 0..=3000)) => Http::Response(status, time),
        _ => Http::Unknown,
    };
    let job = match (checks.job, age) {
        (false, _) => Job::Unknown,
        (_, "idle") => Job::Idle,
        _ => match age.parse::<u64>() {
            Ok(seconds) if seconds < STALE => Job::Active(seconds),
            Ok(seconds @ STALE..=9_999_999_999) => Job::Stale(seconds),
            _ => Job::Unknown,
        },
    };
    Sample { http, job }
}

async fn sample(ssh: &Ssh, checks: Checks) -> Sample {
    let script = format!(
        "sh -s <<'VEYRA_APPS'\n{}\nveyra_apps {} {}\nVEYRA_APPS\n",
        include_str!("apps.sh").replace('\r', ""),
        checks.port,
        u8::from(checks.job)
    );
    match exec_limit(ssh, &script, 5, 1024, None).await {
        Ok(raw) => parse(checks, &raw),
        Err(_) => Sample::default(),
    }
}

#[derive(Default)]
struct Schedule {
    previous: Plan,
    next: Option<Instant>,
}

impl Schedule {
    fn deadline(&mut self, plan: Plan, now: Instant) -> Option<Instant> {
        let old = std::mem::replace(&mut self.previous, plan);
        if plan.view != View::Summary || !plan.checks.active() {
            return None;
        }
        let manual =
            old.view != plan.view || old.refresh != plan.refresh || old.checks != plan.checks;
        (manual || plan.seconds > 0).then(|| self.next.unwrap_or(now).max(now))
    }
}

// Use the existing SSH session without blocking the host sampler on slow HTTP.
pub(super) async fn poll(ssh: &Ssh, out: &Events, mut rx: watch::Receiver<Plan>) -> Result<()> {
    let mut schedule = Schedule::default();
    loop {
        let plan = *rx.borrow_and_update();
        let Some(deadline) = schedule.deadline(plan, Instant::now()) else {
            rx.changed().await?;
            continue;
        };
        tokio::select! {
            biased;
            result = rx.changed() => { result?; continue; },
            _ = sleep_until(deadline) => {},
        }
        schedule.next = Some(Instant::now() + INTERVAL);
        let reading = sample(ssh, plan.checks).await;
        let current = *rx.borrow();
        if current.view == View::Summary && current.checks == plan.checks {
            out.post(Event::Monitor(Update::Apps(plan.checks, reading)))
                .await?;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOTH: Checks = Checks {
        port: 8080,
        job: true,
    };

    #[test]
    fn disabled_unknown_and_idle_are_distinct_from_failures() {
        assert_eq!(
            parse(BOTH, "0 0 idle\n"),
            Sample {
                http: Http::Down,
                job: Job::Idle
            }
        );
        assert_eq!(parse(BOTH, "- - -\n"), Sample::default());
        assert_eq!(
            parse(BOTH, "200 12 599"),
            Sample {
                http: Http::Response(200, 12),
                job: Job::Active(599)
            }
        );
        assert_eq!(
            parse(BOTH, "503 154 600"),
            Sample {
                http: Http::Response(503, 154),
                job: Job::Stale(600)
            }
        );
        assert_eq!(parse(Checks::default(), "0 0 1000"), Sample::default());
        for malformed in [
            "",
            "503",
            "500 5000 -",
            "0 0 123 extra",
            "701 9 -1",
            "x y 99999999999",
        ] {
            assert_eq!(parse(BOTH, malformed), Sample::default());
        }
    }

    #[test]
    fn cooldown_survives_manual_refresh_and_navigation() {
        let now = Instant::now();
        let mut schedule = Schedule::default();
        let mut p = Plan {
            seconds: 5,
            ..Plan::default()
        };
        p.view = View::Summary;
        assert_eq!(schedule.deadline(p, now), None);
        p.checks = BOTH;
        assert_eq!(schedule.deadline(p, now), Some(now));
        schedule.next = Some(now + INTERVAL);
        assert_eq!(schedule.deadline(p, now), Some(now + INTERVAL));
        p.seconds = 0;
        assert_eq!(schedule.deadline(p, now), None);
        p.refresh += 1;
        assert_eq!(schedule.deadline(p, now), Some(now + INTERVAL));
        for view in [
            View::Idle,
            View::Diagnosis,
            View::Docker,
            View::Services,
            View::Processes,
        ] {
            p.view = view;
            p.seconds = 5;
            assert_eq!(schedule.deadline(p, now), None);
        }
        p.view = View::Summary;
        p.seconds = 0;
        assert_eq!(schedule.deadline(p, now), Some(now + INTERVAL));
        assert_eq!(schedule.deadline(p, now + INTERVAL), None);
    }
}
