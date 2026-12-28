use super::*;
mod blur;
use windows::Win32::{
    Foundation::E_INVALIDARG,
    Graphics::{Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM, Imaging::*},
    System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance},
};
use windows::core::Error;

const EDGE: u32 = 64;
pub const THUMB_BYTES: usize = (EDGE * EDGE * 4) as usize;
const FLAGS: &[u8] = include_bytes!("../../../../design/assets/flags.png");
const GRID: u32 = 16;
const CELL_W: u32 = 48;
const CELL_H: u32 = 36;

const MAX_PIXELS: u32 = 1280 * 800;
pub const WALLPAPER_LIMIT: usize = 8 + MAX_PIXELS as usize * 4;

#[derive(Clone, Copy, PartialEq)]
enum ImageKind {
    Atlas,
    Icon,
    Wallpaper,
}

fn wallpaper_size(w: u32, h: u32) -> (u32, u32) {
    let factor = (1280.0 / w.max(h) as f64)
        .min((MAX_PIXELS as f64 / (w as f64 * h as f64)).sqrt())
        .min(1.0);
    let scale = |n| ((n as f64 * factor) as u32).max(1);
    (scale(w), scale(h))
}

pub fn wallpaper_pixels(data: &[u8]) -> Result<Vec<u8>> {
    decode(data, ImageKind::Wallpaper)
}

fn decode(data: &[u8], kind: ImageKind) -> Result<Vec<u8>> {
    let bad = || Error::from_hresult(E_INVALIDARG);
    let wall = kind == ImageKind::Wallpaper;
    if data.len() > (if wall { 16 } else { 4 }) * 1024 * 1024
        || !(data.starts_with(b"\x89PNG\r\n\x1a\n") || data.starts_with(b"\xff\xd8\xff"))
    {
        return Err(bad());
    }
    unsafe {
        let wic: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let stream = wic.CreateStream()?;
        stream.InitializeFromMemory(data)?;
        let decoder =
            wic.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?;
        let frame = decoder.GetFrame(0)?;
        let (mut w, mut h) = (0, 0);
        frame.GetSize(&mut w, &mut h)?;
        if w == 0 || h == 0 || w.max(h) > 8192 || w * h > 34_000_000 || (!wall && w.max(h) > 2048) {
            return Err(bad());
        }
        let source = WICConvertBitmapSource(&GUID_WICPixelFormat32bppPBGRA, &frame)?;
        if wall {
            let (width, height) = wallpaper_size(w, h);
            let scaled = wic.CreateBitmapScaler()?;
            scaled.Initialize(&source, width, height, WICBitmapInterpolationModeLinear)?;
            let mut out = vec![0; 8 + (width * height * 4) as usize];
            out[..4].copy_from_slice(&width.to_le_bytes());
            out[4..8].copy_from_slice(&height.to_le_bytes());
            scaled.CopyPixels(std::ptr::null(), width * 4, &mut out[8..])?;
            return Ok(out);
        }
        if kind == ImageKind::Atlas {
            if (w, h) != (GRID * CELL_W, GRID * CELL_H) {
                return Err(bad());
            }
            let mut out = vec![0; (w * h * 4) as usize];
            source.CopyPixels(std::ptr::null(), w * 4, &mut out)?;
            return Ok(out);
        }
        let scale = |n: u32| (n * EDGE / w.max(h)).max(1);
        let (width, height) = (scale(w), scale(h));
        let scaled = wic.CreateBitmapScaler()?;
        scaled.Initialize(&source, width, height, WICBitmapInterpolationModeFant)?;
        let mut out = vec![0; THUMB_BYTES];
        let offset = ((EDGE - height) / 2 * EDGE + (EDGE - width) / 2) * 4;
        scaled.CopyPixels(std::ptr::null(), EDGE * 4, &mut out[offset as usize..])?;
        Ok(out)
    }
}

pub fn thumbnail(data: &[u8]) -> Result<Vec<u8>> {
    decode(data, ImageKind::Icon)
}

fn unpack(data: &[u8]) -> Option<(D2D_SIZE_U, &[u8])> {
    let (header, pixels) = data.split_at_checked(8)?;
    let width = u32::from_le_bytes(header[..4].try_into().ok()?);
    let height = u32::from_le_bytes(header[4..].try_into().ok()?);
    if width.min(height) == 0
        || width.max(height) > 1280
        || width * height > MAX_PIXELS
        || pixels.len() != (width * height * 4) as usize
    {
        return None;
    }
    Some((D2D_SIZE_U { width, height }, pixels))
}

struct Layer {
    brush: ID2D1BitmapBrush,
    size: D2D_SIZE_U,
}

pub(super) struct Wallpaper {
    original: Layer,
    blurred: [Option<Layer>; 2],
    surface: std::cell::Cell<Option<(Matrix3x2, f32, usize)>>,
}

impl Wallpaper {
    fn layer(&self, blur: usize) -> &Layer {
        blur.checked_sub(1)
            .and_then(|i| self.blurred.get(i))
            .and_then(Option::as_ref)
            .unwrap_or(&self.original)
    }

    fn cover(&self, r: Rect, layer: &Layer) -> Matrix3x2 {
        let w = self.original.size.width as f32;
        let h = self.original.size.height as f32;
        let scale = (r.w / w).max(r.h / h);
        Matrix3x2 {
            M11: scale * w / layer.size.width as f32,
            M12: 0.,
            M21: 0.,
            M22: scale * h / layer.size.height as f32,
            M31: r.x + (r.w - w * scale) * 0.5,
            M32: r.y + (r.h - h * scale) * 0.5,
        }
    }
}

// RGB alone cannot identify surfaces: a terminal cell or swatch can use the same color.
// The high byte scales the wallpaper contribution during animated color transitions.
const SURFACE: u32 = 0xff000000;

impl Canvas {
    pub fn surface_color(rgb: u32) -> u32 {
        SURFACE | rgb
    }

    pub fn prepare_surfaces(&self, area: Rect, opacity: f32, blur: usize) {
        if let Some(wall) = &self.wallpaper {
            wall.surface.set(
                (opacity > 0.).then(|| (wall.cover(area, wall.layer(blur)), opacity.min(1.), blur)),
            );
        }
    }

    // Sample only the wallpaper. Even nested dialogs fully cover the content underneath.
    pub(super) fn surface_brush(&self, c: u32) -> Option<&ID2D1BitmapBrush> {
        if c & SURFACE == 0 {
            return None;
        }
        let wall = self.wallpaper.as_ref()?;
        let (mut matrix, alpha, blur) = wall.surface.get()?;
        let brush = &wall.layer(blur).brush;
        unsafe {
            if let Some(mut m) = self.transforms.borrow().last().copied() {
                if !D2D1InvertMatrix(&mut m).as_bool() {
                    return None;
                }
                matrix = matrix * m;
            }
            brush.SetTransform(&matrix);
            brush.SetOpacity(alpha * ((c >> 24) as f32 / 255.));
        }
        Some(brush)
    }

    pub fn clear_wallpaper(&mut self) {
        self.wallpaper = None;
    }

    pub fn set_wallpaper(&mut self, data: &[u8]) -> Result<()> {
        let invalid = || Error::from_hresult(E_INVALIDARG);
        let (size, pixels) = unpack(data).ok_or_else(invalid)?;
        let layer = |size, bytes: &[u8]| -> Result<Layer> {
            let bitmap = self.bitmap(size, bytes).ok_or_else(invalid)?;
            let brush = unsafe { self.target.CreateBitmapBrush(&bitmap, None, None)? };
            Ok(Layer { brush, size })
        };
        let original = layer(size, pixels)?;
        let blurred = [192, 80].map(|edge| {
            let (small, data) = blur::preview(size, pixels, edge);
            layer(small, &data).ok()
        });
        self.wallpaper = Some(Wallpaper {
            original,
            blurred,
            surface: Default::default(),
        });
        Ok(())
    }

    pub fn wallpaper(&self, r: Rect, radius: f32, opacity: f32) {
        let Some(wall) = &self.wallpaper else {
            return;
        };
        if r.w <= 0. || r.h <= 0. {
            return;
        }
        let brush = &wall.original.brush;
        let transform = wall.cover(r, &wall.original);
        unsafe {
            brush.SetTransform(&transform);
            brush.SetOpacity(opacity.clamp(0., 1.));
            self.target.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: r.native(),
                    radiusX: radius,
                    radiusY: radius,
                },
                brush,
            )
        }
    }

    fn bitmap(&self, size: D2D_SIZE_U, data: &[u8]) -> Option<ID2D1Bitmap> {
        if data.len() != size.width.checked_mul(size.height)?.checked_mul(4)? as usize {
            return None;
        }
        let props = D2D1_BITMAP_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.,
            dpiY: 96.,
        };
        unsafe {
            self.target
                .CreateBitmap(size, Some(data.as_ptr().cast()), size.width * 4, &props)
                .ok()
        }
    }
    /// Draw a packed, opaque BGRA desktop in logical coordinates.
    pub fn desktop(&self, r: Rect, width: u16, height: u16, bgra: &[u8]) {
        let size = D2D_SIZE_U {
            width: width.into(),
            height: height.into(),
        };
        if width != 0
            && height != 0
            && let Some(bitmap) = self.bitmap(size, bgra)
        {
            unsafe {
                self.target.DrawBitmap(
                    &bitmap,
                    Some(&r.native()),
                    1.,
                    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                    None,
                );
            }
        }
    }

    pub fn flag(&self, r: Rect, index: usize) {
        let mut atlas = self.flags.borrow_mut();
        let size = D2D_SIZE_U {
            width: GRID * CELL_W,
            height: GRID * CELL_H,
        };
        let Some(bitmap) =
            atlas.get_or_insert_with(|| self.bitmap(size, &decode(FLAGS, ImageKind::Atlas).ok()?))
        else {
            return;
        };
        let i = index as u32;
        let src = rect(
            (i % GRID * CELL_W) as f32,
            (i / GRID * CELL_H) as f32,
            CELL_W as f32,
            CELL_H as f32,
        )
        .inset(0.5);
        unsafe {
            self.target.DrawBitmap(
                &*bitmap,
                Some(&r.native()),
                1.,
                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                Some(&src.native()),
            )
        }
    }
    pub fn thumbnail(&self, r: Rect, id: u128, load: impl FnOnce() -> Option<Vec<u8>>) -> bool {
        let mut cache = self.thumbs.borrow_mut();
        if cache.len() >= 64 && !cache.contains_key(&id) {
            cache.clear();
        }
        let size = D2D_SIZE_U {
            width: EDGE,
            height: EDGE,
        };
        let Some(bitmap) = cache
            .entry(id)
            .or_insert_with(|| self.bitmap(size, &load()?))
        else {
            return false;
        };
        unsafe {
            self.target.DrawBitmap(
                &*bitmap,
                Some(&r.native()),
                1.,
                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                None,
            )
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
    #[test]
    fn wallpaper_dimensions_and_cache_are_bounded() {
        assert_eq!(wallpaper_size(3840, 2160), (1280, 720));
        assert_eq!(wallpaper_size(100, 50), (100, 50));
        assert_eq!(wallpaper_size(2000, 2000), (1011, 1011));
        assert_eq!(wallpaper_size(1, 8192), (1, 1280));
        assert!(unpack(&[255; 8]).is_none());
        assert!(unpack(&[0; 2]).is_none());
        assert!(unpack(&[1, 0, 0, 0, 1, 0, 0, 0]).is_none());
    }
    #[test]
    fn embedded_atlas_and_bounded_thumbnails() {
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap() };
        let pixels = decode(FLAGS, ImageKind::Atlas).unwrap();
        assert_eq!(pixels.len(), (GRID * GRID * CELL_W * CELL_H * 4) as usize);
        assert!(pixels.iter().any(|b| *b != 0));
        assert_eq!(thumbnail(FLAGS).unwrap().len(), THUMB_BYTES);
        assert!(thumbnail(b"not an image").is_err());
        assert!(thumbnail(&FLAGS[..30]).is_err());
        let data = wallpaper_pixels(FLAGS).unwrap();
        let (size, decoded) = unpack(&data).unwrap();
        assert_eq!(size.width, GRID * CELL_W);
        assert_eq!(decoded, pixels);
        assert!(wallpaper_pixels(&FLAGS[..30]).is_err());
        unsafe { CoUninitialize() };
    }
}
