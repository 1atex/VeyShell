use super::*;
use veyra_i18n::tr;

fn delta(k: usize, a: &Point, b: &Point) -> String {
    let Some((old, new)) = a.get(k).zip(b.get(k)) else {
        return "—".into();
    };
    let d = new - old;
    if k <= ROOT {
        tr!(format!("{d:+.1} п.п."))
    } else {
        tr!(format!("{}{}/с", if d < 0. { "−" } else { "+" }, amount(d)))
    }
}

#[derive(Default)]
struct Signals {
    peak: Option<(u64, f32)>,
    memory: Option<f32>,
    disk: Option<f32>,
    gaps: usize,
}
fn signals(t: &Trends, start: usize, end: usize) -> Signals {
    let mut result = Signals::default();
    for (i, p) in t.points.range(start..=end).enumerate() {
        if i != 0 && p.gap {
            result.gaps += 1;
        }
        if let Some(v) = p.get(CPU)
            && result.peak.is_none_or(|(_, peak)| v > peak)
        {
            result.peak = Some((p.ms, v));
        }
        if let Some(v) = p.get(RAM) {
            result.memory = Some(result.memory.unwrap_or_default().max(v));
        }
        if let Some(v) = p.get(ROOT) {
            result.disk = Some(result.disk.unwrap_or_default().max(v));
        }
    }
    result
}

impl Frame<'_> {
    pub(super) fn compare(&self, b: Rect, t: &Trends) {
        let [a, z] = t.indices();
        let (first, last) = (&t.points[a], &t.points[z]);
        let (c, p) = (self.c, &self.p);
        let h = (b.h * 0.46).clamp(128., 340.).min(b.h - 205.);
        self.graph(rect(b.x, b.y, b.w, h), t, true);
        let y = b.y + h + 7.;
        let step = ((b.w - 112.) * 0.5).min(282.);
        for (i, pt) in [first, last].iter().enumerate() {
            let x = b.x + i as f32 * step;
            c.rotate(rect(x, y, 36., 36.), 180.);
            self.ib(x, y, Chart(A::Move(i, -1)), "chevron_right");
            c.reset_transform();
            self.button(
                rect(x + 38., y, step - 76., 36.),
                Chart(A::Cursor(i)),
                &format!("{}   {}", ["A", "B"][i], clock(pt.ms)),
                "",
                i == t.cursor,
            );
            self.ib(x + step - 36., y, Chart(A::Move(i, 1)), "chevron_right");
        }
        self.button(
            rect(b.x + b.w - 106., y, 106., 36.),
            Chart(A::Follow),
            tr!("Сбросить"),
            "restart_alt",
            false,
        );
        let y = y + 43.;
        let height = b.y + b.h - y;
        let width = (b.w * 0.625).max(373.);
        let cw = (width - 22.) / 4.;
        c.fill(rect(b.x, y, width, height), 20., p.card);
        let rows = 7;
        let row = (height - 14.) / (rows + 1) as f32;
        for (i, label) in [tr!("Показатель"), "A", "B", tr!("Разница")]
            .iter()
            .enumerate()
        {
            c.label(
                rect(b.x + 13. + i as f32 * cw, y + 7., cw - 3., row),
                label,
                Font::Heavy,
                [p.sub, p.sky, p.green, p.sub][i],
            );
        }
        for (k, key) in [
            "CPU",
            tr!("Память"),
            tr!("Занято на /"),
            tr!("Приём"),
            tr!("Отдача"),
            tr!("Чтение"),
            tr!("Запись"),
        ]
        .iter()
        .take(rows)
        .enumerate()
        {
            let y = y + 7. + (k + 1) as f32 * row;
            c.line((b.x + 13., y), (b.x + width - 13., y), 1., p.high);
            let va = value(k, first.get(k));
            let vb = value(k, last.get(k));
            let diff = delta(k, first, last);
            for (i, label) in [*key, &va, &vb, &diff].iter().enumerate() {
                c.label(
                    rect(b.x + 13. + cw * i as f32, y, cw - 2., row),
                    label,
                    if cw < 111. || row < 22. {
                        Font::Caption
                    } else {
                        Font::Body
                    },
                    p.ink,
                );
            }
        }
        let x = b.x + width + 6.;
        let w = b.w - width - 6.;
        c.fill(rect(x, y, w, height), 20., p.warm);
        let signal = signals(t, a, z);
        let title = if height >= 190. {
            Font::Title
        } else {
            Font::Label
        };
        c.label(
            rect(x + 15., y + 6., w - 30., 32.),
            tr!("За интервал A — B"),
            title,
            p.ink,
        );
        let dy = ((height - 42.) / 5.).min(43.);
        let high = signal.peak.is_some_and(|(_, v)| v >= 90.);
        let peak = signal.peak.map_or_else(
            || tr!("CPU · нет данных").into(),
            |(ms, v)| tr!(format!("Пик CPU {v:.1}% в {}", clock(ms))),
        );
        let memory = tr!(format!("Пик памяти · {}", value(RAM, signal.memory)));
        let disk = tr!(format!("Максимум на / · {}", value(ROOT, signal.disk)));
        let gap = tr!(format!("Пропуски · {}", signal.gaps));
        let span = tr!(format!(
            "{} с   ·   замеров {}",
            (last.ms - first.ms) / 1000,
            z - a + 1
        ));
        for (i, (label, warn)) in [
            (span.as_str(), false),
            (peak.as_str(), high),
            (memory.as_str(), signal.memory.is_some_and(|v| v >= 90.)),
            (disk.as_str(), signal.disk.is_some_and(|v| v >= 90.)),
            (gap.as_str(), signal.gaps > 0),
        ]
        .into_iter()
        .enumerate()
        {
            let y = y + 37. + i as f32 * dy;
            let col = if warn { p.fg } else { p.sub };
            c.dot(x + 18., y + dy / 2., 3., col);
            c.label(
                rect(x + 28., y, w - 35., dy),
                label,
                if w < 275. || dy < 24. {
                    Font::Caption
                } else {
                    Font::Body
                },
                if warn { col } else { p.ink },
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn interval_detects_peak_pressure_and_missing_data() {
        let mut t = Trends::default();
        for cpu in [99., 15., 91., 5.] {
            let mut readings = [None; 7];
            readings[CPU] = Some(cpu);
            readings[RAM] = Some(92.);
            t.points.push_back(Point::new(0, cpu == 5., readings));
        }
        let result = signals(&t, 1, 3);
        assert_eq!(result.memory, Some(92.));
        assert_eq!(result.disk, None);
        assert_eq!(result.gaps, 1);
        assert_eq!(result.peak.unwrap().1, 91.);
        assert_eq!(delta(ROOT, &t.points[1], &t.points[3]), "—");
    }
}
