use super::*;
use crate::layout::Cell;
use serde::{Deserialize, Serialize};
use veyra_i18n::tr;
use windows::Win32::{
    Foundation::{COLORREF, HWND},
    UI::{
        Controls::Dialogs::{CC_FULLOPEN, CC_RGBINIT, CHOOSECOLORW, ChooseColorW},
        Input::KeyboardAndMouse::*,
    },
};

const FACES: [&str; 2] = ["Consolas", "Courier New"];
static SPACING: veyra_i18n::Pair<[&str; 3]> =
    veyra_i18n::pair!(["Плотный", "Обычный", "Свободный"]);
const MIN: u8 = 11;
const MAX: u8 = 28;
const NORMAL: u8 = 16;

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Typography {
    pub(super) face: usize,
    pub(super) size: u8,
    pub(super) spacing: usize,
    pub(super) vga_palette: bool,
    custom_active: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    custom_colors: Option<[u32; 16]>,
    pub(super) classic_clipboard: bool,
}

impl Default for Typography {
    fn default() -> Self {
        Self {
            face: 0,
            size: NORMAL,
            spacing: 1,
            vga_palette: false,
            custom_active: false,
            custom_colors: None,
            classic_clipboard: false,
        }
    }
}

impl Typography {
    pub(super) fn ansi_mode(&self) -> usize {
        if self.custom_active && self.custom_colors.is_some() {
            2
        } else {
            self.vga_palette as usize
        }
    }

    pub(super) fn ansi_colors(&self) -> [u32; 16] {
        if self.custom_active
            && let Some(colors) = self.custom_colors
        {
            colors
        } else if self.vga_palette {
            veyra_terminal::VGA
        } else {
            veyra_terminal::ANSI
        }
    }

    fn with_color(mut self, index: usize, color: u32) -> Self {
        let mut colors = self.ansi_colors();
        if index < colors.len() && color <= 0xffffff {
            colors[index] = color;
            self.custom_colors = Some(colors);
            self.custom_active = true;
        }
        self
    }

    fn default_font(self) -> Self {
        Self {
            face: 0,
            size: NORMAL,
            spacing: 1,
            ..self
        }
    }

    pub(super) fn validated(mut self) -> Self {
        if self
            .custom_colors
            .as_ref()
            .is_some_and(|colors| colors.iter().any(|&v| v > 0xffffff))
        {
            self.custom_colors = None;
            self.custom_active = false;
        }
        if self.face >= FACES.len()
            || self.spacing >= SPACING.len()
            || !(MIN..=MAX).contains(&self.size)
        {
            self.default_font()
        } else {
            self
        }
    }

    pub(super) fn summary(self) -> String {
        format!(
            "{} · {} · {}",
            FACES[self.face], self.size, SPACING[self.spacing]
        )
    }

    pub(super) fn change(self, action: Act) -> Self {
        let mut next = self;
        match action {
            FontFace(i) => next.face = i,
            FontSpacing(i) => next.spacing = i,
            AnsiPalette(i @ 0..=1) => {
                next.custom_active = false;
                next.vga_palette = i == 1;
            }
            AnsiPalette(2) => {
                next.custom_colors.get_or_insert_with(|| self.ansi_colors());
                next.custom_active = true;
            }
            ClipboardMode(i) => next.classic_clipboard = i == 1,
            FontSize(0) => next.size = NORMAL,
            FontSize(step) => next.size = next.size.saturating_add_signed(step).clamp(MIN, MAX),
            FontReset => next = Self::default(),
            _ => {}
        }
        next.validated()
    }

    fn install(self, c: &mut Canvas) -> windows::core::Result<Cell> {
        let (width, minimum) = c.terminal_font(FACES[self.face], self.size)?;
        let height = (self.size as f32 * [1.1, 1.3, 1.55][self.spacing])
            .ceil()
            .max(minimum);
        Ok(Cell { width, height })
    }
}

// Win32 COLORREF stores 0x00BBGGRR, while terminal colors use 0x00RRGGBB.
fn swap_red_blue(rgb: u32) -> u32 {
    rgb.swap_bytes() >> 8
}

fn pick_ansi_color(hwnd: HWND, colors: [u32; 16], index: usize) -> Option<u32> {
    let initial = *colors.get(index)?;
    let mut samples = colors.map(|rgb| COLORREF(swap_red_blue(rgb)));
    let mut dialog = CHOOSECOLORW {
        lStructSize: std::mem::size_of::<CHOOSECOLORW>() as u32,
        hwndOwner: hwnd,
        rgbResult: COLORREF(swap_red_blue(initial)),
        lpCustColors: samples.as_mut_ptr(),
        Flags: CC_FULLOPEN | CC_RGBINIT,
        ..Default::default()
    };
    // ChooseColorW runs synchronously. Its 16 writable sample slots live until it returns.
    unsafe { ChooseColorW(&mut dialog) }
        .as_bool()
        .then(|| swap_red_blue(dialog.rgbResult.0))
}

fn zoom_key(key: VIRTUAL_KEY, shift: bool) -> Option<Act> {
    match key {
        VK_OEM_PLUS | VK_ADD => Some(FontSize(1)),
        VK_OEM_MINUS | VK_SUBTRACT if !shift => Some(FontSize(-1)),
        VK_0 | VK_NUMPAD0 if !shift => Some(FontSize(0)),
        _ => None,
    }
}

impl Workspace {
    pub(crate) fn load_typography(&mut self) {
        let t = self.desk.typography;
        if let Ok(metrics) = t.install(&mut self.canvas) {
            self.desk.metrics = metrics;
        } else {
            let t = t.default_font();
            self.desk.typography = t;
            self.desk.metrics = t.install(&mut self.canvas).unwrap_or_default();
        }
    }

    fn change_typography(&mut self, a: Act) {
        let current = self.desk.typography;
        let next = if let EditAnsiColor(index) = a {
            let Some(rgb) = pick_ansi_color(self.hwnd, current.ansi_colors(), index) else {
                return;
            };
            current.with_color(index, rgb)
        } else {
            current.change(a)
        };
        if next == self.desk.typography {
            return;
        }
        if matches!(a, AnsiPalette(_) | EditAnsiColor(_) | ClipboardMode(_)) {
            self.desk.typography = next;
            self.save_preferences();
            return;
        }
        match next.install(&mut self.canvas) {
            Ok(metrics) => {
                self.desk.typography = next;
                self.desk.metrics = metrics;
                self.save_preferences();
            }
            Err(_) => {
                crate::native::dialog(
                    self.hwnd,
                    tr!("Этот шрифт недоступен. Выберите другой шрифт терминала."),
                    windows::Win32::UI::WindowsAndMessaging::MB_ICONWARNING,
                );
            }
        }
    }

    pub(super) fn typography_command(&mut self, a: Act, editing_font: bool) {
        if editing_font {
            self.desk.panel = Some(Panel::Typography);
        }
        self.change_typography(a);
    }

    pub(crate) fn terminal_zoom(&mut self, key: VIRTUAL_KEY, shift: bool, first: bool) -> bool {
        let Some(a) = zoom_key(key, shift) else {
            return false;
        };
        let tab = &self.tabs[self.current];
        if tab.verification.is_some()
            || !tab.text_surface()
            || (self.on_desk() && !self.live_term())
        {
            return false;
        }
        if first {
            self.change_typography(a);
            self.layout();
        }
        true
    }
}

impl Frame<'_> {
    pub(super) fn typography_panel(&self) {
        let (c, p, d) = (self.c, &self.p, self.d);
        let t = d.typography;
        let area = rect((d.width - 560.) / 2., (d.height - 508.) / 2., 560., 508.);
        let (x, y) = (area.x + 24., area.y);
        c.transform(area, 0.965 + 0.035 * self.fade(Show(Panel::Typography)), 0.);
        self.dialog_surface(area);
        self.bind(area, Surface);
        self.dialog_header(
            rect(x, y + 10., 512., 46.),
            tr!("Настройки терминала"),
            "terminal",
        );

        let tile = rect(x, y + 65., 512., 60.);
        d.background.terminal(c, tile, 20.);
        let line = d.metrics.height;
        let top = tile.y + (tile.h - line) * 0.5;
        let colors = t.ansi_colors();
        c.label(
            rect(tile.x + 18., top, 262., line),
            "~/web $ ls -lh",
            Font::TerminalBold,
            colors[10],
        );
        for (i, &color) in colors.iter().enumerate() {
            let left = x + 290. + (i % 8) as f32 * 26.;
            let top = tile.y + 4. + (i / 8) as f32 * 26.;
            let hit = rect(left, top, 26., 26.);
            let action = EditAnsiColor(i);
            self.bind(hit, action);
            let down = d.down == Some(action);
            if down || d.hover == Some(action) {
                c.fill(hit, 7., 0xffffff);
                c.fill(hit.inset(1.), 6., 0x101419);
                self.small(
                    rect(x + 360., y + 126., 152., 23.),
                    &format!("ANSI {i} · #{color:06X}"),
                );
            }
            c.fill(hit.inset(if down { 4. } else { 2. }), 5., color);
        }
        self.small(
            rect(x, y + 126., 355., 23.),
            tr!("Нажмите на цвет, чтобы изменить его в своей палитре."),
        );
        self.text(rect(x, y + 151., 130., 40.), tr!("Шрифт"));
        self.segments(
            rect(x + 136., y + 151., 376., 40.),
            &FACES,
            t.face,
            FontFace,
        );

        self.text(rect(x, y + 197., 130., 40.), tr!("Размер"));
        self.small(rect(x + 136., y + 197., 176., 40.), &format!("{MIN}–{MAX}"));
        let step = |px, delta, label: &str, enabled| {
            let r = rect(x + px, y + 197., 52., 40.);
            if enabled {
                self.button(r, FontSize(delta), label, "", false);
            } else {
                c.center(r, label, Font::Label, p.sub);
            }
        };
        step(316., -1, "−", t.size > MIN);
        c.center(
            rect(x + 368., y + 197., 92., 40.),
            &t.size.to_string(),
            Font::Title,
            p.fg,
        );
        step(460., 1, "+", t.size < MAX);

        self.text(rect(x, y + 243., 130., 40.), tr!("Интервал"));
        self.segments(
            rect(x + 136., y + 243., 376., 40.),
            SPACING.as_slice(),
            t.spacing,
            FontSpacing,
        );
        self.text(rect(x, y + 289., 130., 40.), tr!("Палитра ANSI"));
        self.segments(
            rect(x + 136., y + 289., 376., 40.),
            &["VeyShell", "VGA", tr!("Своя")],
            t.ansi_mode(),
            AnsiPalette,
        );
        self.text(rect(x, y + 335., 130., 40.), tr!("Буфер обмена"));
        self.segments(
            rect(x + 136., y + 335., 376., 40.),
            &[tr!("Обычный"), tr!("Классический")],
            t.classic_clipboard as usize,
            ClipboardMode,
        );
        self.small(
            rect(x, y + 385., 512., 24.),
            if t.classic_clipboard {
                tr!("Выделение и Enter копируют, ПКМ вставляет, Ctrl+ПКМ открывает вывод.")
            } else {
                tr!("Ctrl+Shift+C копирует, Ctrl+Shift+V вставляет, ПКМ открывает вывод.")
            },
        );
        self.small(
            rect(x, y + 409., 512., 24.),
            tr!("Ctrl и + / − меняют размер в терминале. Ctrl+0 возвращает размер 16."),
        );
        self.button(
            rect(x, y + 444., 137., 42.),
            FontReset,
            tr!("Сбросить"),
            "",
            false,
        );
        self.button(
            rect(x + 382., y + 444., 130., 42.),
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
    fn custom_palette_starts_from_selected_preset_and_survives_switches() {
        let vga = Typography::default().change(AnsiPalette(1));
        assert_eq!(
            vga.change(AnsiPalette(2)).ansi_colors(),
            veyra_terminal::VGA
        );
        let mut custom = vga.with_color(4, 0x10385a);
        let mut expected = veyra_terminal::VGA;
        expected[4] = 0x10385a;
        assert_eq!(custom.ansi_mode(), 2);
        assert_eq!(custom.ansi_colors(), expected);
        for (i, color) in expected.iter_mut().enumerate() {
            *color = 0x113300 + i as u32;
            custom = custom.with_color(i, *color);
        }
        let standard = custom.change(AnsiPalette(0));
        assert_eq!(standard.ansi_colors(), veyra_terminal::ANSI);
        let restored: Typography =
            serde_json::from_slice(&serde_json::to_vec(&standard).unwrap()).unwrap();
        assert_eq!(
            restored.change(AnsiPalette(1)).ansi_colors(),
            veyra_terminal::VGA
        );
        assert_eq!(restored.change(AnsiPalette(2)).ansi_colors(), expected);
        assert!(custom.change(FontReset) == Typography::default());
        assert!(custom.with_color(16, 0) == custom);
        assert!(custom.with_color(0, 0xff001122) == custom);
    }

    #[test]
    fn colorref_preserves_rgb_when_picking_a_color() {
        assert_eq!(swap_red_blue(0x1234ab), 0xab3412);
        for rgb in veyra_terminal::VGA {
            assert_eq!(swap_red_blue(swap_red_blue(rgb)), rgb);
        }
    }

    #[test]
    fn old_preferences_keep_shortcuts_and_palette_until_opted_in() {
        let old: Typography = serde_json::from_str(r#"{"face":1,"size":15,"spacing":2}"#).unwrap();
        assert!(!old.classic_clipboard && !old.vga_palette);
        let classic = old.change(ClipboardMode(1));
        assert!(classic.classic_clipboard && !classic.vga_palette);
        let t = classic.change(AnsiPalette(1));
        let bytes = serde_json::to_vec(&t).unwrap();
        let restored: Typography = serde_json::from_slice(&bytes).unwrap();
        assert!(restored == t && restored.classic_clipboard && restored.vga_palette);
        assert!(restored.change(FontSize(1)).classic_clipboard);
        assert!(restored.change(ClipboardMode(0)).vga_palette);
        assert!(restored.change(FontReset) == Typography::default());
    }

    #[test]
    fn font_options_round_trip_and_clamp() {
        let t = Typography::default()
            .change(FontFace(1))
            .change(FontSpacing(2))
            .change(FontSize(127));
        assert_eq!(t.size, MAX);
        let bytes = serde_json::to_vec(&t).unwrap();
        let other: Typography = serde_json::from_slice(&bytes).unwrap();
        assert!(other.validated() == t);
        assert!(Typography { face: 88, ..t }.validated() == Typography::default());
        assert_eq!(t.change(FontSize(-120)).size, MIN);
        assert_eq!(t.change(FontSize(0)).face, 1);
        assert!(t.change(FontReset) == Typography::default());
    }

    #[test]
    fn keypad_and_main_keys_match_without_stealing_ctrl_underscore() {
        assert!(zoom_key(VK_ADD, false) == zoom_key(VK_OEM_PLUS, true));
        assert!(zoom_key(VK_SUBTRACT, false) == zoom_key(VK_OEM_MINUS, false));
        assert!(zoom_key(VK_NUMPAD0, false) == Some(FontSize(0)));
        assert!(zoom_key(VK_OEM_MINUS, true).is_none());
    }
}
