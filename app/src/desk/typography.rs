use super::*;
use crate::layout::Cell;
use serde::{Deserialize, Serialize};
use veyra_i18n::tr;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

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
}

impl Default for Typography {
    fn default() -> Self {
        Self {
            face: 0,
            size: NORMAL,
            spacing: 1,
        }
    }
}

impl Typography {
    pub(super) fn validated(self) -> Self {
        if self.face >= FACES.len()
            || self.spacing >= SPACING.len()
            || !(MIN..=MAX).contains(&self.size)
        {
            Self::default()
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
            let t = Typography::default();
            self.desk.typography = t;
            self.desk.metrics = t.install(&mut self.canvas).unwrap_or_default();
        }
    }

    fn change_typography(&mut self, a: Act) {
        let next = self.desk.typography.change(a);
        if next == self.desk.typography {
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
            || !tab.has_terminal()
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
            tr!("Шрифт терминала"),
            "terminal",
        );

        let tile = rect(x, y + 65., 512., 156.);
        d.background.terminal(c, tile, 20.);
        let line = d.metrics.height;
        let top = tile.y + (tile.h - 3. * line) * 0.5;
        let preview = |row: f32| rect(tile.x + 20., top + row * line, tile.w - 40., line);
        c.label(
            preview(0.),
            "~/web  $  ls -lh",
            Font::TerminalBold,
            0xbadcc9,
        );
        c.label(
            preview(1.),
            "12K  index.html  01:45",
            Font::Terminal,
            0xdce6f2,
        );
        c.label(
            preview(2.),
            tr!(" 8K  отчёт.log   12:08"),
            Font::Terminal,
            0xdce6f2,
        );
        self.text(rect(x, y + 237., 130., 40.), tr!("Шрифт"));
        self.segments(
            rect(x + 136., y + 237., 376., 40.),
            &FACES,
            t.face,
            FontFace,
        );

        self.text(rect(x, y + 291., 130., 40.), tr!("Размер"));
        self.small(rect(x + 136., y + 291., 176., 40.), &format!("{MIN}–{MAX}"));
        let step = |px, delta, label: &str, enabled| {
            let r = rect(x + px, y + 291., 52., 40.);
            if enabled {
                self.button(r, FontSize(delta), label, "", false);
            } else {
                c.center(r, label, Font::Label, p.sub);
            }
        };
        step(316., -1, "−", t.size > MIN);
        c.center(
            rect(x + 368., y + 291., 92., 40.),
            &t.size.to_string(),
            Font::Title,
            p.fg,
        );
        step(460., 1, "+", t.size < MAX);

        self.text(rect(x, y + 345., 130., 40.), tr!("Интервал"));
        self.segments(
            rect(x + 136., y + 345., 376., 40.),
            SPACING.as_slice(),
            t.spacing,
            FontSpacing,
        );
        self.small(
            rect(x, y + 398., 512., 29.),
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
