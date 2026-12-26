use super::*;
use veyra_i18n::tr;
impl Frame<'_> {
    pub(in crate::desk) fn tools(&self) {
        let (c, p, b) = (self.c, &self.p, &self.app.toolbox);
        if b.gallery && self.app.tabs[self.app.current].has_terminal() {
            return self.gallery();
        }
        let tabs = &self.app.tabs;
        let current = &tabs[self.app.current];
        let count = tabs.iter().filter(|t| t.has_terminal()).count();
        let w = 690f32.min(self.d.width - 30.);
        let pitch = 52f32.min((self.d.height - 310.) / 8.);
        let h = 276. + pitch * count.max(1) as f32;
        let x = (self.d.width - w) / 2.;
        let y = (self.d.height - h) / 2.;
        let end = x + w;
        let sheet = rect(x, y, w, h);
        c.transform(sheet, 0.96 + 0.04 * self.fade(Show(Panel::Toolbox)), 0.);
        self.dialog_surface(sheet);
        self.bind(sheet, Surface);
        self.dialog_heading(rect(x + 24., y + 9., 280., 46.), "MultiExec", "terminal");
        self.small(
            rect(x + 24., y + 51., w - 48., 25.),
            tr!("Выберите сеансы для одной команды. Результат откроется по нажатию на статус."),
        );
        self.ib(end - 55., y + 16., Dismiss, "close");
        if count > 0 {
            self.button(
                rect(end - 224., y + 15., 157., 37.),
                Ops(A::All),
                if count == b.picked.len() {
                    tr!("Снять выбор")
                } else {
                    tr!("Выбрать все")
                },
                "",
                false,
            );
        }
        let mut top = y + 86.;
        if count == 0 {
            self.text(
                rect(x + 24., top, w - 48., pitch),
                tr!("Откройте SSH-вкладку для запуска команд и пресетов."),
            );
            top += pitch;
        }
        for (i, t) in tabs.iter().enumerate().filter(|(_, t)| t.has_terminal()) {
            let row = rect(x + 17., top, w - 34., pitch - 3.);
            let active = b.picked.contains(&t.epoch);
            c.fill(row, 13., if active { p.sel } else { p.high });
            self.bind(row, Ops(A::Pick(t.epoch)));
            let glyph = rect(x + 25., top, 35., pitch - 3.);
            c.symbol(if active { "check" } else { "terminal" }, glyph, 21., p.fg);
            self.text(
                rect(x + 67., top, w - 295., pitch - 3.),
                &toolbox::target(i, t),
            );
            if let Some((at, r)) = b.rows.iter().enumerate().find(|(_, r)| r.epoch == t.epoch) {
                let badge = rect(end - 222., top + 4., 197., pitch - 11.);
                c.fill(badge, 16., p.card);
                c.center(badge, &r.status(), Font::Heavy, p.fg);
                self.bind(badge, Ops(A::Output(at)));
            }
            top += pitch;
        }
        if current.has_terminal() {
            let cap = b
                .preset
                .as_ref()
                .and_then(|path| path.file_name())
                .map(|file| file.to_string_lossy())
                .unwrap_or(tr!("Bash-файл не выбран").into());
            self.text(
                rect(x + 24., top + 9., w - 425., 30.),
                &tr!(format!("Пресет · {}", current.display_title())),
            );
            self.small(rect(x + 24., top + 38., w - 425., 23.), &cap);
            let bx = if b.preset.is_some() {
                end - 404.
            } else {
                end - 360.
            };
            self.button(
                rect(bx, top + 15., 130., 41.),
                Ops(A::Library),
                tr!("Пресеты"),
                "category",
                true,
            );
            if b.preset.is_some() {
                self.ib(end - 270., top + 16., Ops(A::Detach), "delete");
                self.ib(end - 222., top + 16., Ops(A::Attach), "folder_open");
                if !b.busy() {
                    self.button(
                        rect(end - 174., top + 15., 154., 41.),
                        Ops(A::Run),
                        tr!("Применить"),
                        "play_arrow",
                        false,
                    )
                }
            } else {
                self.button(
                    rect(end - 213., top + 15., 193., 41.),
                    Ops(A::Attach),
                    tr!("Выбрать файл"),
                    "folder_open",
                    false,
                );
            }
        } else {
            self.small(
                rect(x + 24., top + 14., w - 48., 40.),
                tr!("Для пресета откройте нужную вкладку SSH."),
            )
        }
        let bottom = y + h - 65.;
        if self.d.page == Servers && !self.app.book.entries.is_empty() {
            self.button(
                rect(x + 20., bottom, 176., 44.),
                Ops(A::Organize),
                tr!("Имя и группа"),
                "neurology",
                false,
            );
        } else if !b.rows.is_empty() {
            self.button(
                rect(x + 20., bottom, 176., 44.),
                Ops(A::Results),
                tr!("Результаты"),
                "history",
                false,
            );
        }
        if current.has_terminal() && current.tmux_session().is_some() {
            self.button(
                rect(x + 209., bottom, 125., 44.),
                Ops(A::Tmux),
                "tmux",
                "terminal",
                false,
            );
        }
        if b.busy() {
            self.small(
                rect(end - 235., bottom, 220., 44.),
                tr!("Ожидаю ответ сервера…"),
            );
        } else if !b.picked.is_empty() {
            self.button(
                rect(end - 229., bottom, 209., 44.),
                Ops(A::Compose),
                &tr!(format!("Команда · {}", b.picked.len())),
                "terminal",
                true,
            );
        }
        c.reset_transform();
    }
}
