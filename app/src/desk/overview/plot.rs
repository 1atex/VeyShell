use super::*;
use veyra_i18n::tr;

pub(super) struct Plot<'a> {
    pub(super) points: &'a VecDeque<Point>,
    pub(super) start: usize,
    pub(super) ms: u64,
    pub(super) duration: f32,
    pub(super) peak: f32,
    pub(super) area: Rect,
}
impl Plot<'_> {
    fn x(&self, p: &Point) -> f32 {
        self.area.x + self.area.w * ((p.ms - self.ms) as f32 / self.duration)
    }
    fn at(&self, p: &Point, k: usize) -> Option<(f32, f32)> {
        let v = p.get(k)?;
        Some((
            self.x(p),
            self.area.y + self.area.h * (1. - (v / self.peak).clamp(0., 1.)),
        ))
    }
    pub(super) fn draw(&self, c: &Canvas, k: usize, color: u32, dot: bool) {
        let mut last = None;
        for point in self.points.range(self.start..) {
            if point.gap {
                last = None;
            }
            let xy = self.at(point, k);
            if let Some(b) = xy {
                if let Some(a) = last {
                    c.line(a, b, if dot { 2.3 } else { 1.7 }, color);
                } else {
                    c.dot(b.0, b.1, 1.8, color);
                }
            }
            last = xy;
        }
        if dot && let Some((x, y)) = last {
            c.dot(x, y, 4., color);
        }
    }
}

impl Frame<'_> {
    pub(super) fn series_color(&self, index: usize) -> u32 {
        match index {
            CPU | READ | RX => self.p.sky,
            ROOT | TX => self.p.amber,
            _ => self.p.green,
        }
    }

    pub(super) fn spark(&self, r: Rect, t: &Trends, i: usize, ink: u32) {
        let start = t.points.len().saturating_sub(60);
        let last = t.points.back().unwrap();
        let ms = t.points[start].ms;
        let mut plot = Plot {
            points: &t.points,
            start,
            ms,
            duration: (last.ms - ms).max(1) as f32,
            peak: 100.,
            area: r,
        };
        if i == RX {
            plot.peak = t
                .points
                .range(start..)
                .filter_map(|p| p.get(i))
                .fold(1., f32::max);
        }
        plot.draw(self.c, i, ink, false);
    }

    pub(super) fn graph(&self, b: Rect, t: &Trends, history: bool) {
        let (c, p) = (&self.c, &self.p);
        c.fill(b, 22., p.card);
        let analysis = t.show_analytics && !history;
        let (label, series) = if history {
            (tr!("Нагрузка"), &[CPU, RAM][..])
        } else if analysis {
            (
                analytics_view::NAMES[t.focus],
                std::slice::from_ref(&t.focus),
            )
        } else {
            match t.focus {
                CPU => (tr!("Процессор"), &[CPU][..]),
                RAM => (tr!("Память"), &[RAM][..]),
                ROOT => ("", &[ROOT][..]),
                READ | WRITE => ("", &[READ, WRITE][..]),
                _ => (tr!("Сетевой трафик"), &[RX, TX][..]),
            }
        };
        let latest = t.points.back().unwrap();
        let start = if history { 0 } else { t.window_start() };
        let ms = t.points[start].ms;
        let duration = (latest.ms - ms).max(1) as f32;
        let speed = series[0] > ROOT;
        let peak = if speed {
            let high = t
                .points
                .range(start..)
                .flat_map(|point| series.iter().filter_map(|k| point.get(*k)))
                .fold(4., f32::max);
            2f32.powf(high.log2().ceil())
        } else {
            100.
        };
        let end = b.x + b.w;
        let axis = if speed { 85. } else { 56. };
        let area = rect(
            b.x + axis,
            b.y + 54.,
            b.w - axis - 24.,
            (b.h - 90.).max(20.),
        );
        let plot = Plot {
            points: &t.points,
            start,
            ms,
            duration,
            peak,
            area,
        };
        let compact = b.w < 760.;
        let text_w = if compact { 128. } else { 170. };
        if !history && !analysis && matches!(t.focus, ROOT | READ | WRITE) {
            self.segments(
                rect(b.x + 11., b.y + 9., text_w - 3., 31.),
                &[tr!("Место"), "I/O"],
                usize::from(t.focus != ROOT),
                |i| Chart(A::Select([ROOT, READ][i])),
            );
        } else {
            c.label(
                rect(b.x + 17., b.y + 9., text_w, 32.),
                label,
                if compact { Font::Label } else { Font::Title },
                p.ink,
            );
        }
        if !history {
            self.analytics_span(rect(end - 196., b.y + 9., 181., 31.), t);
        }
        let mut hovered = None;
        for idx in start..t.points.len() {
            let point = &t.points[idx];
            let x = plot.x(point);
            if analysis && point.gap && idx > start {
                c.line((x, area.y), (x, area.y + area.h), 1., p.fg);
            }
            let left = if idx == start {
                area.x
            } else {
                (plot.x(&t.points[idx - 1]) + x) * 0.5
            };
            let right = if idx + 1 == t.points.len() {
                area.x + area.w
            } else {
                (plot.x(&t.points[idx + 1]) + x) * 0.5
            };
            let a = Chart(A::Pick(point.ms));
            self.bind(rect(left, area.y - 6., right - left, area.h + 12.), a);
            if self.d.hover == Some(a) {
                hovered = Some(point);
            }
        }
        let marked = hovered.unwrap_or(latest);
        let left = b.x + text_w + 16.;
        let column = (end - left - if history { 18. } else { 203. }) / series.len() as f32;
        for (i, &k) in series.iter().enumerate() {
            let name = match k {
                _ if analysis => "",
                CPU if history => "CPU ",
                RAM if history => "RAM ",
                ROOT => tr!("Занято на / "),
                RX => "↓ ",
                TX => "↑ ",
                READ if compact => tr!("Чт. "),
                WRITE if compact => tr!("Зап. "),
                READ => tr!("Чтение "),
                WRITE => tr!("Запись "),
                _ => "",
            };
            let x = left + column * i as f32;
            let col = self.series_color(k);
            c.dot(x + 6., b.y + 25., 4., col);
            let v = if k == RAM && !history && !analysis && hovered.is_none() {
                let s = t.last.unwrap();
                tr!(format!(
                    "{} из {}",
                    amount(s.mem_total.saturating_sub(s.mem_available) as f32),
                    amount(s.mem_total as f32)
                ))
            } else {
                value(k, marked.get(k))
            };
            c.label(
                rect(x + 16., b.y + 9., column - 18., 32.),
                &format!("{name}{v}"),
                Font::Heavy,
                col,
            );
        }

        let rows = if area.h > 115. {
            4
        } else if area.h < 39. {
            1
        } else {
            2
        };
        for i in 0..=rows {
            let y = area.y + area.h * (i as f32 / rows as f32);
            c.line((area.x, y), (area.x + area.w, y), 1., p.hover);
            let v = peak * (1. - i as f32 / rows as f32);
            self.small(
                rect(b.x + 14., y - 10., axis - 17., 20.),
                &if speed { amount(v) } else { format!("{v:.0}%") },
            );
        }
        for k in series {
            plot.draw(c, *k, self.series_color(*k), true);
        }
        if !history
            && t.points
                .range(start..)
                .all(|p| series.iter().all(|i| p.get(*i).is_none()))
        {
            let msg = if series[0] == ROOT {
                tr!("Нет данных о занятом месте на /")
            } else if series[0] == RAM {
                tr!("Нет данных о памяти")
            } else if !self.app.tabs[self.app.current].monitor.enabled {
                tr!("Включите мониторинг для расчёта по двум замерам")
            } else if matches!(series[0], READ | WRITE) && start + 1 < t.points.len() && !latest.gap
            {
                tr!("Нет счётчиков диска")
            } else {
                tr!("Ожидание двух последовательных замеров")
            };
            c.center(area, msg, Font::Body, p.sub);
        }
        if history {
            for (i, idx) in t.indices().into_iter().enumerate() {
                let x = plot.x(&t.points[idx]);
                let color = [p.sky, p.green][i];
                c.line((x, area.y), (x, area.y + area.h), 2., color);
                let top = area.y + if i == 0 { 10. } else { area.h - 10. };
                c.dot(x, top, 10., color);
                c.center(
                    rect(x - 10., top - 10., 20., 20.),
                    ["A", "B"][i],
                    Font::Heavy,
                    p.base,
                );
            }
        }
        let footer = b.y + b.h - 26.;
        if let Some(point) = hovered {
            let x = plot.x(point);
            c.line((x, area.y), (x, area.y + area.h), 1., p.sub);
            for &k in series {
                if let Some((x, y)) = plot.at(point, k) {
                    c.dot(x, y, 6., p.card);
                    c.dot(x, y, 4., self.series_color(k));
                }
            }
        }
        self.small(rect(area.x - 5., footer, 96., 20.), &clock(ms));
        self.small(rect(end - 72., footer, 68., 20.), &clock(latest.ms));
        let middle = if hovered.is_some() {
            format!("{} UTC", clock(marked.ms))
        } else if analysis {
            let a = &t.analytics;
            tr!(format!(
                "UTC   ·   {:.0} с   ·   Замеры {} из {}   ·   Разрывы {}",
                a.seconds, a.series[t.focus].n, a.samples, a.gaps
            ))
        } else if history {
            tr!(format!(
                "UTC   ·   Замеров {}   ·   Нажмите для выбора {}",
                t.points.len(),
                ["A", "B"][t.cursor]
            ))
        } else {
            tr!(format!("UTC   ·   Замеров {}", t.points.len() - start))
        };
        c.center(
            rect(area.x + 65., footer, area.w - 130., 20.),
            &middle,
            Font::Caption,
            p.sub,
        );
    }
}
