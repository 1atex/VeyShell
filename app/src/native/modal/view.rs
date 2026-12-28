use super::*;
use veyra_i18n::tr;
use windows::Win32::Graphics::DirectWrite::*;

const TOP: f32 = 86.;
const ROW: f32 = 22.;
const FOOTER: f32 = 88.;
const RADIUS: f32 = 32.;
const MARGIN: f32 = 24.;

pub(super) struct View<'a> {
    width: f32,
    height: f32,
    inset: f32,
    input: Option<HWND>,
    dpi: u32,
    lines: Vec<&'a str>,
    start: i32,
    grab: f32,
    pub rows: i32,
    pub hover: HWND,
}

impl AnswerField {
    fn layout(&mut self, r: Rect, dpi: u32) -> Result<()> {
        let px = |v: f32| (v * dpi as f32 / 96.).round() as i32;
        unsafe {
            let font = CreateFontW(
                -px(15.),
                0,
                0,
                0,
                400,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                CLEARTYPE_QUALITY,
                0,
                w!("Segoe UI"),
            );
            if font.is_invalid() {
                return Err(windows::core::Error::from(E_FAIL));
            }
            SendMessageW(self.hwnd, WM_SETFONT, Some(WPARAM(font.0 as usize)), None);
            if !self.font.is_invalid() {
                let _ = DeleteObject(self.font.into());
            }
            self.font = font;
            SetWindowPos(
                self.hwnd,
                None,
                px(r.x + 44.),
                px(r.y + 13.),
                px(r.w - 60.),
                px(22.),
                SWP_NOZORDER | SWP_NOACTIVATE,
            )
        }
    }
}

// Match Canvas::Body. Take break positions from DirectWrite, including emergency
// breaks inside long paths and commands, without rewriting the message.
pub(crate) fn wrap(text: &str, width: f32) -> Result<Vec<&str>> {
    unsafe {
        let factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
        let font = factory.CreateTextFormat(
            w!("Segoe UI"),
            None,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            14.,
            w!("ru-RU"),
        )?;
        font.SetWordWrapping(DWRITE_WORD_WRAPPING_EMERGENCY_BREAK)?;
        let data: Vec<u16> = text.encode_utf16().collect();
        let layout = factory.CreateTextLayout(&data, &font, width, f32::MAX)?;
        let mut metrics = DWRITE_TEXT_METRICS::default();
        layout.GetMetrics(&mut metrics)?;
        let mut lines = vec![DWRITE_LINE_METRICS::default(); metrics.lineCount as usize];
        let mut count = 0;
        layout.GetLineMetrics(Some(&mut lines), &mut count)?;
        let mut result = Vec::with_capacity(lines.len());
        let mut chars = text.chars();
        for line in lines {
            let start = chars.as_str();
            let mut units = 0;
            while units < line.length {
                let Some(ch) = chars.next() else {
                    return Err(windows::core::Error::from(E_FAIL));
                };
                units += ch.len_utf16() as u32;
            }
            if units != line.length || line.isTrimmed.as_bool() {
                return Err(windows::core::Error::from(E_FAIL));
            }
            result.push(start[..start.len() - chars.as_str().len()].trim_end_matches(['\r', '\n']));
        }
        if !chars.as_str().is_empty() {
            return Err(windows::core::Error::from(E_FAIL));
        }
        Ok(result)
    }
}

impl<'a> View<'a> {
    fn measure(
        text: &'a str,
        available: (f32, f32),
        dpi: u32,
        input: Option<HWND>,
    ) -> Result<Self> {
        let preferred = match text.chars().take(321).count() {
            0..=86 if input.is_none() => 408.,
            0..=320 => 516.,
            _ => 640.,
        };
        let width = available.0.min(preferred);
        let fixed = TOP + FOOTER + if input.is_some() { 64. } else { 0. };
        let room = available.1 - fixed;
        if room < ROW || width < 288. {
            return Err(windows::core::Error::from(E_FAIL));
        }
        let lines = wrap(text, width - 78.)?;
        let count = lines.len() as i32;
        let inset = if count >= 6 || count as f32 * ROW > room {
            ((room - ROW) * 0.5).floor().min(12.)
        } else {
            0.
        };
        let capacity = ((room - 2. * inset) / ROW).floor().min(19.) as i32;
        let rows = count.clamp(1, capacity);
        Ok(Self {
            width,
            height: fixed + ROW * rows as f32 + 2. * inset,
            inset,
            input,
            dpi,
            lines,
            rows,
            start: 0,
            grab: 0.,
            hover: HWND::default(),
        })
    }

    pub fn layout(
        hwnd: HWND,
        owner: HWND,
        text: &'a str,
        buttons: &[Button],
        field: Option<&mut AnswerField>,
    ) -> Result<Self> {
        unsafe {
            let mut monitor = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            let screen = if owner.is_invalid() {
                MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY)
            } else {
                MonitorFromWindow(owner, MONITOR_DEFAULTTONEAREST)
            };
            GetMonitorInfoW(screen, &mut monitor).ok()?;
            let work = monitor.rcWork;
            let mut anchor = work;
            let dpi = if owner.is_invalid() {
                GetDpiForSystem()
            } else {
                GetWindowRect(owner, &mut anchor)?;
                GetDpiForWindow(owner)
            };
            let scale = dpi as f32 / 96.;
            let px = |v: f32| (v * scale).round() as i32;
            let available = (
                (work.right - work.left) as f32 / scale - 24.,
                (work.bottom - work.top) as f32 / scale - 24.,
            );
            let view = Self::measure(text, available, dpi, field.as_ref().map(|f| f.hwnd))?;
            let w = px(view.width);
            let h = px(view.height);
            let x = ((anchor.left + anchor.right - w) / 2).clamp(work.left, work.right - w);
            let y = ((anchor.top + anchor.bottom - h) / 2).clamp(work.top, work.bottom - h);
            let flags = SWP_NOZORDER | SWP_NOACTIVATE;
            SetWindowPos(hwnd, None, x, y, w, h, flags)?;
            let diameter = px(RADIUS * 2.);
            let region = CreateRoundRectRgn(0, 0, w + 1, h + 1, diameter, diameter);
            if SetWindowRgn(hwnd, Some(region), true) == 0 {
                let _ = DeleteObject(region.into());
            }
            for b in buttons {
                let r = view.button(b.id);
                SetWindowPos(b.hwnd, None, px(r.x), px(r.y), px(r.w), px(r.h), flags)?;
            }
            if let Some(field) = field {
                field.layout(view.field(), dpi)?;
            }
            Ok(view)
        }
    }

    fn field(&self) -> Rect {
        rect(
            MARGIN,
            self.height - FOOTER - 48.,
            self.width - MARGIN * 2.,
            48.,
        )
    }

    fn button(&self, id: MESSAGEBOX_RESULT) -> Rect {
        if id == IDCANCEL {
            rect(self.width - MARGIN - 40., 24., 40., 40.)
        } else {
            let width = if self.width < 380. {
                88.
            } else if self.input.is_some() {
                112.
            } else {
                96.
            };
            let right = MARGIN + if id == IDYES { width + 12. } else { 0. };
            rect(self.width - right - width, self.height - 68., width, 44.)
        }
    }

    fn end(&self) -> i32 {
        (self.lines.len() as i32 - self.rows).max(0)
    }

    pub fn scroll(&mut self, n: i32) {
        self.start = self.start.saturating_add(n).clamp(0, self.end());
    }

    fn track(&self) -> (Rect, Rect) {
        let track = rect(
            self.width - 32.,
            TOP + self.inset,
            5.,
            self.rows as f32 * ROW,
        );
        let h = (track.h * self.rows as f32 / self.lines.len() as f32).max(14.);
        let y = track.y + (track.h - h) * self.start as f32 / self.end() as f32;
        (track, rect(track.x, y, track.w, h))
    }

    pub fn seek(&mut self, p: LPARAM, dragging: bool) -> bool {
        if self.end() == 0 {
            return false;
        }
        let dip = |v: isize| v as i16 as f32 * 96. / self.dpi as f32;
        let (x, y) = (dip(p.0), dip(p.0 >> 16));
        let (track, thumb) = self.track();
        if !dragging {
            if !track.inset(-9.).contains(x, y) {
                return false;
            }
            self.grab = if (thumb.y..thumb.y + thumb.h).contains(&y) {
                y - thumb.y
            } else {
                thumb.h / 2.
            };
        }
        let fraction = ((y - track.y - self.grab) / (track.h - thumb.h)).clamp(0., 1.);
        self.start = (fraction * self.end() as f32).round() as i32;
        true
    }

    fn heading(&self, c: &Canvas, style: MESSAGEBOX_STYLE, p: &Palette, mode: &Mode<'_>) {
        let (icon, title, tint) = match style & MB_ICONMASK {
            MB_ICONERROR => ("error", tr!("Ошибка"), p.error),
            MB_ICONWARNING => ("error", tr!("Внимание"), p.amber),
            MB_ICONQUESTION if matches!(mode, Mode::DeviceName) => {
                ("sync", tr!("Новое устройство"), p.fg)
            }
            MB_ICONQUESTION if matches!(mode, Mode::Passphrase) => {
                ("key", tr!("Парольная фраза VeyShell"), p.fg)
            }
            MB_ICONQUESTION if matches!(mode, Mode::Recovery) => {
                ("key", tr!("Ключ восстановления"), p.fg)
            }
            MB_ICONQUESTION if matches!(mode, Mode::Setup) => {
                ("key", tr!("Свой сервер синхронизации"), p.fg)
            }
            MB_ICONQUESTION if matches!(mode, Mode::Vnc) => ("key", "VNC", p.fg),
            MB_ICONQUESTION if self.input.is_some() => ("key", tr!("Вход по SSH"), p.fg),
            MB_ICONQUESTION => ("help", tr!("Подтверждение"), p.fg),
            _ => ("notifications", tr!("Уведомление"), p.fg),
        };
        let emblem = rect(MARGIN, 23., 42., 42.);
        let fill = if tint == p.fg {
            p.sel
        } else {
            mix(p.card, tint, 0.15)
        };
        c.shape(emblem, 3, 3, 1., fill);
        c.symbol(icon, emblem, 23., tint);
        let x = MARGIN + 55.;
        let title_box = rect(x, 20., self.button(IDCANCEL).x - x - 6., 48.);
        let font = if title_box.w < 158. {
            Font::Label
        } else {
            Font::Title
        };
        c.label(title_box, title, font, p.ink);
    }

    fn message(&self, c: &Canvas, p: &Palette) {
        let top = TOP + self.inset;
        let x = if self.inset > 0. {
            let panel = rect(
                16.,
                TOP,
                self.width - 32.,
                ROW * self.rows as f32 + 2. * self.inset,
            );
            c.fill(panel, 18., mix(p.card, p.high, 0.65));
            32.
        } else {
            MARGIN
        };
        let lines = self
            .lines
            .iter()
            .skip(self.start as usize)
            .take(self.rows as usize);
        for (i, text) in lines.enumerate() {
            let line = rect(x, top + ROW * i as f32, self.width - x - 40., ROW);
            c.label(line, text, Font::Body, p.ink);
        }
        if self.end() == 0 {
            return;
        }
        let (track, thumb) = self.track();
        c.fill(track, 2.5, mix(p.high, p.sub, 0.2));
        c.fill(thumb, 2.5, p.fg);
        let range = format!("{}–{}", self.start + 1, self.start + self.rows);
        let available = self.button(IDYES).x - MARGIN - 10.;
        let line = rect(MARGIN, self.height - 67., available, 21.);
        let second = rect(MARGIN, line.y + line.h, available, line.h);
        if available < 144. {
            c.label(line, &range, Font::Caption, p.ink);
            c.label(
                second,
                &tr!(format!("из {}", self.lines.len())),
                Font::Caption,
                p.sub,
            );
        } else {
            c.label(
                line,
                &tr!(format!("{range} из {}", self.lines.len())),
                Font::Heavy,
                p.ink,
            );
            c.label(
                second,
                tr!("Прокрутка  ·  PgUp / PgDn"),
                Font::Caption,
                p.sub,
            );
        }
    }

    fn action(&self, c: &Canvas, b: &Button, p: &Palette, focus: HWND) {
        let r = self.button(b.id);
        let over = self.hover == b.hwnd;
        let pressed =
            unsafe { SendMessageW(b.hwnd, BM_GETSTATE, None, None).0 as u32 & BST_PUSHED != 0 };
        let radius = if pressed {
            10.
        } else if b.id == IDYES {
            16.
        } else {
            r.h * 0.5
        };
        if focus == b.hwnd {
            c.fill(r.inset(-4.), radius + 4., p.fg);
            c.fill(r.inset(-2.), radius + 2., p.card);
        }
        let (fill, ink) = match b.id {
            IDCANCEL => (p.high, if over { p.ink } else { p.sub }),
            IDYES => (p.sel, p.fg),
            _ => (p.fg, p.on),
        };
        let opacity = if pressed {
            0.13
        } else if over {
            0.07
        } else {
            0.
        };
        c.fill(r, radius, mix(fill, ink, opacity));
        if b.id == IDCANCEL {
            c.symbol("close", r, 22., ink);
        } else {
            c.center(r, b.label, Font::Label, ink);
        }
    }

    pub fn paint(
        &self,
        c: &mut Canvas,
        style: MESSAGEBOX_STYLE,
        p: &Palette,
        buttons: &[Button],
        mode: &Mode<'_>,
    ) -> Result<()> {
        let px = |v: f32| (v * self.dpi as f32 / 96.).round() as u32;
        c.begin(px(self.width), px(self.height), self.dpi, p.dialog_edge())?;
        let area = rect(0., 0., self.width, self.height);
        c.fill(area.inset(1.), RADIUS - 1., p.card);
        self.heading(c, style, p, mode);
        self.message(c, p);
        let focused = unsafe { GetFocus() };
        if let Some(input) = self.input {
            let r = self.field();
            if focused == input {
                c.fill(r.inset(-2.), 18., p.fg);
            }
            c.fill(r, 16., p.high);
            c.symbol("lock", rect(r.x + 12., r.y, 22., r.h), 20., p.sub);
        }
        for b in buttons {
            self.action(c, b, p, focused);
        }
        c.finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_preserves_unicode_whitespace_and_unbroken_arguments() {
        let token = "Аб😃x".repeat(256);
        let text = format!("Сеанс\r\n\n   {token}  && echo 'готово' ");
        let rows = wrap(&text, 140.).unwrap();
        assert_eq!(&rows[..2], &["Сеанс", ""]);
        assert!(rows.len() > 19);
        assert_eq!(rows.concat(), text.replace(['\r', '\n'], ""));
    }

    #[test]
    fn scrolling_exposes_the_last_line_and_returns_home() {
        let text = vec!["строка"; 100].join("\n");
        let mut view = View::measure(&text, (512., 418.), 144, None).unwrap();
        assert_eq!(view.rows, 10);
        view.scroll(i32::MAX);
        assert_eq!(view.start, 90);
        let (track, thumb) = view.track();
        assert_eq!(track.y + track.h, thumb.y + thumb.h);
        view.scroll(i32::MIN);
        assert_eq!(view.start, 0);
    }

    #[test]
    fn narrow_challenge_keeps_text_field_and_actions_separate() {
        let text = "Сервер запрашивает ответ.\n".repeat(30);
        for dpi in [96, 120, 144, 192] {
            for h in [260., 275., 320., 460.] {
                let mut view = View::measure(&text, (288., h), dpi, Some(HWND::default())).unwrap();
                let field = view.field();
                let yes = view.button(IDYES);
                let no = view.button(IDNO);
                let (track, thumb) = view.track();
                assert!(view.height <= h && view.rows >= 1);
                assert!(track.h > thumb.h && track.y + track.h < field.y);
                assert!(field.y + field.h < yes.y && yes.x >= MARGIN);
                assert!(yes.x + yes.w < no.x && no.x + no.w <= view.width - MARGIN);

                let px = |v: f32| (v * dpi as f32 / 96.).round() as isize;
                let pos = |y| LPARAM(px(track.x + track.w / 2.) | (px(y) << 16));
                assert!(view.seek(pos(thumb.y + thumb.h / 2.), false));
                assert!(view.seek(pos(track.y + track.h), true));
                assert_eq!(view.start, view.end());
            }
        }
    }

    #[test]
    fn single_line_notices_fit_without_a_scroll_panel() {
        let view = View::measure("Ключ скопирован.", (800., 600.), 96, None).unwrap();
        assert_eq!(view.rows, 1);
        assert_eq!(view.inset, 0.);
        assert_eq!(view.end(), 0);
    }
}
