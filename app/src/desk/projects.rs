use super::*;
use crate::{
    native::dialog,
    projects::{Action, Binding, api},
    tabs::Tab,
};
use veyra_i18n::tr;
use veyra_ssh::sftp::Request;
use windows::Win32::UI::WindowsAndMessaging::{
    IDYES, MB_DEFBUTTON2, MB_ICONINFORMATION, MB_ICONQUESTION, MB_YESNO,
};
use zeroize::Zeroize;

pub(super) fn server(t: &Tab) -> String {
    format!(
        "{} · {}",
        t.view.account,
        t.view
            .endpoint
            .rsplit_once(" · ")
            .map_or("", |(_, port)| port)
    )
}
impl Desk {
    pub(super) fn api_secret(&self, i: usize) -> bool {
        self.kind == SharedPassword
            || (self.ai_editor()
                || matches!(self.kind, SshRoute(access_route::Action::Proxy(_)))
                || self.kind == Journal(journal::Command::Telegram))
                && i == 2
    }
    pub fn clear_api_key(&mut self) {
        if matches!(
            self.kind,
            SharedPassword
                | SshRoute(access_route::Action::Proxy(_))
                | Snippet(_)
                | Ops(crate::toolbox::Action::Compose
                    | crate::toolbox::Action::Change(..)
                    | crate::toolbox::Action::Describe(_))
                | Ask(assistant::Action::Question | assistant::Action::EditCommand)
        ) {
            self.edit.zeroize();
        }
        if self.api_secret(2)
            && let Some(s) = self.edit.get_mut(2)
        {
            s.zeroize();
        }
    }
}
impl Workspace {
    pub fn drop_project_snapshot(&mut self, i: usize) {
        if self
            .projects
            .snapshot
            .as_ref()
            .is_some_and(|s| s.binding.server == server(&self.tabs[i]))
        {
            self.projects.snapshot = None;
        }
    }
    pub fn poll_projects(&mut self) {
        self.projects.poll();
    }
    pub(super) fn project_action(&mut self, action: Action) {
        let t = &self.tabs[self.current];
        if !t.is_online() {
            return;
        }
        let host = server(t);
        let p = &mut self.projects;
        if action == Action::Bind {
            let path = t
                .browser
                .as_ref()
                .map(|b| b.files.paths[1].clone())
                .unwrap_or_default();
            self.desk.edit(Project(action), vec![String::new(), path]);
            return;
        }
        let Some(i) = p.current(&host) else {
            return;
        };
        let binding = &p.entries[i];
        let snap = p.snapshot.as_ref().filter(|s| &s.binding == binding);
        match action {
            Action::Edit => self.desk.edit(
                Project(action),
                vec![binding.name.clone(), binding.path.clone()],
            ),
            Action::Remove => {
                let message = tr!(format!(
                    "Убрать привязку «{}» к {}?\n\nФайлы на сервере останутся на месте.",
                    binding.name, host
                ));
                if dialog(
                    self.hwnd,
                    &message,
                    MB_YESNO | MB_DEFBUTTON2 | MB_ICONQUESTION,
                ) == IDYES
                    && let Err(e) = p.change(Some(i), None)
                {
                    self.desk.info(&e);
                }
            }
            Action::Change(step) => {
                let ids: Vec<_> = p
                    .entries
                    .iter()
                    .enumerate()
                    .filter(|(_, v)| v.server == host)
                    .map(|(i, _)| i)
                    .collect();
                let pos = ids.iter().position(|v| *v == i).unwrap();
                p.selected = ids[(pos as isize + step).rem_euclid(ids.len() as isize) as usize];
            }
            Action::Page(n) => {
                if let Some(s) = p.snapshot.as_mut().filter(|s| &s.binding == binding) {
                    s.page = n;
                }
            }
            Action::Files => {
                if t.browser.as_ref().is_some_and(|b| b.loading[1]) {
                    self.desk.info(tr!("Дождитесь загрузки каталога в SFTP."));
                    return;
                }
                let path = binding.path.clone();
                self.open_files_at(Some(path));
                self.show_desk(Sftp);
            }
            Action::Scan if snap.is_none_or(|s| !s.scanning) => {
                let dir = binding.path.clone();
                let id = p.start(binding.clone());
                if !t
                    .session
                    .as_ref()
                    .is_some_and(|s| s.files(Request::Project(id, dir)))
                {
                    p.scanned(
                        id,
                        Err(tr!("Не удалось поставить проверку в очередь SFTP").into()),
                    );
                }
            }
            Action::Configure if !p.analyzing() && snap.is_some_and(|s| !s.hints().is_empty()) => {
                self.desk.edit(
                    Project(action),
                    vec![
                        if p.url.is_empty() {
                            crate::assistant::DEFAULT_URL.into()
                        } else {
                            p.url.clone()
                        },
                        if p.model.is_empty() {
                            crate::assistant::DEFAULT_MODEL.into()
                        } else {
                            p.model.clone()
                        },
                        String::with_capacity(16384),
                    ],
                );
            }
            Action::Details | Action::Answer => {
                let Some(s) = snap else {
                    return;
                };
                if action == Action::Answer {
                    dialog(
                        self.hwnd,
                        &tr!(format!("Предположение модели\n\n{}", s.answer)),
                        MB_ICONINFORMATION,
                    );
                } else if let Ok(r) = &s.scan {
                    let mut msg = format!("{} · {}\n{}\n\n", host, binding.path, s.hints());
                    for (n, d) in &r.sources {
                        msg.push_str(&format!("{n} — {d}\n"));
                    }
                    self.desk
                        .info(if crate::native::copy(self.hwnd, &msg).is_ok() {
                            tr!("Локальная сводка скопирована.")
                        } else {
                            tr!("Не удалось открыть буфер обмена.")
                        });
                }
            }
            _ => {}
        }
    }
    pub(super) fn save_project(&mut self) {
        let t = &self.tabs[self.current];
        let d = &mut self.desk;
        if !t.is_online() {
            d.clear_api_key();
            return;
        }
        let host = server(t);
        let p = &mut self.projects;
        let index = p.current(&host);
        if d.kind == Project(Action::Configure) {
            let key = match d.take_ai_key() {
                Ok(key) => key,
                Err(e) => return d.info(&e),
            };
            let Some(i) = index else {
                return;
            };
            let Some(s) = p.snapshot.as_ref().filter(|s| s.binding == p.entries[i]) else {
                return;
            };
            let Some(url) = api::Endpoint::parse(d.edit[0].trim()) else {
                d.info(tr!("Укажите полный URL Chat Completions через HTTPS. Для локального API доступен HTTP по адресу 127.0.0.1."));
                return;
            };
            let model = d.edit[1].trim();
            let key = match url.credentials(model, key) {
                Ok(key) => key,
                Err(e) => {
                    d.info(e);
                    return;
                }
            };
            p.url = d.edit[0].trim().to_owned();
            p.model = model.to_owned();
            let text = tr!(format!(
                "Отправить запрос к {}?\n\nМодель · {}\nКлюч · {}\n\n{}\n\nТехнологии · {}\n\nИмена файлов, пути, адрес сервера и содержимое манифестов в запрос не входят.",
                p.url,
                p.model,
                if key.is_empty() {
                    "без ключа"
                } else {
                    "в заголовке Authorization"
                },
                api::msg_prompt(),
                s.hints()
            ));
            if dialog(self.hwnd, &text, MB_ICONQUESTION | MB_YESNO | MB_DEFBUTTON2) == IDYES
                && let Err(e) = p.analyze(self.hwnd, url, key)
            {
                d.info(&e);
            }
            return;
        }
        let index = if d.kind == Project(Action::Edit) {
            index
        } else {
            None
        };
        let binding = Binding {
            server: host,
            name: d.edit[0].trim().to_owned(),
            path: d.edit[1].trim().to_owned(),
        };
        if let Err(e) = p.change(index, Some(binding)) {
            d.info(&e);
        }
    }
}

impl Frame<'_> {
    pub fn projects(&self, b: Rect) {
        let (c, p, book) = (self.c, &self.p, &self.app.projects);
        let t = &self.app.tabs[self.app.current];
        let area = b.inset(14.);
        let (x, y, w) = (area.x, area.y, area.w);
        let end = x + w;
        let host = server(t);
        let show_empty = |caption: &str, button: Act, label: &str| {
            let mid = y + area.h * 0.42;
            c.fill(rect(x, mid - 115., w, 258.), 30., p.card);
            c.symbol("folder_open", rect(x, mid - 94., w, 66.), 48., p.fg);
            c.center(rect(x, mid - 12., w, 44.), caption, Font::Title, p.ink);
            self.button(
                rect(x + w / 2. - 100., mid + 58., 200., 46.),
                button,
                label,
                "add",
                true,
            );
        };
        c.label(
            rect(x, y, w - 210., 36.),
            tr!("Проекты"),
            Font::Brand,
            p.ink,
        );
        if !book.error.is_empty() {
            self.text(rect(x, y + 78., w, 40.), &book.error);
            return;
        }
        if !t.is_online() {
            show_empty(
                tr!("Подключитесь к серверу"),
                Go(Servers),
                tr!("Мои серверы"),
            );
            return;
        }
        self.small(rect(x, y + 36., w, 22.), &host);
        let Some(i) = book.current(&host) else {
            show_empty(
                tr!("Укажите каталог проекта на сервере"),
                Project(Action::Bind),
                tr!("Привязать проект"),
            );
            return;
        };
        let row = &book.entries[i];
        let count = book.entries.iter().filter(|e| e.server == host).count();
        let other = book
            .entries
            .iter()
            .filter(|e| e.server != host && e.name == row.name)
            .map(|e| &e.server)
            .collect::<std::collections::BTreeSet<_>>()
            .len();
        self.button(
            rect(end - 174., y + 6., 174., 42.),
            Project(Action::Bind),
            tr!("Новый проект"),
            "add",
            true,
        );
        let a = y + 70.;
        c.fill(rect(x, a, w, 114.), 24., p.warm);
        c.symbol("folder_open", rect(x + 14., a + 14., 44., 44.), 28., p.fg);
        c.label(
            rect(x + 66., a + 15., w - 248., 36.),
            &row.name,
            Font::Title,
            p.ink,
        );
        self.text(rect(x + 22., a + 54., w - 382., 23.), &row.path);
        self.small(
            rect(x + 22., a + 79., w - 382., 24.),
            &tr!(format!(
                "Проектов · {count}    Серверов в проекте · {}",
                other + 1
            )),
        );
        if count > 1 {
            let back = rect(end - 161., a + 14., 36., 36.);
            c.rotate(back, 180.);
            self.ib(back.x, back.y, Project(Action::Change(-1)), "chevron_right");
            c.reset_transform();
            self.ib(
                end - 125.,
                a + 14.,
                Project(Action::Change(1)),
                "chevron_right",
            );
        }
        self.ib(end - 89., a + 14., Project(Action::Edit), "edit");
        self.ib(end - 53., a + 14., Project(Action::Remove), "delete");
        self.button(
            rect(end - 355., a + 60., 137., 40.),
            Project(Action::Files),
            tr!("Открыть в SFTP"),
            "",
            false,
        );
        let snap = book.snapshot.as_ref().filter(|s| &s.binding == row);
        let scan_button = rect(end - 212., a + 60., 194., 40.);
        if snap.is_some_and(|s| s.scanning) {
            c.center(scan_button, tr!("Чтение по SFTP…"), Font::Heavy, p.fg);
        } else {
            self.button(
                scan_button,
                Project(Action::Scan),
                tr!("Проверить по SFTP"),
                "search",
                false,
            );
        }

        let top = a + 124.;
        let bot = area.y + area.h;
        let ai = bot - 134.;
        c.fill(rect(x, top, w, ai - top - 10.), 22., p.card);
        c.fill(rect(x, ai, w, 134.), 22., p.sage);
        self.title(
            rect(x + 20., top + 12., w - 190., 35.),
            tr!("Манифесты и службы"),
        );
        self.title(rect(x + 20., ai + 12., w - 200., 35.), tr!("Ассистент"));
        let body = |yy: f32, text: &str| self.text(rect(x + 20., yy, w - 40., 28.), text);
        let hint = |yy: f32, text: &str| self.small(rect(x + 20., yy, w - 40., 25.), text);
        let Some(s) = snap else {
            body(
                top + 54.,
                tr!("Проверка читает имена файлов и манифесты Compose в этой папке."),
            );
            hint(
                top + 87.,
                tr!("Без вложенных каталогов, запуска команд и обращения к API."),
            );
            body(ai + 56., tr!("Сначала проверьте каталог проекта."));
            hint(
                ai + 90.,
                tr!("Перед отправкой вы увидите адрес API, модель и состав запроса."),
            );
            return;
        };
        if book.analyzing() {
            body(
                ai + 54.,
                if s.answer.is_empty() {
                    tr!("Ожидаю ответ API для предыдущего снимка…")
                } else {
                    &s.answer
                },
            );
            hint(
                ai + 89.,
                tr!("Новый запрос станет доступен после завершения текущего."),
            );
        } else if !s.answer.is_empty() {
            body(ai + 58., &s.answer);
            self.button(
                rect(x + 17., ai + 88., 156., 34.),
                Project(Action::Answer),
                tr!("Показать ответ"),
                "",
                false,
            );
        } else {
            body(
                ai + 54.,
                tr!("Гипотеза о роли проекта по списку технологий."),
            );
            hint(
                ai + 89.,
                tr!("В API передаются только метки технологий после подтверждения."),
            );
        }
        let scan = match &s.scan {
            Ok(r) => r,
            Err(e) => {
                body(top + 55., e);
                return;
            }
        };
        if scan.sources.is_empty() {
            body(top + 58., tr!("Поддерживаемые манифесты не найдены."));
            hint(top + 87., &tr!(format!("Пропущено · {}", scan.skipped)));
            return;
        }
        if !book.analyzing() {
            self.button(
                rect(end - 179., ai + 14., 161., 39.),
                Project(Action::Configure),
                tr!("Анализ через API"),
                "",
                true,
            );
        }
        self.button(
            rect(end - 173., top + 13., 155., 36.),
            Project(Action::Details),
            tr!("Копировать"),
            "content_copy",
            false,
        );
        c.label(
            rect(x + 20., top + 52., w - 40., 26.),
            &s.hints(),
            Font::Heavy,
            p.fg,
        );
        let rows = (((ai - top - 130.) / 35.).floor() as usize).max(1);
        let pages = scan.sources.len().div_ceil(rows);
        let page = s.page.min(pages - 1);
        if pages > 1 {
            self.button(
                rect(end - 290., top + 13., 110., 36.),
                Project(Action::Page((page + 1) % pages)),
                &format!("{} / {}", page + 1, pages),
                "chevron_right",
                false,
            );
        }
        let mut yy = top + 86.;
        for (f, v) in scan.sources.iter().skip(page * rows).take(rows) {
            c.fill(rect(x + 12., yy, w - 24., 32.), 9., p.high);
            self.text(rect(x + 22., yy, w * 0.42 - 16., 32.), f);
            self.small(rect(x + w * 0.42 + 12., yy, w * 0.58 - 36., 32.), v);
            yy += 35.;
        }
        hint(
            ai - 44.,
            &tr!(format!(
                "Файлов · {}    Пропущено · {}    Возраст снимка · {} мин    Запуск служб не проверялся",
                scan.sources.len(),
                scan.skipped,
                s.when.elapsed().as_secs() / 60
            )),
        );
    }
}
