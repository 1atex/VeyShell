use super::*;
use folders::Row;
use veyra_i18n::tr;
impl HostInfo {
    pub(super) fn matches_query(&self, query: &str) -> bool {
        if query.is_empty() {
            return true;
        }
        self.matches_lowercase(&query.trim().to_lowercase())
    }
    pub(super) fn matches_lowercase(&self, query: &str) -> bool {
        [
            self.name.as_str(),
            &self.group,
            &self.ip,
            &self.user,
            self.city,
        ]
        .iter()
        .any(|v| v.to_lowercase().contains(query))
    }

    pub(super) fn address(&self) -> String {
        if self.ip.contains(':') && !self.ip.starts_with('[') {
            format!("[{}]:{}", self.ip, self.port)
        } else {
            format!("{}:{}", self.ip, self.port)
        }
    }
}

struct HostList<'a> {
    rows: std::borrow::Cow<'a, [Row]>,
    header: f32,
    height: f32,
    limit: usize,
}

fn host_radius(height: f32, full: bool, edge: bool, shape: f32) -> f32 {
    let rest = if !full {
        10.
    } else if edge {
        (height / 3.).min(20.)
    } else {
        6.
    };
    rest + (height * 0.5 - rest) * shape
}

impl Desk {
    fn host_list(&self, hosts: &[HostInfo], full: bool) -> HostList<'_> {
        let rows = self.host_rows(hosts);
        let header = if self.height >= 810. { 38. } else { 30. };
        let area = self.height - if full { 220. } else { 245. };
        let height = if self.compact {
            43.
        } else if full {
            ((area - 129.) / 8.).clamp(48., 65.)
        } else {
            ((area - 118.) / 8.).clamp(42., 58.)
        };
        // When a page starts inside a folder, repeat its heading with the full path.
        let mut used = 0.;
        let mut limit = rows.len();
        for (n, row) in rows.iter().enumerate().rev() {
            let host = matches!(row, Row::Host { .. });
            used += if host { height } else { header };
            if used > area {
                break;
            }
            if used + if host { header } else { 0. } <= area - 38. {
                limit = n;
            }
        }
        if used <= area {
            limit = 0;
        }
        HostList {
            rows,
            header,
            height,
            limit,
        }
    }
    pub(super) fn scroll_hosts(&mut self, step: i32) {
        let hosts = &self.saved;
        let limit = self.host_list(hosts, self.page == Servers).limit;
        self.offset = self
            .offset
            .min(limit)
            .saturating_add_signed(step as isize)
            .min(limit);
    }
}
impl Frame<'_> {
    pub fn shell(&self, hosts: &[HostInfo]) {
        let (d, c, p) = (self.d, self.c, &self.p);
        if d.zoom {
            return;
        }
        let w = d.width;
        if !d.background.custom_surface() {
            c.fill(rect(0., 0., w, 60.), 0., p.rail);
            c.fill(rect(0., 60., 80., d.height - 60.), 0., p.rail);
        }
        crate::art::logo(c, p.fg, p.green);
        c.label(rect(69., 3., 100., 52.), "VeyShell", Font::Heading, p.ink);
        self.bind(rect(10., 4., 148., 50.), Go(Servers));
        let start = 218.;
        self.ib(
            start - 49.,
            11.,
            if matches!(d.page, Servers | Connect) {
                Go(Terminal)
            } else {
                Sidebar
            },
            if !matches!(d.page, Servers | Connect) {
                "dock_to_right"
            } else {
                "terminal"
            },
        );
        let end = w - 249.;
        let tabs = &self.app.tabs;
        let step = ((end - start - 36.) / tabs.len() as f32).min(160.);
        let selection = self.selection(RealTab(self.app.current), self.app.current);
        for (i, t) in tabs.iter().enumerate() {
            let x = start + step * t.position as f32;
            let a = RealTab(i);
            let tab = rect(x, 9., step - 3., 40.);
            let hover = d.hover == Some(a) || d.hover == Some(Close(i));
            if i == self.app.current || hover || !d.background.custom_surface() {
                c.fill(
                    tab,
                    12. + 8. * selection.shape(i),
                    selection.tint(i, if hover { p.hover } else { p.rail }, p.sel),
                );
            }
            self.bind(tab, a);
            let close = !t.pinned
                && step >= 65.
                && (hover || i == self.app.current || d.down == Some(Close(i)));
            if close {
                self.ib(x + step - 38., 11., Close(i), "close");
            } else if t.pinned {
                tab_strip::pin(c, tab, p.fg);
            }
            let color = selection.tint(i, p.ink, p.fg);
            if step >= 84. {
                c.dot(
                    x + 15.,
                    29.,
                    3.5,
                    if t.is_online() { p.green } else { p.sub },
                );
                c.label(
                    rect(
                        x + 24.,
                        9.,
                        step - if close || t.pinned { 60. } else { 31. },
                        40.,
                    ),
                    t.display_title(),
                    Font::Heavy,
                    color,
                );
            } else {
                let trailing = if close || (t.pinned && step >= 55.) {
                    30.
                } else {
                    0.
                };
                c.center(
                    rect(tab.x, tab.y, tab.w - trailing, tab.h),
                    &(t.position + 1).to_string(),
                    Font::Heavy,
                    color,
                )
            }
        }
        self.ib(
            start + tabs.len() as f32 * step,
            11.,
            Show(Panel::Pick),
            "add",
        );
        self.button(
            rect(w - 243., 11., 82., 36.),
            Show(Panel::Search),
            "Ctrl K",
            "search",
            false,
        );
        self.ib(w - 156., 11., Show(Panel::Events), "notifications");
        if self.app.alerts.unread() {
            c.dot(w - 131., 21., 6., p.rail);
            c.dot(w - 131., 21., 4.5, p.error);
        }
        self.text_button(
            rect(w - 117., 11., 107., 36.),
            Go(Agent),
            tr!("Ассистент"),
            "neurology",
        );
        let plus = rect(13., 77., 54., 54.);
        if d.panel != Some(Panel::Create) {
            let trigger = Show(Panel::Create);
            let pressed = d.down == Some(trigger);
            c.fill(
                plus,
                if pressed { 12. } else { 17. },
                if d.hover == Some(trigger) {
                    mix(p.fg, p.on, 0.1)
                } else {
                    p.fg
                },
            );
            c.symbol("add", plus, if pressed { 23. } else { 27. }, p.on);
            self.bind(plus, trigger);
        }
        let height = ((d.height - 153.) / RAIL.len() as f32).min(65.);
        for (i, (page, icon, title)) in RAIL.into_iter().enumerate() {
            if d.page == Terminal
                && self.app.tabs[self.app.current].embedded.is_some()
                && !matches!(page, Servers | Terminal | Settings)
            {
                continue;
            }
            if d.page == Terminal
                && d.custom.ssh_only
                && matches!(page, Tunnels | History | Snippets)
            {
                continue;
            }
            let y = if d.page == Terminal
                && self.app.tabs[self.app.current].embedded.is_some()
                && page == Terminal
            {
                147. + height
            } else if i < 7 {
                147. + i as f32 * height
            } else {
                d.height - 6. - (RAIL.len() - i) as f32 * height
            };
            let a = Go(page);
            let selected = page == d.page
                || (page == Overview && SECTIONS.iter().any(|(s, _, _)| *s == d.page));
            let r = rect(11., y, 58., (height - 20.).min(34.));
            let pressed = d.down == Some(a);
            if selected || d.hover == Some(a) || pressed {
                let t = if pressed {
                    0.
                } else if selected {
                    self.fade(a)
                } else {
                    1.
                };
                let dx = 12. * (1. - t);
                c.fill(
                    rect(r.x + dx, r.y, r.w - 2. * dx, r.h),
                    11. + 6. * t,
                    if selected { p.sel } else { p.high },
                )
            }
            c.symbol(
                icon,
                r,
                if pressed {
                    19.
                } else if selected {
                    24.
                } else {
                    22.
                },
                if selected { p.fg } else { p.sub },
            );
            c.center(
                rect(0., y + r.h, 78., 19.),
                title,
                if !selected || height < 55. {
                    Font::Caption
                } else {
                    Font::Heavy
                },
                if selected { p.fg } else { p.sub },
            );
            self.bind(rect(0., y, 78., height), a)
        }
        if d.sidebar() == 0. {
            return;
        }
        let x = 80.;
        let sw = d.sidebar();
        let sidebar = rect(x, 66., sw, d.height - 72.);
        c.fill(rect(x, 66., sw, d.height - 72.), 26., p.card);
        self.title(rect(x + 17., 73., 117., 37.), tr!("Серверы"));
        self.bind(rect(x + 8., 70., 145., 41.), Go(Servers));
        c.symbol("arrow_outward", rect(x + 111., 82., 22., 28.), 15., p.sub);
        self.button(rect(x + sw - 53., 79., 36., 36.), Login, "", "add", false);
        self.button(
            rect(x + 15., 127., sw - 30., 40.),
            SearchHost,
            if d.query.is_empty() {
                tr!("Найти сервер")
            } else {
                &d.query
            },
            "search",
            false,
        );
        self.hosts(rect(x + 8., 176., sw - 16., d.height - 245.), hosts, false);
        self.text_button(
            rect(x + 10., d.height - 55., sw - 20., 39.),
            Import,
            tr!("Импорт серверов"),
            "download",
        );
        c.tint(sidebar, p.base, 0.62 * (1. - self.effect(Sidebar)));
    }
    pub fn hosts(&self, r: Rect, hosts: &[HostInfo], full: bool) {
        let (c, d, p) = (self.c, self.d, &self.p);
        let HostList {
            rows,
            header,
            height,
            limit,
        } = d.host_list(hosts, full);
        let offset = d.offset.min(limit);
        let bottom = r.y + r.h - if limit > 0 { 38. } else { 0. };
        let mut y = r.y;
        let total = rows.len();
        let mut visible = 0;
        let index = d.selected;
        let tree = d.directory();
        let draw_header = |id, count: usize, y, sticky: bool| {
            let path = tree.path(id);
            let search = !d.query.trim().is_empty();
            let closed = !search && d.folded.contains(path);
            let indent = if sticky {
                0.
            } else {
                tree.depth(id).min(5) as f32 * 13.
            };
            let x = r.x + indent;
            let bulk = full;
            let menu = bulk && !path.is_empty() && r.w > 313.;
            let end = r.x + r.w - if bulk { 99. } else { 0. } - if menu { 35. } else { 0. };
            let action = Fold(id);
            if !search {
                let area = rect(r.x, y, end - r.x, 28.);
                self.bind(area, action);
                if d.hover == Some(action) {
                    c.fill(area, 10., p.hover);
                }
                let caret = rect(x, y, 22., 26.);
                let t = self.fade(action);
                c.rotate(caret, 90. * if closed { 1. - t } else { t });
                c.symbol("chevron_right", caret, 17., p.sub);
                c.reset_transform();
            }
            c.symbol(
                if closed { "folder" } else { "folder_open" },
                rect(x + 20., y, 22., 26.),
                17.,
                p.fg,
            );
            let label = if path.is_empty() {
                tr!("Без группы")
            } else if sticky {
                path
            } else {
                path.rsplit('\\').next().unwrap()
            };
            let width = end - x - 86.;
            c.label(
                rect(x + 46., y, width, 26.),
                &components::tail(label, (width / 7.5) as usize),
                Font::Heavy,
                p.sub,
            );
            c.center(
                rect(end - 38., y, 36., 28.),
                &count.to_string(),
                Font::Caption,
                p.sub,
            );
            if search {
                self.bind(rect(r.x, y, end - r.x, 28.), action);
            }
            if menu {
                self.text_button(
                    rect(end + 1., y, 33., 27.),
                    Show(Panel::BookMenu(
                        arrange::Node::Folder(id),
                        end as u16,
                        (y + 28.) as u16,
                    )),
                    "",
                    "more_horiz",
                );
            }
            if bulk {
                self.text_button(
                    rect(r.x + r.w - 95., y, 95., 27.),
                    BulkFolder(id),
                    tr!("Доступ"),
                    "key",
                );
            }
        };
        if let Some(Row::Host { parent, .. }) = rows.get(offset)
            && let Row::Folder { id, count } = rows[*parent]
        {
            draw_header(id, count, y, true);
            y += header;
        }
        for &row in &rows[offset..] {
            let (i, parent) = match row {
                Row::Folder { id, count } => {
                    if y + header > bottom {
                        break;
                    }
                    draw_header(id, count, y, visible == 0 && offset > 0);
                    y += header;
                    visible += 1;
                    continue;
                }
                Row::Host { index, parent } => (index, parent),
            };
            let h = &hosts[i];
            let Row::Folder { id, .. } = rows[parent] else {
                unreachable!()
            };
            let dx = tree.depth(id).min(5) as f32 * 13.;
            let r = rect(r.x + dx, r.y, r.w - dx, r.h);
            if y + height > bottom {
                break;
            }
            let selected = index == i;
            let a = Inspect(i);
            let item = rect(r.x, y, r.w, height - 3.);
            self.bind(item, a);
            let row = offset + visible;
            let first = row == offset || row == parent + 1;
            let last =
                y + 2. * height > bottom || !matches!(rows.get(row + 1), Some(Row::Host { .. }));
            let weight = self.app.host_weight(i);
            let active = weight.color;
            let radius = |edge| host_radius(item.h, full, edge, weight.shape);
            let hover = [
                a,
                RenameProfile(i),
                Pin(i),
                QuickLogin(i),
                Badge(badges::Pick::Open(i)),
            ]
            .into_iter()
            .any(|a| d.hover == Some(a));
            let bg = mix(if hover { p.high } else { p.card }, p.sel, active);
            if full || bg != p.card {
                c.stacked(item, radius(first), radius(last), bg);
            }
            let cy = (y + item.h / 2.).round();
            let size = (height - 9.).min(if full { 41. } else { 34. });
            let badge = rect(r.x + 9., cy - size / 2., size, size);
            if full {
                self.bind(badge, Badge(badges::Pick::Open(i)));
            }
            self.mark(badge, h, active);
            let tx = r.x + size + 20.;
            let end = r.x + r.w;
            let extra = if full { 40. } else { 0. };
            let tail = if full {
                extra + if r.w > 650. { 330. } else { 100. }
            } else {
                19.
            };
            let compact = height < 46.;
            let name = rect(
                tx,
                cy - if compact { 18. } else { 20. },
                end - tx - tail,
                if compact { 19. } else { 21. },
            );
            c.label(
                self.environment_badge(i, name, !full),
                &h.name,
                if full && !compact {
                    Font::Label
                } else {
                    Font::Heavy
                },
                mix(p.ink, p.fg, active),
            );
            let addr = if full {
                format!("{}@{}", h.user, h.address())
            } else if h.port != 22 {
                h.address()
            } else {
                h.ip.clone()
            };
            c.label(
                rect(
                    tx,
                    cy + 1.,
                    end - tx - tail,
                    if compact { 16. } else { 18. },
                ),
                &components::tail(&addr, ((end - tx - tail) / 7.2) as usize),
                Font::SmallMono,
                p.sub,
            );
            if full {
                if r.w > 650. {
                    let city = rect(end - 320. - extra, cy - 14., 135., 28.);
                    if let Some(spec) = h.hardware {
                        if h.city.is_empty() {
                            self.small(city, &spec.brief());
                        } else {
                            self.small(rect(city.x, cy - 19., city.w, 18.), h.city);
                            self.small(rect(city.x, cy, city.w, 18.), &spec.brief());
                        }
                    } else {
                        self.small(city, h.city);
                    }
                    c.label(
                        rect(end - 180. - extra, cy - 15., 82., 30.),
                        if h.online {
                            tr!("В сети")
                        } else {
                            tr!("Отключён")
                        },
                        Font::Caption,
                        if h.online { p.green } else { p.sub },
                    )
                }
                let connect = QuickLogin(i);
                let show_actions = selected || hover;
                if show_actions {
                    self.ib(end - 132., cy - 18., RenameProfile(i), "edit");
                } else {
                    self.bind(rect(end - 132., cy - 18., 36., 36.), RenameProfile(i));
                }
                if show_actions || d.pins.contains(&i) {
                    self.ib(
                        end - 92.,
                        cy - 18.,
                        Pin(i),
                        if d.pins.contains(&i) {
                            "star-fill"
                        } else {
                            "star"
                        },
                    );
                } else {
                    self.bind(rect(end - 92., cy - 18., 36., 36.), Pin(i));
                }
                if show_actions {
                    self.ib(end - 48., cy - 18., connect, "terminal");
                } else {
                    c.symbol(
                        "chevron_right",
                        rect(end - 44., cy - 14., 28., 28.),
                        17.,
                        p.sub,
                    );
                    self.bind(rect(end - 48., cy - 18., 36., 36.), connect);
                }
            } else if d.pins.contains(&i) {
                c.symbol(
                    "star-fill",
                    rect(end - 25., cy - 10., 20., 20.),
                    15.,
                    p.amber,
                )
            }
            y += height;
            visible += 1;
        }
        if visible == 0 {
            self.small(
                rect(r.x + 15., r.y + 10., r.w - 20., 26.),
                if hosts.is_empty() {
                    tr!("Добавьте первый сервер")
                } else {
                    tr!("Нет совпадений")
                },
            )
        }
        if limit > 0 {
            let bottom = r.y + r.h - 30.;
            c.fill(rect(r.x, bottom, r.w, 32.), 12., p.card);
            if offset > 0 {
                self.ib(r.x + 5., bottom - 2., NextHost(-1), "arrow_upward")
            }
            if offset < limit {
                self.ib(
                    r.x + r.w - 41.,
                    bottom - 2.,
                    NextHost(1),
                    "keyboard_arrow_down",
                )
            }
            c.center(
                rect(r.x + 48., bottom, r.w - 96., 32.),
                &format!("{}–{} / {}", offset + 1, offset + visible, total),
                Font::Caption,
                p.sub,
            )
        }
    }
    pub fn servers(&self, r: Rect, hosts: &[HostInfo]) {
        let (d, c, p) = (self.d, self.c, &self.p);
        if hosts.is_empty() {
            if d.page != Servers || d.panel == Some(Panel::Welcome) {
                return;
            }
            let x = r.x + r.w * 0.5;
            let y = r.y + r.h * 0.5;
            let badge = rect(x - 34., y - 116., 68., 68.);
            c.shape(badge, 2, 3, 1., p.sel);
            c.symbol("dns", badge, 32., p.fg);
            c.center(
                rect(x - 240., y - 33., 480., 38.),
                tr!("Список серверов пуст"),
                Font::Heading,
                p.ink,
            );
            c.center(
                rect(x - 260., y + 7., 520., 28.),
                tr!("Добавьте сервер, импортируйте подключения или восстановите книгу."),
                Font::Body,
                p.sub,
            );
            self.button(
                rect(x - 107., y + 55., 214., 46.),
                Show(Panel::Welcome),
                tr!("Начало работы"),
                "add",
                true,
            );
            if self.app.changes.available() || !self.app.toolbox.undo.is_empty() {
                self.text_button(
                    rect(x - 85., y + 112., 170., 41.),
                    UndoLabels,
                    tr!("Отменить"),
                    "arrow_back",
                );
            }
            return;
        }
        let x = r.x + 21.;
        let y = r.y + 24.;
        let end = r.x + r.w - 30.;
        let side = (r.w * 0.27).clamp(265., 360.);
        let w = end - side - x - 22.;
        c.label(rect(x, y, 148., 42.), tr!("Серверы"), Font::Brand, p.ink);
        c.fill(rect(x + 146., y + 8., 42., 25.), 13., p.high);
        c.center(
            rect(x + 146., y + 8., 42., 25.),
            &hosts.len().to_string(),
            Font::Caption,
            p.sub,
        );
        if (self.app.changes.available() || !self.app.toolbox.undo.is_empty()) && end - x > 470. {
            let right = end - 423.;
            let available = right - x - 194.;
            if available > 105. {
                self.text_button(
                    rect(right - 108., y, 108., 41.),
                    UndoLabels,
                    tr!("Отменить"),
                    "",
                );
            } else if available > 38. {
                self.button(
                    rect(right - 38., y, 38., 41.),
                    UndoLabels,
                    "",
                    "arrow_back",
                    false,
                );
            }
        }
        if end - x > 670.
            && !self.app.changes.available()
            && self.app.toolbox.undo.is_empty()
            && self.app.toolbox.reply.is_none()
        {
            let full = end - x > 794.;
            let width = if full { 164. } else { 42. };
            self.text_button(
                rect(end - 424. - width, y, width, 41.),
                Cloud(sync::Command::Open),
                if full {
                    tr!("Синхронизация")
                } else {
                    ""
                },
                "sync",
            );
            if self.app.vault_sync.warning.is_some() {
                c.fill(rect(end - 435., y + 5., 8., 8.), 4., p.amber);
            }
        }
        self.button(
            rect(end - 418., y, 144., 41.),
            Digest(fleet::Command::Open),
            tr!("Сводка"),
            "space_dashboard",
            false,
        );
        if self.app.toolbox.reply.is_some()
            && end - x > 830.
            && !self.app.changes.available()
            && self.app.toolbox.undo.is_empty()
        {
            self.small(rect(end - 614., y, 190., 41.), tr!("Подбираю имена…"));
        }
        self.text_button(
            rect(end - 268., y, 111., 41.),
            Import,
            tr!("Импорт"),
            "download",
        );
        self.button(
            rect(end - 151., y, 151., 41.),
            Login,
            tr!("Новый сервер"),
            "add",
            true,
        );
        let mut search_width = w - 258.;
        let width = if search_width >= 304. { 128. } else { 42. };
        self.sort_button(rect(x + search_width - width, y + 65., width, 42.));
        search_width -= width + 8.;
        if d.query.trim().is_empty() && search_width >= 180. {
            let close = d.folded.is_empty();
            let wide = search_width >= 325.;
            let width = if wide { 150. } else { 42. };
            self.text_button(
                rect(x + search_width - width, y + 65., width, 42.),
                FoldAll(close),
                if !wide {
                    ""
                } else if close {
                    tr!("Свернуть все")
                } else {
                    tr!("Развернуть все")
                },
                if close { "folder" } else { "folder_open" },
            );
            search_width -= width + 8.;
        }
        self.button(
            rect(x, y + 65., search_width, 42.),
            SearchHost,
            if d.query.is_empty() {
                if search_width < 145. {
                    tr!("Поиск")
                } else if search_width < 225. {
                    tr!("Найти сервер")
                } else {
                    tr!("Имя, адрес или группа")
                }
            } else {
                &d.query
            },
            "search",
            false,
        );
        self.segments(
            rect(x + w - 250., y + 65., 250., 42.),
            &[tr!("Все"), tr!("В сети"), tr!("Избранные")],
            d.scope,
            Scope,
        );
        self.hosts(rect(x, y + 120., w, d.height - y - 136.), hosts, true);
        let x = end - side;
        let y = y + 65.;
        c.stacked(rect(x, y, side, 181.), 30., 8., p.warm);
        let i = d.selected;
        if let Some(h) = hosts.get(i) {
            let avatar = rect(x + 16., y + 12., 46., 46.);
            self.mark(avatar, h, 1.);
            let pick = Badge(badges::Pick::Open(i));
            self.bind(avatar, pick);
            self.ib(x + 65., y + 17., pick, "palette");
            self.text_button(
                rect(end - 158., y + 20., 102., 36.),
                Journal(journal::Command::Profile(d.selected)),
                tr!("История"),
                "history",
            );
            self.ib(end - 53., y + 20., Edit, "settings");
            c.label(
                self.environment_badge(i, rect(x + 18., y + 62., side - 32., 30.), false),
                &h.name,
                Font::Heading,
                p.ink,
            );
            c.label(
                rect(x + 18., y + 93., side - 76., 24.),
                &tail(&h.address(), ((side - 76.) / 7.2) as usize),
                Font::SmallMono,
                p.sub,
            );
            self.ib(end - 54., y + 87., Copy, "content_copy");
            let action_width = (side - 82.) / 2.;
            self.button(
                rect(x + 14., y + 126., action_width, 41.),
                QuickLogin(i),
                "SSH",
                "terminal",
                true,
            );
            self.button(
                rect(x + 21. + action_width, y + 126., action_width, 41.),
                OpenSftp(i),
                "SFTP",
                "folder_open",
                false,
            );
            self.button(
                rect(end - 54., y + 126., 40., 41.),
                Show(Panel::Tools),
                "",
                "more_horiz",
                false,
            );
            let compact = d.height - y < 514.;
            let proxy_width = if compact { 112. } else { side };
            self.button(
                rect(x, y + 185., proxy_width, 42.),
                SshRoute(access_route::Action::Open(i)),
                if compact {
                    tr!("Прокси")
                } else {
                    tr!("Прокси и вход SSH")
                },
                "conversion_path",
                false,
            );
            let more = if compact {
                rect(x + 117., y + 185., side - 117., 42.)
            } else {
                rect(x, y + 231., side, 42.)
            };
            c.stacked(
                more,
                8.,
                if d.custom.details { 8. } else { 24. },
                if d.hover == Some(HostDetails) {
                    p.high
                } else {
                    p.card
                },
            );
            self.bind(more, HostDetails);
            c.label(
                rect(more.x + 14., more.y, more.w - 52., more.h),
                if compact {
                    tr!("Сведения")
                } else {
                    tr!("Сведения и управление")
                },
                Font::Heavy,
                p.ink,
            );
            let arrow = rect(end - 46., more.y, 36., more.h);
            c.rotate(arrow, if d.custom.details { 180. } else { 0. });
            c.symbol("keyboard_arrow_down", arrow, 21., p.fg);
            c.reset_transform();
            if !d.custom.details {
                return;
            }
            let top = more.y + 46.;
            let info = (d.height - top - 62.).clamp(174., 236.);
            self.hardware_card(rect(x, top, side, info), h, i);
            self.text_button(
                rect(x, top + info + 8., side - 155., 39.),
                OpenRoles(i),
                tr!("Роли"),
                "category",
            );
            self.ib(end - 148., top + info + 9., RenameProfile(i), "edit");
            self.text_button(
                rect(end - 102., top + info + 8., 102., 39.),
                Delete,
                tr!("Удалить"),
                "delete",
            );
        } else {
            self.title(
                rect(x + 20., y + 12., side - 40., 45.),
                tr!("Новый сеанс SSH"),
            );
            self.button(
                rect(x + 20., y + 64., side - 40., 44.),
                Login,
                tr!("Подключиться"),
                "terminal",
                true,
            );
            self.button(
                rect(x + 20., y + 118., side - 40., 44.),
                Import,
                tr!("Импорт"),
                "download",
                false,
            );
        }
    }
    pub fn unavailable(&self, b: Rect) {
        let p = &self.p;
        let x = b.x + b.w / 2.;
        let y = b.y + b.h / 2.;
        self.c
            .shape(rect(x - 54., y - 158., 108., 108.), 3, 3, 1., p.fg);
        self.c
            .symbol("terminal", rect(x - 40., y - 144., 80., 80.), 46., p.on);
        self.c.center(
            rect(b.x, y - 28., b.w, 40.),
            if self.d.page == Terminal {
                tr!("Новый сеанс SSH")
            } else {
                tr!("Откройте сеанс SFTP")
            },
            Font::Heading,
            p.ink,
        );
        self.c.center(
            rect(b.x, y + 17., b.w, 33.),
            tr!("Выберите сервер из книги или создайте подключение."),
            Font::Body,
            p.sub,
        );
        self.button(
            rect(x - 173., y + 81., 166., 44.),
            Login,
            tr!("Подключиться"),
            "add",
            true,
        );
        self.button(
            rect(x + 4., y + 81., 170., 44.),
            Go(Servers),
            tr!("Мои серверы"),
            "dns",
            false,
        );
    }
}

#[cfg(test)]
impl HostInfo {
    pub(super) fn fixture() -> Self {
        HostInfo {
            hardware: None,
            badge: Default::default(),
            name: String::new(),
            ip: String::new(),
            group: String::new(),
            user: String::new(),
            port: 22,
            city: "",
            icon: "dns",
            online: false,
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn host_corners_round_continuously_including_compact_and_single_rows() {
        for height in [39., 40., 45., 55., 62.] {
            for (full, edge) in [(true, true), (true, false), (false, true), (false, false)] {
                let radius = |t| host_radius(height, full, edge, t);
                assert!(radius(0.) < radius(0.5) && radius(0.5) < radius(1.));
                assert_eq!(radius(1.), height / 2.);
            }
        }
    }

    #[test]
    fn last_page_tracks_visible_rows_after_filter_and_fold() {
        let mut desk = Desk::new();
        desk.height = 616.;
        desk.saved = (0..256)
            .map(|i| HostInfo {
                group: format!("Группа {}", i / 32),
                name: format!("host-{i}"),
                ..HostInfo::fixture()
            })
            .collect();
        desk.rebuild_directory();
        desk.scroll_hosts(i32::MAX);
        // 396 available, less 38 for navigation and 30 for a repeated group header.
        assert_eq!(desk.offset, desk.saved.len() + 8 - 6);
        let page = desk.host_list(&desk.saved, true);
        assert_eq!(page.limit, desk.offset);
        assert!(matches!(page.rows, std::borrow::Cow::Borrowed(_)));
        assert_eq!(page.rows.len() - page.limit, 6);
        assert_eq!(page.rows[0], Row::Folder { id: 0, count: 32 });
        desk.folded.insert("Группа 7".into());
        desk.scroll_hosts(i32::MAX);
        // Six hosts and the last closed folder fit beside the repeated heading.
        assert_eq!(desk.offset, desk.saved.len() + 8 - 32 - 7);
        desk.query = "  гРУППА 7  ".into();
        desk.scroll_hosts(i32::MAX);
        assert_eq!(desk.offset, 27);
        desk.scope = 2;
        desk.pins = [255].into();
        desk.scroll_hosts(-1);
        assert_eq!(desk.offset, 0);
        let page = desk.host_list(&desk.saved, true);
        assert_eq!(page.rows.len(), 2);
        assert_eq!(page.rows[0], Row::Folder { id: 7, count: 1 });
        assert_eq!(
            page.rows[1],
            Row::Host {
                index: 255,
                parent: 0
            }
        );
    }

    #[test]
    fn ipv6_address_has_unambiguous_port() {
        let mut host = HostInfo::fixture();
        host.ip = "::1".into();
        host.port = 2222;
        assert_eq!(host.address(), "[::1]:2222");
    }
}
