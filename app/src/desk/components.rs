use super::*;
use crate::layout::Button;

pub(crate) fn mix(from: u32, to: u32, amount: f32) -> u32 {
    if amount <= 0. {
        return from;
    }
    if amount >= 1. {
        return to;
    }
    let channel = |shift: u32| {
        let a = ((from >> shift) & 255) as f32;
        let b = ((to >> shift) & 255) as f32;
        ((a + (b - a) * amount).round() as u32) << shift
    };
    channel(24) | channel(16) | channel(8) | channel(0)
}

pub(super) struct Selection {
    old: usize,
    current: usize,
    progress: f32,
    color: f32,
}
impl Selection {
    fn weight(&self, index: usize, t: f32) -> f32 {
        if self.old == self.current {
            return (index == self.current) as u8 as f32;
        }
        if index == self.current {
            t
        } else if index == self.old {
            1. - t
        } else {
            0.
        }
    }
    pub fn shape(&self, index: usize) -> f32 {
        self.weight(index, self.progress)
    }
    pub fn tint(&self, index: usize, from: u32, to: u32) -> u32 {
        mix(from, to, self.weight(index, self.color))
    }
}
pub fn tail(value: &str, limit: usize) -> String {
    let n = value.chars().count();
    if n <= limit {
        value.to_owned()
    } else {
        format!(
            "…{}",
            value
                .chars()
                .skip(n - limit.saturating_sub(1))
                .collect::<String>()
        )
    }
}
pub(super) static ACCENT_NAMES: veyra_i18n::Pair<[&str; 8]> = veyra_i18n::pair!([
    "Сланец",
    "Шалфей",
    "Лагуна",
    "Песок",
    "Розовый кварц",
    "Серебро",
    "Аметист",
    "Мандарин",
]);
const DARK_ACCENTS: [u32; 8] = [
    ACCENT, 0xb6c9aa, 0x9ecacb, 0xdac6a0, 0xe3bcb9, 0xc3c9ce, 0xd3c0fa, 0xffbb95,
];
const LIGHT_ACCENTS: [u32; 8] = [
    light::ACCENT,
    0x405636,
    0x265858,
    0x614d29,
    0x683f40,
    0x424e57,
    0x513775,
    0x72381f,
];
thread_local! {
    static CURRENT: std::cell::Cell<Palette> = std::cell::Cell::new(Palette::standard(false, 0));
}

#[derive(Clone, Copy)]
pub struct Palette {
    pub light: bool,
    pub base: u32,
    pub workspace: u32,
    pub rail: u32,
    pub card: u32,
    pub high: u32,
    pub hover: u32,
    pub ink: u32,
    pub sub: u32,
    pub fg: u32,
    pub on: u32,
    pub sel: u32,
    pub sky: u32,
    pub error: u32,
    pub amber: u32,
    pub green: u32,
    pub sage: u32,
    pub warm: u32,
}
impl Palette {
    pub(super) fn accents(light: bool) -> [u32; 8] {
        if light { LIGHT_ACCENTS } else { DARK_ACCENTS }
    }
    pub(crate) fn publish(d: &Desk) {
        CURRENT.set(Self::new(d));
        veyra_terminal::set_ansi_palette(d.typography.ansi_colors());
    }
    pub(crate) fn dialog_edge(&self) -> u32 {
        mix(
            self.card & 0xffffff,
            self.ink,
            if self.light { 0.09 } else { 0.13 },
        )
    }
    pub(crate) fn current() -> Self {
        CURRENT.get()
    }
    fn new(d: &Desk) -> Self {
        let mut p = Self::themed(d.light, d.accent);
        d.containers.apply(&mut p, d);
        p
    }
    pub(super) fn themed(light: bool, accent: usize) -> Self {
        let mut p = Self::standard(light, accent);
        if accent >= 6 {
            for color in [
                &mut p.base,
                &mut p.workspace,
                &mut p.card,
                &mut p.high,
                &mut p.rail,
                &mut p.hover,
            ] {
                *color = mix(*color, p.sel, 0.22);
            }
        }
        p
    }
    fn standard(light: bool, i: usize) -> Self {
        let fg = Self::accents(light)[i];
        if light {
            Self {
                light,
                base: 0xf1f0eb,
                workspace: 0xf1f0eb,
                rail: light::BASE,
                card: light::SHEET,
                high: light::FIELD,
                hover: light::HOVER,
                ink: light::INK,
                sub: light::MUTED,
                fg,
                on: light::SHEET,
                sel: [
                    light::SECONDARY,
                    0xdbe5d2,
                    0xd1e4e3,
                    0xede0c5,
                    0xf2dad8,
                    0xdce1e5,
                    0xe5dcf5,
                    0xf6decb,
                ][i],
                green: 0x375837,
                sky: 0x30557a,
                error: 0x89373f,
                amber: 0x674f1a,
                sage: 0xe6ecdf,
                warm: [
                    0xe0e7ed, 0xe7ebdf, 0xdfeae9, 0xeee7d9, 0xf2e5e3, 0xe5e8eb, 0xece7f3, 0xf5e7db,
                ][i],
            }
        } else {
            Self {
                light,
                base: 0x171b20,
                workspace: 0x171b20,
                rail: BASE,
                card: SHEET,
                high: FIELD,
                hover: HOVER,
                ink: INK,
                sub: MUTED,
                fg,
                on: [
                    ON_ACCENT, 0x23331f, 0x103236, 0x352c16, 0x3c2326, 0x202d34, 0x291e3c, 0x371b0c,
                ][i],
                sel: [
                    SECONDARY, 0x374636, 0x294749, 0x49402e, 0x503839, 0x37434b, 0x423753, 0x4c382a,
                ][i],
                green: OK,
                sky: 0x9bc7ec,
                error: ERROR,
                amber: 0xdcc89f,
                sage: 0x29342d,
                warm: [
                    0x263442, 0x2e392d, 0x243738, 0x37332a, 0x3c3031, 0x31373b, 0x352d42, 0x392c25,
                ][i],
            }
        }
    }
}
pub struct Frame<'a> {
    pub c: &'a Canvas,
    pub d: &'a Desk,
    pub app: &'a Workspace,
    pub p: Palette,
}
impl<'a> Frame<'a> {
    pub fn new(c: &'a Canvas, app: &'a Workspace) -> Self {
        Self {
            c,
            d: &app.desk,
            app,
            p: Palette::new(&app.desk),
        }
    }
    pub(super) fn dialog_surface(&self, r: Rect) {
        let (p, c) = (&self.p, self.c);
        for (dy, spread, opacity) in [(7., 5., 0.07), (4., 2., 0.09), (2., 0., 0.12)] {
            let mut shadow = r.inset(-spread);
            shadow.y += dy;
            c.rounded_tint(shadow, 32. + spread, 0, opacity);
        }
        c.fill(r, 32., p.dialog_edge());
        c.fill(r.inset(1.), 31., p.card);
    }
    pub(super) fn dialog_heading(&self, r: Rect, title: &str, icon: &'static str) {
        let mark = rect(r.x, r.y + (r.h - 42.) / 2., 42., 42.);
        self.c.shape(mark, 3, 3, 1., self.p.sel);
        self.c.symbol(icon, mark, 23., self.p.fg);
        self.title(rect(r.x + 55., r.y, r.w - 55., r.h), title);
    }
    pub(super) fn dialog_header(&self, r: Rect, title: &str, icon: &'static str) {
        self.dialog_heading(rect(r.x, r.y, r.w - 43., r.h), title, icon);
        self.ib(r.x + r.w - 36., r.y + (r.h - 36.) / 2., Dismiss, "close");
    }
    pub fn bind(&self, r: Rect, a: Act) {
        self.d.hits.borrow_mut().push((r, a))
    }
    pub fn fade(&self, a: Act) -> f32 {
        self.app.spring(Button::Ui(a))
    }
    pub fn effect(&self, a: Act) -> f32 {
        self.app.effect(Button::Ui(a))
    }
    pub fn selection(&self, a: Act, current: usize) -> Selection {
        self.choice(Button::Ui(a), current)
    }
    pub fn choice(&self, button: Button, current: usize) -> Selection {
        Selection {
            current,
            old: self.app.previous(button).unwrap_or(current),
            progress: self.app.spring(button),
            color: self.app.effect(button),
        }
    }
    pub fn button(&self, r: Rect, a: Act, label: &str, icon: &'static str, main: bool) {
        let p = &self.p;
        let hover = self.d.hover == Some(a);
        let down = self.d.down == Some(a);
        let (bg, fg) = if main {
            (
                mix(
                    p.fg,
                    p.on,
                    if down {
                        0.13
                    } else if hover {
                        0.07
                    } else {
                        0.
                    },
                ),
                p.on,
            )
        } else {
            (if down || hover { p.hover } else { p.high }, p.ink)
        };
        let pressure = if down { 1. } else { 1. - self.fade(a) };
        let radius = if main || a == SearchHost || label.is_empty() {
            r.h / 2.
        } else {
            (r.h * 0.35).min(16.)
        };
        self.c
            .fill(r.inset(pressure), radius + (8. - radius) * pressure, bg);
        self.button_content(r, a, label, icon, fg);
    }
    pub(super) fn text_button(&self, r: Rect, a: Act, label: &str, icon: &'static str) {
        let active = self.d.hover == Some(a) || self.d.down == Some(a);
        if active {
            self.c.fill(
                r,
                if self.d.down == Some(a) {
                    10.
                } else {
                    r.h / 2.
                },
                self.p.hover,
            );
        }
        let color = if a == Delete {
            self.p.error
        } else if active {
            self.p.ink
        } else {
            self.p.sub
        };
        self.button_content(r, a, label, icon, color);
    }
    fn button_content(&self, r: Rect, a: Act, label: &str, icon: &'static str, color: u32) {
        self.bind(r, a);
        let size = if self.d.down == Some(a) || (!label.is_empty() && r.w < 118.) {
            18.
        } else {
            20.
        };
        if a == SearchHost {
            self.c
                .symbol(icon, rect(r.x + 9., r.y, 26., r.h), size, self.p.sub);
            self.c.label(
                rect(r.x + 42., r.y, r.w - 50., r.h),
                label,
                Font::Heavy,
                if self.d.query.is_empty() {
                    self.p.sub
                } else {
                    self.p.ink
                },
            );
        } else if label.is_empty() {
            self.c.symbol(icon, r, size, color);
        } else if icon.is_empty() {
            self.c.center(r, label, Font::Heavy, color);
        } else {
            self.c.icon_label(r, icon, label, size, color);
        }
    }
    pub fn ib(&self, x: f32, y: f32, a: Act, s: &'static str) {
        let r = rect(x, y, 36., 36.);
        self.bind(r, a);
        let down = self.d.down == Some(a);
        let pressure = if down { 1. } else { 1. - self.fade(a) };
        if self.d.hover == Some(a) || down {
            self.c
                .fill(r.inset(pressure), 18. - 7. * pressure, self.p.hover)
        }
        self.c.symbol(s, r, 20. - 3. * pressure, self.p.sub)
    }
    pub fn text(&self, r: Rect, s: &str) {
        self.c.label(r, s, Font::Body, self.p.ink)
    }
    pub fn small(&self, r: Rect, s: &str) {
        self.c.label(r, s, Font::Caption, self.p.sub)
    }
    pub fn title(&self, r: Rect, s: &str) {
        self.c.label(r, s, Font::Title, self.p.ink)
    }
    pub fn segments(&self, r: Rect, labels: &[&str], selected: usize, action: fn(usize) -> Act) {
        let p = &self.p;
        let w = (r.w + 2.) / labels.len() as f32;
        let state = self.selection(action(selected), selected);
        for (i, s) in labels.iter().enumerate() {
            let a = action(i);
            // Allow extra room for the longer third directory filter.
            let (left, right) = if matches!(a, Scope(_)) {
                let edges = [0., 0.26, 0.57, 1.];
                let width = r.w + 2.;
                (edges[i] * width, edges[i + 1] * width)
            } else {
                (w * i as f32, w * (i + 1) as f32)
            };
            let item = rect(r.x + left, r.y, right - left - 2., r.h);
            let hover = self.d.hover == Some(a);
            let bg = state.tint(i, if hover { p.hover } else { p.high }, p.sel);
            let fg = state.tint(i, if hover { p.ink } else { p.sub }, p.fg);
            let outside = i == 0 || i == labels.len() - 1;
            let rad = if self.d.down == Some(a) {
                10.
            } else {
                5. + (r.h / 2. - 5.) * state.shape(i).clamp(0., 1.)
            };
            self.c.fill(item, if outside { r.h / 2. } else { rad }, bg);
            if outside && rad < r.h / 2. {
                self.c.fill(
                    rect(
                        item.x + if i == 0 { item.h / 2. } else { 0. },
                        r.y,
                        item.w - item.h / 2.,
                        item.h,
                    ),
                    rad,
                    bg,
                )
            }
            self.c.center(item, s, Font::Heavy, fg);
            self.bind(item, a);
        }
    }
    pub fn toggle(&self, x: f32, y: f32, a: Act, on: bool) {
        let r = rect(x, y, 49., 29.);
        let p = &self.p;
        let state = |t: f32| if on { t } else { 1. - t };
        let t = state(self.fade(a));
        let color = state(self.effect(a));
        let thumb = mix(p.sub, p.on, color);
        self.c.fill(r, 15., mix(p.sub, p.fg, color));
        self.c.fill(r.inset(2.), 13., mix(p.high, p.fg, color));
        let cx = x + 14.5 + 20. * t;
        let size = if self.d.down == Some(a) {
            13.
        } else {
            8. + 3. * t
        };
        self.c.dot(cx, y + 14.5, size, thumb);
        if color > 0. {
            let glyph = rect(cx - 8., y + 6.5, 16., 16.);
            self.c.rotate(glyph, 60. * (t - 1.));
            self.c.symbol("check", glyph, 16., mix(thumb, p.fg, color));
            self.c.reset_transform();
        }
        self.bind(r, a)
    }
    pub fn mark(&self, r: Rect, h: &HostInfo, active: f32) {
        let p = &self.p;
        let fg = mix(p.sub, p.on, active);
        let bg = mix(p.high, p.fg, active);
        if r.w > 50. {
            self.c.shape(r, 3, 3, 1., bg);
        } else {
            self.c.fill(r, r.h * 0.34, bg);
        }
        self.badge_content(r, h.badge, h.icon, fg);
        let x = r.x + r.w - 5.5;
        let y = r.y + r.h - 5.5;
        self.c.dot(x, y, 5.5, p.card);
        self.c
            .dot(x, y, 3.7, if h.online { p.green } else { p.sub });
        if !h.online {
            self.c.dot(x, y, 2.3, p.card);
        }
    }
    pub fn wave(&self, r: Rect, progress: usize, color: u32, track: u32) {
        let len = r.w * progress as f32 / 100.;
        if len + 6. < r.w {
            self.c.fill(
                rect(r.x + len + 6., r.y - 2., r.w - len - 6., 4.),
                2.,
                track,
            )
        }
        let mut a = (r.x, r.y);
        for i in 1..=len as usize / 2 {
            let dx = i as f32 * 2.;
            let b = (
                r.x + dx,
                r.y + 4. * (dx * 0.26 + progress as f32 * 0.15).sin(),
            );
            self.c.line(a, b, 4., color);
            self.c.dot(b.0, b.1, 2., color);
            a = b;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn luminance(c: u32) -> f64 {
        let [_, r, g, b] = c.to_be_bytes();
        let linear = |v: u8| {
            let v = f64::from(v) / 255.;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
    }
    fn check(fg: u32, bg: u32) {
        let (a, b) = (luminance(fg), luminance(bg));
        assert!(
            (a.max(b) + 0.05) / (a.min(b) + 0.05) >= 4.5,
            "{fg:06x} on {bg:06x}"
        );
    }

    #[test]
    fn readable_surface_text_on_extreme_wallpapers() {
        let mut d = Desk::new();
        assert_eq!(
            mix(Canvas::surface_color(0x000000), 0xffffff, 0.5),
            0x80808080
        );
        d.background = serde_json::from_value(serde_json::json!({"photo":vec![0u8;32]})).unwrap();
        for light in [false, true] {
            d.light = light;
            let opposite = if light { 0 } else { 0xffffff };
            for i in 0..ACCENT_NAMES.len() {
                d.accent = i;
                for (tint, level) in (0..3).flat_map(|i| (0..3).map(move |j| (i, j))) {
                    d.set_containers(SurfaceLight(level));
                    d.set_containers(SurfaceTint(tint));
                    for color in [
                        0x000000, 0xffffff, 0x00ffff, 0xff00ff, 0xff0000, 0x00ff00, 0x0000ff,
                    ] {
                        d.set_containers(SurfaceColor(color));
                        for setting in 1..=3 {
                            d.set_containers(SurfaceTransparency(setting));
                            for intensity in 0..3 {
                                d.background.level = intensity;
                                let p = Palette::new(&d);
                                let alpha = d.containers.opacity(d.background);
                                for bg in [p.base, p.rail, p.card, p.warm, p.sage] {
                                    assert_eq!(bg >> 24, 255);
                                    for fg in [p.ink, p.sub, p.fg, p.green, p.error, p.sky, p.amber]
                                    {
                                        check(fg, mix(bg, opposite, alpha));
                                    }
                                }
                                for bg in [p.high, p.hover, p.sel] {
                                    assert_eq!(bg >> 24, 0);
                                }
                                check(p.on, p.fg);
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn custom_container_text_contrast() {
        let mut d = Desk::new();
        for light in [false, true] {
            d.light = light;
            for i in 0..ACCENT_NAMES.len() {
                d.accent = i;
                for (tint, level) in (0..3).flat_map(|i| (0..3).map(move |j| (i, j))) {
                    d.set_containers(SurfaceLight(level));
                    d.set_containers(SurfaceTint(tint));
                    for color in [
                        0x000000, 0xffffff, 0x808080, 0xffff00, 0x00ffff, 0xff00ff, 0xff0000,
                        0x00ff00, 0x0000ff, 0x4ca481, 0x457ba9,
                    ] {
                        d.set_containers(SurfaceColor(color));
                        let p = Palette::new(&d);
                        for bg in [
                            p.base, p.rail, p.card, p.high, p.hover, p.sel, p.warm, p.sage,
                        ] {
                            for fg in [p.ink, p.sub, p.fg, p.green, p.error, p.sky, p.amber] {
                                check(fg, bg);
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn text_contrast_in_both_themes_and_all_accents() {
        let mut d = Desk::new();
        for light in [false, true] {
            d.light = light;
            for i in 0..ACCENT_NAMES.len() {
                d.accent = i;
                let p = Palette::new(&d);
                check(p.on, p.fg);
                check(p.on, mix(p.fg, p.on, 0.13));
                for bg in [
                    p.base, p.rail, p.card, p.high, p.hover, p.sel, p.warm, p.sage,
                ] {
                    for fg in [p.ink, p.sub, p.fg, p.green, p.error, p.sky, p.amber] {
                        check(fg, bg);
                    }
                }
            }
        }
    }
}
