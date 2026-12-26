use super::*;
use crate::{
    native::{copy, dialog},
    snippets::{Action as A, Entry, safe_line},
    tabs::Tab,
};
use veyra_i18n::tr;
use windows::Win32::UI::WindowsAndMessaging::{
    IDYES, MB_DEFBUTTON2, MB_ICONQUESTION, MB_ICONWARNING, MB_YESNO,
};
use zeroize::Zeroize;

const ROW: f32 = 56.;

fn rows(b: Rect) -> usize {
    (((b.h - 311.) / ROW) as usize).max(1)
}

fn server(t: &Tab) -> Option<String> {
    if !t.is_online() || t.session.is_none() {
        return None;
    }
    let (host, port) = t.view.endpoint.rsplit_once(" · ")?;
    let (user, actual_host) = t.view.account.rsplit_once('@')?;
    let port = port.parse::<u16>().ok()?;
    if port == 0 || user.is_empty() || actual_host.is_empty() || host.trim() != actual_host {
        return None;
    }
    let name = format!("{} · {port}", t.view.account);
    safe_line(&name).then_some(name)
}

impl Workspace {
    pub(super) fn snippet_action(&mut self, action: A) {
        if self.desk.page != Snippets || self.snippets.error.is_some() {
            return;
        }
        let t = &self.tabs[self.current];
        let host = server(t);
        let book = &mut self.snippets;
        let d = &mut self.desk;
        match action {
            A::NewLocal if host.is_none() => d.info(tr!("Сначала подключитесь к серверу.")),
            A::New | A::NewLocal => d.edit(Snippet(action), vec![String::new(); 2]),
            A::Search => d.edit(Snippet(action), vec![book.query.clone()]),
            A::Reset => {
                book.search("");
                book.favorites = false;
            }
            A::Favorites => book.favorites = !book.favorites,
            _ => {
                let ids = book.visible(host.as_deref());
                let pos = book.position(&ids);
                let Some(&i) = ids.get(pos) else { return };
                let entry = &book.entries[i];
                let ask = |msg: &str| {
                    dialog(self.hwnd, msg, MB_YESNO | MB_DEFBUTTON2 | MB_ICONQUESTION) == IDYES
                };
                match action {
                    A::Select(index) if ids.contains(&index) => book.selected = index,
                    A::Step(step) | A::Page(step) => {
                        let jump = if matches!(action, A::Page(_)) {
                            rows(d.body())
                        } else {
                            1
                        };
                        let next = pos.saturating_add_signed(step * jump as isize);
                        book.selected = ids[next.min(ids.len() - 1)];
                    }
                    A::Edit => {
                        book.selected = i;
                        d.edit(
                            Snippet(action),
                            vec![entry.name.clone(), entry.command.clone()],
                        );
                    }
                    A::Star => {
                        let mut updated = entry.clone();
                        updated.favorite = !entry.favorite;
                        if let Err(e) = book.change(Some(i), Some(updated)) {
                            d.info(&e);
                        }
                    }
                    A::Remove => {
                        let scope = entry.server.as_deref().unwrap_or(tr!("Все серверы"));
                        if ask(&tr!(format!(
                            "Удалить сниппет «{}»?\n\n{scope}\n{}",
                            entry.name, entry.command
                        ))) && let Err(e) = book.change(Some(i), None)
                        {
                            d.info(&e);
                        }
                    }
                    A::Copy => {
                        if ask(&tr!(format!(
                            "Скопировать строку в буфер обмена?\n\n{}",
                            entry.command
                        ))) && copy(self.hwnd, &entry.command).is_err()
                        {
                            d.info(tr!("Не удалось открыть буфер обмена."));
                        }
                    }
                    A::Insert => {
                        let Some(target) = host.filter(|_| t.has_terminal()) else {
                            d.info(tr!("Откройте сеанс SSH с терминалом."));
                            return;
                        };
                        let msg = tr!(format!(
                            "Вставить в терминал без Enter?\n\nВкладка {} · {target}\n\n{}\n\nПроверьте, что открыта пустая командная строка. Приложение в терминале получит текст сразу.",
                            self.current + 1,
                            entry.command
                        ));
                        if ask(&msg) {
                            let bytes = t.term.paste(&entry.command);
                            d.go(Terminal);
                            self.send(bytes);
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    pub(super) fn save_snippet(&mut self) {
        let d = &mut self.desk;
        let book = &mut self.snippets;
        if d.page != Snippets || book.error.is_some() {
            return;
        }
        if d.kind == Snippet(A::Search) {
            if safe_line(&d.edit[0]) {
                book.search(&d.edit[0]);
            } else {
                d.info(tr!("Проверьте строку поиска."));
            }
            return;
        }
        let host = server(&self.tabs[self.current]);
        let (index, scope, favorite) = match d.kind {
            Snippet(A::New) => (None, None, false),
            Snippet(A::NewLocal) if host.is_some() => (None, host, false),
            Snippet(A::Edit) if book.visible(host.as_deref()).contains(&book.selected) => {
                let old = &book.entries[book.selected];
                (Some(book.selected), old.server.clone(), old.favorite)
            }
            _ => {
                d.info(tr!("Сеанс изменился. Откройте нужный сервер."));
                return;
            }
        };
        let entry = Entry {
            name: d.edit[0].trim_matches(' ').to_owned(),
            command: d.edit[1].clone(),
            server: scope,
            favorite,
        };
        if let Err(error) = book.change(index, Some(entry)) {
            dialog(self.hwnd, &error, MB_ICONWARNING);
            d.panel = Some(Panel::Editor);
            return;
        }
        d.edit.zeroize();
        book.search("");
        book.favorites &= favorite;
    }
}

impl Frame<'_> {
    pub fn live_snippets(&self, b: Rect) {
        let (c, p, book) = (self.c, &self.p, &self.app.snippets);
        let area = b.inset(14.);
        let (x, y, w) = (area.x, area.y, area.w);
        let end = x + w;
        let t = &self.app.tabs[self.app.current];
        let host = server(t);
        c.label(
            rect(x, y, w - 338., 36.),
            tr!("Сниппеты"),
            Font::Brand,
            p.ink,
        );
        if let Some(error) = &book.error {
            self.text(rect(x, y + 56., w, 44.), error);
            return;
        }
        self.small(
            rect(x, y + 34., w - 338., 22.),
            host.as_deref().unwrap_or(tr!("Общие команды · локально")),
        );
        if host.is_some() {
            self.button(
                rect(end - 328., y + 5., 162., 42.),
                Snippet(A::NewLocal),
                tr!("Для сервера"),
                "dns",
                false,
            );
        }
        self.button(
            rect(end - 158., y + 5., 158., 42.),
            Snippet(A::New),
            tr!("Новый общий"),
            "add",
            true,
        );

        let ids = book.visible(host.as_deref());
        let pos = book.position(&ids);
        let count = rows(b);
        let pages = ids.len().div_ceil(count);
        let page = pos / count;
        let filtered = !book.query.is_empty() || book.favorites;
        let bar = y + 66.;
        let search = rect(x, bar, w - 310., 40.);
        c.fill(
            search,
            20.,
            if self.d.hover == Some(Snippet(A::Search)) {
                p.hover
            } else {
                p.high
            },
        );
        self.bind(search, Snippet(A::Search));
        c.symbol("search", rect(x + 6., bar, 36., 40.), 21., p.sub);
        self.text(
            rect(x + 46., bar, search.w - 88., 40.),
            if book.query.is_empty() {
                tr!("Поиск · Ctrl+F")
            } else {
                &book.query
            },
        );
        if filtered {
            self.ib(x + search.w - 39., bar + 2., Snippet(A::Reset), "close");
        }
        self.button(
            rect(end - 302., bar, 151., 40.),
            Snippet(A::Favorites),
            tr!("Избранное"),
            if book.favorites { "star-fill" } else { "star" },
            book.favorites,
        );
        if pages > 1 {
            let back = rect(end - 139., bar + 2., 36., 36.);
            c.rotate(back, 180.);
            self.ib(back.x, back.y, Snippet(A::Page(-1)), "chevron_right");
            c.reset_transform();
            self.ib(end - 36., bar + 2., Snippet(A::Page(1)), "chevron_right");
            c.center(
                rect(end - 103., bar, 67., 40.),
                &format!("{} / {pages}", page + 1),
                Font::Heavy,
                p.sub,
            );
        } else {
            c.center(
                rect(end - 144., bar, 144., 40.),
                &tr!(format!("Команд · {}", ids.len())),
                Font::Heavy,
                p.sub,
            );
        }

        let top = bar + 52.;
        let bottom = y + area.h;
        let Some(&selected) = ids.get(pos) else {
            let mid = (top + bottom) * 0.5;
            c.fill(rect(x, top, w, bottom - top), 28., p.card);
            c.symbol(
                if filtered {
                    "search_off"
                } else {
                    "code_blocks"
                },
                rect(x, mid - 96., w, 58.),
                46.,
                p.fg,
            );
            c.center(
                rect(x, mid - 27., w, 34.),
                if filtered {
                    tr!("Ничего не найдено")
                } else {
                    tr!("Сохраните первую команду")
                },
                Font::Title,
                p.ink,
            );
            c.center(
                rect(x, mid + 13., w, 24.),
                if filtered {
                    tr!("Проверьте запрос и фильтр избранного.")
                } else {
                    tr!("Сниппеты хранятся на компьютере без шифрования. Не добавляйте секреты.")
                },
                Font::Caption,
                p.sub,
            );
            let (action, label, icon) = if filtered {
                (A::Reset, tr!("Сбросить фильтры"), "close")
            } else {
                (A::New, tr!("Создать общий"), "add")
            };
            self.button(
                rect(x + w * 0.5 - 97., mid + 53., 194., 42.),
                Snippet(action),
                label,
                icon,
                true,
            );
            return;
        };

        let foot = bottom - 148.;
        c.fill(rect(x, top, w, foot - top - 8.), 22., p.card);
        for (row, &i) in ids.iter().skip(page * count).take(count).enumerate() {
            let e = &book.entries[i];
            let line = rect(x + 6., top + 6. + row as f32 * ROW, w - 12., ROW - 3.);
            let a = Snippet(A::Select(i));
            self.bind(line, a);
            if i == selected || self.d.hover == Some(a) {
                c.fill(line, 16., if i == selected { p.sel } else { p.hover });
            }
            let (icon, color) = if e.favorite {
                ("star-fill", p.fg)
            } else {
                ("code_blocks", p.sub)
            };
            c.symbol(icon, rect(x + 11., line.y, 40., line.h), 21., color);
            c.label(
                rect(x + 57., line.y + 3., w - 205., 24.),
                &e.name,
                Font::Heavy,
                p.ink,
            );
            c.label(
                rect(x + 57., line.y + 26., w - 205., 22.),
                &e.command,
                Font::SmallMono,
                p.sub,
            );
            c.center(
                rect(end - 142., line.y, 124., line.h),
                if e.server.is_some() {
                    tr!("Этот сервер")
                } else {
                    tr!("Общий")
                },
                Font::Caption,
                p.sub,
            );
        }
        let e = &book.entries[selected];
        c.fill(rect(x, foot, w, 148.), 22., p.warm);
        c.label(
            rect(x + 20., foot + 11., w - 150., 29.),
            &e.name,
            Font::Label,
            p.ink,
        );
        self.ib(
            end - 125.,
            foot + 8.,
            Snippet(A::Star),
            if e.favorite { "star-fill" } else { "star" },
        );
        self.ib(end - 87., foot + 8., Snippet(A::Edit), "edit");
        self.ib(end - 49., foot + 8., Snippet(A::Remove), "delete");
        c.label(
            rect(x + 20., foot + 46., w - 40., 29.),
            &e.command,
            Font::Mono,
            p.fg,
        );
        let online = t.has_terminal() && host.is_some();
        self.small(
            rect(
                x + 20.,
                foot + 86.,
                w - if online { 360. } else { 210. },
                44.,
            ),
            if online {
                tr!("Вставка без Enter · Ctrl+I")
            } else {
                tr!("Для вставки откройте терминал SSH")
            },
        );
        let right = if online { end - 164. } else { end - 16. };
        self.button(
            rect(right - 166., foot + 87., 166., 42.),
            Snippet(A::Copy),
            tr!("Копировать"),
            "content_copy",
            !online,
        );
        if online {
            self.button(
                rect(end - 156., foot + 87., 140., 42.),
                Snippet(A::Insert),
                tr!("Вставить"),
                "terminal",
                true,
            );
        }
    }
}
