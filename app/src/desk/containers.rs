use super::*;
use serde::{Deserialize, Serialize};
use veyra_i18n::tr;

const SAMPLES: [u32; 10] = [
    0x868686, 0x8294a8, 0x5694dc, 0x459fa7, 0x4ca481, 0x8ca773, 0xc3b27e, 0xbc937c, 0xc08089,
    0xb4819d,
];

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Containers {
    mode: usize,
    tint: usize,
    level: usize,
    color: u32,
    transparency: usize,
    blur: usize,
}

impl Default for Containers {
    fn default() -> Self {
        Self {
            mode: 0,
            tint: 1,
            level: 1,
            color: SAMPLES[3],
            transparency: 0,
            blur: 1,
        }
    }
}

impl Containers {
    pub(super) fn validated(mut self) -> Self {
        if self.mode > 2 || self.tint > 2 || self.level > 2 || self.color > 0xffffff {
            return Self::default();
        }
        if self.transparency > 3 || self.blur > 2 {
            self.transparency = 0;
            self.blur = 1;
        }
        self
    }
    fn seed(self, d: &Desk) -> u32 {
        match self.mode {
            1 => Palette::accents(d.light)[d.accent],
            2 => self.color,
            _ => d.background.seed(d.wallpaper_seed).unwrap_or(SAMPLES[1]),
        }
    }

    pub(super) fn opacity(self, background: background::Background) -> f32 {
        if background.interface_photo() {
            [0., 0.12, 0.20, 0.28][self.transparency] * [0.8, 0.9, 1.][background.level]
        } else {
            0.
        }
    }

    pub(super) fn prepare(self, c: &Canvas, d: &Desk) {
        c.prepare_surfaces(
            rect(0., 0., d.width, d.height),
            self.opacity(d.background),
            self.blur,
        );
    }

    pub(super) fn apply(self, p: &mut Palette, d: &Desk) {
        self.colors(p, d);
        if self.transparency == 0 {
            return;
        }
        let alpha = self.opacity(d.background);
        let surfaces = [
            &mut p.base,
            &mut p.rail,
            &mut p.card,
            &mut p.sage,
            &mut p.warm,
        ];
        if alpha == 0. {
            let bg = d.background.interface_color(p.workspace, d.light);
            for surface in surfaces {
                *surface = mix(*surface, bg, [0., 0.2, 0.4, 0.6][self.transparency]);
            }
            return;
        }
        // Reserve headroom for white photos in dark mode and black photos in light mode.
        let (paper, ink) = if d.light {
            (0xffffff, 0)
        } else {
            (0, 0xffffff)
        };
        for surface in surfaces {
            *surface = Canvas::surface_color(mix(*surface, paper, alpha));
        }
        let boost = ((alpha - 0.06) * if d.light { 1.65 } else { 2.85 }).max(0.);
        for fg in [
            &mut p.sub,
            &mut p.fg,
            &mut p.green,
            &mut p.error,
            &mut p.amber,
            &mut p.sky,
        ] {
            *fg = mix(*fg, ink, boost);
        }
        p.ink = mix(p.ink, ink, boost * 0.8);
    }

    fn colors(self, p: &mut Palette, d: &Desk) {
        if self.mode == 0 && !d.background.custom_surface() && self.level == 1 && self.tint == 1 {
            return;
        }
        self.tint_palette(p, self.seed(d));
    }

    pub(super) fn tint_palette(self, p: &mut Palette, seed: u32) {
        let [_, r, g, b] = seed.to_be_bytes();
        let rgb = [r, g, b].map(f32::from);
        let y = rgb[0] * 0.26 + rgb[1] * 0.64 + rgb[2] * 0.10;
        let delta = rgb.map(|v| v - y);
        let span = delta.iter().fold(40_f32, |a, v| a.max(v.abs()));
        let strength = [7., 15., 25.][self.tint] / span;
        let shade = |level: f32| {
            let [r, g, b] = delta.map(|v| (level + v * strength).round().clamp(0., 255.) as u8);
            u32::from_be_bytes([0, r, g, b])
        };
        let (rail, card, high, hover) = if p.light {
            (233., 247., 228., 219.)
        } else {
            (30., 39., 49., 60.)
        };
        let lift = if p.light {
            [-12., 0., 8.]
        } else {
            [-13., 0., 9.]
        }[self.level];
        p.base = shade((if p.light { 239. } else { 26. }) + lift);
        p.rail = shade(rail + lift);
        p.card = shade(card + lift);
        p.high = shade(high + lift * 0.75);
        p.hover = shade(hover + lift * 0.32);
        p.sage = mix(p.card, p.sel, 0.42);
        p.warm = mix(p.card, p.sel, 0.58);
        p.sel = mix(p.sel, p.hover, 0.23);
    }
    pub(super) fn selection(self, a: Act) -> usize {
        match a {
            SurfaceMode(_) => self.mode,
            SurfaceTint(_) => self.tint,
            SurfaceLight(_) => self.level,
            SurfaceTransparency(_) => self.transparency,
            SurfaceBlur(_) => self.blur,
            _ => unreachable!(),
        }
    }

    fn change(&mut self, a: Act) {
        match a {
            SurfaceMode(i) => self.mode = i,
            SurfaceTint(i) => self.tint = i,
            SurfaceLight(i) => self.level = i,
            SurfaceTransparency(i) => self.transparency = i,
            SurfaceBlur(i) => self.blur = i,
            SurfaceColor(i) => {
                self.mode = 2;
                self.color = i as u32;
            }
            SurfaceReset => *self = Self::default(),
            _ => (),
        }
        *self = self.validated();
    }
}

pub(super) fn parse_hex(text: &str) -> Option<u32> {
    let s = text.trim();
    let digits = s.strip_prefix('#').unwrap_or(s);
    if digits.len() != 6 || !digits.bytes().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(digits, 16).ok()
}

impl Desk {
    pub(super) fn set_containers(&mut self, a: Act) {
        self.panel = Some(Panel::Containers);
        self.containers.change(a);
        self.color_entry = (a == SurfaceHex).then(String::new);
    }
}
impl Frame<'_> {
    pub(super) fn containers_panel(&self) {
        let (c, p, d) = (self.c, &self.p, self.d);
        let v = d.containers;
        let area = rect((d.width - 560.) / 2., (d.height - 570.) / 2., 560., 570.);
        let (x, y) = (area.x + 24., area.y);
        let t = self.fade(Show(Panel::Containers));
        c.transform(area, 0.96 + 0.04 * t, 8. * (1. - t));
        self.dialog_surface(area);
        self.bind(area, Surface);
        self.dialog_header(rect(x, y + 8., 512., 46.), tr!("Контейнеры"), "palette");
        let tile = rect(x, y + 60., 512., 79.);
        d.background.draw(c, tile, 21., p.workspace, false, d.light);
        c.prepare_surfaces(tile, v.opacity(d.background), v.blur);
        for (i, (label, ink, color)) in [
            (tr!("Панель"), p.sub, p.rail),
            (tr!("Карточка"), p.ink, p.card),
            (tr!("Поле"), p.ink, p.high),
            (tr!("Выбор"), p.fg, p.sel),
        ]
        .into_iter()
        .enumerate()
        {
            let r = rect(x + 8. + i as f32 * 125., tile.y + 8., 121., 63.);
            c.fill(r, 15., color);
            c.center(rect(r.x, r.y + 5., r.w, 28.), label, Font::Heavy, ink);
            c.center(
                rect(r.x, r.y + 31., r.w, 25.),
                &format!("#{:06X}", color & 0xffffff),
                Font::SmallMono,
                p.sub,
            );
        }
        v.prepare(c, d);
        self.segments(
            rect(x, y + 149., 512., 38.),
            &[tr!("По фону"), tr!("По акценту"), tr!("Свой цвет")],
            v.mode,
            SurfaceMode,
        );
        for (i, seed) in SAMPLES.into_iter().enumerate() {
            let r = rect(x + i as f32 * 52., y + 197., 44., 44.);
            let action = SurfaceColor(seed as usize);
            let chosen = v.mode == 2 && seed == v.color;
            let t = if chosen { self.fade(action) } else { 0. };
            c.shape(
                r.inset(if d.hover == Some(action) { 0. } else { 2. }),
                0,
                3,
                t,
                seed,
            );
            if chosen {
                c.symbol("check", r, 22., 0x10191c);
            }
            self.bind(r, action);
        }
        let field = rect(x, y + 250., 190., 42.);
        let edited = d.color_entry.as_deref();
        let valid = edited.and_then(parse_hex);
        c.fill(field, 15., if edited.is_some() { p.fg } else { p.high });
        c.fill(field.inset(2.), 13., p.high);
        c.dot(
            x + 22.,
            field.y + 21.,
            10.,
            valid.unwrap_or_else(|| v.seed(d)),
        );
        let code = edited.map_or_else(
            || format!("#{:06X}", v.seed(d)),
            |s| format!("#{s}{}", "·".repeat(6 - s.len())),
        );
        c.label(rect(x + 42., field.y, 94., 42.), &code, Font::Mono, p.ink);
        c.symbol("edit", rect(x + 142., field.y, 38., 42.), 18., p.sub);
        self.bind(field, SurfaceHex);
        if let Some(value) = valid {
            self.button(
                rect(x + 202., field.y, 156., 42.),
                SurfaceColor(value as usize),
                tr!("Применить"),
                "check",
                true,
            );
        } else {
            self.small(
                rect(x + 205., field.y, 307., 42.),
                if edited.is_some() {
                    tr!("Введите 6 знаков HEX или вставьте код")
                } else if v.mode == 0 {
                    tr!("Исходный оттенок фона")
                } else if v.mode == 1 {
                    tr!("Исходный оттенок акцента")
                } else {
                    tr!("Оттенок адаптируется к теме окна")
                },
            );
        }
        self.text(rect(x, y + 304., 142., 37.), tr!("Насыщенность"));
        let [_, r, g, b] = v.seed(d).to_be_bytes();
        let tint = rect(x + 144., y + 304., 368., 37.);
        if r == g && g == b {
            self.small(tint, tr!("Нейтральный цвет без оттенка"));
        } else {
            self.segments(
                tint,
                &[tr!("Низкая"), tr!("Средняя"), tr!("Высокая")],
                v.tint,
                SurfaceTint,
            );
        }
        self.text(rect(x, y + 349., 142., 37.), tr!("Яркость"));
        self.segments(
            rect(x + 144., y + 349., 368., 37.),
            &[tr!("Темнее"), tr!("Обычная"), tr!("Светлее")],
            v.level,
            SurfaceLight,
        );
        self.text(rect(x, y + 394., 142., 37.), tr!("Прозрачность"));
        self.segments(
            rect(x + 144., y + 394., 368., 37.),
            &[tr!("Нет"), tr!("Низкая"), tr!("Средняя"), tr!("Высокая")],
            v.transparency,
            SurfaceTransparency,
        );
        self.text(rect(x, y + 439., 142., 37.), tr!("Размытие фона"));
        self.segments(
            rect(x + 144., y + 439., 368., 37.),
            &[tr!("Нет"), tr!("Мягкое"), tr!("Сильное")],
            v.blur,
            SurfaceBlur,
        );
        self.small(
            rect(x, y + 482., 512., 24.),
            if !d.background.interface_photo() {
                tr!("Для размытия выберите изображение для интерфейса в разделе «Фон».")
            } else if v.transparency == 0 {
                tr!("Чтобы увидеть фон под контейнерами, включите прозрачность.")
            } else {
                tr!("Размытие применяется только к обоям под контейнерами.")
            },
        );
        self.text_button(
            rect(x + 153., y + 515., 120., 40.),
            Show(Panel::Background),
            tr!("Фон"),
            "dock_to_right",
        );
        self.text_button(
            rect(x, y + 515., 145., 40.),
            SurfaceReset,
            tr!("Сбросить"),
            "sync",
        );
        self.button(
            rect(x + 383., y + 515., 129., 40.),
            Dismiss,
            tr!("Готово"),
            "",
            true,
        );
        c.reset_transform();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn legacy_surfaces_are_opaque_and_new_settings_round_trip() {
        let legacy = r#"{"mode":2,"tint":1,"level":0,"color":399922}"#;
        let mut v = serde_json::from_str::<Containers>(legacy)
            .unwrap()
            .validated();
        assert_eq!(v.transparency, 0);
        assert_eq!(v.color, 399922);
        v.change(SurfaceTransparency(3));
        v.change(SurfaceBlur(2));
        let data = serde_json::to_string(&v).unwrap();
        assert!(
            serde_json::from_str::<Containers>(&data)
                .unwrap()
                .validated()
                == v
        );
        assert_eq!(v.opacity(background::Background::default()), 0.);
        v.change(SurfaceBlur(99));
        assert_eq!(v.transparency, 0);
        assert_eq!(v.color, 399922);
        v.change(SurfaceReset);
        assert!(v == Containers::default());
    }

    #[test]
    fn photo_levels_are_bounded_and_terminal_wallpaper_stays_private() {
        let mut b: background::Background =
            serde_json::from_value(serde_json::json!({"photo":vec![0u8;32]})).unwrap();
        let mut v = Containers::default();
        for level in 0..3 {
            b.level = level;
            let mut last = 0.;
            for setting in 1..=3 {
                v.change(SurfaceTransparency(setting));
                let alpha = v.opacity(b);
                assert!(alpha > last && alpha <= 0.28);
                last = alpha;
            }
        }
        b.area = 1;
        assert_eq!(v.opacity(b), 0.);
    }

    #[test]
    fn only_complete_rgb_values_apply() {
        assert_eq!(parse_hex(" #55a1Cc "), Some(0x55a1cc));
        assert_eq!(parse_hex("000000"), Some(0));
        for s in ["##aaaaaa", "+-0000", "fff", "ff00000", "00ffff00", "00000g"] {
            assert_eq!(parse_hex(s), None);
        }
        assert!(
            Containers {
                mode: 4,
                ..Default::default()
            }
            .validated()
                == Containers::default()
        );
    }
}
