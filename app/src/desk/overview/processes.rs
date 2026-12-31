use super::*;
use veyra_i18n::tr;

#[derive(Default)]
pub(super) struct Table {
    pub query: String,
    rows: Vec<Process>,
    ready: bool,
    matching: Vec<usize>,
    skip: usize,
    visible: std::cell::Cell<usize>,
    key: usize,
    ascending: bool,
}

impl Table {
    pub fn update(&mut self, rows: Vec<Process>) {
        self.ready = true;
        self.rows = rows;
        self.rebuild();
    }
    pub fn filter(&mut self, s: &str) {
        self.query = s.trim().chars().take(64).collect();
        self.skip = 0;
        self.rebuild();
    }
    pub fn order(&mut self, k: usize) {
        self.ascending = if self.key == k {
            !self.ascending
        } else {
            k >= 2
        };
        self.key = k;
        self.skip = 0;
        self.rebuild();
    }
    pub fn scroll(&mut self, step: isize) {
        let max = self
            .matching
            .len()
            .saturating_sub(self.visible.get().max(1));
        self.skip = self.skip.min(max).saturating_add_signed(step).min(max);
    }
    fn rebuild(&mut self) {
        let s = self.query.to_lowercase();
        let search_pid = s.bytes().all(|b| b.is_ascii_digit());
        self.matching.clear();
        for (i, p) in self.rows.iter().enumerate() {
            if s.is_empty()
                || p.name.to_lowercase().contains(&s)
                || p.owner.to_lowercase().contains(&s)
                || (search_pid && p.pid.to_string().contains(&s))
            {
                self.matching.push(i);
            }
        }
        self.matching.sort_unstable_by(|&a, &b| {
            let (a, b) = (&self.rows[a], &self.rows[b]);
            let cmp = match self.key {
                0 => a.cpu.total_cmp(&b.cpu),
                1 => a.rss.cmp(&b.rss),
                2 => a.name.cmp(&b.name),
                _ => a.pid.cmp(&b.pid),
            };
            let cmp = if self.ascending { cmp } else { cmp.reverse() };
            cmp.then(a.pid.cmp(&b.pid))
        });
        self.scroll(0);
    }
}

impl Frame<'_> {
    pub(super) fn processes_table(&self, b: Rect, t: &Table) {
        let (c, p) = (self.c, &self.p);
        let x = b.x;
        let y = b.y;
        let end = b.x + b.w;
        let width = (b.w * 0.52).min(460.);
        let filter = rect(x, y, width, 41.);
        let a = Chart(A::Filter);
        c.fill(
            filter,
            21.,
            if self.d.hover == Some(a) {
                p.hover
            } else {
                p.high
            },
        );
        c.symbol("search", rect(x + 10., y, 24., 41.), 20., p.sub);
        self.bind(filter, a);
        c.label(
            rect(x + 42., y, width - 83., 41.),
            if t.query.is_empty() {
                tr!("Имя процесса или PID")
            } else {
                &t.query
            },
            Font::Heavy,
            p.sub,
        );
        if !t.query.is_empty() {
            self.ib(x + width - 39., y + 2., Chart(A::Clear), "close");
        }
        let status = if t.ready {
            tr!(format!("Найдено {} из {}", t.matching.len(), t.rows.len()))
        } else {
            String::new()
        };
        self.small(
            rect(x + width + 14., y, end - x - width - 100., 41.),
            &status,
        );

        let body = rect(x, y + 48., b.w, b.h - 48.);
        c.fill(body, 21., p.card);
        let col = (b.w * 0.2).clamp(109., 208.);
        let state = end - col * 2. - 116.;
        let bsd = t.rows.first().is_some_and(|p| p.pmem.is_some());
        let owner_width = if bsd && b.w >= 790. { 112. } else { 0. };
        if owner_width > 0. {
            self.small(
                rect(
                    state - 79. - owner_width,
                    body.y + 2.,
                    owner_width - 5.,
                    36.,
                ),
                tr!("Владелец"),
            );
        }
        let columns = [
            (end - col * 2., "CPU"),
            (end - col, "RSS"),
            (x + 17., tr!("Процесс")),
            (state - 79., "PID"),
        ];
        for (k, (left, label)) in columns.iter().enumerate() {
            let active = t.key == k;
            let act = Chart(A::Order(k));
            let ink = if active || self.d.hover == Some(act) {
                p.fg
            } else {
                p.sub
            };
            let header = rect(
                *left - 7.,
                body.y + 2.,
                if k == 2 { 112. } else { 78. },
                36.,
            );
            c.label(rect(*left, header.y, 68., 36.), label, Font::Heavy, ink);
            if active {
                c.symbol(
                    if t.ascending {
                        "arrow_upward"
                    } else {
                        "keyboard_arrow_down"
                    },
                    rect(*left + if k == 2 { 66. } else { 37. }, header.y, 20., 36.),
                    18.,
                    ink,
                );
            }
            self.bind(header, act);
        }
        self.small(rect(state, body.y + 2., 104., 36.), tr!("Состояние"));
        let rh = if self.d.compact || body.h < 354. {
            33.
        } else {
            40.
        };
        let count = ((body.h - 78.) / rh).max(0.) as usize;
        t.visible.set(count);
        let first = t.skip.min(t.matching.len().saturating_sub(count));
        if first > 0 {
            self.ib(end - 80., y + 2., Chart(A::Scroll(-1)), "arrow_upward");
        }
        if first + count < t.matching.len() {
            c.rotate(rect(end - 38., y + 2., 36., 36.), 180.);
            self.ib(end - 38., y + 2., Chart(A::Scroll(1)), "arrow_upward");
            c.reset_transform();
        }
        let max = t.rows.iter().map(|p| p.rss).max().unwrap_or(1).max(1);
        for (idx, &i) in t.matching.iter().skip(first).take(count).enumerate() {
            let row = &t.rows[i];
            let y = body.y + 41. + idx as f32 * rh;
            let r = rect(x + 9., y, b.w - 18., rh - 3.);
            c.fill(
                r,
                10.,
                if idx % 2 == 0 {
                    p.high
                } else {
                    mix(p.card, p.high, 0.42)
                },
            );
            if owner_width > 0. {
                c.label(
                    rect(state - 79. - owner_width, y, owner_width - 5., r.h),
                    &row.owner,
                    Font::SmallMono,
                    p.sub,
                );
            }
            let name;
            c.label(
                rect(x + 17., y, state - x - 100. - owner_width, r.h),
                if bsd && owner_width == 0. {
                    name = format!("{} · {}", row.name, row.owner);
                    &name
                } else {
                    &row.name
                },
                Font::Heavy,
                p.ink,
            );
            c.label(
                rect(state - 79., y, 75., r.h),
                &row.pid.to_string(),
                Font::SmallMono,
                p.sub,
            );
            let (status, color) = match row.state {
                'R' => (tr!("Активен"), p.green),
                'Z' => (tr!("Зомби"), p.fg),
                'T' | 't' => (tr!("Остановлен"), p.fg),
                'D' => (tr!("Ожидание I/O"), p.fg),
                'S' => (tr!("Сон"), p.sub),
                'I' => (tr!("Простой"), p.sub),
                _ => (tr!("Другое"), p.sub),
            };
            c.dot(state + 4., y + r.h * 0.5, 3., color);
            c.label(
                rect(state + 14., y, 101., r.h),
                status,
                Font::Caption,
                color,
            );
            for (j, (value, fraction, ink)) in [
                (format!("{:.1}%", row.cpu), (row.cpu / 100.).min(1.), p.fg),
                (
                    match row.pmem {
                        Some(percent) if col >= 165. => {
                            format!("{} · {percent:.1}%", amount(row.rss as f32))
                        }
                        _ => amount(row.rss as f32),
                    },
                    row.rss as f32 / max as f32,
                    p.green,
                ),
            ]
            .into_iter()
            .enumerate()
            {
                let left = columns[j].0;
                let w = col - 22.;
                if fraction > 0. {
                    c.fill(
                        rect(left - 5., y + 4., (fraction * w).max(3.), r.h - 8.),
                        7.,
                        mix(p.high, ink, 0.18),
                    );
                }
                c.label(rect(left, y, w, r.h), &value, Font::SmallMono, ink);
            }
        }
        if t.matching.is_empty() {
            c.center(
                body,
                if !t.ready {
                    tr!("Ожидание списка процессов")
                } else if t.rows.is_empty() {
                    tr!("Нет доступных процессов")
                } else {
                    tr!("По запросу ничего не найдено")
                },
                Font::Body,
                p.sub,
            );
        }
        let bottom = b.y + b.h - 35.;
        self.small(
            rect(x + 16., bottom, b.w - 156., 30.),
            if bsd {
                tr!("FreeBSD · CPU и память по данным ps")
            } else {
                tr!("Топ по CPU и RSS   ·   CPU за время работы процесса, 100% = одно ядро")
            },
        );
        if !t.matching.is_empty() {
            let range = format!(
                "{}–{} / {}",
                first + 1,
                (first + count).min(t.matching.len()),
                t.matching.len()
            );
            c.center(
                rect(end - 134., bottom, 123., 30.),
                &range,
                Font::Caption,
                p.sub,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn filter_and_sort_across_updates() {
        let mut table = Table::default();
        let process = |pid, name: &str, rss, cpu| Process {
            pid,
            name: name.into(),
            state: 'S',
            cpu,
            rss,
            owner: String::new(),
            pmem: None,
        };
        table.update(vec![
            process(101, "Api", 20, 2.),
            process(115, "nginx", 10, 8.),
        ]);
        assert_eq!(table.matching, [1, 0]);
        table.visible.set(2);
        table.scroll(1);
        assert_eq!(table.skip, 0);
        table.order(1);
        assert_eq!(table.matching, [0, 1]);
        table.filter("API");
        assert_eq!(table.matching, [0]);
        table.filter("115");
        assert_eq!(table.matching, [1]);
        table.update(vec![]);
        assert!(table.matching.is_empty());
        assert!(table.ready);
    }
}
