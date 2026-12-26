use crate::{
    desk::{
        journal::{self, Signal},
        overview::archive::{Archive, Bucket, STEP_MS},
    },
    profiles::Profile,
    workspace::Workspace,
};
use std::{collections::HashMap, fmt::Write, path::PathBuf};
use veyra_i18n::tr;
use veyra_ssh::monitor::collector::Policy;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Status {
    Attention,
    Recovered,
    Healthy,
    Stale,
    Unknown,
}
pub(super) struct Row {
    pub id: usize,
    pub status: Status,
    pub detail: String,
    pub evidence: String,
    pub(super) facts: Facts,
}

const FRESH: u64 = 3 * STEP_MS;
const MINUTE: u64 = 60_000;
const KEYS: [&str; 3] = ["cpu", "ram", "root"];
static NAMES: veyra_i18n::Pair<[&str; 3]> = veyra_i18n::pair!(["CPU", "ОЗУ", "Диск"]);

#[derive(Clone, Copy)]
struct Notice {
    age: u64,
    down: bool,
}
#[derive(Default, Clone, Copy)]
struct Apps {
    http: Option<Notice>,
    port: u16,
    job: Option<Notice>,
}

#[derive(Default)]
pub(super) struct Events {
    at: u64,
    apps: HashMap<usize, Apps>,
}

pub(super) fn period(hours: u32) -> u64 {
    u64::from(hours.clamp(1, 168)) * 60 * MINUTE
}

pub(super) fn snapshot(app: &Workspace, entries: &[(usize, Profile)], hours: u32) -> Events {
    let at = journal::now();
    let mut apps = HashMap::<usize, Apps>::new();
    for (profile, ms, signal) in app.alerts.fleet_events() {
        let Some(age) = at.checked_sub(ms) else {
            continue;
        };
        if age > period(hours) || matches!(signal, Signal::Host(_)) {
            continue;
        }
        for (id, p) in entries {
            if !crate::access::matches_account(profile, p) {
                continue;
            }
            let events = apps.entry(*id).or_default();
            match signal {
                Signal::Http { port, down } if events.http.is_none_or(|old| age < old.age) => {
                    events.http = Some(Notice { age, down });
                    events.port = port;
                }
                Signal::Job { stalled } if events.job.is_none_or(|old| age < old.age) => {
                    events.job = Some(Notice { age, down: stalled });
                }
                _ => {}
            }
        }
    }
    Events { at, apps }
}

fn unavailable(id: usize, error: bool) -> Row {
    let (detail, code) = if error {
        (
            tr!("Не удалось прочитать историю или настройки"),
            "READ_ERROR",
        )
    } else {
        (tr!("Нет замеров за период"), "NO_DATA")
    };
    Row {
        id,
        status: Status::Unknown,
        detail: detail.into(),
        evidence: code.into(),
        facts: Facts {
            read_failed: error,
            ..Default::default()
        },
    }
}

pub(super) fn collect(
    entries: Vec<(usize, Profile)>,
    hours: u32,
    events: Events,
    updates: super::refresh::ResultMap,
    at: u64,
) -> Vec<Row> {
    let dir = std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("Veyra/history"));
    let span = period(hours);
    entries
        .into_iter()
        .map(|(id, p)| {
            let Some(root) = &dir else {
                return unavailable(id, true);
            };
            let archive = Archive::new(root, &p.user, &p.host, p.port);
            let mut apps = events.apps.get(&id).copied().unwrap_or_default();
            for notice in [&mut apps.http, &mut apps.job] {
                *notice = notice.and_then(|mut e| {
                    e.age = e.age.saturating_add(at.saturating_sub(events.at));
                    (e.age <= span).then_some(e)
                });
            }
            let roles = crate::roles::load(&p.user, &p.host, p.port);
            let bad_roles = roles.is_err();
            let roles = roles.unwrap_or_default();
            if apps.port != roles.checks.port {
                apps.http = None;
            }
            if !roles.checks.job {
                apps.job = None;
            }
            let render = journal::effective(&roles, &archive) == Policy::Render;
            let result = archive.read(at, span);
            let read_failed = result.is_err() || bad_roles;
            let mut rows = result.unwrap_or_default();
            let update = updates.get(&id).copied();
            let live = update
                .and_then(Result::ok)
                .filter(|m| m.ms <= at && at / STEP_MS < m.ms / STEP_MS + span / STEP_MS);
            if let Some(value) = live {
                include_live(&mut rows, value);
            }
            let mut row =
                if read_failed && rows.is_empty() && apps.http.is_none() && apps.job.is_none() {
                    unavailable(id, true)
                } else {
                    summarize(id, &rows, at, span, render, apps)
                };
            row.facts.read_failed = read_failed;
            match update {
                Some(Ok(m)) if live.is_some() && at.saturating_sub(m.ms) <= FRESH => {
                    row.facts.live = Some(true);
                    row.facts.note = m.note;
                    // Keep the five-minute means for trends but show the actual sample.
                    if rows
                        .last()
                        .is_some_and(|b| b.last_ms / STEP_MS == m.ms / STEP_MS)
                    {
                        for (stat, value) in row.facts.stats.iter_mut().zip(m.values) {
                            stat.last = value.map(|v| v.round() as u8);
                        }
                        row.evidence = row.facts.evidence();
                    }
                    if row.status == Status::Unknown {
                        row.detail = tr!("SSH · мало истории").into();
                    }
                }
                Some(Err(reason)) => {
                    row.facts.live = Some(false);
                    row.facts.note = reason;
                    row.status = Status::Attention;
                    row.detail = reason.into();
                }
                _ => {}
            }
            row
        })
        .collect()
}

fn include_live(rows: &mut Vec<Bucket>, value: super::refresh::Measurement) {
    let ms = value.ms / STEP_MS * STEP_MS;
    let bucket = match rows.binary_search_by_key(&ms, |b| b.ms) {
        Ok(i) if value.saved && rows[i].last_ms >= value.ms => return,
        Ok(i) => &mut rows[i],
        Err(i) => {
            rows.insert(
                i,
                Bucket {
                    ms,
                    first_ms: value.ms,
                    last_ms: value.ms,
                    ..Default::default()
                },
            );
            &mut rows[i]
        }
    };
    bucket.include(value.ms, value.values);
}

fn minutes(ms: u64) -> u64 {
    if ms < MINUTE { 0 } else { ms.div_ceil(MINUTE) }
}

fn elapsed(ms: u64) -> String {
    let n = minutes(ms);
    match n {
        0 => tr!("<1 мин").into(),
        1..60 => tr!(format!("{n} мин")),
        60..1440 => tr!(format!("{} ч {} мин", n / 60, n % 60)),
        _ => tr!(format!("{} д {} ч {} мин", n / 1440, n / 60 % 24, n % 60)),
    }
}

#[derive(Clone, Copy)]
struct Incident {
    start_age: u64,
    recovery_age: Option<u64>,
}

#[derive(Default)]
struct Resource {
    n: usize,
    sum: f64,
    peak: f32,
    last: Option<f32>,
    rise: usize,
    rise_age: u64,
    fall: usize,
    incident: Option<Incident>,
}

impl Resource {
    fn gap(&mut self) {
        self.rise = 0;
        self.fall = 0;
        self.incident = None;
        self.last = None;
    }

    fn observe(&mut self, v: f32, age: u64) {
        self.n += 1;
        self.sum += f64::from(v);
        self.peak = self.peak.max(v);
        self.last = Some(v);
        self.rise = if v >= 90. { self.rise + 1 } else { 0 };
        self.fall = if v < 85. { self.fall + 1 } else { 0 };
        if self.rise == 1 {
            self.rise_age = age;
        } else if self.rise == 3 && self.incident.is_none_or(|e| e.recovery_age.is_some()) {
            self.incident = Some(Incident {
                start_age: self.rise_age,
                recovery_age: None,
            });
        } else if self.fall == 2
            && let Some(e) = &mut self.incident
        {
            e.recovery_age.get_or_insert(age);
        }
    }

    fn reading(self) -> Reading {
        Reading {
            last: self.last.map(|v| v.round() as u8),
            values: (self.n > 0).then(|| {
                (
                    (self.sum / self.n as f64).round() as u8,
                    self.peak.round() as u8,
                )
            }),
            incident: self.incident,
        }
    }
}

#[derive(Default)]
struct Reading {
    last: Option<u8>,
    values: Option<(u8, u8)>,
    incident: Option<Incident>,
}

impl Reading {
    fn code(&self) -> String {
        let Some((mean, peak)) = self.values else {
            return "-".into();
        };
        let last = self.last.map_or_else(|| "-".into(), |v| v.to_string());
        format!("{last}/{mean}/{peak}")
    }
}

fn notice_code(event: Option<Notice>) -> String {
    event.map_or_else(
        || "-".into(),
        |e| format!("{}@{}", if e.down { "down" } else { "ok" }, minutes(e.age)),
    )
}

#[derive(Default)]
pub(super) struct Facts {
    stats: [Reading; 3],
    slots: usize,
    total: u64,
    age: Option<u64>,
    render: bool,
    apps: Apps,
    read_failed: bool,
    pub(super) live: Option<bool>,
    note: &'static str,
}

impl Facts {
    fn incidents(&self) -> impl Iterator<Item = (usize, Incident)> {
        self.stats
            .iter()
            .enumerate()
            .skip(usize::from(self.render))
            .filter_map(|(i, stat)| Some((i, stat.incident?)))
    }

    fn events(&self) -> impl Iterator<Item = (&'static str, &'static str, Notice)> {
        [
            ("HTTP", tr!("восстановление"), self.apps.http),
            (tr!("Задача"), tr!("сигнал зависания снят"), self.apps.job),
        ]
        .into_iter()
        .filter_map(|(name, ok, notice)| Some((name, ok, notice?)))
    }

    fn evidence(&self) -> String {
        let mut high = String::new();
        let mut recovered = String::new();
        for (i, incident) in self.incidents() {
            let code = if incident.recovery_age.is_some() {
                &mut recovered
            } else {
                &mut high
            };
            if !code.is_empty() {
                code.push(',');
            }
            write!(code, "{}@{}", KEYS[i], minutes(incident.start_age)).unwrap();
            if let Some(age) = incident.recovery_age {
                write!(code, "/{}", minutes(age)).unwrap();
            }
        }
        let age_min = self
            .age
            .map_or_else(|| "-".into(), |x| minutes(x).to_string());
        format!(
            "age_min={age_min} slots={}/{} cpu={} ram={} root={} high={} recovered={} render={} http={} job={}",
            self.slots,
            self.total,
            self.stats[0].code(),
            self.stats[1].code(),
            self.stats[2].code(),
            if high.is_empty() { "-" } else { &high },
            if recovered.is_empty() {
                "-"
            } else {
                &recovered
            },
            u8::from(self.render),
            notice_code(self.apps.http),
            notice_code(self.apps.job)
        )
    }

    fn assessment(&self, continuous: usize) -> (Status, String) {
        let fresh = self.age.is_some_and(|ms| ms <= FRESH);
        let event = |down: bool, fresh: bool| {
            self.events()
                .find(|(_, _, e)| e.down == down && (e.age <= FRESH) == fresh)
        };
        if let Some((name, _, e)) = event(true, true) {
            (
                Status::Attention,
                tr!(format!(
                    "{name} · сбой {} назад, нет подтверждения восстановления",
                    elapsed(e.age)
                )),
            )
        } else if fresh
            && let Some((i, e)) = self.incidents().find(|(_, e)| e.recovery_age.is_none())
        {
            (
                Status::Attention,
                tr!(format!(
                    "{} · перегрузка началась {} назад",
                    NAMES[i],
                    elapsed(e.start_age)
                )),
            )
        } else if let Some((name, _, e)) = event(true, false) {
            (
                Status::Stale,
                tr!(format!(
                    "{name} · сбой {} назад, статус неизвестен",
                    elapsed(e.age)
                )),
            )
        } else if let Some((name, ok, e)) = event(false, true) {
            (
                Status::Recovered,
                tr!(format!("{name} · {ok} {} назад", elapsed(e.age))),
            )
        } else if let Some(ms) = self.age
            && ms > FRESH
        {
            (
                Status::Stale,
                tr!(format!("Последний замер {} назад", elapsed(ms))),
            )
        } else if !fresh || continuous < 3 {
            (
                Status::Unknown,
                tr!("Недостаточно последовательных замеров").into(),
            )
        } else if let Some((i, start, end)) = self
            .incidents()
            .filter_map(|(i, e)| Some((i, e.start_age, e.recovery_age?)))
            .min_by_key(|(_, _, ms)| *ms)
        {
            (
                Status::Recovered,
                tr!(format!(
                    "{} · начало {} назад, спад {} назад",
                    NAMES[i],
                    elapsed(start),
                    elapsed(end)
                )),
            )
        } else {
            (
                Status::Healthy,
                tr!(format!(
                    "Без устойчивых перегрузок · {} назад",
                    elapsed(self.age.unwrap_or_default())
                )),
            )
        }
    }
}

impl Row {
    pub(super) fn measured(&self) -> bool {
        self.facts.live == Some(true)
            || (self.status != Status::Unknown && self.facts.live != Some(false))
    }
    pub(super) fn ssh(&self) -> Option<bool> {
        self.facts.live
    }

    pub(super) fn latest(&self) -> [Option<u8>; 3] {
        self.facts.stats.each_ref().map(|stat| stat.last)
    }

    pub(super) fn last_sample(&self) -> String {
        let Some(age) = self.facts.age else {
            return tr!("Нет замеров").into();
        };
        let mut line = tr!(format!("Замер {} назад", elapsed(age)));
        for (resource, value) in NAMES.iter().zip(self.latest()) {
            if let Some(percent) = value {
                write!(line, "   ·   {resource} {percent}%").unwrap();
            }
        }
        line
    }

    pub(super) fn explanation(&self) -> String {
        let f = &self.facts;
        let mut out = String::new();
        match f.live {
            Some(true) => out.push_str(tr!("Замер получен по SSH.\n")),
            Some(false) => out.push_str(tr!(
                "Свежий замер не получен. Показаны только данные из архива.\n"
            )),
            None => (),
        }
        if !f.note.is_empty() {
            writeln!(out, "{}", f.note).unwrap();
        }
        if f.read_failed {
            out.push_str(tr!(
                "Не удалось прочитать локальный архив или настройки. Повторите сбор сводки.\n"
            ));
        }
        if f.slots == 0 {
            out.push_str(tr!(
                "В локальном архиве нет замеров за этот период. Доступность сервера неизвестна.\n"
            ));
        } else {
            tr!(writeln!(
                out,
                "Пятиминутные интервалы с данными · {} из {}. Последний замер {} назад.",
                f.slots,
                f.total,
                elapsed(f.age.unwrap_or_default())
            ))
            .unwrap();
            for (name, stat) in NAMES.iter().zip(&f.stats) {
                if let Some((mean, peak)) = stat.values {
                    let last = stat
                        .last
                        .map_or_else(|| tr!("нет данных").to_string(), |v| format!("{v}%"));
                    tr!(writeln!(
                        out,
                        "{name} · последнее значение {last}, среднее {mean}%, пик {peak}%"
                    ))
                    .unwrap();
                } else {
                    tr!(writeln!(out, "{name} · нет данных")).unwrap();
                }
            }
            if f.render {
                out.push_str(tr!("Для рендера высокая нагрузка CPU ожидаема.\n"));
            }
            if f.incidents().next().is_some() {
                out.push_str(tr!("\nПерегрузка — три интервала подряд от 90%. Восстановление — два подряд ниже 85%.\n"));
                for (i, e) in f.incidents() {
                    tr!(write!(
                        out,
                        "{} · начало {} назад",
                        NAMES[i],
                        elapsed(e.start_age)
                    ))
                    .unwrap();
                    if let Some(ms) = e.recovery_age {
                        tr!(writeln!(out, ", восстановление {} назад", elapsed(ms))).unwrap();
                    } else {
                        out.push_str(tr!(", восстановление не зафиксировано\n"));
                    }
                }
            }
        }
        if f.events().next().is_some() {
            out.push_str(tr!("\nСобытия за текущий запуск VeyShell\n"));
            for (name, ok, e) in f.events() {
                let state = if e.down { tr!("сбой") } else { ok };
                tr!(writeln!(out, "{name} · {state} {} назад", elapsed(e.age))).unwrap();
            }
        }
        out.pop();
        out
    }
}

fn summarize(id: usize, rows: &[Bucket], at: u64, span: u64, render: bool, apps: Apps) -> Row {
    if rows.is_empty() && apps.http.is_none() && apps.job.is_none() {
        return unavailable(id, false);
    }
    let mut stats: [Resource; 3] = Default::default();
    let mut continuous = 0;
    let mut previous = None;
    for row in rows {
        if previous.is_some_and(|ms| row.ms != ms + STEP_MS) {
            for stat in &mut stats {
                stat.gap();
            }
            continuous = 0;
        }
        let mut complete = true;
        for (i, stat) in stats.iter_mut().enumerate() {
            let metric = row.metrics[i];
            if metric.count == 0 {
                stat.gap();
                if i != 0 || !render {
                    complete = false;
                }
            } else {
                stat.observe(metric.mean, at.saturating_sub(row.last_ms));
            }
        }
        previous = Some(row.ms);
        continuous = if complete { continuous + 1 } else { 0 };
    }

    let facts = Facts {
        stats: stats.map(Resource::reading),
        slots: rows.len(),
        total: span / STEP_MS,
        age: rows.last().map(|r| at.saturating_sub(r.last_ms)),
        render,
        apps,
        read_failed: false,
        live: None,
        note: "",
    };
    let (status, detail) = facts.assessment(continuous);
    Row {
        id,
        status,
        detail,
        evidence: facts.evidence(),
        facts,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desk::overview::archive::Metric;

    fn sample(slot: u64, cpu: f32) -> Bucket {
        let mut b = Bucket {
            ms: slot * STEP_MS,
            last_ms: slot * STEP_MS,
            first_ms: slot * STEP_MS,
            ..Default::default()
        };
        for (i, v) in [cpu, 40., 50.].into_iter().enumerate() {
            b.metrics[i] = Metric {
                count: 1,
                min: v,
                mean: v,
                max: v,
            };
        }
        b
    }

    fn series(xs: &[f32]) -> Vec<Bucket> {
        xs.iter()
            .enumerate()
            .map(|(i, &v)| sample(i as u64, v))
            .collect()
    }

    fn report(rows: &[Bucket], age: u64, render: bool, apps: Apps) -> Row {
        summarize(
            7,
            rows,
            rows.last().map_or(0, |r| r.last_ms) + age,
            period(1),
            render,
            apps,
        )
    }

    #[test]
    fn dashboard_uses_last_slot_and_never_fills_gaps_with_zero_or_previous_values() {
        let mut rows = series(&[90., 95., 98., 0.]);
        rows[3].metrics[1] = Metric::default();
        let row = report(&rows, 17 * MINUTE, false, Apps::default());
        assert_eq!(row.latest(), [Some(0), None, Some(50)]);
        let sample = row.last_sample();
        assert!(sample.contains("17 мин назад") && sample.contains("CPU 0%"));
        assert!(!sample.contains("ОЗУ"));
        assert!(row.status == Status::Stale);
        let empty = unavailable(1, false);
        assert_eq!(empty.latest(), [None; 3]);
        assert_eq!(empty.last_sample(), "Нет замеров");
    }

    #[test]
    fn live_point_combines_with_history_once_and_preserves_gaps() {
        use super::super::refresh::Measurement;
        let mut rows = Vec::new();
        let mut point = Measurement {
            ms: STEP_MS + 1,
            values: [Some(20.); 7],
            saved: true,
            note: "",
        };
        include_live(&mut rows, point);
        include_live(&mut rows, point);
        assert_eq!(rows[0].metrics[0].count, 1);
        point.ms += 1;
        point.saved = false;
        point.values[0] = Some(80.);
        include_live(&mut rows, point);
        assert_eq!(rows[0].metrics[0].mean, 50.);
        point.ms += STEP_MS * 2;
        include_live(&mut rows, point);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1].metrics[0].mean, 80.);
    }

    #[test]
    fn actual_archive_windows_use_only_their_own_slots() -> std::io::Result<()> {
        let dir = tempfile::tempdir()?;
        let file = Archive::new(dir.path(), "private-user", "secret.invalid", 32221);
        let now = 1_800_000_000_000;
        let empty = file.read(now, period(24))?;
        let first = summarize(300, &empty, now, period(24), false, Apps::default());
        assert_eq!(first.evidence, "NO_DATA");
        assert!(first.explanation().contains("нет замеров"));
        for (age, cpu) in [(48, 96.), (2, 60.), (0, 20.)] {
            file.record(now - period(1) * age, [Some(cpu); 7])?;
        }
        for (hours, slots, expected) in [
            (1, 1, "20/20/20"),
            (24, 2, "20/40/60"),
            (168, 3, "20/59/96"),
        ] {
            let span = period(hours);
            let rows = file.read(now, span)?;
            let report = summarize(300, &rows, now, span, false, Apps::default());
            assert_eq!(report.id, 300);
            assert!(
                report
                    .evidence
                    .contains(&format!(" slots={slots}/{} cpu={expected} ", 12 * hours))
            );
            assert!(
                !report.evidence.contains("secret")
                    && !report.evidence.contains("private")
                    && !report.evidence.contains("32221")
            );
            assert!(report.status == Status::Unknown);
        }
        Ok(())
    }

    #[test]
    fn short_spikes_and_render_load_do_not_page() {
        let spike = series(&[20., 99., 40.]);
        let result = report(&spike, MINUTE, false, Apps::default());
        assert!(result.status == Status::Healthy);
        assert_eq!(
            result.evidence,
            "age_min=1 slots=3/12 cpu=40/53/99 ram=40/40/40 root=50/50/50 high=- recovered=- render=0 http=- job=-"
        );
        let sustained = series(&[98., 99., 99.]);
        let alert = report(&sustained, 0, false, Apps::default());
        assert!(alert.status == Status::Attention && alert.evidence.contains(" high=cpu@10 "));
        assert!(report(&sustained, 0, true, Apps::default()).status == Status::Healthy);
        let once = series(&[98., 99., 99., 40.]);
        assert!(report(&once, 0, false, Apps::default()).status == Status::Attention);
        let twice = series(&[98., 99., 99., 40., 35.]);
        assert!(report(&twice, 0, false, Apps::default()).status == Status::Recovered);
    }

    #[test]
    fn recovery_ages_are_independent_of_latest_sample_and_reset_at_gaps() {
        let mut rows = series(&[99., 98., 91., 92., 35., 40., 51., 20., 80.]);
        rows[0].last_ms += MINUTE;
        rows[5].last_ms += 2 * MINUTE;
        let result = report(&rows, 0, false, Apps::default());
        assert!(result.status == Status::Recovered);
        assert!(result.evidence.contains(" recovered=cpu@39/13 "));
        assert!(result.detail.contains("39 мин") && result.detail.contains("13 мин"));
        let text = result.explanation();
        assert!(text.contains("восстановление 13 мин назад") && !text.contains("recovered="));
        rows.remove(5);
        assert!(report(&rows, 0, false, Apps::default()).status == Status::Healthy);
        rows.insert(5, sample(5, 40.));
        rows.extend([sample(10, 40.), sample(11, 40.), sample(12, 40.)]);
        let after = report(&rows, 0, false, Apps::default());
        assert!(after.status == Status::Healthy && after.evidence.contains(" recovered=- "));
    }

    #[test]
    fn a_weekly_report_dates_historical_incidents_even_with_new_readings() {
        let mut rows = series(&[99., 98., 91., 35., 40.]);
        rows.extend((5..=864).map(|i| sample(i, 50.)));
        let result = summarize(2, &rows, 864 * STEP_MS, period(168), false, Apps::default());
        assert!(result.evidence.contains(" recovered=cpu@4320/4300 "));
        assert!(result.detail.contains("3 д") && result.explanation().contains("2 д 23 ч 40 мин"));
        rows.extend((865..=868).map(|i| sample(i, 95.)));
        let alert = summarize(2, &rows, 868 * STEP_MS, period(168), false, Apps::default());
        assert!(alert.evidence.contains(" high=cpu@15 recovered=- "));
        assert!(alert.status == Status::Attention);
    }

    #[test]
    fn gaps_missing_metrics_and_stale_samples_never_imply_health() {
        let empty = report(&[], 0, false, Apps::default());
        assert!(empty.status == Status::Unknown && empty.evidence == "NO_DATA");
        let mut rows = vec![sample(0, 91.), sample(1, 98.), sample(3, 95.)];
        assert!(report(&rows, 0, false, Apps::default()).status == Status::Unknown);
        rows.push(sample(4, 91.));
        rows.push(sample(5, 99.));
        assert!(report(&rows, FRESH + 1, false, Apps::default()).status == Status::Stale);
        rows[4].metrics[0] = Metric::default();
        let partial = report(&rows, 0, false, Apps::default());
        assert!(partial.status == Status::Unknown && partial.evidence.contains(" cpu=-/"));
        rows[4].metrics[1] = Metric::default();
        assert!(report(&rows, 0, true, Apps::default()).status == Status::Unknown);
    }

    #[test]
    fn application_signals_are_time_limited_and_omit_the_port() {
        let rows = series(&[21., 31., 24.]);
        let mut apps = Apps {
            http: Some(Notice {
                age: 2 * MINUTE,
                down: true,
            }),
            port: 49123,
            job: None,
        };
        let alert = report(&rows, 0, false, apps);
        assert!(alert.status == Status::Attention);
        assert!(alert.evidence.contains("http=down@2") && !alert.evidence.contains("49123"));
        apps.http = Some(Notice {
            age: FRESH + 1,
            down: true,
        });
        let stale = report(&rows, 0, false, apps);
        assert!(stale.status == Status::Stale && stale.evidence.contains("http=down@16"));
        apps.http = Some(Notice {
            age: MINUTE,
            down: false,
        });
        assert!(report(&rows, 0, false, apps).status == Status::Recovered);
        apps.job = Some(Notice {
            age: MINUTE,
            down: true,
        });
        assert!(report(&[], 0, false, apps).status == Status::Attention);
    }
}
