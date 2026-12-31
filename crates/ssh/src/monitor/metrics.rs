use anyhow::{Context, Result, ensure};
use veyra_i18n::tr;

pub const METRICS: &str = include_str!("metrics.sh");
pub const PROCESSES: &str = include_str!("processes.sh");
pub const FREEBSD_METRICS: &str = include_str!("freebsd_metrics.sh");
pub const FREEBSD_PROCESSES: &str = include_str!("freebsd_processes.sh");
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
    pub owner: String,
    pub pmem: Option<f32>,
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
    tr!(ensure!(raw.len() <= 4096, "Слишком длинная сводка"));
    let line = raw
        .lines()
        .find(|line| line.starts_with("V1 "))
        .context(tr!("Нет данных мониторинга"))?;
    let mut fields = line.split_ascii_whitespace().skip(1);
    let mut next = || fields.next().context(tr!("Неполная сводка"));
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
        "Некорректные показатели"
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
        let mut fields = line.split('\t');
        let mut next = || fields.next().context(tr!("Неполные данные процесса"));
        let pid = next()?.parse()?;
        let state: char = next()?.parse()?;
        let cpu: f32 = next()?.parse()?;
        let rss = next()?.parse()?;
        let clean = |s: &str| {
            s.chars()
                .filter(|c| {
                    !c.is_control() && !matches!(*c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
                })
                .take(64)
                .collect::<String>()
        };
        let name = clean(next()?);
        let owner = clean(fields.next().unwrap_or_default());
        let pmem = fields.next().map(str::parse::<f32>).transpose()?;
        tr!(ensure!(
            fields.next().is_none() && pmem.is_none_or(|v| v.is_finite() && v >= 0.),
            "Некорректные данные процесса"
        ));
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
            owner,
            pmem,
        });
    }
    tr!(ensure!(!data.is_empty(), "Нет доступа к списку процессов"));
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;
    const RAW: &str = "V1 42.12 4 0.19 0.35 0.03 200 300 8192 4096 0 0 0 0 1024 256 5120 2048";

    fn probe(script: &str) -> Option<String> {
        #[cfg(windows)]
        let shell = {
            // Windows CI includes Git for Windows. No shell is required on a client.
            let path = std::path::PathBuf::from(std::env::var_os("ProgramFiles")?)
                .join("Git/usr/bin/sh.exe");
            if !path.is_file() {
                return None;
            }
            path
        };
        #[cfg(not(windows))]
        let shell = "/bin/sh";
        let output = std::process::Command::new(shell)
            .args(["-c", script])
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        Some(String::from_utf8(output.stdout).unwrap())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_procfs_probes_still_produce_v1_and_processes() {
        let sample = parse_metrics(&probe(METRICS).unwrap()).unwrap();
        assert!(sample.mem_total > 0 && sample.cores > 0);
        parse_processes(&probe(PROCESSES).unwrap()).unwrap();
    }

    #[test]
    fn freebsd_base_tools_report_cumulative_counters_and_bytes() {
        let fixture = r#"
date() { echo 1798739914.767979119; }
sysctl() { cat <<'END'
kern.boottime: { sec = 1798739884, usec = 158662 } Thu Dec 31 17:58:04 2026
hw.ncpu: 4
vm.loadavg: { 0.23 0.06 0.02 }
kern.cp_time: 100 10 20 5 1000
hw.physmem: 8589934592
vm.stats.vm.v_page_size: 4096
vm.stats.vm.v_free_count: 100
vm.stats.vm.v_inactive_count: 300
END
}
swapinfo() { echo '/dev/ada0p2 2048 1024 1024 50%
/dev/ada1p2 1024 0 1024 0%
Total 3072 1024 2048 33%'; }
df() { echo 'zroot/ROOT/default 4096 2048 2048 50% /'; }
netstat() { echo 'Name Mtu Network Address Ipkts Ierrs Idrop Ibytes Opkts Oerrs Obytes Coll
lo0 16384 <Link#1> lo0 1 0 0 1000 2 0 1000 0
em0 1500 <Link#2> 00:01:02:03:04:05 1 0 0 400 2 0 600 0
em0 - 192.0.2.0/24 192.0.2.1 1 - - 400 2 - 600 -
tun0 1500 <Link#3> 1 0 0 20 2 0 10 0'; }
iostat() { echo 'device r/i w/i kr/i kw/i qlen tsvc_t/i sb/i
ada0 10.0 2.0 40.0 8.0 0 1.1 1.0
ada1 2.0 1.0 8.0 4.0 0 1.1 1.0'; }
"#;
        let Some(raw) = probe(&format!("{fixture}{FREEBSD_METRICS}")) else {
            return;
        };
        let s = parse_metrics(&raw).unwrap();
        assert_eq!((s.uptime, s.cores, s.load), (30.61, 4, [0.23, 0.06, 0.02]));
        assert_eq!((s.cpu_busy, s.cpu_total), (135, 1135));
        assert_eq!((s.mem_total, s.mem_available), (1 << 33, 400 * 4096));
        assert_eq!((s.swap_total, s.swap_free), (3072 * 1024, 2048 * 1024));
        assert_eq!((s.disk_total, s.disk_used), (4096 * 1024, 2048 * 1024));
        assert_eq!((s.rx, s.tx), (420, 610));
        assert_eq!((s.read, s.written), (48 * 1024, 12 * 1024));

        let limited = "iostat() { return 1; }; netstat() { return 1; }";
        let raw = probe(&format!("{fixture}{limited}\n{FREEBSD_METRICS}")).unwrap();
        let s = parse_metrics(&raw).unwrap();
        assert_eq!([s.rx, s.tx, s.read, s.written], [UNAVAILABLE; 4]);
    }

    #[test]
    fn freebsd_ps_preserves_names_and_deduplicates_both_rankings() {
        let fixture = r#"
ps() {
    [ "$3" = pid,ppid,state,pcpu,rss,pmem,user,comm ] || return 1
    echo ' PID PPID STAT  %CPU  RSS %MEM USER COMMAND
   0    0 DLs    0.0  512 0.1 root kernel
  11    0 RNL  197.3   32 0.0 root idle
  12    1 Ss+    1.0  555 0.7 www idle worker
  13    1 R+   120.5   22 0.3 root active'
}
"#;
        let Some(raw) = probe(&format!("{fixture}\n{FREEBSD_PROCESSES}")) else {
            return;
        };
        let rows = parse_processes(&raw).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!((rows[0].pid, rows[0].cpu), (13, 120.5));
        assert_eq!((rows[1].state, rows[1].rss), ('S', 555 * 1024));
        assert_eq!(rows[1].name, "idle worker");
        assert_eq!(rows[1].owner, "www");
        assert_eq!(rows[1].pmem, Some(0.7));
    }

    #[test]
    fn freebsd_ports_only_return_listening_port_counts() {
        let fixture = r#"netstat() { echo 'tcp4 0 0 *.22 *.* LISTEN
tcp6 0 0 *.22 *.* LISTEN
tcp4 0 0 192.0.2.1.22 192.0.2.2.4022 ESTABLISHED
tcp4 0 0 192.0.2.1.22 192.0.2.2.4023 ESTABLISHED
tcp6 0 0 ::1.22 2001:db8::1.4023 ESTABLISHED
tcp4 0 0 192.0.2.1.4000 192.0.2.2.443 ESTABLISHED
tcp6 0 0 *.443 *.* LISTEN'; }
"#;
        let Some(raw) = probe(&format!("{fixture}{}", include_str!("freebsd_ports.sh"))) else {
            return;
        };
        assert_eq!(
            super::super::inventory::ports(&raw).unwrap(),
            vec![(22, 3, 2), (443, 0, 0)]
        );
    }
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
        for script in [METRICS, PROCESSES, FREEBSD_METRICS, FREEBSD_PROCESSES] {
            assert!(!script.contains('\r'));
        }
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
