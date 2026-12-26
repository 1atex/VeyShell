use veyra_i18n::tr;
mod country;
use super::*;
use crate::profiles::badge::{Badge as Style, COUNTRIES, ICONS, Icon};
pub(super) use country::Countries;
use std::{fs::File, io::Read, path::PathBuf};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::{
    Win32::{Foundation::HWND, UI::Controls::Dialogs::*},
    core::{GUID, PWSTR, w},
};

const PER_PAGE: usize = 8;
const CELL: f32 = 9.;
const VISIBLE: usize = 29;
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Pick {
    Open(usize),
    Symbol(usize),
    Image,
    Auto,
    Lookup,
    Search,
    Country(usize),
    ClearFlag,
    Page(isize),
    ClearQuery,
    Enter,
    Save,
}

#[derive(Default)]
pub(super) struct Picker {
    profile: Option<crate::profiles::Profile>,
    style: Style,
    pending: Option<Vec<u8>>,
    page: usize,
    query: String,
    caret: usize,
    select_all: bool,
    request: Option<country::Request>,
    status: &'static str,
}
impl Picker {
    fn edited(&mut self) {
        self.page = 0;
        self.select_all = false;
        self.request = None;
        self.status = "";
    }

    fn clear(&mut self) {
        self.query.clear();
        self.caret = 0;
        self.edited();
    }

    fn insert(&mut self, value: &str) {
        if self.select_all {
            self.clear();
        }
        let remaining = 64 - self.query.chars().count();
        for ch in value.chars().filter(|ch| !ch.is_control()).take(remaining) {
            self.query.insert(self.caret, ch);
            self.caret += ch.len_utf8();
        }
        self.edited();
    }

    fn erase(&mut self, back: bool) {
        if self.select_all {
            self.clear();
        } else if back && self.caret > 0 {
            self.caret = self.query.floor_char_boundary(self.caret - 1);
            self.query.remove(self.caret);
            self.edited();
        } else if !back && self.caret < self.query.len() {
            self.query.remove(self.caret);
            self.edited();
        }
    }

    fn start(&self) -> usize {
        self.query[..self.caret]
            .chars()
            .count()
            .saturating_sub(VISIBLE)
    }

    pub(super) fn click(&mut self, x: f32, width: f32) {
        let col = ((x - ((width - 552.) / 2. + 68.)) / CELL).round() as usize;
        self.caret = self
            .query
            .char_indices()
            .nth(self.start() + col)
            .map_or(self.query.len(), |(pos, _)| pos);
        self.select_all = false;
    }

    pub(super) fn key(&mut self, k: VIRTUAL_KEY, ctrl: bool, hwnd: HWND) -> bool {
        match k {
            VK_A if ctrl => {
                self.select_all = !self.query.is_empty();
                return true;
            }
            VK_C | VK_X if ctrl && self.select_all => {
                if crate::native::copy(hwnd, &self.query).is_ok() && k == VK_X {
                    self.clear();
                }
                return true;
            }
            VK_V if ctrl => {
                if let Some(text) = crate::native::paste(hwnd).map(zeroize::Zeroizing::new) {
                    self.insert(text.lines().next().unwrap_or("").trim());
                }
            }
            VK_LEFT if self.select_all => self.caret = 0,
            VK_RIGHT if self.select_all => self.caret = self.query.len(),
            VK_HOME => self.caret = 0,
            VK_END => self.caret = self.query.len(),
            VK_LEFT => self.caret = self.query.floor_char_boundary(self.caret.saturating_sub(1)),
            VK_RIGHT => self.caret = self.query.ceil_char_boundary(self.caret + 1),
            VK_DELETE => self.erase(false),
            _ => return false,
        }
        self.select_all = false;
        true
    }

    pub(super) fn character(&mut self, surrogate: &mut Option<u16>, code: u16) {
        if code == 8 {
            *surrogate = None;
            self.erase(true);
        } else if let Some(ch) = crate::input::decode_char(surrogate, code)
            && !ch.is_control()
        {
            self.insert(ch.encode_utf8(&mut [0; 4]));
        }
    }

    fn matches(&self) -> Vec<usize> {
        let q = self.query.trim().to_lowercase().replace('ё', "е");
        let mut results = Vec::new();
        for (i, c) in COUNTRIES.iter().enumerate() {
            if c.code.eq_ignore_ascii_case(&q) {
                results.insert(0, i);
            } else if q.is_empty()
                || c.name.to_lowercase().replace('ё', "е").contains(&q)
                || c.english.to_lowercase().contains(&q)
                || c.code.to_lowercase().starts_with(&q)
            {
                results.push(i);
            }
        }
        results
    }
    fn choose(&mut self, i: usize) {
        self.style.flag = Some(i);
        self.clear();
        self.page = i / PER_PAGE;
    }
}

pub(super) fn choose_image(hwnd: HWND, title: windows::core::PCWSTR) -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    let mut path = vec![0u16; 32768];
    let mut picker = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: hwnd,
        lpstrFile: PWSTR(path.as_mut_ptr()),
        nMaxFile: path.len() as u32,
        lpstrTitle: title,
        lpstrFilter: tr!(w!("Изображения PNG и JPEG\0*.png;*.jpg;*.jpeg\0")),
        Flags: OFN_FILEMUSTEXIST | OFN_NOCHANGEDIR | OFN_PATHMUSTEXIST | OFN_EXPLORER,
        ..Default::default()
    };
    unsafe { GetOpenFileNameW(&mut picker) }.as_bool().then(|| {
        let len = path.iter().position(|v| *v == 0).unwrap_or(path.len());
        std::ffi::OsString::from_wide(&path[..len]).into()
    })
}

fn image_data(path: PathBuf) -> Option<(u128, Vec<u8>)> {
    let mut data = vec![];
    File::open(path)
        .ok()?
        .take(4 * 1024 * 1024 + 1)
        .read_to_end(&mut data)
        .ok()?;
    Some((
        GUID::new().ok()?.to_u128(),
        veyra_ui::thumbnail(&data).ok()?,
    ))
}

impl Workspace {
    pub(super) fn badge_action(&mut self, pick: Pick) {
        if self.desk.page != Servers {
            return;
        }
        if let Pick::Open(i) = pick {
            let Some(p) = self.book.entries.get(i) else {
                return;
            };
            self.desk.selected = i;
            self.desk.countries.remove(p);
            self.desk.badges = Picker {
                profile: Some(p.clone()),
                style: p.badge,
                page: p.badge.flag.unwrap_or(0) / PER_PAGE,
                ..Default::default()
            };
            self.animate(Button::Ui(Show(Panel::Badges)));
        }
        if self.book.entries.get(self.desk.selected) != self.desk.badges.profile.as_ref() {
            self.desk.badges = Picker::default();
            self.desk.info(tr!(
                "Профиль изменился. Откройте оформление сервера заново."
            ));
            return;
        }
        if pick == Pick::Lookup {
            self.lookup_flag();
            return;
        }
        let d = &mut self.desk;
        let i = d.selected;
        let Some(old) = self.book.entries.get(i) else {
            return;
        };
        let b = &mut d.badges;
        d.panel = Some(Panel::Badges);
        match pick {
            Pick::Open(_) | Pick::Lookup | Pick::Search => {}
            Pick::Image => {
                let Some(path) = choose_image(
                    self.hwnd,
                    tr!(w!("Значок сервера · до 4 МиБ и 2048 × 2048")),
                ) else {
                    return;
                };
                if let Some((id, data)) = image_data(path) {
                    b.style.icon = Icon::Image(id);
                    b.pending = Some(data);
                } else {
                    crate::native::dialog(
                        self.hwnd,
                        tr!(
                            "Не удалось открыть значок. Выберите PNG или JPEG размером до 2048 × 2048 и 4 МиБ."
                        ),
                        windows::Win32::UI::WindowsAndMessaging::MB_ICONWARNING,
                    );
                }
            }
            Pick::Auto | Pick::Symbol(_) => {
                b.pending = None;
                b.style.icon = if let Pick::Symbol(n) = pick {
                    Icon::Symbol(ICONS[n])
                } else {
                    Icon::Auto
                };
            }
            Pick::Country(n) => b.choose(n),
            Pick::ClearFlag => {
                b.request = None;
                b.status = "";
                b.style.flag = None;
            }
            Pick::Page(step) => {
                b.page = b
                    .page
                    .saturating_add_signed(step)
                    .min(b.matches().len().saturating_sub(1) / PER_PAGE)
            }
            Pick::ClearQuery => b.clear(),
            Pick::Enter | Pick::Save => {
                if pick == Pick::Enter && !b.query.trim().is_empty() {
                    let Some(&n) = b.matches().get(b.page * PER_PAGE) else {
                        return;
                    };
                    b.choose(n);
                }
                let old = old.clone();
                if let Err(e) = self.book.set_badge(i, b.style, b.pending.as_deref()) {
                    d.info(&tr!(format!("Не удалось сохранить оформление. {e}")));
                    return;
                }
                for tab in &mut self.tabs {
                    if tab.selected.as_ref() == Some(&old) {
                        tab.selected = Some(self.book.entries[i].clone());
                    }
                }
                d.saved[i].badge = b.style;
                d.saved[i].city = b.style.country();
                d.badges = Picker::default();
                d.panel = None;
            }
        }
    }
}

impl Frame<'_> {
    pub(super) fn session_mark(&self, r: Rect, default: &'static str, size: f32) {
        let tab = &self.app.tabs[self.app.current];
        if tab.is_online()
            && let Some(profile) = &tab.selected
            && profile.badge != Style::default()
            && tab.view.account == format!("{}@{}", profile.user, profile.host)
            && tab.view.endpoint == format!("{} · {}", profile.host, profile.port)
            && self.app.book.entries.contains(profile)
        {
            self.badge_content(r, profile.badge, default, self.p.on);
        } else {
            self.c.symbol(default, r, size, self.p.on);
        }
    }

    pub(super) fn badge_content(&self, r: Rect, style: Style, default: &'static str, fg: u32) {
        let c = self.c;
        let flag_only = style.flag.is_some() && style.icon == Icon::Auto;
        if let Some(i) = style.flag {
            let w = r.w * if flag_only { 0.72 } else { 0.43 };
            let (x, y) = if flag_only {
                (r.x + (r.w - w) / 2., r.y + (r.h - w * 0.75) / 2.)
            } else {
                (r.x + 1.5, r.y + r.h - w * 0.75 - 1.5)
            };
            let region = rect(x, y, w, w * 0.75);
            c.fill(region.inset(-1.3), 2., self.p.card);
            c.flag(region, i);
            if flag_only {
                return;
            }
        }
        let glyph = if style.flag.is_some() {
            rect(r.x + r.w * 0.27, r.y + r.h * 0.06, r.w * 0.54, r.h * 0.54)
        } else {
            r.inset(r.w * 0.12)
        };
        if let Icon::Image(id) = style.icon
            && c.thumbnail(glyph, id, || {
                if self.d.badges.style.icon == style.icon
                    && let Some(data) = &self.d.badges.pending
                {
                    Some(data.clone())
                } else {
                    self.app.book.read_image(id)
                }
            })
        {
            return;
        }
        let symbol = if let Icon::Symbol(s) = style.icon {
            s
        } else {
            default
        };
        c.symbol(
            symbol,
            glyph,
            r.w * if style.flag.is_some() { 0.48 } else { 0.55 },
            fg,
        );
    }
    pub(super) fn badge_picker(&self) {
        let (c, d, p) = (self.c, self.d, &self.p);
        let b = &d.badges;
        let (x, y) = ((d.width - 552.) / 2., (d.height - 560.) / 2.);
        let sheet = rect(x, y, 552., 560.);
        let tx = x + 24.;
        let t = self.fade(Show(Panel::Badges));
        c.transform(sheet, 0.94 + 0.06 * t, 0.);
        self.dialog_surface(sheet);
        self.bind(sheet, Surface);
        let preview = rect(tx, y + 19., 58., 58.);
        c.shape(preview, 3, 3, 1., p.fg);
        self.badge_content(preview, b.style, "dns", p.on);
        c.label(
            rect(tx + 76., y + 17., 374., 34.),
            tr!("Оформление сервера"),
            Font::Title,
            p.ink,
        );
        self.small(
            rect(tx + 76., y + 50., 375., 24.),
            b.profile.as_ref().map_or("", |p| &p.name),
        );
        self.ib(x + 495., y + 21., Dismiss, "close");
        self.small(rect(tx, y + 82., 240., 24.), tr!("Значок"));
        for (i, &glyph) in ICONS.iter().enumerate() {
            let a = Badge(Pick::Symbol(i));
            let r = rect(tx + 51. * i as f32, y + 110., 45., 44.);
            let active = b.style.icon == Icon::Symbol(glyph);
            c.fill(
                r,
                if active { 11. } else { 22. },
                if active {
                    p.fg
                } else if d.hover == Some(a) {
                    p.hover
                } else {
                    p.high
                },
            );
            c.symbol(
                glyph,
                r,
                23. * (0.82 + 0.18 * self.fade(a)),
                if active { p.on } else { p.ink },
            );
            self.bind(r, a);
        }
        self.button(
            rect(tx, y + 165., 205., 38.),
            Badge(Pick::Image),
            tr!("Своё изображение"),
            "file_open",
            matches!(b.style.icon, Icon::Image(_)),
        );
        self.button(
            rect(tx + 213., y + 165., 164., 38.),
            Badge(Pick::Auto),
            tr!("Автоматически"),
            "restart_alt",
            b.style.icon == Icon::Auto,
        );
        let label = if b.style.flag.is_some() {
            tr!(format!("Флаг · {}", b.style.country()))
        } else {
            tr!("Флаг страны").into()
        };
        c.label(rect(tx, y + 209., 367., 34.), &label, Font::Heavy, p.ink);
        self.button(
            rect(tx + 385., y + 165., 119., 38.),
            Badge(Pick::Lookup),
            if b.request.is_some() {
                tr!("Ищем…")
            } else {
                tr!("По IP")
            },
            "public",
            b.request.is_some(),
        );
        if b.style.flag.is_some() {
            self.button(
                rect(tx + 380., y + 209., 124., 32.),
                Badge(Pick::ClearFlag),
                tr!("Без флага"),
                "close",
                false,
            );
        }
        let field = rect(tx, y + 248., 369., 40.);
        self.bind(field, Badge(Pick::Search));
        c.fill(field, 20., p.fg);
        c.fill(field.inset(1.5), 19., p.high);
        c.symbol("search", rect(tx + 6., y + 248., 36., 40.), 20., p.fg);
        let visible: String = b.query.chars().skip(b.start()).take(VISIBLE).collect();
        let text = rect(tx + 44., y + 248., 279., 40.);
        if b.select_all {
            c.fill(
                rect(
                    text.x - 2.,
                    text.y + 7.,
                    visible.chars().count() as f32 * CELL + 4.,
                    26.,
                ),
                4.,
                p.sel,
            );
        } else {
            let col = b.query[..b.caret].chars().count().min(VISIBLE);
            c.fill(
                rect(text.x + col as f32 * CELL - 1., text.y + 9., 1.5, 22.),
                0.75,
                p.fg,
            );
        }
        c.label(
            text,
            if b.query.is_empty() {
                tr!(" Введите страну или код ISO")
            } else {
                &visible
            },
            if b.query.is_empty() {
                Font::Body
            } else {
                Font::Mono
            },
            if b.query.is_empty() { p.sub } else { p.ink },
        );
        if !b.query.is_empty() {
            self.ib(tx + 329., y + 250., Badge(Pick::ClearQuery), "close");
        }
        let results = b.matches();
        let pages = results.len().div_ceil(PER_PAGE);
        if pages == 0 {
            c.center(
                rect(tx, y + 359., 504., 40.),
                tr!("Страна не найдена"),
                Font::Body,
                p.sub,
            );
        } else {
            if b.page > 0 {
                self.ib(tx + 374., y + 250., Badge(Pick::Page(-1)), "arrow_upward");
            }
            c.center(
                rect(tx + 410., y + 248., 58., 40.),
                &format!("{} / {}", b.page + 1, pages),
                Font::Caption,
                p.sub,
            );
            if b.page + 1 < pages {
                self.ib(
                    tx + 468.,
                    y + 250.,
                    Badge(Pick::Page(1)),
                    "keyboard_arrow_down",
                );
            }
        }
        for (pos, &n) in results
            .iter()
            .skip(b.page * PER_PAGE)
            .take(PER_PAGE)
            .enumerate()
        {
            let a = Badge(Pick::Country(n));
            let r = rect(
                tx + (pos % 2) as f32 * 255.,
                y + 299. + (pos / 2) as f32 * 45.,
                249.,
                41.,
            );
            let selected = b.style.flag == Some(n);
            c.fill(
                r,
                if selected { 20.5 } else { 10. },
                if selected {
                    p.sel
                } else if d.hover == Some(a) {
                    p.hover
                } else {
                    p.high
                },
            );
            c.flag(rect(r.x + 13., r.y + 10., 28., 21.), n);
            c.label(
                rect(r.x + 51., r.y, 156., r.h),
                if veyra_i18n::english() {
                    COUNTRIES[n].english
                } else {
                    COUNTRIES[n].name
                },
                Font::Heavy,
                if selected { p.fg } else { p.ink },
            );
            c.center(
                rect(r.x + 207., r.y, 38., r.h),
                COUNTRIES[n].code,
                Font::Caption,
                p.sub,
            );
            self.bind(r, a);
        }
        self.small(
            rect(tx, y + 494., 248., 40.),
            if b.status.is_empty() {
                tr!("PNG или JPEG до 4 МиБ")
            } else {
                b.status
            },
        );
        self.button(
            rect(tx + 257., y + 493., 105., 42.),
            Dismiss,
            tr!("Отмена"),
            "",
            false,
        );
        self.button(
            rect(tx + 369., y + 493., 135., 42.),
            Badge(Pick::Save),
            tr!("Сохранить"),
            "check",
            true,
        );
        c.reset_transform();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn search_click_and_keyboard_respect_unicode_boundaries() {
        let mut picker = Picker::default();
        picker.insert("Грмания");
        picker.click(68. + CELL, 552.);
        picker.character(&mut None, 'е' as u16);
        assert_eq!(picker.query, "Германия");
        assert_eq!(COUNTRIES[picker.matches()[0]].code, "DE");
        picker.erase(true);
        assert_eq!(picker.query, "Грмания");
        picker.erase(false);
        assert_eq!(picker.query, "Гмания");
        picker.select_all = true;
        picker.insert("de");
        assert_eq!(picker.query, "de");
        picker.choose(picker.matches()[0]);
        assert!(picker.query.is_empty());
        assert_eq!(picker.caret, 0);
    }

    #[test]
    fn search_is_bounded_and_can_scroll_to_start() {
        let mut picker = Picker::default();
        picker.insert(&"ф".repeat(300));
        assert_eq!(picker.query.chars().count(), 64);
        assert_eq!(picker.start(), 64 - VISIBLE);
        picker.key(VK_HOME, false, HWND::default());
        picker.key(VK_LEFT, false, HWND::default());
        assert_eq!(picker.start(), 0);
        picker.key(VK_END, false, HWND::default());
        picker.key(VK_RIGHT, false, HWND::default());
        assert_eq!(picker.caret, picker.query.len());
    }

    #[test]
    fn exact_country_code_wins() {
        for q in ["de", "DE", "ГЕРМАНИЯ", "Germany"] {
            let picker = Picker {
                query: q.into(),
                ..Default::default()
            };
            assert_eq!(COUNTRIES[picker.matches()[0]].code, "DE");
        }
    }
}
