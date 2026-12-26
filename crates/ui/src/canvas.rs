use std::{cell::RefCell, collections::HashMap};
use windows::{
    Win32::{
        Foundation::HWND,
        Graphics::{
            Direct2D::{Common::*, *},
            DirectWrite::*,
        },
    },
    core::{Interface, Result, w},
};
use windows_numerics::{Matrix3x2, Vector2};
mod images;
mod stacked;
mod symbols;
mod terminal;
pub use images::{THUMB_BYTES, WALLPAPER_LIMIT, thumbnail, wallpaper_pixels};

#[derive(Clone, Copy, Debug, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}
pub const fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect { x, y, w, h }
}
impl Rect {
    pub fn contains(self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
    pub fn inset(self, d: f32) -> Self {
        rect(self.x + d, self.y + d, self.w - d * 2., self.h - d * 2.)
    }
    fn native(self) -> D2D_RECT_F {
        D2D_RECT_F {
            left: self.x,
            top: self.y,
            right: self.x + self.w,
            bottom: self.y + self.h,
        }
    }
}

#[derive(Clone, Copy)]
pub enum Font {
    Caption,
    Body,
    Label,
    Heading,
    Brand,
    Mono,
    TerminalBold,
    Icon,
    SmallIcon,
    Title,
    Display,
    SmallMono,
    Heavy,
    Terminal,
    PromptIcon,
}
fn color(c: u32) -> D2D1_COLOR_F {
    let [_, r, g, b] = c.to_be_bytes();
    D2D1_COLOR_F {
        r: r as f32 / 255.,
        g: g as f32 / 255.,
        b: b as f32 / 255.,
        a: 1.,
    }
}
struct Typeface {
    dw: IDWriteFactory5,
    loader: IDWriteInMemoryFontFileLoader,
    set: IDWriteFontCollection,
}
impl Typeface {
    fn new(dw: &IDWriteFactory) -> Result<Self> {
        unsafe {
            let dw: IDWriteFactory5 = dw.cast()?;
            let loader = dw.CreateInMemoryFontFileLoader()?;
            let builder = dw.CreateFontSetBuilder()?;
            dw.RegisterFontFileLoader(&loader)?;
            let fonts = || -> Result<IDWriteFontCollection> {
                for data in [
                    include_bytes!("../../../design/assets/SymbolsNerdFontMono-Regular.ttf")
                        .as_slice(),
                    include_bytes!("../../../design/assets/veyra-650.ttf").as_slice(),
                    include_bytes!("../../../design/assets/veyra-800.ttf").as_slice(),
                ] {
                    let file = loader.CreateInMemoryFontFileReference(
                        &dw.cast::<IDWriteFactory>()?,
                        data.as_ptr().cast(),
                        data.len() as u32,
                        None,
                    )?;
                    builder.AddFontFile(&file)?;
                }
                dw.CreateFontCollectionFromFontSet(&builder.CreateFontSet()?)?
                    .cast()
            };
            match fonts() {
                Ok(set) => Ok(Self { dw, loader, set }),
                Err(e) => {
                    let _ = dw.UnregisterFontFileLoader(&loader);
                    Err(e)
                }
            }
        }
    }
}
impl Drop for Typeface {
    fn drop(&mut self) {
        unsafe {
            let _ = self.dw.UnregisterFontFileLoader(&self.loader);
        }
    }
}
pub struct Canvas {
    _typeface: Option<Typeface>,
    dw: IDWriteFactory,
    target: ID2D1HwndRenderTarget,
    brush: ID2D1SolidColorBrush,
    factory: ID2D1Factory,
    wallpaper: Option<images::Wallpaper>,
    flags: RefCell<Option<Option<ID2D1Bitmap>>>,
    thumbs: RefCell<HashMap<u128, Option<ID2D1Bitmap>>>,
    icons: RefCell<HashMap<&'static str, ID2D1PathGeometry>>,
    fonts: Vec<IDWriteTextFormat>,
    pixels: (u32, u32),
    transforms: RefCell<Vec<Matrix3x2>>,
}
impl Canvas {
    pub fn new(hwnd: HWND) -> Result<Self> {
        unsafe {
            let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let target = factory.CreateHwndRenderTarget(
                &D2D1_RENDER_TARGET_PROPERTIES {
                    r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                    ..Default::default()
                },
                &D2D1_HWND_RENDER_TARGET_PROPERTIES {
                    hwnd,
                    pixelSize: D2D_SIZE_U {
                        width: 1,
                        height: 1,
                    },
                    ..Default::default()
                },
            )?;
            let brush = target.CreateSolidColorBrush(&color(0), None)?;
            let dw: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let ui = w!("Segoe UI");
            let family = Typeface::new(&dw).ok();
            let title = if family.is_some() { w!("Veyra UI") } else { ui };
            let mono = w!("Consolas");
            let icons = w!("Segoe MDL2 Assets");
            let mut fonts = Vec::new();
            for (face, size, weight) in [
                (ui, 12., 500),
                (ui, 14., 400),
                (title, 15., 650),
                (title, 22., 800),
                (title, 30., 800),
                (mono, 16.37, 400),
                (mono, 16.37, 700),
                (icons, 20., 400),
                (icons, 16., 400),
                (title, 18., 800),
                (title, 48., 800),
                (mono, 13., 400),
                (title, 13., 650),
            ] {
                let font = dw.CreateTextFormat(
                    face,
                    family.as_ref().filter(|_| face == title).map(|f| &f.set),
                    DWRITE_FONT_WEIGHT(weight),
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size,
                    w!("ru-RU"),
                )?;
                font.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                font.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
                fonts.push(font);
            }
            fonts.push(fonts[Font::Mono as usize].clone());
            fonts.push(Self::prompt_font(&dw, family.as_ref(), 16.37)?);
            Ok(Self {
                _typeface: family,
                dw,
                target,
                brush,
                factory,
                wallpaper: None,
                flags: Default::default(),
                thumbs: Default::default(),
                icons: RefCell::new(HashMap::new()),
                fonts,
                pixels: (1, 1),
                transforms: RefCell::new(Vec::with_capacity(4)),
            })
        }
    }
    pub fn begin(&mut self, width: u32, height: u32, dpi: u32, background: u32) -> Result<()> {
        unsafe {
            if self.pixels != (width, height) {
                self.target.Resize(&D2D_SIZE_U { width, height })?;
                self.pixels = (width, height);
            }
            self.target.SetDpi(dpi as f32, dpi as f32);
            self.target.BeginDraw();
            self.target.Clear(Some(&color(background)));
            Ok(())
        }
    }
    pub fn finish(&self) -> Result<()> {
        debug_assert!(self.transforms.borrow().is_empty());
        unsafe { self.target.EndDraw(None, None) }
    }
    fn push_transform(&self, matrix: Matrix3x2) {
        let mut stack = self.transforms.borrow_mut();
        let combined = matrix * stack.last().copied().unwrap_or_else(Matrix3x2::identity);
        stack.push(combined);
        unsafe {
            self.target.SetTransform(&combined);
        }
    }
    pub fn transform(&self, r: Rect, scale: f32, dy: f32) {
        let center = Vector2 {
            X: r.x + r.w * 0.5,
            Y: r.y + r.h * 0.5,
        };
        self.push_transform(
            Matrix3x2::scale_around(scale, scale, center) * Matrix3x2::translation(0., dy),
        );
    }
    pub fn rotate(&self, r: Rect, degrees: f32) {
        let center = Vector2 {
            X: r.x + r.w * 0.5,
            Y: r.y + r.h * 0.5,
        };
        self.push_transform(Matrix3x2::rotation_around(degrees, center));
    }
    pub fn reset_transform(&self) {
        let mut stack = self.transforms.borrow_mut();
        debug_assert!(!stack.is_empty());
        stack.pop();
        unsafe {
            self.target
                .SetTransform(stack.last().unwrap_or(&Matrix3x2::identity()))
        }
    }
    pub fn group(&self, r: Rect, outer: f32, inner: f32, left: bool, top: bool, c: u32) {
        self.fill(r, outer, c);
        self.fill(
            rect(if left { r.x + r.w / 2. } else { r.x }, r.y, r.w / 2., r.h),
            inner,
            c,
        );
        self.fill(
            rect(r.x, if top { r.y + r.h / 2. } else { r.y }, r.w, r.h / 2.),
            inner,
            c,
        );
    }
    pub fn scrim_at(&self, r: Rect, t: f32) {
        self.tint(r, 0x0d1117, 0.565 * t);
    }
    pub fn tint(&self, r: Rect, color: u32, opacity: f32) {
        self.rounded_tint(r, 0., color, opacity);
    }
    pub fn rounded_tint(&self, r: Rect, radius: f32, color: u32, opacity: f32) {
        if opacity <= 0. {
            return;
        }
        unsafe {
            self.brush.SetOpacity(opacity.min(1.));
        }
        self.fill(r, radius, color & 0xffffff);
        unsafe {
            self.brush.SetOpacity(1.);
        }
    }
    pub fn fill(&self, r: Rect, radius: f32, c: u32) {
        unsafe {
            self.brush.SetColor(&color(c));
            let shape = D2D1_ROUNDED_RECT {
                rect: r.native(),
                radiusX: radius,
                radiusY: radius,
            };
            self.target.FillRoundedRectangle(&shape, &self.brush);
            if let Some(brush) = self.surface_brush(c) {
                self.target.FillRoundedRectangle(&shape, brush);
            }
        }
    }
    pub fn dot(&self, x: f32, y: f32, radius: f32, c: u32) {
        unsafe {
            self.brush.SetColor(&color(c));
            self.target.FillEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 { X: x, Y: y },
                    radiusX: radius,
                    radiusY: radius,
                },
                &self.brush,
            );
        }
    }
    pub fn line(&self, a: (f32, f32), b: (f32, f32), width: f32, c: u32) {
        unsafe {
            self.brush.SetColor(&color(c));
            self.target.DrawLine(
                Vector2 { X: a.0, Y: a.1 },
                Vector2 { X: b.0, Y: b.1 },
                &self.brush,
                width,
                None,
            );
        }
    }
    pub fn label(&self, r: Rect, text: &str, font: Font, c: u32) {
        self.write(r, text, font, c, false)
    }
    pub fn center(&self, r: Rect, text: &str, font: Font, c: u32) {
        self.write(r, text, font, c, true)
    }
    // Use the same layout for measuring and painting. The icon follows the
    // text edge even when a translated label is much shorter than the button.
    pub fn icon_label(&self, r: Rect, icon: &'static str, text: &str, size: f32, fg: u32) {
        let inset = if r.w < 118. { 5. } else { 9. };
        let margin = size + if r.w < 118. { 5. } else { 8. };
        let label = rect(
            r.x + margin + inset,
            r.y,
            (r.w - margin - inset * 2.).max(1.),
            r.h,
        );
        let mut data = [0; 128];
        let mut len = 0;
        for u in text.encode_utf16().take(data.len()) {
            data[len] = u;
            len += 1;
        }
        let start = unsafe {
            let format = &self.fonts[Font::Heavy as usize];
            self.dw
                .CreateTextLayout(&data[..len], format, label.w, label.h)
                .and_then(|layout| {
                    layout.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
                    let mut metrics = DWRITE_TEXT_METRICS::default();
                    layout.GetMetrics(&mut metrics)?;
                    self.brush.SetColor(&color(fg));
                    self.target.DrawTextLayout(
                        Vector2 {
                            X: label.x,
                            Y: label.y,
                        },
                        &layout,
                        &self.brush,
                        self.text_options(),
                    );
                    Ok(metrics.left.max(0.))
                })
        }
        .unwrap_or_else(|_| {
            self.center(label, text, Font::Heavy, fg);
            0.
        });
        self.symbol(icon, rect(r.x + inset + start, r.y, size, r.h), size, fg);
    }
    fn text_options(&self) -> D2D1_DRAW_TEXT_OPTIONS {
        let mut options = D2D1_DRAW_TEXT_OPTIONS_CLIP;
        if self.transforms.borrow().last().is_some_and(|m| m.M32 != 0.) {
            options |= D2D1_DRAW_TEXT_OPTIONS_NO_SNAP;
        }
        options
    }
    fn write(&self, r: Rect, text: &str, font: Font, c: u32, center: bool) {
        unsafe {
            let format = &self.fonts[font as usize];
            let align = if center {
                DWRITE_TEXT_ALIGNMENT_CENTER
            } else {
                DWRITE_TEXT_ALIGNMENT_LEADING
            };
            if format.GetTextAlignment() != align {
                let _ = format.SetTextAlignment(align);
            }
            self.brush.SetColor(&color(c));
            let mut short = [0; 128];
            let long: Vec<u16>;
            let data = if text.len() <= short.len() {
                let mut len = 0;
                for u in text.encode_utf16() {
                    short[len] = u;
                    len += 1
                }
                &short[..len]
            } else {
                long = text.encode_utf16().collect();
                &long[..]
            };
            let options = self.text_options();
            self.target.DrawText(
                data,
                format,
                &r.native(),
                &self.brush,
                options,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }
}
