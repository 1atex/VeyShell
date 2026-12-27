use super::*;
use serde::{Deserialize, Serialize};
use veyra_i18n::tr;

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Custom {
    pub(super) details: bool,
    pub(super) ssh_only: bool,
    pub(super) sidebar: usize,
    pub(super) dock: usize,
    pub(super) keys: [usize; 6],
}
static LINKS: veyra_i18n::Pair<[(&str, &str, Act); 14]> = veyra_i18n::pair!([
    ("Серверы", "dns", Go(Servers)),
    ("Терминал", "terminal", Go(Terminal)),
    ("Файлы SFTP", "folder_open", Go(Sftp)),
    ("Обзор", "space_dashboard", Go(Overview)),
    ("История", "history", Go(History)),
    ("Сниппеты", "code_blocks", Go(Snippets)),
    ("Туннели", "conversion_path", Go(Tunnels)),
    ("Ассистент", "neurology", Go(Agent)),
    ("Поиск", "search", Show(Panel::Search)),
    ("Настройки", "settings", Go(Settings)),
    ("Новый сервер", "add", Login),
    ("Шрифт терминала", "terminal", Show(Panel::Typography)),
    ("Сводка", "equalizer", Digest(fleet::Command::Open)),
    ("Отключено", "close", Surface),
]);
impl Default for Custom {
    fn default() -> Self {
        Self {
            details: false,
            ssh_only: false,
            sidebar: 0,
            dock: 0,
            keys: [0, 1, 2, 3, 4, 5],
        }
    }
}
impl Custom {
    pub(super) fn validated(mut self) -> Self {
        if self.sidebar >= 3 {
            self.sidebar = 0;
        }
        if self.dock >= 3 {
            self.dock = 0;
        }
        for (i, key) in self.keys.iter_mut().enumerate() {
            if *key >= LINKS.len() {
                *key = i;
            }
        }
        self
    }
    pub(super) fn shortcut(&self, i: usize) -> Option<Act> {
        let a = LINKS[*self.keys.get(i)?].2;
        (a != Surface).then_some(a)
    }
}

impl Frame<'_> {
    pub(super) fn language_picker(&self, area: Rect) {
        self.segments(
            area,
            &[tr!("Авто"), tr!("Русский"), "English"],
            veyra_i18n::mode(),
            Language,
        );
    }

    pub(super) fn key_picker(&self, index: usize) {
        let (c, d) = (self.c, self.d);
        let b = rect((d.width - 534.) / 2., (d.height - 462.) / 2., 534., 462.);
        c.transform(
            b,
            0.96 + 0.04 * self.fade(Show(Panel::KeyPicker(index))),
            0.,
        );
        self.dialog_surface(b);
        self.bind(b, Surface);
        self.dialog_header(
            rect(b.x + 21., b.y + 9., 492., 46.),
            &tr!(format!("Действие для Ctrl + Shift + {}", index + 1)),
            "keyboard",
        );
        for (i, (name, icon, _)) in LINKS.iter().enumerate() {
            let row = rect(
                b.x + 20. + (i % 2) as f32 * 250.,
                b.y + 65. + (i / 2) as f32 * 54.,
                244.,
                48.,
            );
            self.button(row, Assign(index, i), name, icon, d.custom.keys[index] == i)
        }
        c.reset_transform();
    }
    pub fn settings(&self, b: Rect) {
        let (c, p, d) = (self.c, &self.p, self.d);
        let r = b.inset(14.);
        let x = r.x;
        let end = x + r.w;
        c.label(
            rect(x, r.y, r.w - 122., 48.),
            tr!("Настройки"),
            Font::Brand,
            p.ink,
        );
        if r.w > 870. {
            let version = rect(x + 194., r.y + 10., 79., 28.);
            c.fill(version, 14., p.sel);
            c.center(
                version,
                concat!("v", env!("CARGO_PKG_VERSION")),
                Font::Heavy,
                p.fg,
            );
        }
        let wide = r.w >= 752.;
        let step = if wide { 134. } else { 53. };
        // Leave room for the Russian sync label and the trailing icon.
        let extra = if wide { 36. } else { 0. };
        let mut left = end + 6. - 4. * step - extra;
        for (action, title, icon, width) in [
            (
                Cloud(sync::Command::Open),
                tr!("Синхронизация"),
                "sync",
                step + extra,
            ),
            (Viewer, tr!("Просмотр"), "folder", step),
            (AiSettings, tr!("Ключ ИИ"), "key", step),
            (Show(Panel::Maintenance), tr!("Книга"), "category", step),
        ] {
            self.button(
                rect(left, r.y + 4., width - 6., 40.),
                action,
                if wide { title } else { "" },
                icon,
                false,
            );
            left += width;
        }
        let tabs = rect(x, r.y + 59., r.w.min(744.), 42.);
        self.segments(
            tabs,
            &[
                tr!("Оформление"),
                tr!("Панели"),
                tr!("Подключения"),
                tr!("Клавиши"),
            ],
            d.config,
            Config,
        );
        let font = d.typography.summary();
        let data: &[(&str, &str, &str)] = match d.config {
            0 => &[
                (tr!("Язык"), tr!("Авто · по языку Windows"), "language"),
                (
                    tr!("Тема"),
                    tr!("Цвет интерфейса"),
                    if d.light { "light_mode" } else { "dark_mode" },
                ),
                (tr!("Акцент"), ACCENT_NAMES[d.accent], "palette"),
                (
                    tr!("Поверхности"),
                    tr!("Фон, цвет и прозрачность"),
                    "dock_to_right",
                ),
                (tr!("Терминал"), font.as_str(), "terminal"),
                (tr!("Плотность"), tr!("Высота строк списка серверов"), "dns"),
                (
                    tr!("Анимации"),
                    tr!("Плавные переходы и отклик кнопок"),
                    "play_arrow",
                ),
            ],
            1 => &[
                (
                    tr!("Список серверов"),
                    tr!("Боковая панель рядом с терминалом"),
                    "dns",
                ),
                (
                    tr!("Ширина списка"),
                    tr!("Подстраивается под размер окна"),
                    "dock_to_right",
                ),
                (
                    tr!("Инспектор"),
                    if d.custom.ssh_only {
                        tr!("Скрыт в режиме «Только SSH»")
                    } else {
                        tr!("Данные о текущем SSH-сеансе")
                    },
                    "equalizer",
                ),
                (
                    tr!("Панель SFTP"),
                    tr!("Расположение рядом с терминалом"),
                    "folder_open",
                ),
                (
                    tr!("Ширина SFTP"),
                    tr!("Оставлять место для текста терминала"),
                    "vertical_split",
                ),
            ],
            2 => &[
                (
                    tr!("Переподключение"),
                    tr!("Повторять вход при обрыве связи"),
                    "sync",
                ),
                (
                    tr!("Оболочка tmux"),
                    tr!("Сохранять процессы со следующего входа"),
                    "terminal",
                ),
                (
                    tr!("Группировка с ИИ"),
                    tr!("Предлагать имена при добавлении и импорте"),
                    "neurology",
                ),
                (
                    tr!("Страна по IP"),
                    tr!("Проверять новые адреса через api.country.is"),
                    "public",
                ),
                (
                    "MCP",
                    tr!("Сайт для агента · Codex, Claude Code и другие"),
                    "link",
                ),
                (
                    tr!("Только SSH"),
                    tr!("В терминале без инспектора и автоопроса"),
                    "terminal",
                ),
            ],
            _ => &[("", "", "keyboard"); 6],
        };
        let count = data.len();
        let pitch = ((r.h - 161.) / count as f32).min(88.);
        let top = r.y + 119.;
        for (i, &(title, desc, icon)) in data.iter().enumerate() {
            let y = top + i as f32 * pitch;
            let row = rect(x, y, r.w, pitch - 4.);
            let cy = row.y + row.h / 2.;
            c.stacked(
                row,
                if i == 0 { 25. } else { 7. },
                if i + 1 == count { 25. } else { 7. },
                p.card,
            );
            if d.config == 3 {
                let (name, glyph, _) = LINKS[d.custom.keys[i]];
                let key = rect(x + 20., cy - 17., 150., 34.);
                c.fill(key, 10., p.high);
                c.center(
                    key,
                    &format!("Ctrl + Shift + {}", i + 1),
                    Font::SmallMono,
                    p.ink,
                );
                self.button(
                    rect(end - 252., cy - 20., 230., 40.),
                    Show(Panel::KeyPicker(i)),
                    name,
                    glyph,
                    false,
                );
                continue;
            }
            let mut tx = x + 22.;
            if r.w > 684. {
                let badge = rect(tx - 4., cy - 21., 42., 42.);
                c.fill(badge, 16., p.warm);
                c.symbol(icon, badge, 23., p.fg);
                tx += 54.;
            }
            let right = end - 21.;
            let control = rect(right - 259., cy - 20., 259., 40.);
            let toggle = matches!((d.config, i), (0, 6) | (1, 0 | 2) | (2, 0..=3 | 5));
            let max = if toggle { right - 75. } else { control.x - 15. };
            let desc_visible =
                row.h >= 55. && (max - tx > 313. || desc.chars().count() as f32 * 7. < max - tx);
            c.label(
                rect(tx, cy - if desc_visible { 25. } else { 14. }, max - tx, 28.),
                title,
                Font::Label,
                p.ink,
            );
            if desc_visible {
                self.small(rect(tx, cy + 3., max - tx, 23.), desc);
            }
            let switch = |a, on| self.toggle(right - 50., cy - 15., a, on);
            match (d.config, i) {
                (0, 0) => self.language_picker(control),
                (0, 1) => self.segments(
                    control,
                    &[tr!("Тёмная"), tr!("Светлая")],
                    d.light as usize,
                    Style,
                ),
                (0, 2) => {
                    for (j, col) in Palette::accents(d.light).into_iter().enumerate() {
                        let rr = rect(right - 256. + j as f32 * 32., cy - 14., 28., 28.);
                        let t = if d.accent == j {
                            self.fade(Accent(j))
                        } else {
                            0.
                        };
                        c.shape(rr, 0, 3, t, col);
                        if d.accent == j {
                            c.symbol("check", rr, 22., p.on)
                        }
                        self.bind(rr, Accent(j))
                    }
                }
                (0, 3) => {
                    self.button(
                        rect(control.x, control.y, 127., 40.),
                        Show(Panel::Background),
                        tr!("Фон"),
                        "dock_to_right",
                        false,
                    );
                    self.button(
                        rect(control.x + 132., control.y, 127., 40.),
                        Show(Panel::Containers),
                        tr!("Контейнеры"),
                        "palette",
                        false,
                    );
                }
                (0, 4) => self.button(
                    control,
                    Show(Panel::Typography),
                    tr!("Шрифт и интервал"),
                    "terminal",
                    false,
                ),
                (0, 5) => self.segments(
                    control,
                    &[tr!("Обычная"), tr!("Компактная")],
                    d.compact as usize,
                    Density,
                ),
                (0, 6) => switch(Animations, d.motion),
                (1, 0) => switch(Sidebar, !d.collapse),
                (1, 1) => self.segments(
                    control,
                    &["239", "280", "332"],
                    d.custom.sidebar,
                    SidebarSize,
                ),
                (1, 2) => switch(Inspectors, d.inspector),
                (1, 3) => self.segments(
                    control,
                    &[tr!("Слева"), tr!("Справа")],
                    (!d.dock_left) as usize,
                    DockSide,
                ),
                (1, 4) => self.segments(control, &["35%", "40%", "45%"], d.custom.dock, DockSize),
                (2, 5) => switch(SshOnly, d.custom.ssh_only),
                (2, 0) => switch(Reconnect, d.reconnect),
                (2, 1) => switch(KeepShell, d.tmux),
                (2, 2) => switch(AutoGroup, d.auto_group),
                (2, 3) => switch(AutoCountry, d.auto_country),
                (2, 4) => self.button(
                    rect(right - 180., cy - 20., 180., 40.),
                    McpSite,
                    tr!("Сайт по SFTP"),
                    "folder_open",
                    false,
                ),
                _ => {}
            }
        }
        let bottom = top + count as f32 * pitch + 4.;
        if d.config == 3 {
            self.text_button(
                rect(end - 157., bottom, 157., 36.),
                ResetKeys,
                tr!("Сбросить"),
                "sync",
            );
        } else {
            self.text_button(
                rect(end - 257., bottom, 257., 36.),
                Privacy,
                tr!("Политика конфиденциальности"),
                "link",
            );
        }
        let note = [
            tr!("Изменения сохраняются на этом компьютере."),
            tr!("Ctrl + Shift + F открывает SFTP в терминале."),
            tr!("tmux должен быть установлен на сервере."),
            tr!("Ctrl + , открывает настройки. F1 показывает справку."),
        ][d.config];
        self.small(
            rect(
                x + 12.,
                bottom,
                r.w - if d.config == 3 { 180. } else { 275. },
                34.,
            ),
            note,
        );
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn optional_views_are_collapsed_by_default_and_persist() {
        let mut c: Custom = serde_json::from_str(r#"{"sidebar":1}"#).unwrap();
        assert!(!c.ssh_only);
        assert!(!c.details);
        c.details = true;
        c.ssh_only = true;
        let restored: Custom = serde_json::from_slice(&serde_json::to_vec(&c).unwrap()).unwrap();
        assert!(restored.validated().ssh_only);
        assert!(restored.validated().details);
        assert_eq!(restored.sidebar, 1);
    }
    #[test]
    fn disabled_shortcuts_and_invalid_preferences() {
        let c = Custom {
            details: false,
            ssh_only: true,
            sidebar: 7,
            dock: 4,
            keys: [13, 99, 2, 3, 4, 5],
        }
        .validated();
        assert_eq!((c.sidebar, c.dock), (0, 0));
        assert!(c.shortcut(0).is_none());
        assert!(c.shortcut(1) == Some(Go(Terminal)));
        assert!(c.shortcut(6).is_none());
    }
}
