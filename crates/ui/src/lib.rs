mod canvas;
mod controls;

pub use canvas::{
    Canvas, Font, Rect, THUMB_BYTES, WALLPAPER_LIMIT, rect, thumbnail, wallpaper_pixels,
};
pub use controls::{Action, State};

pub mod tone {
    pub const BASE: u32 = 0x1c2127;
    pub const SHEET: u32 = 0x232930;
    pub const FIELD: u32 = 0x2b333d;
    pub const HOVER: u32 = 0x36404b;
    pub const LINE: u32 = 0x48525d;
    pub const ACCENT: u32 = 0xadc5dc;
    pub const ACCENT_HOVER: u32 = 0xbed2e5;
    pub const ON_ACCENT: u32 = 0x192e43;
    pub const SECONDARY: u32 = 0x324559;
    pub const INK: u32 = 0xd9dfe6;
    pub const MUTED: u32 = 0xb2bdca;
    pub const FAINT: u32 = 0xa2afbf;
    pub const OK: u32 = 0xafcbb3;
    pub const ERROR: u32 = 0xedb0af;

    pub mod light {
        pub const BASE: u32 = 0xe9e9e5;
        pub const SHEET: u32 = 0xfaf9f5;
        pub const FIELD: u32 = 0xe3e5e5;
        pub const HOVER: u32 = 0xd6dbdd;
        pub const INK: u32 = 0x262e35;
        pub const MUTED: u32 = 0x4b565f;
        pub const ACCENT: u32 = 0x355470;
        pub const ACCENT_HOVER: u32 = 0x2b4862;
        pub const SECONDARY: u32 = 0xd2e0eb;
    }
}
