use super::*;
use veyra_i18n::tr;

impl Frame<'_> {
    pub(in crate::desk) fn role_panel(&self) {
        let Some(e) = &self.app.roles else { return };
        let c = self.c;
        let x = (self.d.width - 812.) / 2.;
        let y = (self.d.height - 568.) / 2.;
        let sheet = rect(x, y, 812., 568.);
        c.transform(sheet, 0.96 + 0.04 * self.fade(Show(Panel::Roles)), 0.);
        self.dialog_surface(sheet);
        self.bind(sheet, Surface);
        self.ib(x + 756., y + 17., Role(A::Back), "close");
        if let Some(d) = &e.draft {
            self.draft_role(x, y, d);
        } else {
            self.pick_roles(x, y, e);
        }
        c.reset_transform();
    }

    fn pick_roles(&self, x: f32, y: f32, e: &Editor) {
        let (c, p) = (self.c, &self.p);
        self.dialog_heading(
            rect(x + 24., y + 6., 361., 46.),
            tr!("Роли сервера"),
            "category",
        );
        let target = format!("{}@{} · {}", e.profile.user, e.profile.host, e.profile.port);
        self.small(rect(x + 25., y + 47., 364., 25.), &target);
        self.text_button(
            rect(x + 401., y + 19., 166., 40.),
            Role(A::Runner),
            tr!("Шаблон CI/CD"),
            "terminal",
        );
        self.button(
            rect(x + 576., y + 19., 163., 40.),
            Role(A::New),
            tr!("Новая роль"),
            "add",
            false,
        );
        for (i, t) in e.catalog.iter().enumerate().skip(e.page * PAGE).take(PAGE) {
            let on = e.selected.contains(&i);
            let r = rect(x + 21., y + 87. + (i % PAGE) as f32 * 68., 366., 63.);
            let a = Role(A::Toggle(i));
            let (icon, desc) = DEFAULTS
                .get(i)
                .map_or(("layers", tr!("Своя роль")), |&(_, icon, d)| {
                    (icon, d)
                });
            c.fill(
                r,
                if on { 21. } else { 13. },
                if self.d.hover == Some(a) {
                    p.hover
                } else if on {
                    p.sel
                } else {
                    p.high
                },
            );
            self.bind(r, a);
            let mark = rect(r.x + 12., r.y + 11., 41., 41.);
            c.fill(
                mark,
                if on { 20.5 } else { 14. },
                if on { p.fg } else { p.base },
            );
            c.symbol(
                if on { "check" } else { icon },
                mark,
                22.,
                if on { p.on } else { p.fg },
            );
            let cap = if i < DEFAULTS.len() { 284. } else { 248. };
            c.label(
                rect(r.x + 66., r.y + 7., cap, 25.),
                &t.name,
                Font::Heavy,
                p.ink,
            );
            self.small(rect(r.x + 66., r.y + 31., cap, 23.), desc);
            if i >= DEFAULTS.len() {
                self.ib(r.x + 319., r.y + 14., Role(A::Change(i)), "edit");
            }
        }
        let pages = e.catalog.len().div_ceil(PAGE);
        if pages > 1 {
            if e.page > 0 {
                self.text_button(
                    rect(x + 24., y + 432., 100., 37.),
                    Role(A::Page(e.page - 1)),
                    tr!("Назад"),
                    "",
                );
            }
            c.center(
                rect(x + 141., y + 432., 120., 37.),
                &format!("{} / {}", e.page + 1, pages),
                Font::Caption,
                p.sub,
            );
            if e.page + 1 < pages {
                self.text_button(
                    rect(x + 278., y + 432., 109., 37.),
                    Role(A::Page(e.page + 1)),
                    tr!("Далее"),
                    "",
                );
            }
        }
        let left = x + 405.;
        let sub = left + 17.;
        let a = e.set().assignment();
        c.fill(rect(left, y + 87., 386., 335.), 22., p.base);
        c.label(
            rect(sub, y + 98., 353., 30.),
            tr!("На этом ПК"),
            Font::Heavy,
            p.fg,
        );
        self.text(
            rect(sub, y + 136., 353., 25.),
            if a.render {
                tr!("Без тревог CPU на сервере")
            } else {
                tr!("Правила из настроек сборщика")
            },
        );
        self.small(
            rect(sub, y + 166., 353., 22.),
            tr!("Проверки при опросе в «Обзоре»"),
        );
        if a.checks.port != 0 {
            let area = rect(sub, y + 193., 352., 43.);
            c.fill(
                area,
                14.,
                if self.d.hover == Some(Role(A::Port)) {
                    p.hover
                } else {
                    p.high
                },
            );
            c.label(
                rect(area.x + 10., area.y, 298., 43.),
                &format!("GET 127.0.0.1:{}/health", e.port),
                Font::SmallMono,
                p.ink,
            );
            c.symbol(
                "edit",
                rect(area.x + 311., area.y + 4., 33., 34.),
                19.,
                p.sub,
            );
            self.bind(area, Role(A::Port));
        } else {
            self.text(rect(sub, y + 193., 353., 43.), tr!("HTTP выключен"));
        }
        self.text(
            rect(sub, y + 243., 353., 25.),
            if a.checks.job {
                tr!("Прогресс активной задачи")
            } else {
                tr!("Проверка прогресса выключена")
            },
        );
        if a.checks.job {
            let file = if e.profile.user == "root" {
                "/var/lib/veyra-job/status"
            } else {
                "$HOME/.local/state/veyra-job/status"
            };
            c.label(rect(sub, y + 270., 353., 22.), file, Font::SmallMono, p.sub);
        }
        c.fill(rect(sub, y + 307., 351., 1.), 0., p.hover);
        c.label(
            rect(sub, y + 319., 353., 26.),
            &tr!(format!("Наборы команд  ·  {}", a.packs.len())),
            Font::Heavy,
            p.fg,
        );
        self.small(
            rect(sub, y + 348., 353., 23.),
            tr!("В пресетах нажмите «По ролям»."),
        );
        self.small(
            rect(sub, y + 373., 353., 23.),
            tr!("Команды сами не запустятся."),
        );
        self.small(
            rect(left + 2., y + 438., 388., 25.),
            tr!("Для Telegram нажмите «Применить к боту»."),
        );
        if e.changed {
            c.label(
                rect(x + 25., y + 469., 756., 22.),
                tr!("Библиотека изменилась. Перед сохранением проверьте состав ролей."),
                Font::Caption,
                p.amber,
            );
        }
        self.text(
            rect(x + 25., y + 503., 190., 43.),
            &tr!(format!("Выбрано  ·  {}", e.selected.len())),
        );
        if !e.selected.is_empty() {
            self.text_button(
                rect(x + 209., y + 503., 151., 43.),
                Role(A::Clear),
                tr!("Снять выбор"),
                "",
            );
        }
        self.button(
            rect(x + 477., y + 503., 129., 43.),
            Role(A::Back),
            tr!("Отмена"),
            "",
            false,
        );
        self.button(
            rect(x + 619., y + 503., 171., 43.),
            Role(A::Save),
            tr!("Сохранить"),
            "check",
            true,
        );
    }

    fn draft_role(&self, x: f32, y: f32, d: &Draft) {
        let (c, p) = (self.c, &self.p);
        self.dialog_heading(
            rect(x + 24., y + 6., 420., 46.),
            if d.index.is_some() {
                tr!("Изменить роль")
            } else {
                tr!("Новая роль")
            },
            "category",
        );
        self.small(
            rect(x + 25., y + 48., 722., 23.),
            tr!("В библиотеке этого ПК. Назначения на других серверах сохранят прежние настройки."),
        );
        let name = if d.role.name.is_empty() {
            tr!("Указать название")
        } else {
            d.role.name.as_str()
        };
        self.button(
            rect(x + 22., y + 86., 768., 45.),
            Role(A::Name),
            name,
            "edit",
            false,
        );
        c.label(
            rect(x + 25., y + 143., 748., 26.),
            tr!("Наборы команд"),
            Font::Heavy,
            p.fg,
        );
        for (i, pack) in PACKS.iter().enumerate() {
            let r = rect(
                x + 22. + 388. * (i % 2) as f32,
                y + 177. + 42. * (i / 2) as f32,
                380.,
                38.,
            );
            self.role_option(r, A::Pack(i), pack.title, d.role.packs.contains(&i));
        }
        c.label(
            rect(x + 25., y + 396., 720., 26.),
            tr!("Правила и проверки"),
            Font::Heavy,
            p.fg,
        );
        for (i, (label, action, on)) in [
            (tr!("Без тревог CPU"), A::Quiet, d.role.render),
            (tr!("HTTP на /health"), A::Http, d.role.http),
            (tr!("Прогресс задачи"), A::Job, d.role.job),
        ]
        .into_iter()
        .enumerate()
        {
            self.role_option(
                rect(x + 22. + 258. * i as f32, y + 432., 252., 42.),
                action,
                label,
                on,
            );
        }
        if d.index.is_some() {
            self.text_button(
                rect(x + 22., y + 503., 154., 43.),
                Role(A::Delete),
                tr!("Удалить"),
                "delete",
            );
        }
        self.button(
            rect(x + 477., y + 503., 129., 43.),
            Role(A::Back),
            tr!("Отмена"),
            "",
            false,
        );
        self.button(
            rect(x + 619., y + 503., 171., 43.),
            Role(A::Commit),
            tr!("В библиотеку"),
            "check",
            true,
        );
    }

    fn role_option(&self, r: Rect, a: A, label: &str, on: bool) {
        let (c, p) = (self.c, &self.p);
        let act = Role(a);
        c.fill(
            r,
            if on { 19. } else { 12. },
            if self.d.hover == Some(act) {
                p.hover
            } else if on {
                p.sel
            } else {
                p.high
            },
        );
        let mark = rect(r.x + 13., r.y + r.h / 2. - 10., 20., 20.);
        c.fill(
            mark,
            if on { 10. } else { 6. },
            if on { p.fg } else { p.sub },
        );
        if on {
            c.symbol("check", mark, 16., p.on);
        } else {
            c.fill(mark.inset(1.5), 4.5, p.high);
        }
        self.text(rect(r.x + 45., r.y, r.w - 57., r.h), label);
        self.bind(r, act);
    }
}
