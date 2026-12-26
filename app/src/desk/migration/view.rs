use super::*;
use veyra_i18n::tr;
impl Frame<'_> {
    pub(in crate::desk) fn migration_panel(&self) {
        let Some(m) = self.app.migration.as_ref() else {
            return;
        };
        let (c, p) = (self.c, &self.p);
        let width = (self.d.width - 26.).min(854.);
        let height = (self.d.height - 28.).min(700.);
        let x = (self.d.width - width) / 2.;
        let y = (self.d.height - height) / 2.;
        let left = x + 24.;
        let right = x + width - 24.;
        let bottom = y + height;
        let sheet = rect(x, y, width, height);
        c.transform(sheet, 0.96 + 0.04 * self.fade(Show(Panel::Migration)), 0.);
        self.dialog_surface(sheet);
        self.bind(sheet, Surface);
        self.dialog_header(
            rect(left, y + 8., width - 48., 46.),
            &tr!(format!("Миграция  ·  {}", m.origin)),
            "download",
        );
        let stage = match m.stage {
            Stage::Review => 1,
            Stage::Access => 2,
            Stage::Report => 3,
        };
        let slot = (width - 48.) / 4.;
        for (i, name) in [tr!("Источник"), tr!("Профили"), tr!("Доступ"), tr!("Итоги")]
            .into_iter()
            .enumerate()
        {
            let r = rect(left + i as f32 * slot, y + 63., slot - 3., 34.);
            let active = i == stage;
            c.fill(
                r,
                if active { 17. } else { 9. },
                if active {
                    p.fg
                } else if i < stage {
                    p.sel
                } else {
                    p.high
                },
            );
            c.center(
                r,
                &format!("{}  {name}", i + 1),
                Font::Heavy,
                if active {
                    p.on
                } else if i < stage {
                    p.fg
                } else {
                    p.sub
                },
            );
        }
        let count = m.rows.iter().filter(|r| r.included).count();
        let added = m
            .rows
            .iter()
            .filter(|r| r.included && r.kind.adds())
            .count();
        let selected = m.rows.iter().filter(|r| r.selected).count();
        let marked = m.checked().count();
        let ready = m
            .rows
            .iter()
            .filter(|r| r.included && r.access.ready())
            .count();
        let conflicts = m
            .rows
            .iter()
            .filter(|r| matches!(r.kind, Kind::Conflict | Kind::Renamed))
            .count();
        let note = match m.stage {
            Stage::Review => tr!(format!(
                "Всего {}   ·   Выбрано {selected}   ·   Конфликтов {conflicts}   ·   Пропущено при разборе {}",
                m.rows.len(),
                m.data.skipped
            )),
            Stage::Access if m.check.is_some() => {
                tr!("Проверяем локальные настройки входа…").to_owned()
            }
            Stage::Access => tr!(format!(
                "Учтено {count}   ·   Доступ настроен у {ready}   ·   Выбрано для настройки {marked}"
            )),
            Stage::Report => tr!(format!(
                "Добавлено {added}   ·   Уже было {}   ·   С доступом {ready}   ·   Проверить {}",
                count - added,
                count - ready
            )),
        };
        self.text(rect(left, y + 103., width - 185., 34.), &note);
        if !m.data.issues.is_empty() {
            self.button(
                rect(right - 128., y + 105., 128., 31.),
                Migrate(A::Details),
                tr!("Разбор файла"),
                "",
                false,
            );
        }
        let fy = y + 146.;
        let filter = if let Some(hint) = &m.hint {
            tail(hint, 21)
        } else if m.query.is_empty() {
            tr!("Найти профиль").into()
        } else {
            tail(&m.query, 21)
        };
        self.button(
            rect(left, fy, 212., 36.),
            Migrate(A::Filter),
            &filter,
            "search",
            false,
        );
        self.button(
            rect(left + 221., fy, 153., 36.),
            Migrate(A::Attention),
            if m.saved() {
                tr!("Нужна проверка")
            } else {
                tr!("Спорные записи")
            },
            "",
            m.attention,
        );
        if m.attention || m.hint.is_some() || !m.query.is_empty() {
            self.button(
                rect(left + 382., fy, 95., 36.),
                Migrate(A::Clear),
                tr!("Сбросить"),
                "",
                false,
            );
        }
        if m.stage != Stage::Report {
            let all = m
                .visible
                .iter()
                .filter(|&&i| m.rows[i].selectable(m.saved()))
                .count()
                == marked;
            self.button(
                rect(right - 200., fy, 200., 36.),
                Migrate(A::All),
                if all {
                    tr!("Снять в фильтре")
                } else {
                    tr!("Выбрать в фильтре")
                },
                "check",
                false,
            );
        }
        let capacity = ((height - 377.) / 50.).floor().max(1.) as usize;
        let end = (m.offset + capacity).min(m.visible.len());
        if m.visible.is_empty() {
            c.center(
                rect(left, fy + 67., right - left, 65.),
                if m.rows.is_empty() {
                    tr!("Нет поддерживаемых записей SSH. Проверьте источник.")
                } else {
                    tr!("Нет совпадений. Измените фильтр.")
                },
                Font::Body,
                p.sub,
            );
        }
        for (line, &i) in m.visible[m.offset..end].iter().enumerate() {
            let r = &m.rows[i];
            let profile = &r.profile;
            let row = rect(left, y + 195. + 50. * line as f32, right - left, 47.);
            let action = Migrate(A::Pick(i));
            let select = r.selectable(m.saved()) && m.stage != Stage::Report;
            let active = select && r.selected;
            c.fill(
                row,
                if active { 16. } else { 10. },
                if select && self.d.hover == Some(action) {
                    p.hover
                } else if active {
                    p.sel
                } else {
                    p.high
                },
            );
            if select {
                self.bind(row, action);
            }
            let badge = rect(left + 9., row.y + 10., 27., 27.);
            c.fill(
                badge,
                if active { 13. } else { 8. },
                if active { p.fg } else { p.card },
            );
            if active {
                c.symbol("check", badge, 17., p.on)
            } else if !select {
                c.symbol(
                    if r.access.ready() { "check" } else { "dns" },
                    badge,
                    16.,
                    p.sub,
                )
            }
            let title_w = (row.w * 0.31).min(250.);
            c.label(
                rect(left + 46., row.y + 2., title_w, 24.),
                &profile.name,
                Font::Heavy,
                p.ink,
            );
            self.small(rect(left + 46., row.y + 23., title_w, 22.), &profile.group);
            let start = left + 48. + title_w;
            let hint = m.data.keys.get(i).and_then(Option::as_ref);
            let available = right - start - 186.;
            let height = if hint.is_some() { 25. } else { 47. };
            let endpoint = profile.endpoint();
            let (address, port) = endpoint.rsplit_once(':').unwrap();
            let width = available - 54.;
            c.label(
                rect(start, row.y, width, height),
                &short_address(address, width),
                Font::SmallMono,
                p.ink,
            );
            c.label(
                rect(start + width + 6., row.y, 48., height),
                &format!(":{port}"),
                Font::SmallMono,
                p.ink,
            );
            if let Some(hint) = hint {
                let target = rect(start, row.y + 23., available, 22.);
                c.label(
                    target,
                    &tr!(format!("Ключ · {}", tail(hint, 29))),
                    Font::Caption,
                    p.fg,
                );
                self.bind(target, Migrate(A::Hint(i)));
            }
            c.label(
                rect(right - 177., row.y, 171., 47.),
                r.status(m.saved()),
                Font::Heavy,
                if r.access.ready() {
                    p.green
                } else if active {
                    p.fg
                } else {
                    p.sub
                },
            );
        }
        let line = bottom - 178.;
        let n = if end == 0 { 0 } else { m.offset + 1 };
        self.small(
            rect(left, line, 210., 34.),
            &tr!(format!("{n}–{end} из {}", m.visible.len())),
        );
        if m.offset > 0 {
            self.ib(
                right - 80.,
                line - 2.,
                Migrate(A::Scroll(-(capacity as isize))),
                "arrow_upward",
            )
        }
        if end < m.visible.len() {
            self.ib(
                right - 36.,
                line - 2.,
                Migrate(A::Scroll(capacity as isize)),
                "keyboard_arrow_down",
            )
        }
        let yb = bottom - 131.;
        let foot = bottom - 62.;
        match m.stage {
            Stage::Review => {
                self.button(
                    rect(left, yb, 202., 38.),
                    Migrate(A::Login),
                    if m.login.is_empty() {
                        tr!("Заполнить логины")
                    } else {
                        tr!("Изменить логин")
                    },
                    "",
                    false,
                );
                self.button(
                    rect(left + 210., yb, 251., 38.),
                    Migrate(A::Rename),
                    if m.rename {
                        tr!("Конфликты · добавить (2)")
                    } else {
                        tr!("Конфликты · пропустить")
                    },
                    "",
                    m.rename,
                );
                self.small(rect(left,yb+39.,right-left,23.),tr!("Сохранится весь выбор, включая скрытые строки. Существующие профили останутся без изменений."));
                self.button(
                    rect(left, foot, 132., 41.),
                    Migrate(A::Return),
                    tr!("К источнику"),
                    "",
                    false,
                );
                self.button(
                    rect(left + 143., foot, 206., 41.),
                    Migrate(A::SaveReport),
                    tr!("Сохранить сводку"),
                    "download",
                    false,
                );
                self.button(
                    rect(right - 210., foot, 210., 41.),
                    Migrate(A::Commit),
                    tr!("Сохранить выбор"),
                    "check",
                    true,
                );
            }
            Stage::Access => {
                if m.check.is_none() {
                    let login = m.visible.iter().any(|&i| m.rows[i].access == Access::Login);
                    let step = (right - left + 6.) / if login { 5. } else { 4. };
                    for (n, (a, label)) in [
                        (A::Password, tr!("Общий пароль")),
                        (A::Csv, tr!("Импорт паролей")),
                        (A::Template, tr!("Шаблон CSV")),
                        (A::Key, tr!("Ключ SSH")),
                        (A::Fill, tr!("Логины")),
                    ]
                    .into_iter()
                    .take(if login { 5 } else { 4 })
                    .enumerate()
                    {
                        self.button(
                            rect(left + n as f32 * step, yb, step - 6., 38.),
                            Migrate(a),
                            label,
                            "",
                            false,
                        );
                    }
                }
                self.small(rect(left,yb+39.,right-left,23.),tr!("Доступ получат отмеченные профили в фильтре. Нажмите путь ключа для отбора по нему."));
                self.button(
                    rect(left, foot, 142., 41.),
                    Migrate(A::Exit),
                    tr!("Закрыть"),
                    "",
                    false,
                );
                if m.check.is_none() {
                    if m.data.keys.iter().any(Option::is_some) {
                        self.button(
                            rect(left + 154., foot, 164., 41.),
                            Migrate(A::FindKeys(false)),
                            tr!("Найти ключи"),
                            "key",
                            false,
                        );
                        self.button(
                            rect(left + 328., foot, 147., 41.),
                            Migrate(A::FindKeys(true)),
                            tr!("Из папки…"),
                            "folder",
                            false,
                        );
                    }
                    self.button(
                        rect(right - 193., foot, 193., 41.),
                        Migrate(A::Report),
                        tr!("Показать итоги"),
                        "check",
                        true,
                    )
                }
            }
            Stage::Report => {
                self.text(
                    rect(left, yb, right - left, 30.),
                    &tr!(format!(
                        "Без переноса · {}   Включая ошибки разбора · {}",
                        m.rows.len() + m.data.skipped - count,
                        m.data.skipped
                    )),
                );
                self.small(
                    rect(left, yb + 33., right - left, 26.),
                    tr!(
                        "Статус отражает сохранённые данные Windows. Вход на серверы не проверялся."
                    ),
                );
                self.button(
                    rect(left, foot, 139., 41.),
                    Migrate(A::Return),
                    tr!("К доступу"),
                    "",
                    false,
                );
                self.button(
                    rect(left + 150., foot, 200., 41.),
                    Migrate(A::CopyReport),
                    tr!("Копировать отчёт"),
                    "content_copy",
                    false,
                );
                self.button(
                    rect(left + 359., foot, 166., 41.),
                    Migrate(A::SaveReport),
                    tr!("Сохранить TXT"),
                    "download",
                    false,
                );
                self.button(
                    rect(right - 152., foot, 152., 41.),
                    Migrate(A::Exit),
                    tr!("Готово"),
                    "check",
                    true,
                );
            }
        }
        c.reset_transform();
    }
}

fn short_address(value: &str, width: f32) -> String {
    let limit = (width / 7.3) as usize;
    let cells = |ch: char| if ch.is_ascii() { 1 } else { 2 };
    if value.chars().map(cells).sum::<usize>() <= limit {
        return value.to_owned();
    }
    let mut budget = limit.saturating_sub(2);
    let mut visible = String::new();
    for ch in value.chars() {
        let Some(left) = budget.checked_sub(cells(ch)) else {
            break;
        };
        visible.push(ch);
        budget = left;
    }
    visible.push('…');
    visible
}
