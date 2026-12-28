use super::*;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};
use veyra_i18n::tr;
use veyra_terminal::BACKGROUND as INK;
use windows::Win32::UI::WindowsAndMessaging::MB_ICONWARNING;

const CACHE: &str = "wallpaper.bgra";
const SOURCE_LIMIT: u64 = 16 * 1024 * 1024;
static TONES: veyra_i18n::Pair<[(&str, u32, u32); 5]> = veyra_i18n::pair!([
    ("Стандарт", INK, 0xf1f0eb),
    ("Полночь", 0x071831, 0xdbe7f8),
    ("Хвоя", 0x06221c, 0xd8eee1),
    ("Уголь", 0x060607, 0xe3e1dd),
    ("Закат", 0x2d1616, 0xffe6d9),
]);

#[derive(Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Background {
    tone: usize,
    pub(super) area: usize,
    pub(super) level: usize,
    photo: Option<[u8; 32]>,
}

impl Background {
    pub(super) fn preset(tone: usize) -> Self {
        Self {
            tone,
            level: usize::from(tone != 0),
            ..Self::default()
        }
        .validated()
    }

    pub(super) fn name(self) -> &'static str {
        TONES[self.tone].0
    }

    pub(super) fn validated(self) -> Self {
        if self.tone >= TONES.len() || self.area > 2 || self.level > 2 {
            return Self::default();
        }
        self
    }

    fn applies(self, terminal: bool) -> bool {
        self.area == 0 || self.area == if terminal { 1 } else { 2 }
    }

    pub(crate) fn custom_surface(self) -> bool {
        self.applies(false) && (self.photo.is_some() || self.tone != 0)
    }
    pub(super) fn interface_photo(self) -> bool {
        self.photo.is_some() && self.applies(false)
    }

    pub(super) fn interface_color(self, base: u32, light: bool) -> u32 {
        if self.applies(false) {
            self.tint(base, light)
        } else {
            base
        }
    }
    fn opacity(self) -> f32 {
        [0.09, 0.15, 0.22][self.level]
    }
    fn tint(self, base: u32, light: bool) -> u32 {
        if self.tone == 0 || self.photo.is_some() {
            return base;
        }
        let (_, dark, pale) = TONES[self.tone];
        mix(
            base,
            if light { pale } else { dark },
            [0.55, 0.8, 1.][self.level],
        )
    }

    pub(super) fn seed(self, photo: Option<u32>) -> Option<u32> {
        if !self.custom_surface() {
            return None;
        }
        if self.photo.is_some() {
            return photo;
        }
        Some([0, 0x598ac6, 0x4ea386, 0x777777, 0xd37e61][self.tone])
    }

    pub(super) fn draw(
        self,
        c: &Canvas,
        r: Rect,
        radius: f32,
        base: u32,
        terminal: bool,
        light: bool,
    ) {
        let photo = self.photo.is_some();
        let color = if self.applies(terminal) {
            self.tint(base, light)
        } else {
            base
        };
        c.fill(r, radius, color);
        if photo && self.applies(terminal) {
            c.wallpaper(r, radius, self.opacity());
        }
    }

    pub(crate) fn terminal(self, c: &Canvas, r: Rect, radius: f32) {
        self.draw(c, r, radius, INK, true, false)
    }

    pub(crate) fn surface(self, c: &Canvas, r: Rect, base: u32, light: bool) {
        self.draw(c, r, 0., base, false, light)
    }
}

impl Desk {
    pub(crate) fn caption_color(&self) -> u32 {
        if !self.background.custom_surface() {
            return if self.light { light::BASE } else { BASE };
        }
        let base = if self.light { 0xf1f0eb } else { 0x171b20 };
        if self.background.photo.is_some() {
            let alpha = (self.wallpaper_edge >> 24) as f32 / 255.;
            return mix(
                base,
                self.wallpaper_edge & 0xffffff,
                alpha * self.background.opacity(),
            );
        }
        self.background.tint(base, self.light)
    }
}

// Sample the image once on decode. Weight saturated pixels so sky and foliage
// still contribute when much of a picture is neutral.
fn picture_color(pixels: &[u8]) -> Option<u32> {
    let bytes = pixels.get(8..)?;
    let stride = (bytes.len() / 4).div_ceil(4096).max(1);
    let mut bins = [[0u64; 4]; 64];
    for px in bytes.chunks_exact(4).step_by(stride) {
        let a = u32::from(px[3]);
        if a < 24 {
            continue;
        }
        let [b, g, r] = [px[0], px[1], px[2]].map(|v| (u32::from(v) * 255 / a).min(255) as usize);
        let weight = u64::from(a) * (18 + r.max(g).max(b) - r.min(g).min(b)) as u64;
        let bin = &mut bins[(r >> 6) * 16 + (g >> 6) * 4 + (b >> 6)];
        for (sum, c) in bin.iter_mut().zip([r, g, b, 1]) {
            *sum += c as u64 * weight;
        }
    }
    let [r, g, b, w] = *bins.iter().max_by_key(|s| s[3])?;
    (w > 0).then(|| u32::from_be_bytes([0, (r / w) as u8, (g / w) as u8, (b / w) as u8]))
}

fn edge_color(pixels: &[u8]) -> u32 {
    let Some(header) = pixels.get(..8) else {
        return 0;
    };
    let width = u32::from_le_bytes(header[..4].try_into().unwrap()) as usize;
    let mut total = [0u32; 4];
    let mut count = 0;
    for px in pixels[8..].chunks_exact(4).take(width.min(1280) * 4) {
        for (sum, c) in total.iter_mut().zip(px) {
            *sum += u32::from(*c);
        }
        count += 1;
    }
    if total[3] == 0 {
        return 0;
    }
    let mut rgba = [0u8; 4];
    for i in 0..3 {
        rgba[i] = (total[i] * 255 / total[3]).min(255) as u8;
    }
    rgba[3] = (total[3] / count) as u8;
    u32::from_le_bytes(rgba)
}

fn directory() -> PathBuf {
    PathBuf::from(std::env::var_os("LOCALAPPDATA").expect("checked on startup")).join("Veyra")
}
fn read(path: &Path, limit: u64) -> std::io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(limit + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    Ok(bytes)
}
fn cached(dir: &Path, expected: Option<[u8; 32]>) -> Option<Vec<u8>> {
    let data = read(&dir.join(CACHE), veyra_ui::WALLPAPER_LIMIT as u64).ok()?;
    if expected.is_some_and(|id| id != <[u8; 32]>::from(Sha256::digest(&data))) {
        return None;
    }
    Some(data)
}
fn save(dir: &Path, bytes: &[u8]) -> std::io::Result<()> {
    fs::create_dir_all(dir)?;
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    file.persist(dir.join(CACHE))?;
    Ok(())
}

impl Workspace {
    pub(crate) fn reload_background(&mut self) {
        let dir = directory();
        self.desk.has_photo = dir.join(CACHE).is_file();
        self.canvas.clear_wallpaper();
        if let Some(id) = self.desk.background.photo
            && cached(&dir, Some(id)).is_none_or(|pixels| {
                self.desk.wallpaper_edge = edge_color(&pixels);
                self.desk.wallpaper_seed = picture_color(&pixels);
                self.canvas.set_wallpaper(&pixels).is_err()
            })
        {
            self.desk.background.photo = None;
            self.desk.background.tone = 0;
        }
    }

    fn set_background(&mut self, a: Act) -> Result<(), &'static str> {
        let dir = directory();
        let b = &mut self.desk.background;
        match a {
            BackTone(i) if i < TONES.len() => {
                b.tone = i;
                b.photo = None;
                self.canvas.clear_wallpaper();
            }
            BackArea(i) => b.area = i,
            BackLevel(i) => b.level = i,
            BackRemove => {
                if let Err(e) = fs::remove_file(dir.join(CACHE))
                    && e.kind() != std::io::ErrorKind::NotFound
                {
                    return Err(tr!("Не удалось убрать локальную копию фона."));
                }
                self.desk.has_photo = false;
                b.photo = None;
                self.canvas.clear_wallpaper();
            }
            BackPick | BackReuse => {
                let pixels = if a == BackPick {
                    let Some(path) = badges::choose_image(
                        self.hwnd,
                        tr!(windows::core::w!("Фон · PNG или JPEG до 16 МиБ")),
                    ) else {
                        return Ok(());
                    };
                    let bytes = read(&path, SOURCE_LIMIT).map_err(|_| {
                        tr!("Не удалось прочитать файл. Выберите изображение до 16 МиБ.")
                    })?;
                    veyra_ui::wallpaper_pixels(&bytes).map_err(|_| {
                        tr!("Нужен PNG или JPEG до 34 Мп и 8192 пикселей по длинной стороне.")
                    })?
                } else {
                    cached(&dir, None).ok_or(tr!(
                        "Локальная копия недоступна. Выберите изображение заново."
                    ))?
                };
                self.canvas
                    .set_wallpaper(&pixels)
                    .map_err(|_| tr!("Не удалось показать фон. Выберите другое изображение."))?;
                if a == BackPick && save(&dir, &pixels).is_err() {
                    self.reload_background();
                    return Err(tr!("Не удалось сохранить фон. Проверьте свободное место."));
                }
                self.desk.wallpaper_edge = edge_color(&pixels);
                self.desk.wallpaper_seed = picture_color(&pixels);
                b.photo = Some(Sha256::digest(&pixels).into());
                self.desk.has_photo = true;
            }
            _ => return Ok(()),
        }
        self.save_preferences();
        Ok(())
    }

    pub(super) fn background_command(&mut self, a: Act) {
        self.desk.panel = Some(Panel::Background);
        if let Err(message) = self.set_background(a) {
            crate::native::dialog(self.hwnd, message, MB_ICONWARNING);
        }
    }
}

impl Frame<'_> {
    pub(super) fn background_panel(&self) {
        let (c, p, d) = (self.c, &self.p, self.d);
        let b = d.background;
        let area = rect((d.width - 560.) / 2., (d.height - 508.) / 2., 560., 508.);
        let (x, y) = (area.x + 24., area.y);
        c.transform(area, 0.965 + 0.035 * self.fade(Show(Panel::Background)), 0.);
        self.dialog_surface(area);
        self.bind(area, Surface);
        self.dialog_header(
            rect(x, y + 10., 512., 46.),
            tr!("Фон рабочего пространства"),
            "dock_to_right",
        );

        let tile = rect(x, y + 65., 512., 134.);
        b.draw(c, tile, 20., p.workspace, false, d.light);
        c.symbol("dns", rect(x + 13., tile.y + 14., 27., 28.), 20., p.fg);
        c.label(
            rect(x + 45., tile.y + 12., 128., 31.),
            tr!("Серверы"),
            Font::Heavy,
            p.ink,
        );
        for i in 0..3 {
            let row = rect(x + 15., tile.y + 53. + i as f32 * 23., 132., 16.);
            c.fill(row, 8., if i == 0 { p.sel } else { p.card });
            c.fill(
                rect(row.x + 9., row.y + 6., [74., 49., 65.][i], 4.),
                2.,
                p.sub,
            );
        }
        let terminal = rect(x + 164., tile.y + 11., 337., 112.);
        b.terminal(c, terminal, 14.);
        for (i, (line, color)) in [
            ("~  $  pwd", 0xbadcc9),
            ("/home", 0xdce6f2),
            ("~  $  ▍", 0xbadcc9),
        ]
        .into_iter()
        .enumerate()
        {
            c.label(
                rect(
                    terminal.x + 15.,
                    terminal.y + 14. + i as f32 * 27.,
                    280.,
                    26.,
                ),
                line,
                Font::Mono,
                color,
            );
        }
        for (i, (name, dark, pale)) in TONES.into_iter().enumerate() {
            let pitch = 516. / TONES.len() as f32;
            let r = rect(x + i as f32 * pitch, y + 213., pitch - 4., 45.);
            let active = b.photo.is_none() && b.tone == i;
            let act = BackTone(i);
            c.fill(
                r,
                if active { 22. } else { 12. },
                if active {
                    p.sel
                } else if d.hover == Some(act) {
                    p.hover
                } else {
                    p.high
                },
            );
            let sample = rect(r.x + 7., r.y + 12., 21., 21.);
            c.fill(sample, 12.5, if d.light { pale } else { dark });
            if active {
                c.symbol(
                    "check",
                    sample,
                    16.,
                    if d.light { 0x15222e } else { 0xe5f2fb },
                );
            }
            c.label(
                rect(r.x + 33., r.y, r.w - 36., r.h),
                name,
                Font::Heavy,
                if active { p.fg } else { p.ink },
            );
            self.bind(r, act);
        }
        self.button(
            rect(x, y + 270., if d.has_photo { 272. } else { 512. }, 42.),
            BackPick,
            if d.has_photo {
                tr!("Заменить изображение")
            } else {
                tr!("Выбрать изображение")
            },
            "folder_open",
            false,
        );
        if d.has_photo {
            self.button(
                rect(x + 280., y + 270., 184., 42.),
                BackReuse,
                tr!("Свой фон"),
                "",
                b.photo.is_some(),
            );
            self.ib(x + 476., y + 273., BackRemove, "delete");
        }
        self.text(rect(x, y + 325., 136., 38.), tr!("Где показывать"));
        self.segments(
            rect(x + 142., y + 325., 370., 38.),
            &[tr!("Везде"), tr!("Терминал"), tr!("Интерфейс")],
            b.area,
            BackArea,
        );
        self.text(rect(x, y + 374., 136., 38.), tr!("Интенсивность"));
        self.segments(
            rect(x + 142., y + 374., 370., 38.),
            &[tr!("Низкая"), tr!("Средняя"), tr!("Высокая")],
            b.level,
            BackLevel,
        );
        self.small(
            rect(x, y + 423., 512., 22.),
            tr!("PNG или JPEG до 16 МиБ. Уменьшенная копия хранится на этом ПК."),
        );
        self.button(
            rect(x, y + 451., 205., 40.),
            Show(Panel::Containers),
            tr!("Контейнеры"),
            "palette",
            false,
        );
        self.button(
            rect(x + 382., y + 451., 130., 40.),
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
    #[test]
    fn automatic_surfaces_follow_workspace_only() {
        let mut b = Background {
            tone: 2,
            ..Background::default()
        };
        assert!(b.seed(None).is_some());
        b.area = 1;
        assert_eq!(b.seed(None), None);
        b.area = 2;
        b.photo = Some([0; 32]);
        assert!(b.interface_photo());
        b.area = 1;
        assert!(!b.interface_photo());
        b.area = 2;
        let mut data = vec![0; 8];
        data.extend([23, 114, 42, 255, 1, 1, 1, 255, 0, 0, 0, 0]);
        assert_eq!(b.seed(picture_color(&data)), Some(0x2a7217));
        assert_eq!(picture_color(&[0; 32]), None);
    }
    use super::*;
    #[test]
    fn local_copy_is_bounded_and_matches_the_selected_photo() -> std::io::Result<()> {
        let dir = tempfile::tempdir()?;
        let data = b"opaque pixels";
        let expected = Sha256::digest(data).into();
        save(dir.path(), data)?;
        assert_eq!(
            cached(dir.path(), Some(expected)).as_deref(),
            Some(data.as_slice())
        );
        save(dir.path(), b"different")?;
        assert!(cached(dir.path(), Some(expected)).is_none());
        assert!(read(&dir.path().join(CACHE), 3).is_err());
        Ok(())
    }
    #[test]
    fn settings_cover_both_views_and_reject_invalid_values() {
        let mut b = Background::default();
        assert!(b.applies(true) && b.applies(false));
        b.area = 1;
        assert!(b.applies(true) && !b.applies(false));
        b.area = 2;
        assert!(!b.applies(true) && b.applies(false));
        b.tone = 99;
        assert!(b.validated() == Background::default());
    }
}
