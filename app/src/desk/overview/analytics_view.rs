use super::*;
use veyra_i18n::tr;

pub(in crate::desk) static NAMES: veyra_i18n::Pair<[&str; 7]> = veyra_i18n::pair!([
    "CPU",
    "Память",
    "Занято на /",
    "Приём",
    "Отдача",
    "Чтение",
    "Запись",
]);

fn trend_text(k: usize, series: &analytics::Series) -> String {
    let Some(slope) = series.slope else {
        return tr!("Тренд пока неизвестен").into();
    };
    let minute = slope * 60.;
    let rate = if k <= ROOT {
        tr!(format!("{minute:+.2} п.п./мин"))
    } else {
        let sign = if minute < 0. { "−" } else { "+" };
        tr!(format!(
            "{sign}{} в минуту",
            value(k, Some(minute.abs() as f32))
        ))
    };
    match series.r2 {
        Some(r2) => tr!(format!("Тренд   {rate}    ·    R² {r2:.2}")),
        None => tr!(format!("Тренд   {rate}")),
    }
}

impl Frame<'_> {
    pub(super) fn analytics_button(&self, b: Rect) {
        self.button(
            b,
            Chart(A::Analytics),
            tr!("Аналитика   F8"),
            "equalizer",
            true,
        );
    }

    pub(super) fn analytics_metrics(&self, b: Rect, t: &Trends) {
        self.segments(b, NAMES.as_slice(), t.focus, |i| Chart(A::Select(i)));
    }

    pub(super) fn analytics_span(&self, b: Rect, t: &Trends) {
        self.segments(
            b,
            &[tr!("1 мин"), tr!("5 мин"), tr!("Все")],
            t.span,
            |i| Chart(A::Span(i)),
        );
    }

    pub(super) fn analytics_view(&self, b: Rect, t: &Trends) {
        let (c, p) = (self.c, &self.p);
        let end = b.x + b.w;
        self.button(
            rect(b.x, b.y, 100., 35.),
            Chart(A::Analytics),
            tr!("Обзор"),
            "chevron_left",
            false,
        );
        self.title(rect(b.x + 113., b.y, 115., 35.), tr!("Аналитика"));
        self.segments(
            rect(end - 285., b.y, 285., 35.),
            &[tr!("Сеанс"), tr!("Серверы"), tr!("Архив")],
            usize::from(t.compare_servers),
            |i| {
                if i == 2 {
                    Journal(journal::Command::Current)
                } else {
                    Chart(A::Servers(i == 1))
                }
            },
        );
        let area = rect(b.x, b.y + 42., b.w, b.h - 42.);
        if t.compare_servers {
            self.analytics_servers(area, t);
            return;
        }
        self.analytics_metrics(rect(area.x, area.y, area.w, 34.), t);
        let y = area.y + 41.;
        let h = area.h - 41.;
        let Some(last) = t.points.back() else {
            let mid = y + h / 2.;
            c.fill(rect(b.x, y, b.w, h), 22., p.card);
            c.center(
                rect(b.x, mid - 37., b.w, 32.),
                tr!("Нет замеров в этом сеансе"),
                Font::Title,
                p.ink,
            );
            c.center(
                rect(b.x, mid, b.w, 28.),
                tr!("Нажмите F5 для замера или включите автоопрос"),
                Font::Body,
                p.sub,
            );
            return;
        };
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        let age = now.saturating_sub(last.ms) / 1000;
        let stale = t.interrupted || now < last.ms || age > 2 * t.interval.max(1) + 2;
        let mut status = if stale {
            tr!("Данные устарели").to_string()
        } else {
            tr!(format!("Замер {age} с назад"))
        };
        if !stale {
            for (i, series) in t.analytics.series.iter().enumerate() {
                if series.pressure.is_some() || series.anomaly.is_some() {
                    let step = (b.w + 2.) / 7.;
                    let mid = b.x + step * (i as f32 + 0.5) - 1.;
                    c.fill(rect(mid - 12., area.y + 29., 24., 3.), 1.5, p.fg);
                }
            }
        }
        if b.w > 950. {
            status.push_str(tr!("     ·     1–7  показатель     ·     ← →  интервал"));
        }
        c.label(
            rect(b.x + 232., b.y, b.w - 523., 35.),
            &status,
            Font::Heavy,
            if stale { p.fg } else { p.sub },
        );
        let details = (h * 0.41).clamp(136., 265.);
        let stats = (h * 0.14).clamp(46., 74.);
        let graph = h - stats - details - 12.;
        let aside = (b.w * 0.37).clamp(236., 476.);
        self.graph(rect(b.x, y, b.w, graph), t, false);
        self.distribution(rect(b.x, y + graph + 6., b.w, stats), t);
        let y = b.y + b.h - details;
        self.insights(rect(b.x, y, b.w - aside - 6., details), t, stale);
        self.correlations(rect(end - aside, y, aside, details), t);
    }

    fn distribution(&self, b: Rect, t: &Trends) {
        let (c, p) = (self.c, &self.p);
        let k = t.focus;
        let s = &t.analytics.series[k];
        c.fill(b, 17., p.card);
        let step = (b.w - 12.) / 5.;
        for (i, (name, v)) in [
            (tr!("Минимум"), s.min),
            (tr!("Среднее"), s.mean),
            ("P95", s.p95),
            (tr!("Пик"), s.max),
            (tr!("Ст. отклонение"), s.deviation),
        ]
        .into_iter()
        .enumerate()
        {
            let x = b.x + 6. + i as f32 * step;
            if i > 0 {
                c.fill(rect(x, b.y + 9., 1., b.h - 18.), 0., p.hover);
            }
            let text = if s.n == 0 {
                "—".into()
            } else if i == 4 && k <= ROOT {
                tr!(format!("{v:.1} п.п."))
            } else {
                value(k, Some(v))
            };
            let mid = b.y + b.h * 0.5;
            c.center(rect(x, mid - 21., step, 19.), name, Font::Caption, p.sub);
            c.center(
                rect(x, mid - 3., step, 23.),
                &text,
                if step > 154. && b.h >= 58. {
                    Font::Title
                } else {
                    Font::Heavy
                },
                if i == 2 { self.series_color(k) } else { p.ink },
            );
        }
    }

    fn insights(&self, b: Rect, t: &Trends, stale: bool) {
        let (c, p) = (self.c, &self.p);
        let k = t.focus;
        let s = &t.analytics.series[k];
        c.fill(b, 19., p.warm);
        let pad = if b.w > 480. { 19. } else { 14. };
        let row = (b.h - 16.) / 5.;
        let line = |i: f32| rect(b.x + pad, b.y + 8. + row * i, b.w - 2. * pad, row);
        let heading = if stale {
            tr!("Последний интервал")
        } else {
            tr!("Оценка нагрузки")
        };
        c.label(
            line(0.),
            heading,
            if row > 30. { Font::Title } else { Font::Label },
            p.ink,
        );
        let flag = s.pressure.as_deref().or(s.anomaly.as_deref());
        let state = match (flag, s.consecutive) {
            (Some(message), _) => message.to_owned(),
            (None, 0) if s.n == 0 => tr!("Нет данных для этого показателя").into(),
            (None, 0) => tr!("Нет значения в последнем замере").into(),
            (None, n) if n < 12 => tr!(format!("Проверка аномалий   ·   {n} из 12 замеров подряд")),
            _ => tr!("Аномалий не выявлено").into(),
        };
        let font = if b.w < 424. {
            Font::Caption
        } else {
            Font::Body
        };
        c.label(
            line(1.),
            &state,
            Font::Heavy,
            if flag.is_some() { p.fg } else { p.sub },
        );
        c.label(line(2.), &trend_text(k, s), font, p.sub);
        let forecast = if stale {
            tr!("Прогноз недоступен без свежих замеров").to_string()
        } else if matches!(k, RAM | ROOT)
            && t.span == 0
            && s.consecutive > 0
            && t.analytics.seconds < 60.
            && t.points
                .back()
                .and_then(|p| p.get(k))
                .is_some_and(|v| v < 99.95)
        {
            tr!("Для прогноза выберите интервал «5 мин»").to_string()
        } else if matches!(k, RAM | ROOT) {
            tr!(format!("Прогноз   ·   {}", s.forecast))
        } else {
            s.forecast.clone()
        };
        c.label(line(3.), &forecast, font, p.ink);
        let advice = if stale {
            tr!("Нажмите F5 или включите автоопрос")
        } else if flag.is_none() && (1..12).contains(&s.consecutive) {
            if !self.app.tabs[self.app.current].monitor.enabled {
                tr!("Включите автоопрос для непрерывных замеров")
            } else if (t.span == 0 && t.interval >= 10) || (t.span == 1 && t.interval >= 30) {
                tr!("Выберите «Все» для анализа редких замеров")
            } else {
                tr!("Продолжайте автоопрос до 12 замеров подряд")
            }
        } else {
            &s.advice
        };
        c.label(line(4.), advice, font, p.fg);
    }

    fn correlations(&self, b: Rect, t: &Trends) {
        let (c, p) = (self.c, &self.p);
        let k = t.focus;
        c.fill(b, 19., p.card);
        let x = b.x + 13.;
        let end = b.x + b.w - 9.;
        let y = b.y + 7.;
        let row = (b.h - 14.) / 7.;
        let title = if b.w >= 338. {
            tr!("Корреляция Пирсона · от 8 пар")
        } else if b.w >= 274. {
            tr!("Корреляция · от 8 пар")
        } else {
            tr!("Связь · от 8 пар")
        };
        c.label(rect(x, y, b.w - 118., row), title, Font::Heavy, p.ink);
        let score = |y| rect(end - 91., y, 48., row);
        let count = |y| rect(end - 43., y, 43., row);
        c.center(score(y), "r", Font::Caption, p.sub);
        c.center(count(y), tr!("Пар"), Font::Caption, p.sub);
        let mut y = y;
        for (i, name) in NAMES.iter().enumerate() {
            if i == k {
                continue;
            }
            y += row;
            let pair = &t.analytics.pairs[k][i];
            let color = if pair.r.is_some_and(|r| r < 0.) {
                p.fg
            } else {
                p.green
            };
            let text = pair.r.map_or_else(|| "—".into(), |r| format!("{r:+.2}"));
            let font = if row >= 21. {
                Font::Heavy
            } else {
                Font::Caption
            };
            c.label(rect(x, y, 78., row), name, font, p.ink);
            c.center(
                score(y),
                &text,
                font,
                if pair.r.is_some() { color } else { p.sub },
            );
            c.center(count(y), &pair.n.to_string(), Font::Caption, p.sub);
            let w = (end - 96. - x - 78.) / 2.;
            let mid = x + 78. + w;
            let center = y + row / 2.;
            c.fill(rect(mid - w, center - 2., w * 2., 4.), 2., p.hover);
            if let Some(r) = pair.r {
                let delta = w * r as f32;
                c.fill(
                    rect(mid + delta.min(0.), center - 2., delta.abs(), 4.),
                    2.,
                    color,
                );
            }
            c.fill(rect(mid - 0.5, center - 4., 1., 8.), 0., p.sub);
        }
    }
}
