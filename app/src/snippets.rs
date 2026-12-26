use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
};
use veyra_i18n::tr;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

const LIMIT: usize = 256;
const FILE_LIMIT: u64 = 512 * 1024;
fn msg_invalid() -> &'static str {
    tr!("Проверьте snippets.json. Файл повреждён или содержит недопустимые данные.")
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Action {
    New,
    NewLocal,
    Edit,
    Remove,
    Star,
    Favorites,
    Search,
    Reset,
    Select(usize),
    Step(isize),
    Page(isize),
    Copy,
    Insert,
}

impl Action {
    pub fn title(self) -> &'static str {
        match self {
            Self::New => tr!("Общий сниппет"),
            Self::NewLocal => tr!("Сниппет для сервера"),
            Self::Search => tr!("Поиск сниппетов"),
            _ => tr!("Изменить сниппет"),
        }
    }

    pub fn fields(self) -> Vec<&'static str> {
        if self == Self::Search {
            vec![tr!("Название или команда · очистите для сброса")]
        } else {
            vec![
                tr!("Название"),
                tr!("Одна строка · без паролей, ключей и токенов"),
            ]
        }
    }
}

pub fn shortcut(key: VIRTUAL_KEY, ctrl: bool) -> Option<Action> {
    Some(match (key, ctrl) {
        (VK_N, true) => Action::New,
        (VK_G, true) => Action::NewLocal,
        (VK_F, true) => Action::Search,
        (VK_C, true) => Action::Copy,
        (VK_I, true) => Action::Insert,
        (VK_D, true) => Action::Star,
        (VK_F2, false) => Action::Edit,
        (VK_DELETE, false) => Action::Remove,
        (VK_ESCAPE, false) => Action::Reset,
        (VK_UP, false) => Action::Step(-1),
        (VK_DOWN, false) => Action::Step(1),
        (VK_PRIOR, false) => Action::Page(-1),
        (VK_NEXT, false) => Action::Page(1),
        _ => return None,
    })
}

pub fn safe_line(text: &str) -> bool {
    text.len() <= 512
        && !text.chars().any(|c| {
            c.is_control()
                || (c != ' ' && c.is_whitespace())
                || matches!(c, '\u{ad}' | '\u{61c}' | '\u{200b}'..='\u{200f}'
                    | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}'
                    | '\u{e0000}'..='\u{e007f}')
        })
}

fn sensitive(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    [
        "private key-----",
        "authorization:",
        "bearer ",
        "password=",
        "passwd=",
        "token=",
        "secret=",
        "api_key=",
        "api-key=",
        "apikey=",
        "--password ",
        "--token ",
        "--api-key ",
        "sshpass -p",
        "github_pat_",
        "ghp_",
        "sk-proj-",
    ]
    .iter()
    .any(|marker| lower.contains(marker))
        || lower.split("://").skip(1).any(|s| {
            s.split(['/', '?', '#', ' '])
                .next()
                .is_some_and(|authority| {
                    authority
                        .split_once('@')
                        .is_some_and(|(user, _)| user.contains(':'))
                })
        })
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub name: String,
    pub command: String,
    // Only an explicit null makes a snippet global.
    #[serde(deserialize_with = "Option::deserialize")]
    pub server: Option<String>,
    pub favorite: bool,
}

impl Entry {
    fn validate(&self) -> Result<(), &'static str> {
        if self.name.trim().is_empty() || self.name.len() > 128 || !safe_line(&self.name) {
            return Err(tr!("Укажите название в одну строку до 128 байт."));
        }
        if self.command.trim().is_empty() || !safe_line(&self.command) {
            return Err(tr!(
                "Введите команду до 512 байт в одну строку без управляющих символов."
            ));
        }
        if sensitive(&self.command) || sensitive(&self.name) {
            return Err(tr!(
                "Похоже, строка содержит секрет. Уберите данные доступа перед сохранением."
            ));
        }
        if let Some(server) = &self.server
            && (server.is_empty() || !safe_line(server))
        {
            return Err(tr!("Проверьте адрес сервера."));
        }
        Ok(())
    }
}

fn read(path: &Path) -> Result<Vec<Entry>, String> {
    let file = match File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.to_string()),
    };
    let mut bytes = Vec::new();
    file.take(FILE_LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > FILE_LIMIT {
        return Err(msg_invalid().into());
    }
    let items: Vec<Entry> = serde_json::from_slice(&bytes).map_err(|_| msg_invalid())?;
    if items.len() > LIMIT || items.iter().any(|e| e.validate().is_err()) {
        return Err(msg_invalid().into());
    }
    Ok(items)
}

#[derive(Default)]
pub struct Library {
    path: PathBuf,
    pub error: Option<String>,
    pub entries: Vec<Entry>,
    pub selected: usize,
    pub favorites: bool,
    pub query: String,
    matches: Vec<bool>,
}

impl Library {
    pub fn open() -> Self {
        let Some(dir) = std::env::var_os("LOCALAPPDATA").filter(|d| !d.is_empty()) else {
            return Self {
                error: Some(tr!("Недоступен LOCALAPPDATA").into()),
                ..Self::default()
            };
        };
        Self::at(PathBuf::from(dir).join("Veyra/snippets.json"))
    }

    fn at(path: PathBuf) -> Self {
        match read(&path) {
            Ok(entries) => Self {
                path,
                entries,
                ..Self::default()
            },
            Err(error) => Self {
                path,
                error: Some(error),
                ..Self::default()
            },
        }
    }

    pub fn search(&mut self, query: &str) {
        self.query = query.trim().to_owned();
        self.matches.clear();
        if !self.query.is_empty() {
            let needle = self.query.to_lowercase();
            self.matches.extend(self.entries.iter().map(|e| {
                e.name.to_lowercase().contains(&needle)
                    || e.command.to_lowercase().contains(&needle)
            }));
        }
    }

    pub fn visible(&self, server: Option<&str>) -> Vec<usize> {
        self.entries
            .iter()
            .enumerate()
            .filter_map(|(i, e)| {
                ((e.server.is_none() || e.server.as_deref() == server)
                    && (!self.favorites || e.favorite)
                    && (self.query.is_empty() || self.matches[i]))
                    .then_some(i)
            })
            .collect()
    }

    pub fn position(&self, ids: &[usize]) -> usize {
        ids.iter().position(|&i| i == self.selected).unwrap_or(0)
    }

    pub fn change(&mut self, index: Option<usize>, entry: Option<Entry>) -> Result<(), String> {
        if let Some(e) = &self.error {
            return Err(e.clone());
        }
        if index.is_some_and(|i| i >= self.entries.len()) {
            return Err(tr!("Сниппет не найден.").into());
        }
        if let Some(e) = &entry {
            e.validate()?;
            if index.is_none() && self.entries.len() >= LIMIT {
                return Err(tr!("Сохранено 256 сниппетов. Удалите ненужные.").into());
            }
            let name = e.name.to_lowercase();
            if self.entries.iter().enumerate().any(|(i, old)| {
                Some(i) != index && old.server == e.server && old.name.to_lowercase() == name
            }) {
                return Err(tr!("Сниппет с таким названием уже есть в этом списке.").into());
            }
        }
        let dir = self.path.parent().ok_or(msg_invalid())?;
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let lock = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(dir.join("snippets.lock"))
            .map_err(|e| e.to_string())?;
        lock.try_lock()
            .map_err(|_| tr!("Сниппеты открыты для записи в другом окне."))?;
        if read(&self.path)? != self.entries {
            return Err(tr!("Список изменился в другом окне. Перезапустите VeyShell.").into());
        }

        let mut next = self.entries.clone();
        let pos = index.unwrap_or(next.len());
        if index.is_some() {
            next.remove(pos);
        }
        if let Some(e) = entry {
            next.insert(pos, e);
        }
        let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
        let bytes = serde_json::to_vec(&next).map_err(|e| e.to_string())?;
        if bytes.len() as u64 > FILE_LIMIT {
            return Err(tr!("Файл сниппетов больше 512 КиБ.").into());
        }
        tmp.write_all(&bytes)
            .and_then(|_| tmp.as_file().sync_all())
            .map_err(|e| e.to_string())?;
        tmp.persist(&self.path).map_err(|e| e.error.to_string())?;
        self.entries = next;
        self.selected = pos.min(self.entries.len().saturating_sub(1));
        if !self.query.is_empty() {
            let query = std::mem::take(&mut self.query);
            self.search(&query);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Entry {
        Entry {
            name: "Диски".into(),
            command: "df -h".into(),
            server: None,
            favorite: false,
        }
    }

    #[test]
    fn safe_input_never_appends_enter() {
        use veyra_terminal::{Size, Terminal};
        let mut term = Terminal::new(Size { cols: 80, rows: 24 });
        for line in [
            "id\r",
            "id\n",
            "a\tb",
            "id\0",
            "\x1b[201~",
            "\u{85}",
            "\u{2028}",
            "\u{2029}",
            "\u{202e}",
            "\u{2067}",
            "\u{200b}",
            "\u{feff}",
            "\u{ad}",
        ] {
            assert!(!safe_line(line));
        }
        assert!(safe_line(&"ж".repeat(256)));
        assert!(!safe_line(&"a".repeat(513)));
        let text = " printf '%s' 'Привет' ";
        assert!(safe_line(text));
        assert_eq!(term.paste(text), text.as_bytes());
        term.feed(b"\x1b[?2004h");
        assert_eq!(
            term.paste(text),
            format!("\x1b[200~{text}\x1b[201~").as_bytes()
        );
        assert!(shortcut(VK_RETURN, false).is_none());
        assert!(shortcut(VK_RETURN, true).is_none());
    }

    #[test]
    fn reject_obvious_credentials_and_preserve_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("snippets.json");
        let mut book = Library::at(path.clone());
        book.change(None, Some(sample())).unwrap();
        let saved = fs::read(&path).unwrap();
        for text in [
            "TOKEN=example",
            "curl -H 'Authorization: Basic example'",
            "sshpass -p example",
            "psql postgres://name:example@localhost/db",
            "-----BEGIN OPENSSH PRIVATE KEY-----",
            "one\ntwo",
            " ",
        ] {
            assert!(
                book.change(
                    Some(0),
                    Some(Entry {
                        command: text.into(),
                        ..sample()
                    })
                )
                .is_err()
            );
            assert!(
                book.change(
                    Some(0),
                    Some(Entry {
                        name: text.into(),
                        ..sample()
                    })
                )
                .is_err()
            );
        }
        assert_eq!(book.entries[0].command, "df -h");
        assert_eq!(fs::read(path).unwrap(), saved);
    }

    #[test]
    fn scope_search_favorites_and_crud() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("snippets.json");
        let mut book = Library::at(path.clone());
        let server = "dev@host · 22";
        book.change(None, Some(sample())).unwrap();
        assert!(book.change(None, Some(sample())).is_err());
        book.change(
            None,
            Some(Entry {
                server: Some(server.into()),
                favorite: true,
                command: "lsblk".into(),
                ..sample()
            }),
        )
        .unwrap();
        let mut book = Library::at(path.clone());
        for other in [
            None,
            Some("dev@host · 23"),
            Some("user@host · 22"),
            Some("dev@other · 22"),
        ] {
            assert_eq!(book.visible(other), [0]);
        }
        book.search("ДИСКИ");
        assert_eq!(book.visible(Some(server)), [0, 1]);
        book.favorites = true;
        assert_eq!(book.visible(Some(server)), [1]);
        book.favorites = false;
        book.search("LSBLK");
        assert_eq!(book.visible(Some(server)), [1]);
        book.change(
            Some(1),
            Some(Entry {
                command: "df -i".into(),
                ..book.entries[1].clone()
            }),
        )
        .unwrap();
        assert!(book.visible(Some(server)).is_empty());
        book.change(Some(0), None).unwrap();
        let book = Library::at(path);
        assert_eq!(book.entries.len(), 1);
        assert_eq!(book.entries[0].command, "df -i");
        assert!(book.entries[0].favorite);
    }

    #[test]
    fn stale_or_malformed_library_is_never_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("snippets.json");
        let mut stale = Library::at(path.clone());
        Library::at(path.clone())
            .change(None, Some(sample()))
            .unwrap();
        assert!(stale.change(None, Some(sample())).is_err());
        assert!(stale.entries.is_empty());
        for data in [
            b"[".to_vec(),
            br#"[{"name":"scope missing","command":"df","favorite":false}]"#.to_vec(),
            serde_json::to_vec(&[Entry {
                command: "id\r".into(),
                ..sample()
            }])
            .unwrap(),
            serde_json::to_vec(&vec![sample(); LIMIT + 1]).unwrap(),
            [b"[]".as_slice(), &vec![b' '; FILE_LIMIT as usize]].concat(),
        ] {
            fs::write(&path, &data).unwrap();
            let mut book = Library::at(path.clone());
            assert!(book.error.is_some());
            assert!(book.change(None, Some(sample())).is_err());
            assert_eq!(fs::read(&path).unwrap(), data);
        }
    }
}
