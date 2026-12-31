use super::*;
use crate::toolbox::Action as Operation;
use veyra_i18n::tr;

type MenuEntry<'a> = (Act, &'static str, &'a str);

pub(super) fn popup_bounds(anchor: Rect, width: f32, height: f32) -> Rect {
    let w = anchor.w.min(width - 16.).max(1.);
    let h = anchor.h.min(height - 16.).max(1.);
    rect(
        anchor.x.min(width - w - 8.).max(8.),
        anchor.y.min(height - h - 8.).max(8.),
        w,
        h,
    )
}

impl Frame<'_> {
    pub(super) fn popup_title(&self, area: Rect, icon: &'static str, title: &str) {
        self.dialog_surface(area);
        let mark = rect(area.x + 13., area.y + 10., 32., 32.);
        self.c.fill(mark, 12., self.p.sel);
        self.c.symbol(icon, mark, 19., self.p.fg);
        self.c.label(
            rect(area.x + 55., mark.y, area.w - 69., mark.h),
            title,
            Font::Heavy,
            self.p.ink,
        );
    }

    pub(super) fn menu_background(
        &self,
        r: Rect,
        first: bool,
        last: bool,
        hover: bool,
        down: bool,
        bg: u32,
    ) {
        let radius = |edge| {
            if down {
                10.
            } else if edge || hover {
                (r.h / 2.).min(19.)
            } else {
                5.
            }
        };
        self.c.stacked(
            r.inset(if down { 1. } else { 0. }),
            radius(first),
            radius(last),
            bg,
        );
    }

    fn menu_row(&self, r: Rect, (action, glyph, text): MenuEntry<'_>, first: bool, last: bool) {
        let (c, p, d) = (self.c, &self.p, self.d);
        if action == Surface && glyph.is_empty() {
            self.small(rect(r.x + 12., r.y, r.w - 24., r.h), text);
            return;
        }
        let down = d.down == Some(action) && action != Surface;
        let hover = d.hover == Some(action) && action != Surface;
        let danger = matches!(
            action,
            Remove
                | Disconnect
                | CloseReal
                | RevokeMcp(_)
                | RevokeGroupMcp(_)
                | Arrange(arrange::Action::Erase(_))
        );
        let accent = matches!(action, SearchHost | Login | CopyMcp(_) | CopyGroupMcp(_));
        let bg = if down || (hover && accent) {
            p.hover
        } else if hover || accent {
            p.sel
        } else {
            p.high
        };
        self.menu_background(r, first, last, hover, down, bg);
        let ink = if danger {
            p.error
        } else if action == Surface {
            p.sub
        } else if accent {
            p.fg
        } else {
            p.ink
        };
        let icon = if danger || action == Surface {
            ink
        } else {
            p.fg
        };
        c.symbol(
            glyph,
            rect(r.x + 10., r.y, 30., r.h),
            if down { 18. } else { 21. },
            icon,
        );
        let wide = r.w > 350.;
        let shortcut = match action {
            Ops(Operation::Open) => "Ctrl+Shift+M",
            SshRoute(_) => "F8",
            _ => "",
        };
        let end = if wide && !shortcut.is_empty() {
            let width = if shortcut == "F8" { 36. } else { 104. };
            let key = rect(r.x + r.w - width - 12., r.y + (r.h - 25.) / 2., width, 25.);
            c.fill(key, 9., p.card);
            c.center(key, shortcut, Font::SmallMono, p.sub);
            width + 20.
        } else if wide && !danger {
            c.symbol(
                "chevron_right",
                rect(r.x + r.w - 35., r.y, 24., r.h),
                18.,
                p.sub,
            );
            36.
        } else {
            10.
        };
        c.label(
            rect(r.x + 48., r.y, r.w - 48. - end, r.h),
            text,
            Font::Label,
            ink,
        );
        self.bind(r, action);
    }

    fn menu_group(&self, area: Rect, items: &[MenuEntry<'_>]) {
        let step = (area.h + 3.) / items.len() as f32;
        for (i, &item) in items.iter().enumerate() {
            let row = rect(area.x, area.y + step * i as f32, area.w, step - 3.);
            let first = i == 0 || items[i - 1].1.is_empty() || matches!(item.0, NewFile(_));
            let last = i + 1 == items.len()
                || items[i + 1].1.is_empty()
                || matches!(items[i + 1].0, NewFile(_));
            self.menu_row(row, item, first, last);
        }
    }

    pub(super) fn context_menu(
        &self,
        x: f32,
        y: f32,
        icon: &'static str,
        title: &str,
        items: &[MenuEntry<'_>],
        server: Option<usize>,
    ) {
        let extra = if server.is_some() { 70. } else { 0. };
        let h = 58. + 42. * items.len() as f32 + extra;
        let area = popup_bounds(rect(x, y, 298., h), self.d.width, self.d.height);
        self.popup_title(area, icon, &tail(title, 28));
        self.bind(area, Surface);
        let rows = rect(
            area.x + 10.,
            area.y + 51.,
            area.w - 20.,
            area.h - 61. - extra,
        );
        self.menu_group(rows, items);
        if let Some(index) = server {
            self.environment_menu(
                index,
                rect(rows.x, rows.y + rows.h + 4., rows.w, extra - 4.),
            );
        }
    }

    fn quick_menu(&self) {
        let (c, p, d) = (self.c, &self.p, self.d);
        let plus = rect(13., 77., 54., 54.);
        let trigger = Show(Panel::Create);
        let t = self.fade(trigger);
        let tint = self.effect(trigger);
        c.fill(plus, 17. + 10. * t, mix(p.fg, p.sel, tint));
        c.rotate(plus, 135. * t);
        c.symbol("add", plus, 27., mix(p.on, p.fg, tint));
        c.reset_transform();
        self.bind(plus, Dismiss);
        let items = [
            (Login, "add", tr!("Добавить сервер")),
            (Show(Panel::Pick), "terminal", tr!("Открыть сеанс")),
            (External(None), "conversion_path", external::LABEL),
            (Import, "download", tr!("Импортировать серверы")),
            (Go(Settings), "settings", tr!("Настройки")),
            (
                Ops(Operation::Open),
                "code_blocks",
                tr!("MultiExec и пресеты"),
            ),
            (Ops(Operation::Group), "neurology", tr!("Группировка с ИИ")),
            (
                Digest(fleet::Command::Open),
                "equalizer",
                tr!("Сводка по серверам"),
            ),
            (BulkAccess, "key", tr!("Доступ к серверам")),
        ];
        let area = popup_bounds(rect(77., 67., 306., 476.), d.width, d.height);
        self.dialog_surface(area);
        self.bind(area, Surface);
        for (i, item) in items.into_iter().enumerate() {
            let t = self
                .app
                .staggered(Button::Ui(trigger), i as f32 * 0.055, 0.6);
            if t == 0. {
                continue;
            }
            let top = area.y + 10. + i as f32 * 50. + if i >= 5 { 9. } else { 0. };
            let r = rect(area.x + 10., top, area.w - 20., 47.);
            c.transform(r, 0.94 + 0.06 * t, (t - 1.) * 6.);
            self.menu_row(r, item, matches!(i, 0 | 5), matches!(i, 4 | 8));
            c.reset_transform();
        }
    }
    pub fn overlay(&self, panel: Panel) {
        let (d, c, p) = (self.d, self.c, &self.p);
        if let Panel::BookMenu(node, x, y) = panel {
            return self.book_menu(node, x as f32, y as f32);
        }
        if let Panel::FileMenu(side, x, y) = panel {
            return self.file_menu(side, x as f32, y as f32);
        }
        c.scrim_at(rect(0., 0., d.width, d.height), self.effect(Show(panel)));
        if panel == Panel::SshRoute {
            return self.ssh_panel();
        }
        if panel == Panel::Editor && d.deck_editor() {
            return self.deck_editor();
        }
        let site = panel == Panel::Editor && d.kind == McpSite;
        let external = panel == Panel::Editor && matches!(d.kind, ExternalProtocol(_));
        let w = if site { 590. } else { 488. };
        let notice = || assistant::wrap(&d.notice, 46);
        let h = match panel {
            Panel::Editor if matches!(d.kind, SshRoute(access_route::Action::Proxy(_))) => 411.,
            Panel::Editor if external => 426.,
            Panel::Editor => 156. + 65. * d.edit.len() as f32,
            Panel::Source => 287.,
            Panel::Alert => 157. + 22. * notice().take(16).count() as f32,
            Panel::Help => 570.,
            Panel::More if d.page == Terminal => 554.,
            Panel::Access if self.app.bulk.busy() => 150.,
            Panel::Access => 438.,
            Panel::Sort => 404.,
            Panel::Tools if d.page == Servers => 550.,
            Panel::Search => 556.,
            Panel::Pick => 450.,
            _ => 400.,
        };
        let x = (d.width - w) / 2.;
        let y = (d.height - h) / 2.;
        let title = match panel {
            Panel::Containers => return self.containers_panel(),
            Panel::Fleet => return self.fleet_panel(),
            Panel::UploadAccess(node) => return self.upload_panel(node),
            Panel::KeyPicker(i) => return self.key_picker(i),
            Panel::SshRoute | Panel::FileMenu(..) | Panel::BookMenu(..) => unreachable!(),
            Panel::Typography => return self.typography_panel(),
            Panel::Background => return self.background_panel(),
            Panel::Sync => return self.sync_panel(),
            Panel::Maintenance | Panel::Welcome => {
                return self.manage_panel(panel == Panel::Welcome);
            }
            Panel::Sort => tr!("Сортировка серверов"),
            Panel::Create => return self.quick_menu(),
            Panel::Badges => return self.badge_picker(),
            Panel::Toolbox => return self.tools(),
            Panel::More => tr!("Сеанс"),
            Panel::Tools => tr!("Инструменты"),
            Panel::Search => tr!("Поиск и команды"),
            Panel::Archive => return self.archive_panel(),
            Panel::Events => return self.alert_panel(),
            Panel::Help => tr!("Горячие клавиши"),
            Panel::Alert => "VeyShell",
            Panel::Pick => tr!("Выбрать сервер"),
            Panel::Source => tr!("Мастер миграции"),
            Panel::Roles => return self.role_panel(),
            Panel::Migration => return self.migration_panel(),
            Panel::Access => tr!("Доступ к серверам"),
            Panel::Editor => match d.kind {
                ExternalProtocol(_) => tr!("Другие подключения"),
                Role(roles::Action::Name) => tr!("Название роли"),
                Role(roles::Action::Port) => tr!("HTTP на сервере"),
                Hardware(_) => tr!("Характеристики сервера"),
                Migrate(migration::Action::Login) => tr!("Логин для пустых полей"),
                Migrate(_) => tr!("Фильтр миграции"),
                SharedPassword => tr!("Общий пароль"),
                AiSettings => tr!("Ключ ИИ"),
                McpSite => tr!("Сайт по SFTP · передать агенту"),
                Journal(journal::Command::Telegram) => tr!("Уведомления в Telegram"),
                FillLogins => tr!("Заполнить пустые логины"),
                Ops(Operation::Compose) => "MultiExec",
                Ops(Operation::RequestNames) => tr!("Группировка с ИИ"),
                MakeDir(_) => tr!("Новая папка"),
                NewFile(_) => tr!("Новый файл"),
                PathEdit(_) => tr!("Перейти в папку"),
                Rename => tr!("Переименовать"),
                Arrange(arrange::Action::Rename(_)) => tr!("Переименовать папку"),
                Arrange(_) => tr!("Переместить в папку"),
                SshRoute(access_route::Action::Proxy(kind)) => kind.label(),
                SshRoute(_) => tr!("Поиск шлюза"),
                Viewer => tr!("Просмотр файлов SFTP"),
                RenameProfile(_) => tr!("Переименовать сервер"),
                Permissions => tr!("Права на сервере"),
                MakeLink => tr!("Символическая ссылка"),
                Chart(_) => tr!("Поиск процессов"),
                Watch(_) => tr!("Фильтр"),
                Snippet(action) => action.title(),
                Ask(assistant::Action::Configure) => tr!("Модель и ключ API"),
                Ask(assistant::Action::Commands) => tr!("Предложить команды"),
                Ask(assistant::Action::EditCommand) => tr!("Изменить команду"),
                Ask(_) => tr!("Вопрос ассистенту"),
                Project(crate::projects::Action::Configure) => tr!("Анализ через API"),
                Project(_) => tr!("Проект на сервере"),
                Route(action) => action.title(),
                _ => tr!("Поиск"),
            },
        };
        let icon = match panel {
            Panel::Sort => "sort",
            Panel::More => "terminal",
            Panel::Tools => "category",
            Panel::Search => "search",
            Panel::Help => "keyboard",
            Panel::Alert => "notifications",
            Panel::Pick => "dns",
            Panel::Source => "download",
            Panel::Access => "key",
            _ => match d.kind {
                ExternalProtocol(_) | SshRoute(access_route::Action::Proxy(_)) => "conversion_path",
                Hardware(_) => "memory",
                Role(_) => "group",
                SharedPassword | FillLogins | AiSettings | Permissions => "key",
                Ops(_) => "code_blocks",
                Ask(_) => "neurology",
                MakeDir(_) | PathEdit(_) | Arrange(_) | Project(_) | McpSite => "folder_open",
                Watch(_) | Chart(_) | SearchHost | SshRoute(_) => "search",
                Route(_) => "conversion_path",
                _ => "edit",
            },
        };
        let area = rect(x, y, w, h);
        c.transform(area, 0.94 + 0.06 * self.fade(Show(panel)), 0.);
        self.dialog_surface(area);
        self.bind(area, Surface);
        self.dialog_header(rect(x + 20., y + 16., w - 40., 46.), title, icon);
        let group = |top: f32, items: &[MenuEntry<'_>]| {
            self.menu_group(
                rect(x + 18., y + top, w - 36., 50. * items.len() as f32 - 3.),
                items,
            )
        };
        match panel {
            Panel::Typography
            | Panel::Containers
            | Panel::Fleet
            | Panel::KeyPicker(_)
            | Panel::Background
            | Panel::Sync
            | Panel::Maintenance
            | Panel::Welcome
            | Panel::Archive
            | Panel::SshRoute
            | Panel::FileMenu(..)
            | Panel::UploadAccess(_)
            | Panel::BookMenu(..) => {
                unreachable!()
            }
            Panel::Sort => self.sort_menu(area),
            Panel::Create | Panel::Badges | Panel::Toolbox | Panel::Migration | Panel::Roles => {
                unreachable!()
            }
            Panel::More => {
                let terminal = d.page == Terminal;
                if terminal {
                    let inspector = if d.custom.ssh_only || d.docked || d.zoom || d.body().w <= 790.
                    {
                        (Go(Sftp), "folder_open", tr!("Открыть SFTP"))
                    } else {
                        (
                            Inspectors,
                            "equalizer",
                            if d.inspector {
                                tr!("Скрыть инспектор")
                            } else {
                                tr!("Показать инспектор")
                            },
                        )
                    };
                    group(
                        76.,
                        &[
                            (
                                SshOnly,
                                "terminal",
                                if d.custom.ssh_only {
                                    tr!("Выключить «Только SSH»")
                                } else {
                                    tr!("Только SSH · приостановить автоопрос")
                                },
                            ),
                            inspector,
                            (Clear, "mop", tr!("Очистить экран")),
                        ],
                    );
                }
                let offset = if terminal { 158. } else { 0. };
                group(
                    76. + offset,
                    &[
                        (Go(Servers), "dns", tr!("Серверы")),
                        (Go(Tunnels), "language", tr!("Браузер и приложения")),
                        (Go(History), "history", tr!("История")),
                        (
                            Ops(Operation::Open),
                            "code_blocks",
                            tr!("MultiExec и пресеты"),
                        ),
                    ],
                );
                group(
                    285. + offset,
                    &[
                        (Disconnect, "power_settings_new", tr!("Отключить")),
                        (CloseReal, "close", tr!("Закрыть вкладку")),
                    ],
                );
            }
            Panel::Tools => {
                let pages = std::array::from_fn::<_, 5, _>(|i| {
                    let (page, icon, title) = RAIL[i];
                    (Go(page), icon, title)
                });
                group(76., &pages);
                let tools = [
                    (Go(Tunnels), "language", tr!("Браузер")),
                    (
                        SshRoute(access_route::Action::Open(d.selected)),
                        "key",
                        tr!("Прокси и вход SSH"),
                    ),
                    (
                        CopyMcp(d.selected),
                        "content_copy",
                        tr!("Скопировать MCP для агента"),
                    ),
                    (
                        External(Some(d.selected)),
                        "conversion_path",
                        external::LABEL,
                    ),
                ];
                group(335., &tools[..if d.page == Servers { 4 } else { 1 }]);
            }
            Panel::Search | Panel::Pick => {
                group(
                    76.,
                    &[
                        (SearchHost, "search", tr!("Поиск по серверам")),
                        (Login, "add", tr!("Подключить сервер")),
                        (External(None), "conversion_path", external::LABEL),
                    ],
                );
                group(
                    235.,
                    &[
                        (Go(Servers), "dns", tr!("Все серверы")),
                        (Go(Terminal), "terminal", tr!("Терминал")),
                        (Go(Sftp), "folder_open", tr!("Файлы SFTP")),
                        (Go(Projects), "folder", tr!("Проекты")),
                    ],
                );
                if panel == Panel::Search {
                    group(
                        444.,
                        &[
                            (
                                Ops(Operation::Open),
                                "code_blocks",
                                tr!("MultiExec и пресеты"),
                            ),
                            (
                                Digest(fleet::Command::Open),
                                "equalizer",
                                tr!("Сводка по серверам"),
                            ),
                        ],
                    )
                }
            }
            Panel::Events => unreachable!(),
            Panel::Help => {
                let keys = [
                    ("Ctrl + Shift + T", tr!("Открыть сеанс")),
                    ("Ctrl + Tab", tr!("Сменить вкладку")),
                    ("Ctrl + Shift + S", tr!("Разделить терминал")),
                    ("Ctrl + Shift + C", tr!("Копировать выделение")),
                    ("Ctrl + Shift + Y", tr!("Вывод последней команды")),
                    ("Ctrl + Shift + O", tr!("Вывод нескольких команд")),
                    ("Shift + PgUp/Dn", tr!("Прокрутка терминала")),
                    ("Ctrl + Shift + V", tr!("Вставить в терминал")),
                    ("F11", tr!("Режим фокуса")),
                    ("Ctrl + Shift + M", tr!("MultiExec и пресеты")),
                    ("Ctrl + Shift + F", tr!("Панель SFTP в терминале")),
                    (tr!("Ctrl + клик"), tr!("Выбрать файлы и папки SFTP")),
                    (tr!("Shift + клик"), tr!("Выбрать диапазон в SFTP")),
                    ("F8 / F9", tr!("Аналитика / архив мониторинга")),
                    ("Ctrl + ,", tr!("Настройки")),
                    ("Ctrl + Shift + 1…6", tr!("Быстрые действия")),
                    ("Ctrl + + / − / 0", tr!("Размер шрифта терминала")),
                ];
                for (i, (shortcut, action)) in keys.into_iter().enumerate() {
                    let top = y + 66. + i as f32 * 26.;
                    let key = rect(x + 22., top, 144., 23.);
                    c.fill(key, 9., p.high);
                    c.center(key, shortcut, Font::SmallMono, p.fg);
                    self.text(rect(x + 182., top, w - 201., 23.), action);
                }
                self.button(
                    rect(x + w - 184., y + h - 58., 164., 40.),
                    Go(Settings),
                    tr!("Настройки"),
                    "settings",
                    true,
                )
            }
            Panel::Alert => {
                let mut lines = notice();
                for i in 0..16 {
                    let Some(line) = lines.next() else { break };
                    let r = rect(x + 24., y + 74. + i as f32 * 22., w - 48., 22.);
                    if i == 15 && lines.next().is_some() {
                        self.text(r, &format!("{}…", line.trim_end()));
                        self.text_button(
                            rect(x + 18., y + h - 63., 219., 43.),
                            ReadNotice,
                            tr!("Показать целиком"),
                            "article",
                        );
                    } else {
                        self.text(r, line);
                    }
                }
                self.button(
                    rect(x + w - 146., y + h - 63., 126., 43.),
                    Dismiss,
                    tr!("Закрыть"),
                    "",
                    true,
                )
            }
            Panel::Access => {
                if self.app.bulk.busy() {
                    self.text(
                        rect(x + 24., y + 86., w - 48., 40.),
                        tr!("Сохраняем параметры входа в Windows…"),
                    );
                } else {
                    c.fill(rect(x + 18., y + 75., w - 36., 84.), 18., p.warm);
                    c.label(
                        rect(x + 33., y + 82., w - 66., 24.),
                        &tr!(format!("Выбрано профилей · {}", self.app.bulk.count())),
                        Font::Label,
                        p.ink,
                    );
                    self.small(
                        rect(x + 33., y + 106., w - 66., 21.),
                        tr!("Сохранённые пароли и ключи останутся прежними."),
                    );
                    self.small(
                        rect(x + 33., y + 127., w - 66., 21.),
                        tr!("Профили без логина будут пропущены."),
                    );
                    group(
                        169.,
                        &[
                            (
                                SharedPassword,
                                "password",
                                tr!("Один пароль для выбранных серверов"),
                            ),
                            (
                                CsvPasswords,
                                "file_open",
                                tr!("Пароли из MobaXterm, CSV или TSV"),
                            ),
                            (LinkKey, "key", tr!("Привязать файл ключа SSH")),
                            (PasswordTemplate, "download", tr!("Шаблон CSV без паролей")),
                        ],
                    );
                    if self.app.bulk.missing() {
                        self.button(
                            rect(x + 24., y + h - 53., 212., 38.),
                            FillLogins,
                            tr!("Заполнить логины"),
                            "",
                            true,
                        );
                    }
                    self.button(
                        rect(x + w - 139., y + h - 53., 117., 38.),
                        Dismiss,
                        tr!("Пропустить"),
                        "",
                        false,
                    );
                }
            }
            Panel::Source => {
                self.small(
                    rect(x + 24., y + 67., w - 48., 32.),
                    tr!("1 из 4  ·  Выберите источник. Файл останется на ПК."),
                );
                let sources = [
                    ("file_open", tr!("Termius · OpenSSH Config или CSV")),
                    ("files", "MobaXterm · .mxtsessions, .moba, INI"),
                    ("article", "OpenSSH Config"),
                ];
                let choices = std::array::from_fn::<_, 3, _>(|i| {
                    let (icon, title) = sources[i];
                    (Migrate(migration::Action::Open(i)), icon, title)
                });
                group(111., &choices);
            }
            Panel::Editor => {
                let labels = match d.kind {
                    ExternalProtocol(i) => {
                        self.external_controls(area, i);
                        vec![tr!("Адрес сервера · имя хоста или IP"), tr!("Порт")]
                    }
                    McpSite => vec![
                        tr!("Папка сайта с index.html · полный путь в Windows"),
                        tr!("Пользователь SSH"),
                        tr!("Адрес сервера · имя хоста или IP"),
                        tr!("Порт SSH"),
                        tr!("Папка выпусков на сервере · существующий путь, например /srv/www"),
                        tr!("Ключ SSH · пусто для Windows OpenSSH Agent"),
                    ],
                    Role(roles::Action::Name) => vec![tr!("Имя · до 32 символов")],
                    Role(roles::Action::Port) => {
                        vec![tr!("Порт для 127.0.0.1/health · от 1 до 65535")]
                    }
                    Hardware(_) => vec![
                        tr!("CPU · логические ядра"),
                        tr!("RAM · ГиБ"),
                        tr!("Диск / · ГиБ"),
                    ],
                    Ops(Operation::Compose) => {
                        vec![tr!("Команда для выбранных SSH-сеансов · до 512 байт")]
                    }
                    Chart(_) => vec![tr!("Имя процесса или PID")],
                    Watch(_) => vec![tr!("Искать текст · пустая строка сбрасывает фильтр")],
                    Snippet(action) => action.fields(),
                    Ask(assistant::Action::EditCommand) => {
                        vec![tr!("Команда · до 512 байт, ASCII и русские буквы")]
                    }
                    Ask(assistant::Action::Question) => {
                        vec![tr!("Вопрос · до 500 символов, без секретов")]
                    }
                    Journal(journal::Command::Telegram) => vec![
                        tr!("Имя сервера в сообщениях · до 48 знаков"),
                        tr!("Числовой ID чата · например −100…"),
                        tr!("Токен бота · сохранится только на сервере"),
                    ],
                    AiSettings
                    | Ops(Operation::RequestNames)
                    | Project(crate::projects::Action::Configure)
                    | Ask(assistant::Action::Configure | assistant::Action::Commands) => vec![
                        tr!("URL Chat Completions · HTTPS или 127.0.0.1"),
                        tr!("Модель"),
                        d.ai_key_label(),
                    ],
                    Project(_) => vec![
                        tr!("Название проекта"),
                        tr!("Каталог Linux · например /opt/app"),
                    ],
                    Route(action) => action.fields(),
                    PathEdit(_) => vec![tr!("Путь")],
                    MakeLink => vec![
                        tr!("Имя ссылки на сервере"),
                        tr!("Цель · например ../bin/start"),
                    ],
                    Permissions => vec![tr!("Режим Unix · например 0755")],
                    Rename | MakeDir(_) | NewFile(_) => vec![tr!("Имя")],
                    Arrange(arrange::Action::Rename(_)) => vec![tr!("Новое название папки")],
                    Arrange(_) => vec![tr!("Путь · Web / Prod  ·  пустое поле — в корень")],
                    SshRoute(access_route::Action::Proxy(_)) => {
                        vec![
                            tr!("Адрес прокси · хост:порт"),
                            tr!("Логин прокси · необязательно"),
                            if d.ssh_route
                                .as_deref()
                                .is_some_and(|e| e.has_password(d.kind))
                            {
                                tr!("Пароль сохранён · для замены введите новый")
                            } else {
                                tr!("Пароль прокси")
                            },
                        ]
                    }
                    SshRoute(_) => vec![tr!("Имя, группа, логин или адрес сервера")],
                    Viewer => vec![tr!("Расширения через запятую · log, txt, json")],
                    RenameProfile(_) => vec![tr!("Имя в VeyShell · до 80 символов")],
                    Migrate(migration::Action::Login) => {
                        vec![tr!("Пользователь SSH · пустое поле отменит подстановку")]
                    }
                    Migrate(_) => vec![tr!("Сервер, папка, логин, адрес или имя ключа")],
                    SharedPassword => vec![tr!("Пароль"), tr!("Повторите пароль")],
                    FillLogins => vec![tr!("Логин для профилей без пользователя")],
                    SearchHost => vec![tr!("Имя, адрес или группа")],
                    _ => vec![
                        tr!("Имя"),
                        tr!("Адрес"),
                        tr!("Порт"),
                        tr!("Пользователь"),
                        tr!("Группа"),
                    ],
                };
                for (i, title) in labels.iter().enumerate() {
                    let pick = site && matches!(i, 0 | 5);
                    let field = rect(
                        x + 22.,
                        y + if external { 130. } else { 76. } + i as f32 * 65.,
                        w - if pick { 144. } else { 44. },
                        59.,
                    );
                    if pick {
                        self.button(
                            rect(x + w - 114., field.y + 6., 92., 47.),
                            PickSite(i),
                            tr!("Обзор"),
                            "",
                            false,
                        );
                    }
                    let on = i == d.edit_idx;
                    let hover = d.hover == Some(Focus(i));
                    c.fill(
                        field,
                        17.,
                        if on {
                            p.fg
                        } else if hover {
                            p.hover
                        } else {
                            p.high
                        },
                    );
                    c.fill(
                        field.inset(2.),
                        15.,
                        if on && d.select_all {
                            p.sel
                        } else if on {
                            p.warm
                        } else {
                            p.high
                        },
                    );
                    c.label(
                        rect(field.x + 15., field.y + 5., field.w - 30., 21.),
                        title,
                        Font::Caption,
                        if on { p.fg } else { p.sub },
                    );
                    self.text(
                        rect(field.x + 15., field.y + 24., field.w - 30., 29.),
                        &format!(
                            "{}{}",
                            if d.api_secret(i) {
                                "•".repeat(d.edit[i].chars().count().min(28))
                            } else {
                                tail(&d.edit[i], if site && !pick { 58 } else { 43 })
                            },
                            if on { "│" } else { "" }
                        ),
                    );
                    self.bind(field, Focus(i))
                }
                if matches!(d.kind, SshRoute(access_route::Action::Proxy(_))) {
                    self.small(
                        rect(x + 24., y + 276., w - 48., 21.),
                        tr!("Можно вставить в адрес сразу хост:порт:логин:пароль."),
                    );
                    self.small(
                        rect(x + 24., y + 298., w - 48., 21.),
                        tr!("Пароль передаётся до прокси без шифрования."),
                    );
                    self.text_button(
                        rect(x + 16., y + h - 64., 132., 43.),
                        Dismiss,
                        tr!("Отмена"),
                        "",
                    );
                }
                if d.ai_editor() {
                    self.ai_key_control(rect(x + 22., y + h - 64., w - 207., 43.));
                }
                if external {
                    c.reset_transform();
                    return;
                }
                if site {
                    let bottom = y + h - 64.;
                    self.text_button(rect(x + 16., bottom, 80., 43.), SiteToml, "TOML", "");
                    self.text_button(rect(x + 100., bottom, 82., 43.), SiteJson, "JSON", "");
                    self.text_button(
                        rect(x + 186., bottom, 115., 43.),
                        RevokeSite,
                        tr!("Отозвать"),
                        "",
                    );
                    self.button(
                        rect(x + w - 264., bottom, 242., 43.),
                        SaveEdit,
                        tr!("Скопировать для агента"),
                        "content_copy",
                        true,
                    );
                    c.reset_transform();
                    return;
                }
                if d.kind == Viewer {
                    self.text_button(
                        rect(x + 12., y + h - 64., 110., 43.),
                        ViewerList,
                        tr!("Правила"),
                        "",
                    );
                    self.text_button(
                        rect(x + 125., y + h - 64., 116., 43.),
                        ViewerReset,
                        tr!("Сбросить"),
                        "",
                    );
                }
                if matches!(d.kind, RenameProfile(_)) {
                    self.button(
                        rect(x + 22., y + h - 64., 100., 43.),
                        Dismiss,
                        tr!("Отмена"),
                        "",
                        false,
                    );
                }
                if matches!(d.kind, Hardware(_)) {
                    self.small(
                        rect(x + 22., y + h - 69., 255., 22.),
                        tr!("Пустые поля очищают значения."),
                    );
                    self.small(
                        rect(x + 22., y + h - 47., 255., 22.),
                        tr!("Мониторинг обновит данные."),
                    );
                }
                self.button(
                    rect(x + w - 174., y + h - 64., 151., 43.),
                    SaveEdit,
                    if matches!(d.kind, SshRoute(access_route::Action::Proxy(_))) {
                        tr!("Далее")
                    } else if d.kind == Viewer {
                        tr!("Выбрать .exe")
                    } else if matches!(d.kind, Ops(_) | SharedPassword | Migrate(_)) {
                        tr!("Проверить")
                    } else if matches!(d.kind, Route(_)) {
                        tr!("Открыть")
                    } else if matches!(
                        d.kind,
                        Ask(assistant::Action::Configure | assistant::Action::Commands)
                    ) {
                        tr!("Проверить")
                    } else if d.kind == Project(crate::projects::Action::Configure) {
                        tr!("Предпросмотр")
                    } else if matches!(
                        d.kind,
                        SearchHost | Watch(_) | Chart(_) | Snippet(crate::snippets::Action::Search)
                    ) {
                        tr!("Найти")
                    } else {
                        tr!("Сохранить")
                    },
                    "check",
                    true,
                )
            }
        }
        c.reset_transform();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_context_menu_preserves_margins_and_row_space_at_client_edges() {
        for (x, y) in [(0., 0.), (879., 619.), (1100., 700.)] {
            let menu = popup_bounds(rect(x, y, 298., 58. + 42. * 12.), 880., 620.);
            assert!(menu.x >= 8. && menu.y >= 8.);
            assert!(menu.x + menu.w <= 872. && menu.y + menu.h <= 612.);
            assert!(menu.w == 298. && menu.h == 562.);
        }
    }
}
