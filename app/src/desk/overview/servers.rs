use super::*;
use analytics::Pair;
use veyra_i18n::tr;

#[derive(Default)]
pub(in crate::desk) struct Comparison {
    stamp: Vec<(usize, u64, usize, Option<u64>)>,
    selection: (usize, usize, usize),
    rows: Vec<Row>,
    earliest: u64,
    latest: u64,
    peak: f32,
}

struct Row {
    tab: usize,
    start: usize,
    latest: Option<f32>,
    mean: Option<f32>,
    p95: Option<f32>,
    n: usize,
    pair: Pair,
}

impl Trends {
    pub(in crate::desk) fn comparing(&self) -> bool {
        self.show_analytics && self.compare_servers
    }
}

// One-to-one matching in local receive time. Never interpolate or reuse observations.
fn align(a: &[(u64, f64)], b: &[(u64, f64)], tolerance: u64) -> Pair {
    let (mut x, mut y) = (Vec::new(), Vec::new());
    let mut j = 0;
    for &(ms, v) in a {
        while j < b.len() && b[j].0.saturating_add(tolerance) < ms {
            j += 1;
        }
        while j + 1 < b.len() && b[j + 1].0.abs_diff(ms) < b[j].0.abs_diff(ms) {
            j += 1;
        }
        if j == b.len() {
            break;
        }
        if b[j].0.abs_diff(ms) <= tolerance {
            x.push(v);
            y.push(b[j].1);
            j += 1;
        }
    }
    Pair::from_samples(&x, &y)
}

impl Workspace {
    pub(in crate::desk) fn sync_comparison(&mut self) {
        let t = &self.tabs[self.current].monitor.trends;
        let selection = (self.current, t.focus, t.span);
        let stamp: Vec<_> = self
            .tabs
            .iter()
            .enumerate()
            .filter(|(_, tab)| tab.has_terminal())
            .map(|(i, tab)| {
                let p = &tab.monitor.trends.points;
                (i, tab.epoch, p.len(), p.back().map(|p| p.ms))
            })
            .collect();
        let cache = &self.tabs[self.current].monitor.comparison;
        if cache.selection == selection && cache.stamp == stamp {
            return;
        }
        let latest = stamp.iter().filter_map(|s| s.3).max().unwrap_or_default();
        let since = latest.saturating_sub([60_000, 300_000, u64::MAX][t.span]);
        let samples = |trend: &Trends| {
            trend
                .points
                .iter()
                .filter(|p| p.ms >= since)
                .filter_map(|p| Some((p.ms, p.get(t.focus)? as f64)))
                .collect::<Vec<_>>()
        };
        let base = samples(t);
        let mut rows = Vec::new();
        let mut earliest = latest;
        let mut peak: f32 = if t.focus <= ROOT { 100. } else { 1. };
        for &(i, _, _, _) in &stamp {
            let other = &self.tabs[i].monitor.trends;
            let data = samples(other);
            let (time, values): (Vec<_>, Vec<_>) = data
                .iter()
                .map(|&(ms, v)| ((ms - since) as f64 / 1000., v))
                .unzip();
            let stats = kernel::stats(&time, &values);
            let pair = if i == self.current {
                Pair::default()
            } else {
                align(
                    &base,
                    &data,
                    (t.interval.min(other.interval) * 500).clamp(1000, 2500),
                )
            };
            let start = other.points.partition_point(|p| p.ms < since);
            if let Some(first) = other.points.get(start) {
                earliest = earliest.min(first.ms);
            }
            peak = peak.max(stats[2] as f32);
            rows.push(Row {
                start,
                tab: i,
                latest: other
                    .points
                    .back()
                    .filter(|p| p.ms >= since)
                    .and_then(|p| p.get(t.focus)),
                mean: stats[0].is_finite().then_some(stats[0] as f32),
                p95: stats[3].is_finite().then_some(stats[3] as f32),
                n: values.len(),
                pair,
            });
        }
        self.tabs[self.current].monitor.comparison = Comparison {
            stamp,
            selection,
            rows,
            earliest,
            latest,
            peak,
        };
    }
}

impl Frame<'_> {
    pub(super) fn analytics_servers(&self, b: Rect, t: &Trends) {
        let (p, c) = (&self.p, self.c);
        let monitor = &self.app.tabs[self.app.current].monitor;
        let rows = &monitor.comparison.rows;
        self.analytics_metrics(rect(b.x, b.y, b.w, 34.), t);
        let y = b.y + 42.;
        self.button(
            rect(b.x, y, 183., 33.),
            Watch(Op::Group),
            if monitor.group {
                tr!("Остановить общий опрос")
            } else {
                tr!("Опросить все вкладки")
            },
            "",
            monitor.group,
        );
        self.analytics_span(rect(b.x + b.w - 181., y, 181., 31.), t);
        c.label(
            rect(b.x + 196., y, b.w - 388., 32.),
            &tr!(format!("Сеансов · {}    Пробел · опрос", rows.len())),
            Font::Caption,
            p.sub,
        );
        let y = y + 42.;
        let height = b.y + b.h - y - 35.;
        let h = (height / (rows.len() + 1) as f32).min(60.);
        c.fill(rect(b.x, y, b.w, height), 22., p.card);
        let chart_y = y + (rows.len() + 1) as f32 * h;
        let remaining = y + height - chart_y;
        let group = &monitor.comparison;
        let chart = remaining >= 117. && group.latest > group.earliest;
        let area = rect(b.x + 18., chart_y + 39., b.w - 36., remaining - 69.);
        let widths = [0.246, 0.144, 0.144, 0.135, 0.088, 0.14, 0.103];
        let cells = |y: f32, vals: [&str; 7], color: u32| {
            let mut x = b.x + 27.;
            for (f, v) in widths.into_iter().zip(vals) {
                let w = (b.w - 34.) * f;
                c.label(
                    rect(x, y, w - 3., h),
                    v,
                    if b.w < 850. || h < 31. {
                        Font::Caption
                    } else {
                        Font::Heavy
                    },
                    color,
                );
                x += w;
            }
        };
        cells(
            y,
            [
                tr!("Сеанс"),
                tr!("Последнее"),
                tr!("Среднее"),
                "P95",
                tr!("Точек"),
                tr!("r · пар"),
                tr!("Давность"),
            ],
            p.sub,
        );
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        if chart {
            c.label(
                rect(area.x, chart_y + 3., area.w, 29.),
                &tr!(format!(
                    "{}   ·   общая шкала до {}",
                    analytics_view::NAMES[t.focus],
                    value(t.focus, Some(group.peak))
                )),
                Font::Heavy,
                p.sub,
            );
            for f in [0., 0.5, 1.] {
                let line = area.y + f * area.h;
                c.line((area.x, line), (area.x + area.w, line), 1., p.hover);
            }
            self.small(
                rect(area.x, area.y + area.h + 4., 100., 21.),
                &clock(group.earliest),
            );
            self.small(
                rect(area.x + area.w - 65., area.y + area.h + 4., 65., 21.),
                &clock(group.latest),
            );
            c.center(
                rect(area.x, area.y + area.h + 4., area.w, 21.),
                "UTC",
                Font::Caption,
                p.sub,
            );
        }
        let mut palette = if self.d.light {
            [
                p.green, p.amber, 0x136265, p.error, 0x3859a3, 0x657300, 0x68594a,
            ]
        } else {
            [
                p.green, p.amber, 0x83cecc, p.error, 0x99aef0, 0xcbd48f, 0xd4b5a3,
            ]
        }
        .into_iter();
        for (i, r) in rows.iter().enumerate() {
            let Some(tab) = self.app.tabs.get(r.tab) else {
                continue;
            };
            let current = r.tab == self.app.current;
            let y = y + (i + 1) as f32 * h;
            if current {
                c.fill(rect(b.x + 4., y, b.w - 8., h - 2.), 14., p.warm);
            }
            let color = if current {
                p.sky
            } else {
                palette.next().unwrap_or(p.sub)
            };
            c.dot(b.x + 15., y + h * 0.5, 4., color);
            if chart {
                let points = &tab.monitor.trends.points;
                if r.start < points.len() {
                    let plot = plot::Plot {
                        points,
                        start: r.start,
                        ms: group.earliest,
                        duration: (group.latest - group.earliest) as f32,
                        peak: group.peak,
                        area,
                    };
                    plot.draw(c, t.focus, color, true);
                }
            }
            let corr = if current {
                tr!("Опора").into()
            } else {
                let v = r.pair.r.map_or("—".into(), |v| format!("{v:+.2}"));
                format!("{v} · {}", r.pair.n)
            };
            let age = tab.monitor.trends.points.back().map_or_else(
                || "—".into(),
                |pt| {
                    let s = now.saturating_sub(pt.ms) / 1000;
                    if s < 60 {
                        tr!(format!("{s} с"))
                    } else {
                        tr!(format!("{} м", s / 60))
                    }
                },
            );
            cells(
                y,
                [
                    tab.display_title(),
                    &value(t.focus, r.latest),
                    &value(t.focus, r.mean),
                    &value(t.focus, r.p95),
                    &r.n.to_string(),
                    &corr,
                    &age,
                ],
                if current { p.fg } else { p.ink },
            );
        }
        let notice = if rows.len() <= 1 {
            tr!("Откройте второй SSH-сеанс для сравнения.")
        } else if monitor.group {
            tr!("Опрос идёт на всех SSH-вкладках до выхода из сравнения.")
        } else {
            tr!("r · связь с опорным сеансом от 8 пар замеров. Общий опрос выключен.")
        };
        c.label(
            rect(b.x + 8., b.y + b.h - 32., b.w - 16., 31.),
            notice,
            Font::Caption,
            p.sub,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn offsets_and_disjoint_windows_do_not_invent_pairs() {
        let a: Vec<_> = (0..12).map(|i| (i * 2000, i as f64)).collect();
        let b: Vec<_> = a.iter().map(|(ms, v)| (ms + 350, -v)).collect();
        let r = align(&a, &b, 1000);
        assert_eq!(r.n, 12);
        assert!(r.r.unwrap() < -0.999);
        assert_eq!(align(&a, &b, 300).n, 0);
        assert_eq!(align(&a, &b[..1], 5000).n, 1);
        assert!(align(&a, &b[..7], 1000).r.is_none());
    }
}
