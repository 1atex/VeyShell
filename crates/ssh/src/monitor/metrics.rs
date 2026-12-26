use anyhow::{Context, Result, ensure};
use veyra_i18n::tr;

pub const METRICS: &str = include_str!("metrics.sh");
pub const PROCESSES: &str = include_str!("processes.sh");
const UNAVAILABLE: u64 = u64::MAX;

#[derive(Clone, Copy, Debug, Default)]
pub struct Sample {
    pub uptime: f64,
    pub cores: u32,
    pub load: [f32; 3],
    pub cpu_busy: u64,
    pub cpu_total: u64,
    pub mem_total: u64,
    pub mem_available: u64,
    pub swap_total: u64,
    pub swap_free: u64,
    pub disk_total: u64,
    pub disk_used: u64,
    pub rx: u64,
    pub tx: u64,
    pub read: u64,
    pub written: u64,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Rates {
    pub cpu: Option<f32>,
    pub rx: Option<f64>,
    pub tx: Option<f64>,
    pub read: Option<f64>,
    pub written: Option<f64>,
}

#[derive(Clone, Debug)]
pub struct Process {
    pub pid: u32,
    pub name: String,
    pub state: char,
    pub cpu: f32,
    pub rss: u64,
}

impl Sample {
    pub fn rates(&self, previous: &Self) -> Rates {
        let seconds = self.uptime - previous.uptime;
        if seconds <= 0. || !seconds.is_finite() || previous.cores == 0 {
            return Rates::default();
        }
        let rate = |now: u64, old: u64| {
            if now == UNAVAILABLE || old == UNAVAILABLE {
                return None;
            }
            Some(now.checked_sub(old)? as f64 / seconds)
        };
        let cpu = match (
            self.cpu_busy.checked_sub(previous.cpu_busy),
            self.cpu_total.checked_sub(previous.cpu_total),
        ) {
            (Some(busy), Some(total))
                if busy <= total && total > 0 && self.cores == previous.cores =>
            {
                Some((100. * busy as f64 / total as f64) as f32)
            }
            _ => None,
        };
        Rates {
            cpu,
            rx: rate(self.rx, previous.rx),
            tx: rate(self.tx, previous.tx),
            read: rate(self.read, previous.read),
            written: rate(self.written, previous.written),
        }
    }
}

fn counter(raw: &str) -> Result<u64> {
    Ok(if raw == "-1" {
        UNAVAILABLE
    } else {
        raw.parse()?
    })
}

pub fn parse_metrics(raw: &str) -> Result<Sample> {
    tr!(ensure!(raw.len() <= 4096, "Слишком длинная сводка Linux"));
    let line = raw
        .lines()
        .find(|line| line.starts_with("V1 "))
        .context(tr!("Нет данных /proc"))?;
    let mut fields = line.split_ascii_whitespace().skip(1);
    let mut next = || fields.next().context(tr!("Неполная сводка Linux"));
    let s = Sample {
        uptime: next()?.parse()?,
        cores: next()?.parse()?,
        load: [next()?.parse()?, next()?.parse()?, next()?.parse()?],
        cpu_busy: next()?.parse()?,
        cpu_total: next()?.parse()?,
        mem_total: next()?.parse()?,
        mem_available: next()?.parse()?,
        swap_total: next()?.parse()?,
        swap_free: next()?.parse()?,
        disk_total: next()?.parse()?,
        disk_used: next()?.parse()?,
        rx: counter(next()?)?,
        tx: counter(next()?)?,
        read: counter(next()?)?,
        written: counter(next()?)?,
    };
    tr!(ensure!(
        fields.next().is_none()
            && s.uptime.is_finite()
            && s.uptime > 0.
            && s.cores > 0
            && s.cpu_total > 0
            && s.cpu_busy <= s.cpu_total
            && s.mem_total > 0
            && s.mem_available <= s.mem_total
            && s.swap_free <= s.swap_total
            && s.disk_used <= s.disk_total
            && s.load.iter().all(|v| v.is_finite() && *v >= 0.),
        "Некорректные показатели Linux"
    ));
    Ok(s)
}

pub fn parse_processes(raw: &str) -> Result<Vec<Process>> {
    tr!(ensure!(
        raw.len() <= 32 * 1024,
        "Слишком большой список процессов"
    ));
    let mut data = Vec::new();
    for line in raw.lines().filter(|line| line.contains('\t')) {
        tr!(ensure!(data.len() < 128, "Слишком много процессов"));
        let mut fields = line.splitn(5, '\t');
        let mut next = || fields.next().context(tr!("Неполные данные процесса"));
        let pid = next()?.parse()?;
        let state: char = next()?.parse()?;
        let cpu: f32 = next()?.parse()?;
        let rss = next()?.parse()?;
        let name: String = next()?
            .chars()
            .filter(|c| {
                !c.is_control() && !matches!(*c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
            })
            .take(64)
            .collect();
        tr!(ensure!(
            pid != 0 && state.is_ascii_alphabetic() && cpu.is_finite() && cpu >= 0.,
            "Некорректные данные процесса"
        ));
        data.push(Process {
            pid,
            name,
            state,
            cpu,
            rss,
        });
    }
    tr!(ensure!(
        !data.is_empty(),
        "Нет доступа к списку процессов /proc"
    ));
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;
    const RAW: &str = "V1 42.12 4 0.19 0.35 0.03 200 300 8192 4096 0 0 0 0 1024 256 5120 2048";

    #[test]
    fn rates_from_server_time_ignore_resets() {
        let old = parse_metrics(RAW).unwrap();
        let mut new = Sample {
            uptime: old.uptime + 2.,
            cpu_busy: 220,
            cpu_total: 400,
            rx: 100,
            tx: 768,
            read: UNAVAILABLE,
            written: 3072,
            ..old
        };
        let rates = new.rates(&old);
        assert_eq!(rates.cpu, Some(20.));
        assert_eq!(rates.rx, None);
        assert_eq!(rates.tx, Some(256.));
        assert_eq!(rates.read, None);
        assert_eq!(rates.written, Some(512.));
        new.uptime = 1.;
        assert!(new.rates(&old).tx.is_none());
        assert!(new.rates(&old).cpu.is_none());
        assert!(old.rates(&old).cpu.is_none());
    }

    #[test]
    fn reject_invalid_or_partial_metrics() {
        for bad in [
            RAW.replace("8192", "0"),
            RAW.replace("42.12", "NaN"),
            RAW.replace("0.35", "inf"),
            "V1 12 13".into(),
        ] {
            assert!(parse_metrics(&bad).is_err());
        }
        let omitted = parse_metrics(&RAW.replace("5120 2048", "-1 -1")).unwrap();
        assert_eq!(omitted.written, UNAVAILABLE);
        assert!(!METRICS.contains('\r') && !PROCESSES.contains('\r'));
    }

    #[test]
    fn bounded_sanitized_process_names() {
        let row = "50\tR\t123.41\t1048576\tfront (worker)\u{202e}\n";
        let p = &parse_processes(row).unwrap()[0];
        assert_eq!((p.pid, p.state, p.rss), (50, 'R', 1048576));
        assert_eq!(p.name, "front (worker)");
        assert_eq!(p.cpu, 123.41);
        assert!(parse_processes(&row.repeat(129)).is_err());
        assert!(parse_processes("1\tZ\tNaN\t0\ttest").is_err());
    }
}
