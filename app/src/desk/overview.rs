use veyra_i18n::tr;
mod analytics;
mod analytics_view;
pub(super) mod archive;
pub(super) use analytics_view::NAMES;
mod history;
pub(super) mod kernel;
mod plot;
mod processes;
pub(super) mod servers;

use super::*;
use std::collections::VecDeque;
use std::time::{SystemTime, UNIX_EPOCH};
use veyra_ssh::monitor::metrics::{Process, Sample};

pub(super) const ANOMALY_FLOOR: [f64; 7] = [8., 2., 0.5, 65536., 65536., 65536., 65536.];
const CAP: usize = 1024;
const CPU: usize = 0;
const RAM: usize = 1;
const ROOT: usize = 2;
const RX: usize = 3;
const TX: usize = 4;
const READ: usize = 5;
const WRITE: usize = 6;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ChartAction {
    Analytics,
    Servers(bool),
    Select(usize),
    Span(usize),
    Pick(u64),
    Move(usize, isize),
    Cursor(usize),
    Follow,
    Filter,
    Apply,
    Clear,
    Order(usize),
    Scroll(isize),
}
use ChartAction as A;

#[derive(Clone, Copy, Debug, Default)]
struct Point {
    ms: u64,
    gap: bool,
    valid: u8,
    values: [f32; 7],
}

impl Point {
    fn new(ms: u64, gap: bool, readings: [Option<f32>; 7]) -> Self {
        let mut point = Self {
            ms,
            gap,
            ..Self::default()
        };
        for (i, reading) in readings.into_iter().enumerate() {
            if let Some(v) = reading {
                point.valid |= 1 << i;
                point.values[i] = v;
            }
        }
        point
    }

    fn get(&self, i: usize) -> Option<f32> {
        (self.valid & (1 << i) != 0).then_some(self.values[i])
    }
}
#[derive(Default)]
pub struct Trends {
    last: Option<Sample>,
    points: VecDeque<Point>,
    interval: u64,
    interrupted: bool,
    focus: usize,
    span: usize,
    show_analytics: bool,
    compare_servers: bool,
    analytics: analytics::Analysis,
    cursor: usize,
    pinned: [Option<u64>; 2],
    table: processes::Table,
}

fn percent(part: u64, total: u64) -> Option<f32> {
    (total != 0).then(|| 100. * part.min(total) as f32 / total as f32)
}
pub(super) fn sample_values(s: Sample, previous: Option<Sample>) -> [Option<f32>; 7] {
    let rates = previous.map(|p| s.rates(&p)).unwrap_or_default();
    [
        rates.cpu,
        percent(s.mem_total.saturating_sub(s.mem_available), s.mem_total),
        percent(s.disk_used, s.disk_total),
        rates.rx.map(|v| v as f32),
        rates.tx.map(|v| v as f32),
        rates.read.map(|v| v as f32),
        rates.written.map(|v| v as f32),
    ]
}
fn amount(v: f32) -> String {
    let mut n = v.abs();
    let mut unit = tr!("Б");
    for next in [tr!("КиБ"), tr!("МиБ"), tr!("ГиБ"), tr!("ТиБ"), tr!("ПиБ")] {
        if n < 1024. {
            break;
        }
        n /= 1024.;
        unit = next;
    }
    if n >= 100. || unit == tr!("Б") {
        format!("{n:.0} {unit}")
    } else {
        format!("{n:.1} {unit}")
    }
}
pub(super) fn value(index: usize, v: Option<f32>) -> String {
    match v {
        None => "—".into(),
        Some(n) if index <= ROOT => format!("{n:.1}%"),
        Some(n) => tr!(format!("{}/с", amount(n))),
    }
}
fn clock(ms: u64) -> String {
    let s = ms / 1000;
    format!("{:02}:{:02}:{:02}", (s / 3600) % 24, (s / 60) % 60, s % 60)
}

impl Trends {
    pub(super) fn warnings(&self) -> Vec<String> {
        let Some(p) = self.points.back() else {
            return vec![];
        };
        let mut notes = Vec::new();
        for (index, label, check) in [
            (CPU, "CPU", tr!("проверьте процессы")),
            (RAM, "RAM", tr!("проверьте RSS и swap")),
            (
                ROOT,
                tr!("Занято на /"),
                tr!("проверьте свободное место и журналы"),
            ),
        ] {
            if let Some(v) = p.get(index)
                && v >= 90.
            {
                notes.push(format!("{label} {v:.1}% · {check}"));
            }
        }
        notes
    }
    pub(super) fn summary(&self) -> Option<context::Summary> {
        let point = self.points.back()?;
        let s = self.last?;
        let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
        let age = now.saturating_sub(point.ms / 1000);
        let at = |i| value(i, point.get(i));
        let recent = self
            .points
            .iter()
            .rev()
            .take(12)
            .take_while(|p| !p.gap)
            .filter_map(|p| p.get(CPU))
            .reduce(f32::max);
        Some(context::Summary {
            brief: format!("CPU {}   ·   RAM {}", at(CPU), at(RAM)),
            message: tr!(format!(
                "Метрики · {age} с назад · CPU сейчас {}, недавний пик CPU {}, ядер {}, load average за 1 мин {:.2}, RAM занято {} из {}, место на / занято {}, сеть приём {} отдача {}, дисковый ввод-вывод · чтение {} запись {}",
                at(CPU),
                value(CPU, recent),
                s.cores,
                s.load[0],
                at(RAM),
                amount(s.mem_total as f32),
                at(ROOT),
                at(RX),
                at(TX),
                at(READ),
                at(WRITE)
            )),
        })
    }
    pub(super) fn reading(&self) -> Option<(u64, bool, [Option<f32>; 7])> {
        let p = self.points.back()?;
        Some((p.ms, p.gap, std::array::from_fn(|i| p.get(i))))
    }
    pub(super) fn selected_metric(&self) -> usize {
        self.focus
    }
    pub fn gap(&mut self) {
        self.interrupted = true;
    }
    pub fn set_interval(&mut self, secs: u64) {
        self.interval = secs;
    }
    pub fn push(&mut self, sample: Sample) {
        let ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        self.record(ms, sample);
    }
    fn record(&mut self, ms: u64, s: Sample) {
        if self.points.back().is_some_and(|p| p.ms > ms) {
            self.points.clear();
            self.pinned = [None, None];
            self.last = None;
        }
        let gap = self.last.is_some_and(|prev| {
            self.interrupted
                || s.uptime <= prev.uptime
                || s.uptime - prev.uptime > self.interval.max(1) as f64 * 2. + 2.
        });
        let point = Point::new(ms, gap, sample_values(s, self.last.filter(|_| !gap)));
        if self.points.len() == CAP {
            self.points.pop_front();
        }
        self.points.push_back(point);
        self.last = Some(s);
        self.interrupted = false;
        self.recalculate();
    }
    fn window_start(&self) -> usize {
        let Some(latest) = self.points.back() else {
            return 0;
        };
        let span = match self.span {
            0 => 60_000,
            1 => 300_000,
            _ => return 0,
        };
        let since = latest.ms.saturating_sub(span);
        self.points.partition_point(|p| p.ms < since)
    }
    pub(super) fn close_analytics(&mut self) {
        self.show_analytics = false;
        self.compare_servers = false;
    }
    pub(super) fn overview_key(
        &self,
        key: windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY,
    ) -> Option<ChartAction> {
        use windows::Win32::UI::Input::KeyboardAndMouse::*;
        Some(match key {
            VK_F8 => A::Analytics,
            _ if !self.show_analytics => return None,
            VK_ESCAPE => A::Analytics,
            VK_TAB => A::Servers(!self.compare_servers),
            VK_LEFT => A::Span((self.span + 2) % 3),
            VK_RIGHT => A::Span((self.span + 1) % 3),
            _ if (VK_1.0..=VK_7.0).contains(&key.0) => A::Select((key.0 - VK_1.0) as usize),
            _ => return None,
        })
    }
    pub fn processes(&mut self, rows: Vec<Process>) {
        self.table.update(rows)
    }
    fn indices(&self) -> [usize; 2] {
        let last = self.points.len().saturating_sub(1);
        let locate = |ms| self.points.partition_point(|p| p.ms < ms).min(last);
        let b = self.pinned[1].map_or(last, locate);
        let a = self.pinned[0].map_or_else(
            || {
                self.points
                    .iter()
                    .take(b)
                    .position(|p| p.get(CPU).is_some())
                    .unwrap_or(0)
            },
            locate,
        );
        [a.min(b), b]
    }
    fn place(&mut self, which: usize, index: usize) {
        let Some(p) = self.points.get(index) else {
            return;
        };
        let other = 1 - which;
        let old = self.indices()[other];
        if (which == 0 && index > old) || (which == 1 && index < old) {
            self.pinned[other] = Some(p.ms);
        }
        self.pinned[which] = Some(p.ms);
    }
}

impl Workspace {
    pub(super) fn chart_action(&mut self, a: ChartAction) {
        let trends = &mut self.tabs[self.current].monitor.trends;
        match a {
            A::Analytics if trends.show_analytics => trends.close_analytics(),
            A::Analytics => trends.show_analytics = true,
            A::Servers(show) => trends.compare_servers = show,
            A::Select(i) => trends.focus = i,
            A::Span(i) => {
                trends.span = i;
                trends.recalculate();
            }
            A::Filter => self
                .desk
                .edit(Chart(A::Filter), vec![trends.table.query.clone()]),
            A::Apply => trends.table.filter(&self.desk.edit[0]),
            A::Clear => trends.table.filter(""),
            A::Order(i) => trends.table.order(i),
            A::Scroll(step) => trends.table.scroll(step),
            A::Cursor(i) => trends.cursor = i,
            A::Move(i, step) => {
                trends.cursor = i;
                trends.place(i, trends.indices()[i].saturating_add_signed(step));
            }
            A::Pick(ms) => {
                if self.desk.page == Overview {
                    self.desk.go(History);
                    trends.cursor = 0;
                }
                let idx = trends.points.partition_point(|p| p.ms < ms);
                trends.place(trends.cursor, idx);
                trends.cursor = 1 - trends.cursor;
            }
            A::Follow => {
                trends.pinned = [None, None];
                trends.cursor = 0;
            }
        }
    }
}

impl Frame<'_> {
    pub fn overview(&self, b: Rect) {
        let trends = &self.app.tabs[self.app.current].monitor.trends;
        if self.d.page == Processes {
            self.processes_table(b, &trends.table);
            return;
        }
        if self.d.page == Overview && trends.show_analytics {
            self.analytics_view(b, trends);
            return;
        }
        let b = if self.d.page == Overview {
            self.app_strip(b)
        } else {
            b
        };
        let Some(point) = trends.points.back() else {
            self.c.fill(b, 26., self.p.card);
            let mid = b.y + b.h * 0.5;
            self.c.center(
                rect(b.x, mid - 42., b.w, 34.),
                tr!("Ожидание первого замера"),
                Font::Title,
                self.p.sub,
            );
            if self.d.page == Overview {
                self.analytics_button(rect(b.x + b.w * 0.5 - 86., mid + 12., 172., 41.));
            }
            return;
        };
        if self.d.page == History {
            self.compare(b, trends);
            return;
        }
        let s = trends.last.as_ref().unwrap();
        let h = (b.h * 0.24).clamp(87., 153.);
        let w = (b.w - 18.) / 4.;
        for (i, (name, icon, detail)) in [
            (
                tr!("Процессор"),
                "memory",
                tr!(format!("Ядер · {}", s.cores)),
            ),
            (
                tr!("Память"),
                "memory_alt",
                tr!(format!("Доступно {}", amount(s.mem_available as f32))),
            ),
            (
                tr!("Занято на /"),
                "hard_drive",
                if s.disk_total == 0 {
                    tr!("Нет данных").into()
                } else {
                    tr!(format!("Из {}", amount(s.disk_total as f32)))
                },
            ),
            (
                tr!("Сеть"),
                "lan",
                format!("↑ {}", value(TX, point.get(TX))),
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let r = rect(b.x + i as f32 * (w + 6.), b.y, w, h);
            let active = trends.focus == i
                || (i == ROOT && matches!(trends.focus, READ | WRITE))
                || (i == RX && trends.focus == TX);
            let act = Chart(A::Select(i));
            let ink = self.series_color(i);
            let floor = if active {
                0.19
            } else if self.d.hover == Some(act) {
                0.115
            } else {
                0.055
            };
            let bg = mix(self.p.card, ink, floor);
            let inset = if self.d.down == Some(act) { 2. } else { 0. };
            let radius = if active {
                14. + 12. * self.fade(act)
            } else {
                15.
            };
            self.c.fill(r.inset(inset), radius, bg);
            let x = r.x + 14.;
            let big = h >= 118.;
            self.c.symbol(icon, rect(x, r.y + 8., 21., 24.), 20., ink);
            self.c.label(
                rect(x + 28., r.y + 8., w - 47., 24.),
                name,
                Font::Heavy,
                self.p.ink,
            );
            let mut v = value(i, point.get(i));
            if i == RX {
                v.insert_str(0, "↓ ");
            }
            let font = if i == RX && w < 212. {
                Font::Title
            } else if big && i != RX {
                Font::Brand
            } else {
                Font::Heading
            };
            self.c.label(
                rect(x, r.y + 30., w - 18., if big { 40. } else { 29. }),
                &v,
                font,
                ink,
            );
            self.small(
                rect(x, r.y + if big { 70. } else { 59. }, w - 19., 21.),
                &detail,
            );
            if big {
                self.spark(rect(x, r.y + 97., w - 28., h - 107.), trends, i, ink);
            } else if active {
                self.c
                    .fill(rect(r.x + w * 0.35, r.y + h - 6., w * 0.3, 3.), 2., ink);
            }
            self.bind(r, act);
            if i == RX {
                let pending = self.app.tabs[self.app.current].monitor.ports_pending;
                let btn = rect(r.x + w - 67., r.y + 5., 59., 29.);
                self.c.fill(btn, 14., self.p.sel);
                self.c.center(
                    btn,
                    if pending { "…" } else { "TCP ›" },
                    Font::Heavy,
                    self.p.fg,
                );
                self.bind(btn, Watch(monitor::Op::Ports));
            }
        }
        let footer = (b.h * 0.17).clamp(60., 100.);
        self.graph(
            rect(b.x, b.y + h + 7., b.w, b.h - h - footer - 14.),
            trends,
            false,
        );
        let y = b.y + b.h - footer;
        let mins = s.uptime as u64 / 60;
        let elapsed = if mins < 1440 {
            tr!(format!("{} ч {} мин", mins / 60, mins % 60))
        } else {
            tr!(format!("{} д {} ч", mins / 1440, (mins / 60) % 24))
        };
        let [a, b5, c] = s.load;
        let swap = if s.swap_total == 0 {
            tr!("Выключен").into()
        } else {
            format!(
                "{} / {}",
                amount(s.swap_total.saturating_sub(s.swap_free) as f32),
                amount(s.swap_total as f32)
            )
        };
        let cw = (b.w - 6.) / 4.;
        self.c.fill(rect(b.x, y, cw * 3., footer), 20., self.p.card);
        for (i, (label, text)) in [
            (tr!("Аптайм"), elapsed),
            (
                if cw < 172. {
                    tr!("1 / 5 / 15 мин")
                } else {
                    tr!("Нагрузка · 1 / 5 / 15 мин")
                },
                format!("{a:.2}   {b5:.2}   {c:.2}"),
            ),
            ("Swap", swap),
        ]
        .into_iter()
        .enumerate()
        {
            let x = b.x + i as f32 * cw;
            if i > 0 {
                self.c
                    .fill(rect(x, y + 14., 1., footer - 28.), 0., self.p.hover);
            }
            self.small(rect(x + 15., y + footer * 0.5 - 24., cw - 24., 21.), label);
            self.c.label(
                rect(x + 15., y + footer * 0.5 - 2., cw - 24., 26.),
                &text,
                Font::Heavy,
                self.p.ink,
            );
        }
        let x = b.x + cw * 3. + 6.;
        let btn = (footer - 4.) / 2.;
        self.analytics_button(rect(x, y, cw, btn));
        self.button(
            rect(x, y + btn + 4., cw, btn),
            Go(History),
            if cw < 174. {
                tr!("Сравнить")
            } else {
                tr!("Сравнить замеры")
            },
            "history",
            false,
        );
    }

    pub fn inspector_stats(&self, r: Rect) {
        if r.h < 40. {
            return;
        }
        let m = &self.app.tabs[self.app.current].monitor;
        let Some(last) = m
            .trends
            .points
            .back()
            .filter(|_| m.enabled && !m.trends.interrupted && r.h >= 65.)
        else {
            self.button(
                rect(r.x, r.y, r.w, 40.),
                Go(Overview),
                tr!("Мониторинг"),
                "equalizer",
                false,
            );
            return;
        };
        let h = r.h.min(186.);
        self.c.fill(rect(r.x, r.y, r.w, h), 19., self.p.warm);
        if h < 146. {
            let header = if h >= 98. { 36. } else { 0. };
            if header > 0. {
                self.c.label(
                    rect(r.x + 14., r.y + 5., r.w - 54., 31.),
                    tr!("Ресурсы"),
                    Font::Label,
                    self.p.ink,
                );
                self.c.symbol(
                    "arrow_outward",
                    rect(r.x + r.w - 41., r.y + 5., 35., 31.),
                    19.,
                    self.p.sub,
                );
            }
            let col = (r.w - 12.) / 3.;
            let mid = r.y + (h + header) / 2.;
            for (i, key) in ["CPU", "RAM", tr!("Занято на /")].iter().enumerate() {
                let x = r.x + 6. + col * i as f32;
                self.c
                    .center(rect(x, mid - 22., col, 20.), key, Font::Caption, self.p.sub);
                self.c.center(
                    rect(x, mid - 2., col, 24.),
                    &value(i, last.get(i)),
                    Font::Heavy,
                    self.series_color(i),
                );
            }
            self.bind(rect(r.x, r.y, r.w, h), Go(Overview));
            return;
        }
        self.c.label(
            rect(r.x + 14., r.y + 7., r.w - 51., 30.),
            tr!("Ресурсы"),
            Font::Label,
            self.p.ink,
        );
        self.ib(r.x + r.w - 42., r.y + 4., Go(Overview), "arrow_outward");
        for (i, label) in ["CPU", tr!("Память"), tr!("Занято на /")]
            .iter()
            .enumerate()
        {
            let y = r.y + 39. + i as f32 * ((h - 41.) / 3.);
            let v = last.get(i);
            let ink = self.series_color(i);
            self.small(rect(r.x + 14., y, r.w - 93., 19.), label);
            self.c.center(
                rect(r.x + r.w - 74., y, 67., 19.),
                &value(i, v),
                Font::Heavy,
                ink,
            );
            self.c
                .fill(rect(r.x + 14., y + 21., r.w - 28., 6.), 3., self.p.hover);
            if let Some(n) = v {
                self.c.fill(
                    rect(r.x + 14., y + 21., (r.w - 28.) * n / 100., 6.),
                    3.,
                    ink,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample(t: u64) -> Sample {
        Sample {
            cores: 1,
            uptime: t as f64,
            mem_available: 20,
            mem_total: 100,
            rx: t * 100,
            cpu_total: t * 200,
            cpu_busy: t * 20,
            ..Default::default()
        }
    }
    #[test]
    fn analytics_keyboard_stays_in_the_selected_view() {
        use windows::Win32::UI::Input::KeyboardAndMouse::*;
        let mut t = Trends::default();
        assert!(t.overview_key(VK_1).is_none());
        assert!(t.overview_key(VK_TAB).is_none());
        assert!(t.overview_key(VK_F8) == Some(A::Analytics));
        t.show_analytics = true;
        assert!(t.overview_key(VK_7) == Some(A::Select(WRITE)));
        assert!(t.overview_key(VK_LEFT) == Some(A::Span(2)));
        assert!(t.overview_key(VK_TAB) == Some(A::Servers(true)));
        t.compare_servers = true;
        t.span = 2;
        assert!(t.overview_key(VK_RIGHT) == Some(A::Span(0)));
        assert!(t.overview_key(VK_TAB) == Some(A::Servers(false)));
        assert!(t.overview_key(VK_ESCAPE) == Some(A::Analytics));
        t.close_analytics();
        assert!(!t.show_analytics && !t.compare_servers);
    }

    #[test]
    fn chart_and_statistics_use_the_same_inclusive_window() {
        let mut t = Trends::default();
        for ms in [0, 1_000, 240_999, 241_000, 301_000] {
            t.record(ms, sample(ms / 1000));
        }
        for (span, expected) in [(0, 2), (1, 4), (2, 5)] {
            t.span = span;
            t.recalculate();
            assert_eq!(t.points.len() - t.window_start(), expected);
            assert_eq!(t.analytics.samples, expected);
            assert_eq!(t.analytics.series[RAM].n, expected);
        }
    }
    #[test]
    fn bounded_and_gap_aware() {
        let mut t = Trends::default();
        assert_eq!(t.points.capacity(), 0);
        for i in 0..CAP as u64 + 1 {
            t.record(i * 1000, sample(i));
        }
        assert_eq!(t.points.len(), CAP);
        assert!(t.points.capacity() * size_of::<Point>() <= 40 * 1024);
        assert_eq!(t.points[0].get(RAM), Some(80.));
        assert_eq!(t.points[1].get(CPU), Some(10.));
        assert_eq!(t.points[1].get(TX), Some(0.));
        assert_eq!(t.points[1].get(ROOT), None);
        let summary = t.summary().unwrap().message;
        assert!(summary.contains("недавний пик CPU 10.0%"));
        assert!(!summary.contains("12 последних"));
        assert!(summary.contains("место на / занято —"));
        assert!(summary.contains("дисковый ввод-вывод"));
        t.gap();
        t.record(1030000, sample(1030));
        assert!(t.points.back().unwrap().gap);
        assert!(t.points.back().unwrap().get(RX).is_none());
        t.record(1031000, sample(1031));
        assert_eq!(t.points.back().unwrap().get(RX), Some(100.));
        t.record(1032000, sample(1));
        assert!(t.points.back().unwrap().get(CPU).is_none());
        t.record(1062000, sample(31));
        assert!(t.points.back().unwrap().gap);
    }
    #[test]
    fn cursors_stay_in_order_while_history_grows() {
        let mut t = Trends::default();
        for i in 1..5 {
            t.record(i * 1000, sample(i));
        }
        assert_eq!(t.indices(), [1, 3]);
        t.place(1, 1);
        t.place(0, 2);
        t.record(5000, sample(5));
        assert_eq!(t.indices(), [2, 2]);
        t.place(1, 4);
        assert_eq!(t.indices(), [2, 4]);
        for i in 6..=CAP as u64 + 5 {
            t.record(i * 1000, sample(i));
        }
        assert_eq!(t.indices(), [0, 0]);
        t.record(1, sample(1));
        assert_eq!(t.points.len(), 1);
        assert_eq!(t.pinned, [None; 2]);
    }
}
