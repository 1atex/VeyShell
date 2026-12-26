//! Locale is a device preference shared by the GUI and the local MCP process.
//! The default before initialization is Russian to keep library tests deterministic.
#[cfg(test)]
extern crate self as veyra_i18n;
use std::{
    io::{self, Write},
    path::PathBuf,
    sync::atomic::{AtomicU8, Ordering},
};
pub use veyra_i18n_macros::{pair, tr};

const MODES: [&str; 3] = ["auto", "ru", "en"];
const ENGLISH: u8 = 4;
static CURRENT: AtomicU8 = AtomicU8::new(1);

fn language(mode: usize, system_ru: bool) -> u8 {
    mode as u8
        | if mode == 2 || (mode == 0 && !system_ru) {
            ENGLISH
        } else {
            0
        }
}
fn apply(mode: usize) {
    #[cfg(windows)]
    let system_ru = {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetUserDefaultUILanguage() -> u16;
        }
        // Primary language, independent of the regional sublanguage.
        unsafe { GetUserDefaultUILanguage() & 0x3ff == 0x19 }
    };
    #[cfg(not(windows))]
    let system_ru = false;
    CURRENT.store(language(mode, system_ru), Ordering::Relaxed);
}
#[inline]
pub fn english() -> bool {
    CURRENT.load(Ordering::Relaxed) & ENGLISH != 0
}
pub fn mode() -> usize {
    (CURRENT.load(Ordering::Relaxed) & 3) as usize
}
fn root() -> io::Result<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .filter(|p| !p.is_empty())
        .map(|p| PathBuf::from(p).join("Veyra"))
        .ok_or(io::ErrorKind::NotFound.into())
}
pub fn init() {
    let value = root()
        .and_then(|d| std::fs::read_to_string(d.join("language.txt")))
        .unwrap_or_default();
    apply(
        MODES
            .iter()
            .position(|v| *v == value.trim())
            .unwrap_or_default(),
    );
}
pub fn select(mode: usize) -> io::Result<()> {
    let value = MODES.get(mode).ok_or(io::ErrorKind::InvalidInput)?;
    let dir = root()?;
    std::fs::create_dir_all(&dir)?;
    let mut tmp = tempfile::NamedTempFile::new_in(&dir)?;
    tmp.write_all(value.as_bytes())?;
    tmp.persist(dir.join("language.txt"))?;
    apply(mode);
    Ok(())
}

/// Two compile-time tables. Selection takes a single atomic load, even during paint.
pub struct Pair<T> {
    pub ru: T,
    pub en: T,
}
impl<T> std::ops::Deref for Pair<T> {
    type Target = T;
    fn deref(&self) -> &T {
        if english() { &self.en } else { &self.ru }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn language_switch_updates_tables_and_keeps_user_input_verbatim() {
        static MENU: Pair<[&str; 2]> = pair!(["Язык", "Серверы"]);
        let input = "Серверы";
        apply(2);
        assert_eq!(MENU[0], "Language");
        assert_eq!(tr!("Серверы"), "Servers");
        assert_eq!(tr!(format!("Флаг · {}", input)), "Flag · Серверы");
        apply(1);
        assert_eq!(MENU[1], input);
        assert_eq!(tr!("Язык"), "Язык");
    }

    #[test]
    fn system_or_explicit_language() {
        assert_eq!(language(0, true), 0);
        assert_eq!(language(0, false), ENGLISH);
        for ru in [true, false] {
            assert_eq!(language(1, ru), 1);
            assert_eq!(language(2, ru), 2 | ENGLISH);
        }
    }
}
