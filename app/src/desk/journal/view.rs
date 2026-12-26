use super::*;
use report::stamp;
use veyra_i18n::tr;

impl Frame<'_> {
    fn sheet(&self, width: f32, height: f32, panel: Panel) -> Rect {
        let w = width.min(self.d.width - 32.);
        let h = height.min(self.d.height - 32.);
        let b = rect((self.d.width - w) / 2., (self.d.height - h) / 2., w, h);
        let t = self.fade(Show(panel));
        self.c.transform(b, 0.97 + 0.03 * t, 10. * (1. - t));
        self.dialog_surface(b);
        self.bind(b, Surface);
        self.ib(b.x + w - 55., b.y + 15., Dismiss, "close");
        rect(b.x + 24., b.y + 18., w - 48., h - 36.)
    }

    pub(in crate::desk) fn archive_panel(&self) {
        let Some(s) = self.app.alerts.sheet.as_ref() else {
            return;
        };
        let b = self.sheet(1000., 710., Panel::Archive);
        let (c, p) = (self.c, &self.p);
        let end = b.x + b.w;
        let bottom = b.y + b.h;
        self.dialog_heading(
            rect(b.x, b.y - 7., 268., 46.),
            tr!("Архив мониторинга"),
            "history",
        );
        c.label(
            rect(b.x + 270., b.y, b.w - 327., 34.),
            &s.source.label,
            Font::Label,
            p.fg,
        );
        if s.managing {
            self.collector_panel(b);
            self.c.reset_transform();
            return;
        }
        let y = b.y + 52.;
        self.segments(
            rect(b.x, y, 349., 36.),
            &[tr!("Сутки"), tr!("Неделя"), tr!("30 дней")],
            s.period,
            |i| Journal(C::Period(i)),
        );
        self.small(
            rect(b.x + 366., y, b.w - 451., 36.),
            &format!("{}  —  {}   UTC", stamp(s.report.start), stamp(s.at)),
        );
        self.ib(end - 77., y, Journal(C::Refresh), "sync");
        self.ib(end - 36., y, Journal(C::Erase), "delete");
        self.segments(
            rect(b.x, y + 49., b.w, 35.),
            NAMES.as_slice(),
            s.metric,
            |i| Journal(C::Metric(i)),
        );
        let r = &s.report;
        let k = s.metric;
        let top = y + 100.;
        let g = rect(b.x, top, b.w, bottom - top - 109.);
        if s.error || s.pending.is_some() || r.total.count == 0 {
            c.fill(g, 26., p.high);
            let (msg, detail) = if s.error {
                (
                    tr!("Ошибка локального архива"),
                    tr!("Проверьте доступ к папке VeyShell и обновите данные"),
                )
            } else if s.pending.is_some() {
                (tr!("Читаем историю…"), "")
            } else {
                (
                    tr!("За этот период нет замеров"),
                    tr!("Включите запись и автоопрос в Обзоре. Для скоростей нужны два замера."),
                )
            };
            let mid = g.y + g.h * 0.5;
            c.center(rect(g.x, mid - 38., g.w, 36.), msg, Font::Title, p.ink);
            c.center(rect(g.x, mid + 4., g.w, 26.), detail, Font::Body, p.sub);
        } else {
            self.archive_chart(g, r, k);
            let info = if let Some(prev) = r.before {
                tr!(format!("Прошлый период   {}", value(k, Some(prev))))
            } else {
                tr!(format!("Последний замер   {}", stamp(r.last)))
            };
            c.label(
                rect(b.x, bottom - 98., b.w * 0.35, 31.),
                &info,
                Font::Heavy,
                p.sub,
            );
            c.center(
                rect(b.x + b.w * 0.325, bottom - 98., b.w * 0.35, 31.),
                &tr!(format!("Пик в интервале   {}", stamp(r.peak))),
                Font::Heavy,
                p.sub,
            );
            let tail = if k <= 2 {
                tr!(format!("Среднее от 90%   ·   {} интервалов", r.high))
            } else {
                tr!(format!("Последний замер   {}", stamp(r.last)))
            };
            c.label(
                rect(end - 241., bottom - 98., 241., 31.),
                &tail,
                Font::Heavy,
                p.sub,
            );
        }
        let on = self.d.notifications.recording;
        self.button(
            rect(b.x, bottom - 45., 195., 41.),
            Journal(C::Recording),
            if on {
                tr!("Запись включена")
            } else {
                tr!("Запись выключена")
            },
            if on { "check" } else { "" },
            on,
        );
        self.small(
            rect(b.x + 208., bottom - 45., b.w - 542., 41.),
            tr!("На этом ПК   ·   Все серверы"),
        );
        self.button(
            rect(end - 326., bottom - 45., 190., 41.),
            Journal(C::Manage),
            "24/7 · Telegram",
            "dns",
            false,
        );
        self.button(
            rect(end - 124., bottom - 45., 124., 41.),
            Dismiss,
            tr!("Готово"),
            "",
            false,
        );
        c.reset_transform();
    }

    fn archive_chart(&self, b: Rect, r: &Report, k: usize) {
        let (c, p) = (self.c, &self.p);
        let step = b.w / 5.;
        let unit = |v: f32| value(k, Some(v));
        for (i, (name, text)) in [
            (tr!("Среднее"), unit(r.total.avg as f32)),
            (tr!("P95 за 5 мин"), unit(r.p95)),
            (tr!("Минимум"), unit(r.total.min)),
            (tr!("Пик"), unit(r.total.max)),
            (tr!("Замеров"), r.total.count.to_string()),
        ]
        .iter()
        .enumerate()
        {
            let x = b.x + i as f32 * step;
            if i > 0 {
                c.fill(rect(x, b.y + 6., 1., 45.), 0., p.hover);
            }
            c.center(rect(x, b.y, step, 20.), name, Font::Caption, p.sub);
            c.center(
                rect(x, b.y + 21., step, 31.),
                text,
                Font::Title,
                if i == 0 { p.fg } else { p.ink },
            );
        }
        let y = b.y + 66.;
        c.fill(rect(b.x, y, b.w, b.h - 66.), 24., p.high);
        let area = rect(b.x + 94., y + 51., b.w - 118., b.h - 157.);
        let scale = if k <= 2 { 100. } else { r.total.max.max(1.) };
        let at = |v: f32| area.y + area.h * (1. - v / scale);
        for i in 0..=4 {
            let v = i as f32 * scale / 4.;
            c.line((area.x, at(v)), (area.x + area.w, at(v)), 1., p.hover);
            self.small(rect(b.x + 15., at(v) - 11., 77., 22.), &unit(v));
        }
        let pitch = area.w / r.bars.len() as f32;
        let mut last = None;
        let mut detail = None;
        for (i, v) in r.bars.iter().enumerate() {
            let a = Journal(C::Inspect(i));
            let x = area.x + i as f32 * pitch;
            self.bind(rect(x, area.y - 3., pitch, area.h + 6.), a);
            let mid = x + pitch * 0.5;
            if self.d.hover == Some(a) {
                c.line((mid, area.y), (mid, area.y + area.h), 1.2, p.sub);
                let mut text = format!("{} UTC", stamp(r.start + i as u64 * r.resolution));
                if v.count > 0 {
                    text += &tr!(format!(
                        "   ·   {} зам.   ·   {}   ·   {} — {}",
                        v.count,
                        unit(v.avg as f32),
                        unit(v.min),
                        unit(v.max)
                    ))
                } else {
                    text += tr!("   ·   Нет данных")
                }
                detail = Some(text)
            }
            if v.count == 0 {
                last = None;
                continue;
            }
            let point = (mid, at(v.avg as f32));
            let color = if k <= 2 && v.avg >= 90. {
                p.amber
            } else {
                p.fg
            };
            c.line(
                (mid, at(v.min)),
                (mid, at(v.max)),
                pitch.max(1.),
                mix(p.high, color, 0.34),
            );
            if let Some(prev) = last
                && v.complete
            {
                c.line(prev, point, 2., color);
            } else {
                c.dot(mid, point.1, 2.4, color);
            }
            last = v.complete.then_some(point);
        }
        let caption=detail.unwrap_or_else(||tr!(format!("Среднее и диапазон   ·   шаг {} мин   ·   есть данные за {} из {} интервалов по 5 мин",r.resolution/60_000,r.total.slots,r.slots)));
        c.label(
            rect(b.x + 18., y + 6., b.w - 36., 30.),
            &caption,
            Font::Heavy,
            p.ink,
        );
        for i in 0..=4 {
            let ms = r.start + r.resolution * (r.bars.len() as u64 - 1) * i / 4;
            c.center(
                rect(
                    area.x + area.w * i as f32 * 0.25 - 59. - if i == 4 { 31. } else { 0. },
                    area.y + area.h + 9.,
                    118.,
                    25.,
                ),
                &stamp(ms),
                Font::Caption,
                p.sub,
            );
        }
    }

    pub(in crate::desk) fn alert_banner(&self) {
        let a = &self.app.alerts;
        if !a.banner {
            return;
        }
        let Some(e) = a.events.front() else { return };
        let (c, p) = (self.c, &self.p);
        let x = self.d.width - 435.;
        let r = rect(x, 68., 415., 80.);
        c.fill(r, 24., p.sel);
        c.symbol("notifications", rect(x + 11., 88., 38., 38.), 25., p.fg);
        c.label(
            rect(x + 55., 78., 300., 26.),
            &e.source.label,
            Font::Heavy,
            p.fg,
        );
        c.label(rect(x + 55., 105., 346., 25.), &e.title, Font::Body, p.ink);
        self.bind(r, Show(Panel::Events));
        self.ib(x + 369., 74., Journal(C::Hide), "close")
    }

    pub(in crate::desk) fn alert_panel(&self) {
        let b = self.sheet(662., 661., Panel::Events);
        let (a, c, p) = (&self.app.alerts, self.c, &self.p);
        self.dialog_heading(
            rect(b.x, b.y - 7., b.w - 50., 46.),
            tr!("Уведомления"),
            "notifications",
        );
        self.segments(
            rect(b.x, b.y + 50., b.w, 38.),
            &[
                tr!("Выключены"),
                tr!("В VeyShell"),
                tr!("VeyShell и Windows"),
            ],
            self.d.notifications.mode as usize,
            |i| Journal(C::Mode(i)),
        );
        let hint = if a.failed {
            tr!("Не удалось записать часть истории. Проверьте доступ к диску.")
        } else if self.d.notifications.mode == Mode::Windows {
            tr!("Windows показывает имя сервера и метрику, в том числе на экране блокировки.")
        } else {
            tr!("Правила для каждого сервера — в Обзоре → 24/7 · Telegram.")
        };
        c.label(
            rect(b.x, b.y + 93., b.w, 34.),
            hint,
            Font::Caption,
            if a.failed { p.error } else { p.sub },
        );
        let y = b.y + 138.;
        let h = b.h - 201.;
        let row = h / PAGE as f32;
        if a.events.is_empty() {
            c.fill(rect(b.x, y, b.w, h), 26., p.high);
            c.center(
                rect(b.x, y + h / 2. - 35., b.w, 32.),
                tr!("Пока нет событий"),
                Font::Title,
                p.ink,
            );
            c.center(
                rect(b.x, y + h / 2. + 2., b.w, 26.),
                tr!("Для наблюдения включите автоопрос в Обзоре"),
                Font::Body,
                p.sub,
            );
        }
        for (i, e) in a.events.iter().enumerate().skip(a.offset).take(PAGE) {
            let r = rect(b.x, y + row * (i - a.offset) as f32, b.w, row - 3.);
            let act = Journal(C::Entry(i));
            c.fill(
                r,
                14.,
                if self.d.hover == Some(act) {
                    p.hover
                } else {
                    p.high
                },
            );
            c.label(
                rect(r.x + 15., r.y + 4., r.w - 230., 25.),
                &e.source.label,
                Font::Heavy,
                p.fg,
            );
            self.small(
                rect(r.x + r.w - 170., r.y + 4., 145., 25.),
                &format!("{} UTC", stamp(e.ms)),
            );
            c.label(
                rect(r.x + 15., r.y + 28., r.w - 64., 23.),
                &e.title,
                Font::Body,
                p.ink,
            );
            c.symbol(
                "chevron_right",
                rect(r.x + r.w - 40., r.y + 22., 27., 26.),
                19.,
                p.sub,
            );
            self.bind(r, act);
        }
        let bottom = b.y + b.h - 44.;
        if !a.events.is_empty() {
            self.button(
                rect(b.x, bottom, 122., 40.),
                Journal(C::Clear),
                tr!("Очистить"),
                "",
                false,
            );
            if a.offset > 0 {
                self.ib(
                    b.x + 145.,
                    bottom,
                    Journal(C::Scroll(-(PAGE as isize))),
                    "chevron_left",
                );
            }
            self.small(
                rect(b.x + 195., bottom, 140., 40.),
                &tr!(format!(
                    "{}–{} из {}",
                    a.offset + 1,
                    (a.offset + PAGE).min(a.events.len()),
                    a.events.len()
                )),
            );
            if a.offset + PAGE < a.events.len() {
                self.ib(
                    b.x + 329.,
                    bottom,
                    Journal(C::Scroll(PAGE as isize)),
                    "chevron_right",
                );
            }
        }
        self.button(
            rect(b.x + b.w - 128., bottom, 128., 40.),
            Dismiss,
            tr!("Готово"),
            "check",
            true,
        );
        c.reset_transform();
    }
}
