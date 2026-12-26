use super::*;
use std::sync::LazyLock;
use veyra_i18n::tr;

pub const ICONS: [&str; 10] = [
    "dns",
    "terminal",
    "database",
    "deployed_code",
    "hard_drive",
    "lan",
    "public",
    "memory",
    "science",
    "home",
];

pub struct Country {
    pub code: &'static str,
    pub name: &'static str,
    pub english: &'static str,
}
pub static COUNTRIES: LazyLock<Vec<Country>> = LazyLock::new(|| {
    include_str!("../../../design/assets/flags.tsv")
        .lines()
        .map(|line| {
            let (code, names) = line.split_once('\t').unwrap();
            let (name, english) = names.split_once('\t').unwrap();
            Country {
                code,
                name,
                english,
            }
        })
        .collect()
});

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum Icon {
    #[default]
    Auto,
    Symbol(&'static str),
    Image(u128),
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Badge {
    pub flag: Option<usize>,
    pub icon: Icon,
}
impl Badge {
    pub fn country(&self) -> &'static str {
        self.flag.map_or("", |i| {
            if veyra_i18n::english() {
                COUNTRIES[i].english
            } else {
                COUNTRIES[i].name
            }
        })
    }
    pub(super) fn parse(extra: &[&str]) -> io::Result<Self> {
        if extra.is_empty() {
            return Ok(Self::default());
        }
        let [code, icon] = extra else {
            return Err(io::Error::other(tr!("Повреждено оформление сервера")));
        };
        let flag = (!code.is_empty())
            .then(|| COUNTRIES.iter().position(|c| c.code == *code))
            .flatten();
        let icon = if let Some(&symbol) = ICONS.iter().find(|&s| s == icon) {
            Icon::Symbol(symbol)
        } else if icon.len() == 32 && icon.bytes().all(|b| b.is_ascii_hexdigit()) {
            Icon::Image(u128::from_str_radix(icon, 16).unwrap())
        } else {
            Icon::Auto
        };
        Ok(Self { flag, icon })
    }
    pub(super) fn suffix(self) -> String {
        if self == Self::default() {
            return String::new();
        }
        let code = self.flag.map_or("", |i| COUNTRIES[i].code);
        let icon = match self.icon {
            Icon::Symbol(s) => s.into(),
            Icon::Image(id) => format!("{id:032x}"),
            Icon::Auto => String::new(),
        };
        format!("\t{code}\t{icon}")
    }
}

impl Book {
    fn image_path(&self, id: u128) -> PathBuf {
        self.path
            .with_extension("icons")
            .join(format!("{id:032x}.bgra"))
    }
    pub fn read_image(&self, id: u128) -> Option<Vec<u8>> {
        let mut data = vec![0; veyra_ui::THUMB_BYTES];
        File::open(self.image_path(id))
            .ok()?
            .read_exact(&mut data)
            .ok()?;
        Some(data)
    }
    pub fn set_badge(&mut self, i: usize, badge: Badge, pixels: Option<&[u8]>) -> io::Result<()> {
        let mut next = self.entries.clone();
        next[i].badge = badge;
        let mut pending = None;
        if let (Icon::Image(id), Some(data)) = (badge.icon, pixels) {
            let path = self.image_path(id);
            fs::create_dir_all(path.parent().unwrap())?;
            let mut file = File::create_new(&path)?;
            let result = file.write_all(data).and_then(|_| file.sync_all());
            drop(file);
            if let Err(e) = result {
                let _ = fs::remove_file(path);
                return Err(e);
            }
            pending = Some(path);
        }
        if let Err(e) = self.persist(next) {
            if let Some(path) = pending {
                let _ = fs::remove_file(path);
            }
            return Err(e);
        }
        Ok(())
    }
    pub(super) fn discard_removed_images(&self, next: &[Profile]) {
        let keep: std::collections::HashSet<_> = next
            .iter()
            .filter_map(|p| match p.badge.icon {
                Icon::Image(id) => Some(id),
                _ => None,
            })
            .collect();
        for p in &self.entries {
            if let Icon::Image(id) = p.badge.icon
                && !keep.contains(&id)
            {
                let _ = fs::remove_file(self.image_path(id));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn old_book_survives_badge_change_and_rename() -> io::Result<()> {
        let path = std::env::temp_dir().join(format!("veyra-badges-{}.tsv", std::process::id()));
        fs::write(&path, "box\tdev\t192.0.2.1\t22\tuser\n")?;
        let mut book = Book::open(path.clone())?;
        let badge = Badge::parse(&["DE", "database"])?;
        assert_eq!(badge.country(), "Германия");
        assert_eq!(COUNTRIES.len(), 249);
        book.set_badge(0, badge, None)?;
        let mut reopened = Book::open(path.clone())?;
        assert_eq!(reopened.entries[0].badge, badge);
        let mut profile = reopened.entries[0].clone();
        profile.name = "renamed".into();
        reopened.change(Some(0), profile)?;
        assert_eq!(load(&path)?[0].badge, badge);
        let image = Badge {
            icon: Icon::Image(42),
            ..badge
        };
        let data = vec![0x80; veyra_ui::THUMB_BYTES];
        reopened.set_badge(0, image, Some(&data))?;
        assert_eq!(load(&path)?[0].badge, image);
        assert_eq!(reopened.read_image(42), Some(data));
        reopened.set_badge(0, Badge::default(), None)?;
        assert!(!reopened.image_path(42).exists());
        fs::remove_dir(path.with_extension("icons"))?;
        fs::remove_file(path)
    }
}
