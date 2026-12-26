use super::{
    Command as A,
    insights::{Insights, LINES},
    *,
};
use veyra_i18n::tr;

static LABELS: veyra_i18n::Pair<[&str; 5]> = veyra_i18n::pair!([
    "Проверить",
    "Восстановлено",
    "Устарело",
    "Мало данных",
    "Без тревог",
]);
const ICONS: [&str; 5] = ["error", "replay", "history", "help", "check_circle"];

impl Frame<'_> {
    fn fleet_color(&self, index: usize) -> u32 {
        let p = &self.p;
        [p.error, p.sky, p.amber, p.sub, p.green][index]
    }

    fn fleet_filters(&self, area: Rect, analysis: bool) {
        let (c, p, d) = (self.c, &self.p, self.d);
        let mut counts = [0usize; 5];
        for row in &d.fleet.report {
            counts[priority(row.status)] += 1;
        }
        let stride = (area.w + 6.) / 5.;
        for (i, count) in counts.into_iter().enumerate() {
            let item = rect(area.x + i as f32 * stride, area.y, stride - 6., area.h);
            let action = Digest(A::Filter(i));
            let active = !analysis && d.fleet.filter == Some(i);
            let color = if count == 0 {
                p.sub
            } else {
                self.fleet_color(i)
            };
            let hover = count > 0 && d.hover == Some(action);
            let bg = if active {
                color
            } else if hover {
                p.hover
            } else {
                mix(p.high, color, if count == 0 { 0. } else { 0.085 })
            };
            let fg = if active { p.card } else { color };
            let radius = if active { 28. } else { 17. };
            c.fill(item, radius, bg);
            let symbol = rect(item.x + 13., item.y + 9., 30., 30.);
            if count > 0 {
                c.shape(symbol, 0, 3, self.fade(action), mix(bg, fg, 0.14));
                self.bind(item, action);
            }
            c.symbol(if active { "check" } else { ICONS[i] }, symbol, 19., fg);
            c.label(
                rect(item.x + 49., item.y + 5., item.w - 58., 36.),
                &count.to_string(),
                Font::Heading,
                fg,
            );
            c.label(
                rect(item.x + 17., item.y + 38., item.w - 24., 24.),
                LABELS[i],
                Font::Heavy,
                if !active && count > 0 { p.ink } else { fg },
            );
        }
    }

    fn fleet_rows(&self, area: Rect) {
        let (c, p, d) = (self.c, &self.p, self.d);
        let s = &d.fleet;
        let range = s.range();
        let stride = area.h / PAGE as f32;
        let right = area.x + area.w;
        let metrics = right - 415.;
        self.small(
            rect(area.x + 17., area.y - 32., metrics - area.x - 20., 32.),
            tr!("Сервер  ·  последние замеры за период"),
        );
        for (j, label) in ["CPU", tr!("ОЗУ"), tr!("Диск"), tr!("Состояние")]
            .iter()
            .enumerate()
        {
            c.center(
                rect(
                    metrics + j as f32 * 89.,
                    area.y - 32.,
                    if j == 3 { 119. } else { 89. },
                    32.,
                ),
                label,
                Font::Caption,
                p.sub,
            );
        }
        let shown = range.len().saturating_sub(s.offset).min(PAGE);
        for i in 0..shown {
            let index = range.start + s.offset + i;
            let v = &s.report[index];
            let Some(host) = d.saved.get(v.id - 1) else {
                continue;
            };
            let row = rect(area.x, area.y + stride * i as f32, area.w, stride - 3.);
            let action = Digest(A::Detail(index));
            let center = row.y + row.h * 0.5;
            let kind = priority(v.status);
            let color = self.fleet_color(kind);
            let muted =
                matches!(v.status, Status::Unknown | Status::Stale) && v.ssh() != Some(true);
            let hover = d.hover == Some(action);
            c.stacked(
                row,
                if i == 0 { 19. } else { 6. },
                if i + 1 == shown { 19. } else { 6. },
                if hover { p.hover } else { p.high },
            );
            c.center(
                rect(row.x + 6., row.y, 52., row.h),
                &format!("S{}", v.id),
                Font::SmallMono,
                p.sub,
            );
            let left = row.x + 64.;
            let width = metrics - left;
            c.label(
                rect(left, center - 21., width, 23.),
                &host.name,
                Font::Label,
                p.ink,
            );
            self.small(rect(left, center, width, 20.), &v.detail);
            let visible = if v.ssh() == Some(false) {
                [None; 3]
            } else {
                v.latest()
            };
            for (j, value) in visible.into_iter().enumerate() {
                let x = metrics + j as f32 * 89.;
                let Some(percent) = value else {
                    c.center(rect(x, row.y, 89., row.h), "—", Font::Body, p.sub);
                    continue;
                };
                let tint = if muted { p.sub } else { p.fg };
                c.center(
                    rect(x, center - 16., 89., 22.),
                    &format!("{percent}%"),
                    Font::Heavy,
                    if muted { p.sub } else { p.ink },
                );
                let mut bar = rect(x + 14., center + 9., 61., 4.);
                c.fill(bar, 2., mix(p.high, tint, 0.22));
                if percent > 0 {
                    bar.w = (bar.w * f32::from(percent.min(100)) / 100.).max(2.);
                    c.fill(bar, 2., tint);
                }
            }
            let pill = rect(right - 148., center - 14., 119., 28.);
            c.fill(pill, 14., mix(p.high, color, 0.1));
            c.center(pill, LABELS[kind], Font::Caption, color);
            c.symbol(
                "chevron_right",
                rect(right - 29., row.y, 25., row.h),
                17.,
                p.sub,
            );
            self.bind(row, action);
        }
    }

    fn fleet_insights(&self, area: Rect, answer: &Insights) {
        let (c, p, d) = (self.c, &self.p, self.d);
        self.small(rect(area.x, area.y - 32., area.w, 32.), tr!("Вся выборка  ·  имена добавлены на этом ПК. Нажмите на карточку одного сервера, чтобы открыть замеры."));
        let pitch = area.h / LINES as f32;
        let end = answer.offset + LINES;
        for card in &answer.cards {
            let first = card.start.max(answer.offset);
            let last = (card.start + card.lines.len()).min(end);
            if first >= last {
                continue;
            }
            let y = area.y + (first - answer.offset) as f32 * pitch;
            let height = (last - first) as f32 * pitch;
            let pad = ((area.y + area.h - y - height) * 0.5).clamp(0., 8.);
            let tile = rect(area.x, y, area.w - 10., height + 2. * pad);
            let (icon, tint, hover) = if let Some(index) = card.target {
                let i = priority(d.fleet.report[index].status);
                let action = Digest(A::Detail(index));
                self.bind(tile, action);
                c.fill(
                    tile,
                    16.,
                    if d.hover == Some(action) {
                        p.hover
                    } else {
                        p.high
                    },
                );
                c.symbol(
                    "chevron_right",
                    rect(tile.x + tile.w - 35., tile.y, 30., tile.h),
                    18.,
                    p.sub,
                );
                (ICONS[i], self.fleet_color(i), d.hover == Some(action))
            } else {
                c.fill(tile, 16., mix(p.high, p.fg, 0.055));
                ("neurology", p.fg, false)
            };
            let mark = rect(
                tile.x + 12.,
                tile.y + (tile.h - 32.).max(0.) * 0.5,
                32.,
                tile.h.min(32.),
            );
            c.shape(
                mark,
                3,
                3,
                1.,
                mix(p.high, tint, if hover { 0.24 } else { 0.13 }),
            );
            c.symbol(icon, mark, 18., tint);
            for n in first..last {
                let i = n - card.start;
                let label = rect(
                    tile.x + 56.,
                    y + pad + pitch * (n - first) as f32,
                    tile.w - 94.,
                    pitch,
                );
                c.label(
                    label,
                    &card.lines[i],
                    Font::Body,
                    if i < card.heading { tint } else { p.ink },
                );
            }
        }
        if answer.total > LINES {
            let track = rect(area.x + area.w - 5., area.y, 5., area.h);
            let h = (track.h * LINES as f32 / answer.total as f32).max(23.);
            let y = track.y + (track.h - h) * answer.offset as f32 / (answer.total - LINES) as f32;
            c.fill(track, 2.5, p.high);
            c.fill(rect(track.x, y, track.w, h), 2.5, p.fg);
        }
    }

    pub(super) fn fleet_dashboard(&self, r: Rect) {
        let (c, p, s) = (self.c, &self.p, &self.d.fleet);
        let x = r.x + 24.;
        let w = r.w - 48.;
        let right = x + w;
        let answer = s.answer.as_ref().filter(|a| a.active);
        self.fleet_filters(rect(x, r.y + 63., w, 69.), answer.is_some());
        let area = rect(x, r.y + 165., w, r.h - 274.);
        let y = r.y + r.h - 104.;
        let measured = s.report.iter().any(Row::measured);
        let (offset, page, total) = if let Some(a) = answer {
            self.fleet_insights(area, a);
            (a.offset, LINES, a.total)
        } else {
            self.fleet_rows(area);
            (s.offset, PAGE, s.range().len())
        };
        let stale = s.stale(journal::now());
        let message = if !s.error.is_empty() {
            &s.error
        } else if s.pending.is_some() {
            tr!("Жду ответ модели…")
        } else if stale {
            tr!("Сводка устарела. Обновите замеры.")
        } else if let Some(a) = answer {
            match a.copied {
                Some(true) => tr!("Исходный ответ скопирован без локальных имён."),
                Some(false) => tr!("Не удалось скопировать ответ."),
                None => {
                    tr!(
                        "Сверяйте выводы ИИ с замерами. В буфер попадёт исходный ответ без локальных имён."
                    )
                }
            }
        } else if !measured {
            tr!("Нет свежих замеров. Проверьте вход по SSH или откройте архив.")
        } else if s.filter.is_some() {
            tr!("Снова нажмите на выбранный статус, чтобы показать все серверы.")
        } else if s.answer.is_some() {
            tr!("Нажмите на сервер для просмотра замеров. ИИ учитывает всю выборку.")
        } else {
            tr!("ИИ получит агрегаты всех выбранных серверов без имён и IP после проверки запроса.")
        };
        c.label(
            rect(x, y, w - 178., 36.),
            message,
            Font::Caption,
            if stale || !s.error.is_empty() {
                p.amber
            } else {
                p.sub
            },
        );
        if s.pending.is_some() {
            return;
        }
        if total > page {
            if offset > 0 {
                self.ib(
                    right - 175.,
                    y,
                    Digest(A::Scroll(-(PAGE as i32))),
                    "arrow_upward",
                );
            }
            if offset + page < total {
                self.ib(
                    right - 36.,
                    y,
                    Digest(A::Scroll(PAGE as i32)),
                    "keyboard_arrow_down",
                );
            }
            let counter = if answer.is_some() {
                "↑ ↓ · PgUp / PgDn".into()
            } else {
                format!("{}–{} / {}", offset + 1, (offset + page).min(total), total)
            };
            c.center(
                rect(right - 139., y, 103., 36.),
                &counter,
                Font::Caption,
                p.sub,
            );
        }
        let bottom = y + 42.;
        self.button(
            rect(x, bottom, 144., 42.),
            Digest(A::Back),
            tr!("Изменить"),
            "edit",
            false,
        );
        self.text_button(
            rect(x + 154., bottom, 158., 42.),
            Digest(A::Collect),
            tr!("Обновить SSH"),
            "sync",
        );
        let primary = rect(right - 217., bottom, 217., 42.);
        if answer.is_some() {
            self.text_button(
                rect(right - 426., bottom, 197., 42.),
                Digest(A::CopyAnswer),
                tr!("Копировать ответ"),
                "content_copy",
            );
            self.button(primary, Digest(A::Answer), tr!("К серверам"), "dns", true);
        } else if s.answer.is_some() {
            self.button(
                primary,
                Digest(A::Answer),
                tr!("Анализ ИИ"),
                "neurology",
                true,
            );
        } else if measured {
            self.button(
                primary,
                Digest(A::Review),
                tr!("Проверить запрос ИИ"),
                "neurology",
                true,
            );
        }
    }
}
