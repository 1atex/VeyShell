use alacritty_terminal::vte::ansi::{Color, NamedColor};
pub const BACKGROUND: u32 = 0x15191e;
pub const CURSOR: u32 = 0xb5cce2;
pub const SELECTION: u32 = 0x395575;
pub const FOREGROUND: u32 = 0xd7dce4;
pub const ANSI: [u32; 16] = [
    0x282e35, 0xe48f92, 0x9bc69f, 0xdbc38a, 0x8fb8e3, 0xd9a6bc, 0x89c7cf, 0xcad3dc, 0x8996a3,
    0xf4afb1, 0xb8dbb5, 0xefd9a8, 0xb3d1f1, 0xe8c2d6, 0xaddce0, 0xeff3f6,
];

// ANSI order (red, green, yellow, blue), with the legacy VGA intensity levels.
pub const VGA: [u32; 16] = [
    0x000000, 0xaa0000, 0x00aa00, 0xaa5500, 0x0000aa, 0xaa00aa, 0x00aaaa, 0xaaaaaa, 0x555555,
    0xff5555, 0x55ff55, 0xffff55, 0x5555ff, 0xff55ff, 0x55ffff, 0xffffff,
];

thread_local! {
    static PALETTE: std::cell::Cell<[u32; 16]> = const { std::cell::Cell::new(ANSI) };
}

/// Publish the UI thread's palette for both rendering and OSC color queries.
pub fn set_ansi_palette(colors: [u32; 16]) {
    PALETTE.set(colors);
}

pub fn palette() -> [u32; 16] {
    PALETTE.get()
}

pub fn rgb(color: Color, ansi: &[u32; 16]) -> u32 {
    match color {
        Color::Spec(c) => u32::from_be_bytes([0, c.r, c.g, c.b]),
        Color::Named(NamedColor::Background) => BACKGROUND,
        Color::Named(n) if (n as usize) < 16 => ansi[n as usize],
        Color::Named(_) => FOREGROUND,
        Color::Indexed(i @ 0..=15) => ansi[i as usize],
        Color::Indexed(i @ 16..=231) => {
            let v = i - 16;
            let f = |k: u8| if k == 0 { 0 } else { 55 + 40 * k };
            u32::from_be_bytes([0, f(v / 36), f(v / 6 % 6), f(v % 6)])
        }
        Color::Indexed(i) => u32::from(8 + 10 * (i - 232)) * 0x010101,
    }
}
