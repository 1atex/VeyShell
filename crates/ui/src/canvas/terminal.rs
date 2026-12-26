use super::*;
use windows::core::HSTRING;

struct TerminalFont {
    regular: IDWriteTextFormat,
    bold: IDWriteTextFormat,
    width: f32,
    height: f32,
}

impl TerminalFont {
    fn new(dw: &IDWriteFactory, name: &str, size: u8) -> Result<Self> {
        let name = HSTRING::from(name);
        let create = |weight| unsafe {
            let format = dw.CreateTextFormat(
                &name,
                None,
                weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size as f32,
                w!("ru-RU"),
            )?;
            format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            Ok::<_, windows::core::Error>(format)
        };
        let measure = |format: &IDWriteTextFormat, ch: u8| unsafe {
            let text = [u16::from(ch); 16];
            let line = dw.CreateTextLayout(&text, format, 2048., 256.)?;
            let mut metrics = DWRITE_TEXT_METRICS::default();
            line.GetMetrics(&mut metrics)?;
            Ok::<_, windows::core::Error>((metrics.width / 16., metrics.height))
        };

        let regular = create(DWRITE_FONT_WEIGHT_NORMAL)?;
        let bold = create(DWRITE_FONT_WEIGHT_BOLD)?;
        let (width, height) = measure(&regular, b'W')?;
        let (bold_width, bold_height) = measure(&bold, b'i')?;
        if width <= 0. || (width - bold_width).abs() > 0.01 {
            return Err(windows::core::Error::from_hresult(
                windows::Win32::Foundation::E_INVALIDARG,
            ));
        }
        Ok(Self {
            regular,
            bold,
            width,
            height: height.max(bold_height).ceil(),
        })
    }
}

impl Canvas {
    pub(super) fn prompt_font(
        dw: &IDWriteFactory,
        family: Option<&Typeface>,
        size: f32,
    ) -> Result<IDWriteTextFormat> {
        unsafe {
            let face = dw.CreateTextFormat(
                w!("Symbols Nerd Font Mono"),
                family.map(|f| &f.set),
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                w!("en-US"),
            )?;
            face.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            face.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            Ok(face)
        }
    }

    /// Fit the square Nerd Font advance into a terminal cell without clipping.
    pub fn prompt_icon(&self, r: Rect, text: &str, color: u32) {
        let em = unsafe { self.fonts[Font::PromptIcon as usize].GetFontSize() };
        let center = Vector2 {
            X: r.x + r.w * 0.5,
            Y: r.y + r.h * 0.5,
        };
        let separator = matches!(text.chars().next(), Some('\u{e0b0}'..='\u{e0d7}'));
        let sx = (r.w / em).min(1.);
        let sy = if separator {
            r.h / em
        } else {
            (sx * 1.22).min(1.)
        };
        self.push_transform(Matrix3x2::scale_around(sx, sy, center));
        self.center(
            rect(center.X - em * 0.5, center.Y - em * 0.5, em, em),
            text,
            Font::PromptIcon,
            color,
        );
        self.reset_transform();
    }

    pub fn terminal_font(&mut self, name: &str, size: u8) -> Result<(f32, f32)> {
        let font = TerminalFont::new(&self.dw, name, size)?;
        self.fonts[Font::PromptIcon as usize] =
            Self::prompt_font(&self.dw, self._typeface.as_ref(), size as f32)?;
        self.fonts[Font::Terminal as usize] = font.regular;
        self.fonts[Font::TerminalBold as usize] = font.bold;
        Ok((font.width, font.height))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_terminal_faces_yield_consistent_and_scalable_metrics() -> Result<()> {
        let dw: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? };
        for face in ["Consolas", "Courier New"] {
            let small = TerminalFont::new(&dw, face, 11)?;
            let large = TerminalFont::new(&dw, face, 28)?;
            assert!(small.width > 4. && small.height >= 11.);
            assert!(large.width > small.width * 2. && large.height > small.height * 2.);
        }
        assert!(TerminalFont::new(&dw, "Segoe UI", 16).is_err());
        Ok(())
    }
}
