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
    ("Настройки терминала", "terminal", Show(Panel::Typography)),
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
        if d.config == 0 {
            self.appearance(r);
            return;
        }
        let data: &[(&str, &str, &str)] = match d.config {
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
            let toggle = matches!((d.config, i), (1, 0 | 2) | (2, 0..=3 | 5));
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
            "",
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
// The same palette inputs are used for each miniature and for the real workspace.
// Persist the individual preferences so an accent or wallpaper can still be changed independently.
const PRESET_ACCENTS: [usize; 5] = [0, 6, 1, 5, 7];

pub(super) fn preset(index: usize) -> Option<(usize, background::Background)> {
    Some((
        *PRESET_ACCENTS.get(index)?,
        background::Background::preset(index),
    ))
}

impl Frame<'_> {
    fn theme_card(&self, r: Rect, index: usize, active: bool) {
        let (c, p, d) = (self.c, &self.p, self.d);
        let Some((accent, bg)) = preset(index) else {
            return;
        };
        let mut sample = Palette::themed(d.light, accent);
        if let Some(seed) = bg.seed(None) {
            containers::Containers::default().tint_palette(&mut sample, seed);
        }
        let act = ThemePreset(index);
        self.bind(r, act);
        let r = r.inset(if d.down == Some(act) { 2. } else { 0. });
        let fill = if active {
            p.sel
        } else if d.hover == Some(act) {
            p.hover
        } else {
            p.card
        };
        if active {
            c.fill(r, 18., p.fg);
        }
        c.fill(r.inset(if active { 2. } else { 0. }), 16., fill);
        let window = rect(r.x + 7., r.y + 7., r.w - 14., r.h - 40.);
        bg.draw(c, window, 12., sample.workspace, false, d.light);
        let side = rect(
            window.x + 5.,
            window.y + 5.,
            (window.w * 0.28).round(),
            window.h - 10.,
        );
        c.fill(side, 7., sample.card);
        let unit = (side.h - 8.) / 4.;
        for (i, ratio) in [0.74, 0.93, 0.55, 0.72].into_iter().enumerate() {
            let y = side.y + 4. + unit * i as f32;
            if i == 1 {
                c.fill(
                    rect(side.x + 3., y, side.w - 6., unit),
                    unit / 2.,
                    sample.fg,
                );
            }
            c.fill(
                rect(
                    side.x + 6.,
                    y + unit * 0.5 - 1.5,
                    (side.w - 12.) * ratio,
                    3.,
                ),
                1.5,
                if i == 1 { sample.on } else { sample.sub },
            );
        }
        let x = side.x + side.w + 4.;
        let w = window.x + window.w - 5. - x;
        let h = (unit * 0.85).clamp(7., 13.);
        c.fill(rect(x, side.y, w * 0.51, h), h / 2., sample.fg);
        c.fill(
            rect(x + w * 0.51 + 3., side.y, w * 0.42, h),
            h / 2.,
            sample.high,
        );
        let term = rect(x, side.y + h + 3., w, side.h - h - 3.);
        bg.terminal(c, term, 7.);
        let line = (term.h - 6.) / 4.;
        let color = Palette::accents(false)[accent];
        for (i, ratio) in [0.37, 0.78, 0.59, 0.22].into_iter().enumerate() {
            let y = term.y + 3. + line * (i as f32 + 0.5);
            let prompt = i == 0 || i == 3;
            c.fill(
                rect(term.x + 6., y - 1.5, (term.w - 12.) * ratio, 3.),
                1.5,
                if prompt { color } else { 0x8294a8 },
            );
            if i == 3 {
                c.fill(
                    rect(term.x + 9. + (term.w - 12.) * ratio, y - 3., 4., 6.),
                    1.,
                    color,
                );
            }
        }
        let title = rect(r.x + 3., window.y + window.h, r.w - 6., 31.);
        if active && r.w >= 116. {
            c.icon_label(title, "check", bg.name(), 17., p.fg);
        } else {
            c.center(
                title,
                bg.name(),
                Font::Heavy,
                if active { p.fg } else { p.ink },
            );
        }
    }

    fn appearance(&self, r: Rect) {
        let (c, p, d) = (self.c, &self.p, self.d);
        let (x, y, end) = (r.x, r.y + 111., r.x + r.w);
        let room = (r.h - 153.).min(585.);
        let gallery = (room * 0.32).clamp(88., 162.);
        let pitch = (room - gallery - 56.) / 4.;
        let active = (0..PRESET_ACCENTS.len()).find(|&i| {
            preset(i) == Some((d.accent, d.background))
                && d.containers == containers::Containers::default()
        });
        self.title(
            rect(x + 12., y, r.w - 290., 38.),
            if active.is_some() {
                tr!("Темы")
            } else {
                tr!("Своя тема")
            },
        );
        self.segments(
            rect(end - 257., y, 257., 38.),
            &[tr!("Тёмная"), tr!("Светлая")],
            d.light as usize,
            Style,
        );
        let step = (r.w + 7.) / PRESET_ACCENTS.len() as f32;
        for i in 0..PRESET_ACCENTS.len() {
            self.theme_card(
                rect(x + i as f32 * step, y + 46., step - 7., gallery),
                i,
                active == Some(i),
            );
        }

        let top = y + gallery + 56.;
        let row = |index: usize| {
            let area = rect(x, top + index as f32 * pitch, r.w, pitch - 4.);
            c.stacked(
                area,
                if index == 0 { 22. } else { 7. },
                if index == 3 { 22. } else { 7. },
                p.card,
            );
            area.y + area.h * 0.5
        };
        let left = x + 16.;
        let right = end - 14.;
        let control = right - 255.;
        let label = |cy, width, title: &str, detail: &str| {
            let two = pitch >= 56. && width >= 176. && !detail.is_empty();
            c.label(
                rect(left, cy - if two { 23. } else { 12. }, width, 24.),
                title,
                Font::Label,
                p.ink,
            );
            if two {
                self.small(rect(left, cy, width, 22.), detail);
            }
        };
        let cy = row(0);
        let stride = ((control - left - 8.) / 8.).min(37.);
        let start = if r.w >= 694. {
            let swatches = control - stride * 8. - 16.;
            label(cy, swatches - left, tr!("Акцент"), ACCENT_NAMES[d.accent]);
            swatches
        } else {
            left
        };
        for (j, col) in Palette::accents(d.light).into_iter().enumerate() {
            let act = Accent(j);
            let target = rect(start + j as f32 * stride, cy - stride / 2., stride, stride);
            let swatch = target.inset(if d.hover == Some(act) { 1. } else { 3. });
            c.shape(
                swatch,
                0,
                3,
                if d.accent == j { self.fade(act) } else { 0. },
                col,
            );
            if d.accent == j {
                c.symbol("check", swatch, 20., p.on);
            }
            self.bind(target, act);
        }
        let button = |x, y, w, act, title: &str, icon| {
            self.button(rect(x, y - 18., w, 36.), act, title, icon, false)
        };
        let bg_width = if veyra_i18n::english() { 135. } else { 97. };
        button(
            control,
            cy,
            bg_width,
            Show(Panel::Background),
            tr!("Фон"),
            "dock_to_right",
        );
        button(
            control + bg_width + 5.,
            cy,
            250. - bg_width,
            Show(Panel::Containers),
            tr!("Поверхности"),
            "palette",
        );

        let cy = row(1);
        let size_x = control - 138.;
        label(
            cy,
            size_x - left,
            if size_x - left > 150. {
                tr!("Шрифт терминала")
            } else {
                tr!("Шрифт")
            },
            &d.typography.summary(),
        );
        for (dx, step, text) in [(0., -1, "−"), (86., 1, "+")] {
            let act = FontSize(step);
            if d.typography.change(act) != d.typography {
                button(size_x + dx, cy, 37., act, text, "");
            } else {
                c.center(
                    rect(size_x + dx, cy - 18., 37., 36.),
                    text,
                    Font::Heavy,
                    p.sub,
                );
            }
        }
        c.center(
            rect(size_x + 37., cy - 18., 49., 36.),
            &d.typography.size.to_string(),
            Font::Label,
            p.fg,
        );
        button(
            control,
            cy,
            255.,
            Show(Panel::Typography),
            tr!("Настройки терминала"),
            "terminal",
        );

        let cy = row(2);
        label(
            cy,
            control - left,
            tr!("Плотность"),
            tr!("Высота строк списка серверов"),
        );
        self.segments(
            rect(control, cy - 18., 255., 36.),
            &[tr!("Обычная"), tr!("Компактная")],
            d.compact as usize,
            Density,
        );
        let cy = row(3);
        label(
            cy,
            control - left,
            tr!("Язык"),
            tr!("Авто · по языку Windows"),
        );
        self.language_picker(rect(control, cy - 18., 255., 36.));
        self.toggle(left, top + 4. * pitch + 6., Animations, d.motion);
        self.text(
            rect(left + 62., top + 4. * pitch, r.w - 340., 40.),
            tr!("Анимации"),
        );
        self.text_button(
            rect(end - 257., top + 4. * pitch, 257., 36.),
            Privacy,
            tr!("Политика конфиденциальности"),
            "link",
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn theme_presets_fit_existing_preferences() {
        let d = Desk::new();
        assert!(preset(0) == Some((d.accent, d.background)));
        assert!(preset(PRESET_ACCENTS.len()).is_none());
        for i in 0..PRESET_ACCENTS.len() {
            let (accent, bg) = preset(i).unwrap();
            assert!(accent < ACCENT_NAMES.len());
            assert_eq!(bg.seed(None).is_some(), i != 0);
            let restored: background::Background =
                serde_json::from_slice(&serde_json::to_vec(&bg).unwrap()).unwrap();
            assert!(restored.validated() == bg);
        }
    }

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
