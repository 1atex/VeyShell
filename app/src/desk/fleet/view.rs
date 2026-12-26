use super::{Command as A, *};
use folders::Row as Item;
use veyra_i18n::tr;

impl Frame<'_> {
    pub(in crate::desk) fn fleet_panel(&self) {
        let (c, d) = (self.c, self.d);
        let s = &d.fleet;
        let report = !s.report.is_empty();
        let w = (d.width - 40.).min(if report { 924. } else { 820. });
        let h = (d.height - 32.).min(if report { 700. } else { 664. });
        let r = rect((d.width - w) / 2., (d.height - h) / 2., w, h);
        let (x, y, right) = (r.x + 24., r.y, r.x + w - 24.);
        let busy = s.pending.is_some();
        let pitch = (h - 292.) / PAGE as f32;
        c.transform(r, 0.97 + 0.03 * self.fade(Show(Panel::Fleet)), 0.);
        self.dialog_surface(r);
        self.bind(r, Surface);
        self.dialog_heading(
            rect(x, y + 9., 364., 46.),
            if s.answer.as_ref().is_some_and(|a| a.active) {
                tr!("Анализ ИИ")
            } else if report {
                tr!("Сводка по серверам")
            } else {
                tr!("Выбор серверов")
            },
            "equalizer",
        );
        self.ib(right - 31., y + 14., Dismiss, "close");
        if !report && !busy {
            self.segments(
                rect(right - 346., y + 15., 294., 36.),
                &[tr!("Час"), tr!("Сутки"), tr!("Неделя")],
                s.period,
                FleetHours,
            );
        } else {
            self.small(
                rect(right - 354., y + 16., 314., 36.),
                &tr!(format!(
                    "{} UTC  ·  {} ч  ·  Хосты {}",
                    journal::fleet_stamp(s.taken),
                    PERIODS[s.period],
                    s.selected.len()
                )),
            );
        }
        if report {
            self.fleet_dashboard(r);
        } else {
            self.fleet_picker(r, pitch, busy);
        }
        if busy {
            self.bind(r, Surface);
            if let Some(progress) = &s.progress
                && !progress.stop.load(Ordering::Relaxed)
            {
                self.text_button(
                    rect(right - 160., y + h - 63., 160., 42.),
                    Digest(A::Stop),
                    tr!("Остановить"),
                    "close",
                );
            }
            self.ib(right - 31., y + 14., Dismiss, "close");
        }
        c.reset_transform();
    }

    fn fleet_picker(&self, r: Rect, pitch: f32, busy: bool) {
        let (c, p, d) = (self.c, &self.p, self.d);
        let s = &d.fleet;
        let (x, y, right, h) = (r.x + 24., r.y, r.x + r.w - 24., r.h);
        let inner = r.w - 48.;
        let visible = s.visible(d);
        let total = visible.len();
        let q = rect(x, y + 64., inner - 281., 42.);
        c.fill(q, 20., p.high);
        c.symbol("search", rect(x + 5., q.y, 36., q.h), 19., p.sub);
        self.text(
            rect(x + 42., q.y, q.w - 87., 42.),
            if s.query.is_empty() {
                tr!("Введите имя, адрес или папку")
            } else {
                &s.query
            },
        );
        if !s.query.is_empty() {
            self.ib(q.x + q.w - 42., q.y + 3., Digest(A::Clear), "close");
        }
        self.button(
            rect(right - 272., q.y, 139., 42.),
            Digest(A::All(true)),
            tr!("Вся книга"),
            "dns",
            false,
        );
        self.button(
            rect(right - 126., q.y, 126., 42.),
            Digest(A::All(false)),
            tr!("Снять все"),
            "",
            false,
        );
        self.small(rect(x,y+110.,inner,30.),tr!("Папка включает вложенные серверы, даже скрытые поиском. Выбор сохраняется при фильтрации."));
        for i in 0..PAGE {
            let n = s.offset + i;
            if n >= total {
                break;
            }
            let row = rect(x, y + 143. + pitch * i as f32, inner, pitch - 3.);
            let cy = row.y + row.h / 2.;
            let (cmd, title, sub, selected, partial, icon) = match visible[n] {
                Item::Folder { id, count } => {
                    let path = d.directory.path(id);
                    let marked = s
                        .selected
                        .iter()
                        .filter(|&&ix| folders::under(d.directory.group(ix), path))
                        .count();
                    (
                        A::Group(id),
                        path,
                        format!("{marked} / {count}"),
                        marked == count,
                        marked > 0,
                        "folder_open",
                    )
                }
                Item::Host { index, .. } => {
                    let host = &d.saved[index];
                    (
                        A::Toggle(index),
                        host.name.as_str(),
                        format!("{}  ·  {}", d.directory.group(index), host.address()),
                        s.selected.contains(&index),
                        false,
                        "dns",
                    )
                }
            };
            let a = Digest(cmd);
            c.fill(
                row,
                12.,
                if d.hover == Some(a) {
                    p.hover
                } else if selected {
                    p.sel
                } else if matches!(cmd, A::Group(_)) {
                    p.high
                } else {
                    p.base
                },
            );
            let mark = rect(x + 14., cy - 10., 20., 20.);
            c.fill(mark, 6., if selected || partial { p.fg } else { p.sub });
            if selected {
                c.symbol("check", mark, 16., p.on);
            } else if partial {
                c.fill(mark.inset(6.), 2., p.on);
            } else {
                c.fill(mark.inset(1.5), 5., p.card);
            }
            c.symbol(icon, rect(x + 43., row.y, 32., row.h), 18., p.sub);
            let name_w = if matches!(cmd, A::Group(_)) {
                inner - 188.
            } else {
                inner * 0.34
            };
            c.label(
                rect(x + 82., row.y, name_w, row.h),
                title,
                Font::Heavy,
                p.ink,
            );
            self.small(
                rect(x + 90. + name_w, row.y, inner - name_w - 104., row.h),
                &sub,
            );
            self.bind(row, a)
        }
        if total == 0 {
            c.center(
                rect(x, y + 143., inner, h - 292.),
                tr!("Серверов не найдено"),
                Font::Label,
                p.sub,
            );
        }
        let footer = y + h - 145.;
        if s.offset > 0 {
            self.ib(x, footer, Digest(A::Scroll(-(PAGE as i32))), "arrow_upward");
        }
        if s.offset + PAGE < total {
            self.ib(
                right - 36.,
                footer,
                Digest(A::Scroll(PAGE as i32)),
                "keyboard_arrow_down",
            );
        }
        c.center(
            rect(x + 55., footer, inner - 110., 36.),
            &tr!(format!(
                "{}–{} / {}    ·    Выбрано {}",
                (s.offset + 1).min(total),
                (s.offset + PAGE).min(total),
                total,
                s.selected.len()
            )),
            Font::Caption,
            p.sub,
        );
        let status;
        let message = if !s.error.is_empty() {
            &s.error
        } else if let Some(progress) = &s.progress {
            status = tr!(format!(
                "{}  ·  {} из {}",
                if progress.stop.load(Ordering::Relaxed) {
                    "Останавливаю сбор…"
                } else {
                    "Собираю метрики по SSH…"
                },
                progress.done.load(Ordering::Relaxed),
                s.selected.len()
            ));
            &status
        } else if busy {
            tr!("Читаю локальную историю…")
        } else {
            tr!(
                "Сбор по SSH. Открытые сеансы сохранятся, временные закроются. ИИ — после подтверждения."
            )
        };
        c.label(
            rect(x, footer + 36., inner, 32.),
            message,
            Font::Caption,
            if s.error.is_empty() { p.sub } else { p.amber },
        );
        let bottom = y + h - 63.;
        if !busy {
            if !s.selected.is_empty() {
                self.text_button(
                    rect(x, bottom, 170., 42.),
                    Digest(A::Archive),
                    tr!("Из архива"),
                    "history",
                );
                self.button(
                    rect(right - 227., bottom, 227., 42.),
                    Digest(A::Collect),
                    tr!("Собрать сводку"),
                    "equalizer",
                    true,
                );
            } else {
                self.small(
                    rect(x, bottom, inner, 42.),
                    tr!("Выберите хотя бы один сервер."),
                );
            }
        }
    }
}
