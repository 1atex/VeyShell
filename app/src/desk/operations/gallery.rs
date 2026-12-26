use super::*;
use toolbox::catalog::PACKS;
use veyra_i18n::tr;
impl Frame<'_> {
    pub(in crate::desk) fn deck_editor(&self) {
        let (c, p, d) = (self.c, &self.p, self.d);
        let change = if let Ops(A::Change(i, s)) = d.kind {
            Some((i, s))
        } else {
            None
        };
        let w = 756f32.min(d.width - 34.);
        let h = 377.;
        let x = (d.width - w) / 2.;
        let y = (d.height - h) / 2.;
        let sheet = rect(x, y, w, h);
        c.transform(sheet, 0.96 + 0.04 * self.fade(Show(Panel::Editor)), 0.);
        self.dialog_surface(sheet);
        self.bind(sheet, Surface);
        self.ib(x + w - 56., y + 17., Dismiss, "close");
        self.dialog_heading(
            rect(x + 24., y + 8., w - 96., 46.),
            change.map_or(
                tr!("Что будет работать на сервере?"),
                |(i, s)| PACKS[i].steps[s].0,
            ),
            "code_blocks",
        );
        self.small(rect(x+24.,y+52.,w-50.,24.),if change.is_some(){tr!("Bash  ·  одна строка до 512 байт. Изменённая команда добавится в набор.")}else{tr!("Опишите задачу без ключей и личных данных. Подбор добавит подходящие наборы к выбранным.")});
        let field = rect(x + 22., y + 89., w - 44., 172.);
        c.fill(field, 15., if d.select_all { p.sel } else { p.base });
        self.bind(field, Focus(0));
        let mut line = d.edit[0].clone();
        line.insert(d.caret, '│');
        if line.len() == 3 && change.is_none() {
            self.small(
                rect(x + 51., field.y + 11., field.w - 55., 24.),
                tr!("Например, воркер видеомонтажа на FFmpeg, GPU NVIDIA и веб-панель Nginx"),
            );
        }
        let chars = line.chars().collect::<Vec<_>>();
        for (i, piece) in chars.chunks(76).enumerate() {
            c.label(
                rect(x + 38., field.y + 10. + i as f32 * 21., w - 76., 22.),
                &piece.iter().collect::<String>(),
                Font::Mono,
                p.ink,
            );
        }
        self.small(rect(x+24.,y+269.,w-50.,25.),if change.is_some(){tr!("← →  Позиция     Home / End  Начало и конец     Ctrl+A  Выделить всё     Esc  Отменить")}else{tr!("Локальный подбор работает без сети. Перед запросом к ИИ вы увидите отправляемые данные.")});
        self.button(
            rect(x + 22., y + h - 64., 120., 42.),
            Dismiss,
            tr!("Отмена"),
            "",
            false,
        );
        if change.is_none() {
            self.button(
                rect(x + w - 389., y + h - 64., 184., 42.),
                Ops(A::Describe(true)),
                tr!("Спросить ИИ"),
                "neurology",
                false,
            );
        }
        self.button(
            rect(x + w - 194., y + h - 64., 172., 42.),
            SaveEdit,
            if change.is_some() {
                tr!("В набор")
            } else {
                tr!("Локально")
            },
            "check",
            true,
        );
        c.reset_transform();
    }
    pub(super) fn gallery(&self) {
        let (c, p, b) = (self.c, &self.p, &self.app.toolbox);
        let d = &b.deck;
        let w = 960f32.min(self.d.width - 28.);
        let h = 626f32.min(self.d.height - 24.);
        let x = (self.d.width - w) / 2.;
        let y = (self.d.height - h) / 2.;
        let right = x + w - 22.;
        let bottom = y + h - 64.;
        let sheet = rect(x, y, w, h);
        c.transform(sheet, 0.96 + 0.04 * self.fade(Show(Panel::Toolbox)), 0.);
        self.dialog_surface(sheet);
        self.bind(sheet, Surface);
        self.dialog_heading(rect(x + 24., y + 7., 240., 46.), tr!("Пресеты"), "tune");
        self.small(
            rect(x + 25., y + 46., w - 624., 23.),
            &toolbox::target(self.app.current, &self.app.tabs[self.app.current]),
        );
        if self.app.tabs[self.app.current]
            .monitor
            .history
            .as_ref()
            .is_some_and(|s| !s.roles.packs.is_empty())
        {
            self.button(
                rect(right - 568., y + 19., 143., 40.),
                Ops(A::FromRoles),
                tr!("По ролям"),
                "category",
                false,
            );
        }
        self.text_button(
            rect(right - 418., y + 19., 135., 40.),
            Ops(A::Open),
            "MultiExec",
            "terminal",
        );
        self.button(
            rect(right - 275., y + 19., 218., 40.),
            Ops(A::Describe(false)),
            tr!("Подбор по задаче"),
            "neurology",
            false,
        );
        self.ib(right - 36., y + 20., Dismiss, "close");
        let labels = [
            tr!("Сеть"),
            tr!("Нагрузка"),
            "Kubernetes",
            "Web",
            tr!("Монтаж"),
            "Zsh / Bash",
        ];
        let span = (w - 39.) / labels.len() as f32;
        for (i, name) in labels.iter().enumerate() {
            let count = d.count(i * 2) + d.count(i * 2 + 1);
            let label = if count > 0 {
                format!("{name}  ·  {count}")
            } else {
                name.to_string()
            };
            let a = Ops(A::Section(i));
            let r = rect(x + 22. + span * i as f32, y + 80., span - 5., 41.);
            let active = d.section == i;
            c.fill(
                r,
                if active { 21. } else { 12. },
                if active {
                    p.sel
                } else if self.d.hover == Some(a) {
                    p.hover
                } else {
                    p.high
                },
            );
            c.center(r, &label, Font::Heavy, if active { p.fg } else { p.ink });
            self.bind(r, a);
        }
        if d.section == labels.len() - 1 {
            self.shell_prompt(x + 22., y + 138., w - 44., bottom);
            if d.waiting.is_some() {
                self.bind(sheet, Surface);
                self.ib(right - 36., y + 20., Dismiss, "close");
            }
            return c.reset_transform();
        }
        let cw = (w - 58.) / 2.;
        for col in 0..2 {
            let i = d.section * 2 + col;
            let pack = &PACKS[i];
            let checked = d.count(i);
            let on = checked > 0;
            let all = checked == pack.steps.len();
            let left = x + 22. + col as f32 * (cw + 14.);
            let header = rect(left, y + 138., cw, 77.);
            let action = Ops(A::Pack(i));
            c.fill(
                header,
                21.,
                if self.d.hover == Some(action) {
                    p.hover
                } else if on {
                    p.sel
                } else {
                    p.high
                },
            );
            let icon = rect(left + 13., header.y + 15., 47., 47.);
            c.fill(
                icon,
                if on { 23.5 } else { 16. },
                if on { p.fg } else { p.sel },
            );
            c.symbol(pack.icon, icon, 25., if on { p.on } else { p.fg });
            c.label(
                rect(left + 73., header.y + 11., cw - 158., 28.),
                pack.title,
                Font::Heading,
                p.ink,
            );
            self.small(
                rect(left + 73., header.y + 39., cw - 146., 24.),
                pack.detail,
            );
            let pick = rect(left + cw - 52., header.y + 19., 38., 38.);
            c.fill(pick, 19., p.card);
            c.symbol(if all { "check" } else { "add" }, pick, 20., p.fg);
            self.bind(header, action);
            let pitch = (bottom - y - 263.) / pack.steps.len().max(4) as f32;
            for (s, &(title, original)) in pack.steps.iter().enumerate() {
                let selected = d.enabled(i, s);
                let r = rect(left, y + 221. + pitch * s as f32, cw, pitch - 4.);
                let a = Ops(A::Step(i, s));
                let line = d.line(i, s);
                let changed = line != original;
                let width = cw - if changed { 145. } else { 105. };
                c.fill(
                    r,
                    13.,
                    if self.d.hover == Some(a) {
                        p.hover
                    } else if selected {
                        mix(p.high, p.sel, 0.48)
                    } else {
                        p.base
                    },
                );
                self.bind(r, a);
                let mark = rect(left + 15., r.y + r.h / 2. - 10., 20., 20.);
                c.fill(
                    mark,
                    if selected { 10. } else { 7. },
                    if selected { p.fg } else { p.sub },
                );
                if selected {
                    c.symbol("check", mark, 16., p.on);
                } else {
                    c.fill(mark.inset(1.5), 6., p.base);
                }
                self.text(rect(left + 47., r.y + r.h / 2. - 23., width, 24.), title);
                let cap = (width / 7.7) as usize;
                let short = if line.chars().count() > cap {
                    format!(
                        "{}…",
                        line.chars().take(cap.saturating_sub(1)).collect::<String>()
                    )
                } else {
                    line.to_owned()
                };
                c.label(
                    rect(left + 47., r.y + r.h / 2. + 1., width, 22.),
                    &short,
                    Font::SmallMono,
                    if changed { p.fg } else { p.sub },
                );
                if changed {
                    self.ib(
                        left + cw - 86.,
                        r.y + r.h / 2. - 18.,
                        Ops(A::Restore(i, s)),
                        "restart_alt",
                    );
                }
                self.ib(
                    left + cw - 46.,
                    r.y + r.h / 2. - 18.,
                    Ops(A::Change(i, s)),
                    "edit",
                );
            }
        }
        let hint = if !d.hint.is_empty() {
            d.hint.as_str()
        } else {
            match d.section {
                1 => {
                    tr!(
                        "Проба отправляет 8 GET на локальный /health. Перед запуском проверьте адрес и порт."
                    )
                }
                2 => {
                    tr!(
                        "kubectl использует текущий контекст на сервере. Проверьте кластер и namespace перед запуском."
                    )
                }
                4 => {
                    tr!(
                        "Загрузка CPU во время рендера ожидаема. Для уведомлений выберите «Монтаж» в сборщике."
                    )
                }
                _ => {
                    tr!(
                        "Нажмите на заголовок для выбора всего набора. Карандаш открывает полную команду."
                    )
                }
            }
        };
        self.small(rect(x + 25., bottom - 37., w - 50., 28.), hint);
        let n = PACKS
            .iter()
            .enumerate()
            .filter(|(i, _)| d.count(*i) > 0)
            .count();
        self.text(
            rect(x + 25., bottom, w - 535., 43.),
            &tr!(format!("Наборов  {n}     ·     Команд  {}", d.total())),
        );
        self.text_button(
            rect(right - 465., bottom, 125., 43.),
            Ops(A::Reset),
            tr!("Сбросить"),
            "restart_alt",
        );
        self.button(
            rect(right - 330., bottom, 139., 43.),
            Ops(A::Remember),
            tr!("Сохранить"),
            "",
            false,
        );
        let r = rect(right - 180., bottom, 180., 43.);
        if n > 0 && d.waiting.is_none() && !b.busy() {
            self.button(r, Ops(A::Review), tr!("Проверить"), "arrow_forward", true);
        } else {
            c.fill(r, 21., p.high);
            c.center(
                r,
                if b.busy() {
                    tr!("Сеанс занят")
                } else {
                    tr!("Проверить")
                },
                Font::Heavy,
                p.sub,
            );
        }
        if d.waiting.is_some() {
            self.bind(sheet, Surface);
            self.ib(right - 36., y + 20., Dismiss, "close");
        }
        c.reset_transform();
    }
}
