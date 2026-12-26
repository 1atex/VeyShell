use super::*;
use veyra_i18n::tr;
impl Frame<'_> {
    fn inspector(&self, r: Rect) {
        let (c, p) = (self.c, &self.p);
        let (x, y, w) = (r.x, r.y, r.w);
        let t = &self.app.tabs[self.app.current];
        c.fill(rect(x, y, w, 108.), 23., p.sage);
        c.fill(rect(x, y + 60., w, 48.), 9., p.sage);
        self.title(rect(x + 16., y + 12., w - 64., 30.), tr!("Сеанс SSH"));
        let lock = rect(x + w - 47., y + 12., 32., 32.);
        c.shape(lock, 3, 3, 1., p.green);
        c.symbol("lock", lock, 18., p.base);
        self.small(rect(x + 16., y + 48., w - 32., 20.), tr!("Сервер"));
        c.label(
            rect(x + 16., y + 68., w - 32., 26.),
            &tail(&t.view.endpoint, ((w - 32.) / 7.2) as usize),
            Font::SmallMono,
            p.ink,
        );
        for (i, (icon, key, val)) in [
            ("keyboard_arrow_down", tr!("Получено"), t.view.received),
            ("arrow_upward", tr!("Отправлено"), t.view.sent),
        ]
        .into_iter()
        .enumerate()
        {
            let width = (w - 4.) / 2.;
            let x = x + i as f32 * (width + 4.);
            let y = y + 112.;
            c.group(rect(x, y, width, 100.), 22., 9., i == 0, false, p.card);
            c.symbol(
                icon,
                rect(x + 10., y + 10., 24., 24.),
                20.,
                if i == 0 { p.green } else { p.fg },
            );
            self.small(rect(x + 12., y + 34., width - 18., 20.), key);
            let value = crate::scene::count(val);
            c.label(
                rect(x + 12., y + 55., width - 16., 28.),
                &value,
                if value.chars().count() > 9 {
                    Font::Caption
                } else {
                    Font::Label
                },
                p.ink,
            );
        }
        self.button(
            rect(x, y + 224., w, 44.),
            Disconnect,
            tr!("Отключиться"),
            "power_settings_new",
            false,
        );
        if r.h >= 374. {
            self.button(
                rect(x, y + 276., w, 44.),
                Go(Projects),
                tr!("Проекты"),
                "folder",
                false,
            );
            self.button(
                rect(x, y + 328., w, 44.),
                Go(Tunnels),
                tr!("Туннели и браузер"),
                "language",
                false,
            );
        }
        if r.h >= 422. {
            self.inspector_stats(rect(x, y + 382., w, r.h - 382.));
        }
    }
    pub fn terminal(&self) {
        let (d, c, p) = (self.d, self.c, &self.p);
        let r = d.body();
        let pane = d.console();
        let end = r.x + r.w;
        let (title, endpoint) = {
            let tab = &self.app.tabs[self.app.current];
            let v = &tab.view;
            let title = tab.display_title();
            if title == v.account {
                (title.to_owned(), v.endpoint.clone())
            } else {
                let port = v.endpoint.rsplit_once(" · ").map_or("", |(_, p)| p);
                (title.to_owned(), format!("{} · {port}", v.account))
            }
        };
        let m = rect(r.x + 8., r.y + 12., 44., 44.);
        c.shape(m, 3, 3, 1., p.fg);
        self.session_mark(m, "terminal", 25.);
        self.bind(m, Go(Overview));
        let iw = d.inspect_width();
        let left = end - 145.;
        let title_width = (left - r.x - 206.).max(1.);
        c.label(
            self.session_title(rect(r.x + 63., r.y + 9., title_width, 27.)),
            &title,
            Font::Label,
            p.ink,
        );
        c.label(
            rect(r.x + 63., r.y + 33., title_width, 22.),
            &tail(&endpoint, (title_width / 7.2) as usize),
            Font::SmallMono,
            p.sub,
        );
        self.bind(rect(r.x + 62., r.y + 33., title_width, 25.), Copy);
        let y = r.y + 14.;
        self.button(
            rect(left - 132., y, 122., 40.),
            DockFiles,
            if d.docked {
                tr!("Скрыть")
            } else {
                tr!("SFTP рядом")
            },
            "dock_to_right",
            d.docked,
        );
        c.fill(rect(left, y - 2., 137., 44.), 22., p.high);
        for (i, (a, icon, on)) in [
            (Split, "vertical_split", false),
            (
                Zoom,
                if d.zoom {
                    "close_fullscreen"
                } else {
                    "open_in_full"
                },
                d.zoom,
            ),
            (Show(Panel::More), "more_horiz", false),
        ]
        .into_iter()
        .enumerate()
        {
            self.button(
                rect(left + 4. + i as f32 * 43., y + 1., 41., 38.),
                a,
                "",
                icon,
                on,
            );
        }
        let t = self
            .fade(Split)
            .min(self.fade(Inspectors))
            .min(self.fade(Zoom));
        c.transform(pane, 0.986 + 0.014 * t, 0.);
        c.fill(pane, 24., p.hover);
        d.background.terminal(c, pane.inset(1.), 23.);
        crate::scene::draw_terminal(c, &self.app.layout, &self.app.tabs[self.app.current].term);
        let y = pane.y + pane.h - 47.;
        c.fill(rect(pane.x + 1., y, pane.w - 2., 46.), 20., SHEET);
        c.fill(rect(pane.x + 1., y, pane.w - 2., 20.), 0., SHEET);
        c.symbol("lock", rect(pane.x + 13., y, 25., 47.), 16., OK);
        c.label(
            rect(pane.x + 41., y, (pane.w - 373.).max(1.), 47.),
            if d.custom.ssh_only && pane.w >= 410. {
                tr!("Только SSH")
            } else if pane.w < 457. {
                ""
            } else if pane.w < 740. {
                "SSH · UTF-8"
            } else {
                "SSH-2    ·    UTF-8    ·    xterm-256color"
            },
            Font::Caption,
            MUTED,
        );
        if pane.w >= 640. {
            let size = self.app.tabs[self.app.current].term.size();
            c.center(
                rect(pane.x + pane.w - 428., y, 100., 47.),
                &format!("{} × {}", size.cols, size.rows),
                Font::SmallMono,
                MUTED,
            );
        }
        self.button(
            rect(pane.x + pane.w - 218., y + 7., 103., 33.),
            Go(Snippets),
            tr!("Сниппеты"),
            "code_blocks",
            false,
        );
        self.button(
            rect(pane.x + pane.w - 112., y + 7., 103., 33.),
            Show(Panel::Help),
            tr!("Команды"),
            "keyboard",
            false,
        );
        c.reset_transform();
        if let Some(area) = d.dock_rect() {
            self.file_dock(area);
        }
        if iw > 0. {
            c.transform(pane, 1., 12. * (1. - self.fade(Inspectors)));
            self.inspector(rect(end - iw, pane.y, iw, pane.h));
            c.reset_transform()
        }
    }
}
