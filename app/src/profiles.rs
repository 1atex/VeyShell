use veyra_i18n::tr;
pub mod badge;
pub(crate) mod sync;
use badge::Badge;
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};
use zeroize::Zeroizing;

pub const MAX: usize = 4096;
pub const GROUP_LIMIT: usize = 256;
const FILE_LIMIT: u64 = 4 * 1024 * 1024;
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Profile {
    pub badge: Badge,
    pub name: String,
    pub group: String,
    pub host: String,
    pub port: u16,
    pub user: String,
}
pub(crate) fn normalized_group(path: &str) -> String {
    path.split(['\\', '/'])
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join("\\")
}

impl Profile {
    pub fn valid(&self) -> bool {
        let text = |s: &str, max: usize| {
            s.encode_utf16().count() <= max
                && !s.chars().any(|c| {
                    c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
                })
        };
        !self.name.trim().is_empty()
            && text(&self.name, 80)
            && text(&self.group, GROUP_LIMIT)
            && text(&self.user, 128)
            && !self.user.contains(char::is_whitespace)
            && self.port > 0
            && !self.host.is_empty()
            && self.host.len() <= 253
            && self
                .host
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || ".-_:".contains(c))
    }
    pub fn endpoint(&self) -> String {
        let user = if self.user.is_empty() {
            String::new()
        } else {
            format!("{}@", self.user)
        };
        if self.host.contains(':') {
            format!("{user}[{}]:{}", self.host, self.port)
        } else {
            format!("{user}{}:{}", self.host, self.port)
        }
    }
    pub(crate) fn conflicts(&self, b: &Self) -> bool {
        fn same(a: &str, b: &str) -> bool {
            if a.is_ascii() && b.is_ascii() {
                a.eq_ignore_ascii_case(b)
            } else {
                a.chars()
                    .flat_map(char::to_lowercase)
                    .eq(b.chars().flat_map(char::to_lowercase))
            }
        }
        same(&self.name, &b.name) && same(&self.group, &b.group)
    }
    pub fn same_endpoint(&self, other: &Self) -> bool {
        self.host == other.host && self.port == other.port && self.user == other.user
    }
}
fn read(path: &Path) -> io::Result<Zeroizing<String>> {
    let mut s = Zeroizing::new(String::new());
    File::open(path)?
        .take(FILE_LIMIT + 1)
        .read_to_string(&mut s)?;
    if s.len() as u64 > FILE_LIMIT {
        return Err(io::Error::other(tr!("Файл больше 4 МиБ")));
    }
    Ok(s)
}
fn load(path: &Path) -> io::Result<Vec<Profile>> {
    let s = match read(path) {
        Ok(s) => s,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
        Err(e) => return Err(e),
    };
    let mut entries = vec![];
    for line in s.lines() {
        let parts: Vec<_> = line.split('\t').collect();
        let [name, group, host, port, user, rest @ ..] = parts.as_slice() else {
            return Err(io::Error::other(tr!("Повреждён список серверов")));
        };
        let p = Profile {
            badge: Badge::parse(rest)?,
            name: name.to_string(),
            group: group.to_string(),
            host: host.to_string(),
            user: user.to_string(),
            port: port.parse().unwrap_or_default(),
        };
        if !p.valid() || entries.len() >= MAX {
            return Err(io::Error::other(tr!("Некорректный профиль")));
        }
        entries.push(p);
    }
    Ok(entries)
}
fn write_rows(file: &mut File, entries: &[Profile]) -> io::Result<()> {
    for p in entries {
        writeln!(
            file,
            "{}\t{}\t{}\t{}\t{}{}",
            p.name,
            p.group,
            p.host,
            p.port,
            p.user,
            p.badge.suffix()
        )?
    }
    if file.metadata()?.len() > FILE_LIMIT {
        return Err(io::Error::other(tr!("Список больше 4 МиБ")));
    }
    file.sync_all()
}
#[derive(Clone)]
pub struct Book {
    path: PathBuf,
    pub entries: Vec<Profile>,
}
impl Book {
    pub fn open(path: PathBuf) -> io::Result<Self> {
        Ok(Self {
            entries: load(&path)?,
            path,
        })
    }
    pub fn save(&mut self, mut entries: Vec<Profile>) -> io::Result<()> {
        entries.sort_by(|a, b| (&a.group, &a.name).cmp(&(&b.group, &b.name)));
        self.persist(entries)
    }
    fn persist(&mut self, entries: Vec<Profile>) -> io::Result<()> {
        self.persist_with_backup(entries, false)
    }
    fn persist_with_backup(&mut self, entries: Vec<Profile>, backup: bool) -> io::Result<()> {
        if entries.len() > MAX || !entries.iter().all(Profile::valid) {
            return Err(io::Error::other(tr!(
                "Проверьте адрес, порт, имя и группу. Лимит 4096 профилей."
            )));
        }
        let dir = self.path.parent().unwrap();
        fs::create_dir_all(dir)?;
        let temp = self.path.with_extension("tmp");
        let mut file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&temp)?;
        let update = || -> io::Result<()> {
            if load(&self.path)? != self.entries {
                return Err(io::Error::other(tr!(
                    "Список изменился. Откройте приложение заново."
                )));
            }
            write_rows(&mut file, &entries)?;
            drop(file);
            if backup && !self.entries.is_empty() {
                // Under the same profiles.tmp lock. Serialize only known profile fields.
                let mut previous = tempfile::NamedTempFile::new_in(dir)?;
                write_rows(previous.as_file_mut(), &self.entries)?;
                previous.persist(dir.join("profiles-before-sync.tsv"))?;
            }
            if std::env::var_os("LOCALAPPDATA")
                .is_some_and(|d| PathBuf::from(d).join("Veyra/profiles.tsv") == self.path)
            {
                crate::auth::mcp::retire_removed(&self.entries, &entries)
                    .map_err(io::Error::other)?;
            }
            fs::rename(&temp, &self.path)
        };
        let result = update();
        if result.is_err() {
            let _ = fs::remove_file(temp);
        }
        result?;
        // The pre-sync backup still references the previous custom badges.
        if !backup {
            self.discard_removed_images(&entries);
        }
        self.entries = entries;
        Ok(())
    }
    pub fn change(&mut self, index: Option<usize>, p: Profile) -> io::Result<usize> {
        if self
            .entries
            .iter()
            .enumerate()
            .any(|(i, b)| Some(i) != index && p.conflicts(b))
        {
            return Err(io::Error::other(tr!("Имя уже используется в этой группе")));
        }
        let mut next = self.entries.clone();
        if let Some(i) = index {
            next[i] = p.clone()
        } else {
            next.push(p.clone())
        }
        self.save(next)?;
        Ok(self.entries.iter().position(|b| *b == p).unwrap())
    }
    pub fn rename(&mut self, index: usize, name: &str) -> io::Result<usize> {
        let mut profile = self
            .entries
            .get(index)
            .ok_or_else(|| io::Error::other(tr!("Профиль не найден")))?
            .clone();
        profile.name = name.trim().to_owned();
        if !profile.valid() {
            return Err(io::Error::other(tr!(
                "Введите имя от 1 до 80 символов без управляющих знаков."
            )));
        }
        self.change(Some(index), profile)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rename_keeps_metadata_and_returns_sorted_index() -> io::Result<()> {
        let path = std::env::temp_dir().join(format!("veyra-rename-{}.tsv", std::process::id()));
        fs::write(
            &path,
            "База\tГруппа\t::1\t2222\tguest\tDE\tdatabase\nВеб\tГруппа\t127.0.0.1\t22\tweb\nЯдро\tТест\t::1\t2222\tguest\n",
        )?;
        let mut book = Book::open(path.clone())?;
        let original = book.entries.clone();
        for invalid in [" ", "вЕБ", "X\tY", "X\u{202e}Y", &"я".repeat(81)] {
            assert!(book.rename(0, invalid).is_err());
        }
        assert!(book.rename(3, "Имя").is_err());
        assert_eq!(book.entries, original);
        assert_eq!(load(&path)?, original);
        let mut stale = Book::open(path.clone())?;
        assert_eq!(book.rename(0, "  Ядро  ")?, 1);
        let mut expected = original.clone();
        expected[0].name = "Ядро".into();
        expected.swap(0, 1);
        assert_eq!(book.entries, expected);
        assert!(stale.rename(0, "Устаревший").is_err());
        assert_eq!(stale.entries, original);
        assert_eq!(load(&path)?, expected);
        fs::remove_file(path)
    }
    #[test]
    fn persistence_conflict_and_recovery() {
        let dir = std::env::temp_dir().join(format!("veyra-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("profiles.tsv");
        let mut a = Book::open(path.clone()).unwrap();
        let mut b = Book::open(path.clone()).unwrap();
        let p = Profile {
            badge: Badge::default(),
            name: "Тест".into(),
            group: "Демо".into(),
            host: "::1".into(),
            user: "guest".into(),
            port: 22,
        };
        a.change(None, p.clone()).unwrap();
        assert!(a.change(None, p.clone()).is_err());
        assert!(b.save(vec![]).is_err());
        let mut invalid = p.clone();
        invalid.group.push('\t');
        assert!(a.change(Some(0), invalid).is_err());
        assert_eq!(load(&path).unwrap(), vec![p]);
        a.save(vec![]).unwrap();
        assert!(load(&path).unwrap().is_empty());
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
