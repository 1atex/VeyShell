use veyra_i18n::tr;
pub mod api;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{BufReader, Read, Write},
    path::PathBuf,
    sync::mpsc::{self, Receiver, TryRecvError},
    time::Instant,
};
use veyra_ssh::sftp::Report;
use windows::Win32::{
    Foundation::{HWND, LPARAM, WPARAM},
    UI::WindowsAndMessaging::PostMessageW,
};
use zeroize::Zeroizing;

const MAX_FILE: u64 = 2 * 1024 * 1024;
const MAX_BINDINGS: usize = 512;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Bind,
    Edit,
    Remove,
    Change(isize),
    Scan,
    Files,
    Configure,
    Details,
    Page(usize),
    Answer,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Binding {
    pub server: String,
    pub name: String,
    pub path: String,
}
fn valid(text: &str, limit: usize) -> bool {
    !text.trim().is_empty()
        && text.len() <= limit
        && !text
            .chars()
            .any(|c| c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
}
impl Binding {
    fn valid(&self) -> bool {
        valid(&self.server, 1024)
            && valid(&self.name, 96)
            && valid(&self.path, 1024)
            && self.path.starts_with('/')
            && !self.path.split('/').any(|p| matches!(p, "." | ".."))
    }
}
pub struct Snapshot {
    pub binding: Binding,
    pub id: u64,
    pub scan: Result<Report, String>,
    pub scanning: bool,
    pub page: usize,
    pub answer: String,
    pub when: Instant,
}
impl Snapshot {
    pub fn hints(&self) -> String {
        self.scan
            .as_ref()
            .map(|r| r.hints.iter().copied().collect::<Vec<_>>().join(", "))
            .unwrap_or_default()
    }
}
#[derive(Default)]
pub struct Projects {
    pub entries: Vec<Binding>,
    pub selected: usize,
    pub snapshot: Option<Snapshot>,
    pub url: String,
    pub model: String,
    pub error: String,
    id: u64,
    pending: Option<(u64, Receiver<String>)>,
}
fn store_path() -> Result<PathBuf, String> {
    Ok(
        PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or(tr!("Недоступен LOCALAPPDATA"))?)
            .join("Veyra/projects.json"),
    )
}
fn load(path: &std::path::Path) -> Result<Vec<Binding>, String> {
    let file = match fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        Err(e) => return Err(e.to_string()),
    };
    let mut input = BufReader::new(file.take(MAX_FILE + 1));
    let entries: Vec<Binding> =
        serde_json::from_reader(&mut input).map_err(|_| tr!("Повреждён список проектов"))?;
    if input.get_ref().limit() == 0 {
        return Err(tr!("Список проектов больше 2 МиБ").into());
    }
    if entries.len() > MAX_BINDINGS || !entries.iter().all(Binding::valid) {
        return Err(tr!("Проверьте список проектов").into());
    }
    Ok(entries)
}
impl Projects {
    pub fn open() -> Self {
        match store_path().and_then(|path| load(&path)) {
            Ok(entries) => Self {
                entries,
                ..Default::default()
            },
            Err(error) => Self {
                error,
                ..Default::default()
            },
        }
    }
    pub fn current(&self, server: &str) -> Option<usize> {
        if self
            .entries
            .get(self.selected)
            .is_some_and(|e| e.server == server)
        {
            Some(self.selected)
        } else {
            self.entries.iter().position(|e| e.server == server)
        }
    }
    pub fn change(&mut self, index: Option<usize>, entry: Option<Binding>) -> Result<(), String> {
        let path = store_path()?;
        let dir = path.parent().unwrap();
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let lock = fs::File::options()
            .create(true)
            .write(true)
            .truncate(false)
            .open(dir.join("projects.lock"))
            .map_err(|e| e.to_string())?;
        lock.try_lock()
            .map_err(|_| tr!("Список занят другим окном"))?;
        if load(&path)? != self.entries {
            return Err(tr!("Список изменился. Перезапустите VeyShell.").into());
        }
        let mut next = self.entries.clone();
        let pos = index.unwrap_or(next.len());
        if let Some(i) = index {
            next.remove(i);
        }
        if let Some(e) = entry {
            if !e.valid() {
                return Err(
                    tr!("Укажите название и абсолютный путь Linux без переходов ..").into(),
                );
            }
            if next.len() >= MAX_BINDINGS {
                return Err(tr!("Лимит 512 привязок").into());
            }
            if next
                .iter()
                .any(|v| v.server == e.server && v.path == e.path)
            {
                return Err(tr!("Папка уже привязана к проекту").into());
            }
            next.insert(pos, e);
        }
        let bytes = serde_json::to_vec(&next).map_err(|e| e.to_string())?;
        if bytes.len() as u64 > MAX_FILE {
            return Err(tr!("Список проектов больше 2 МиБ").into());
        }
        let mut file = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
        file.write_all(&bytes)
            .and_then(|_| file.as_file().sync_all())
            .map_err(|e| e.to_string())?;
        file.persist(path).map_err(|e| e.to_string())?;
        self.entries = next;
        self.selected = pos;
        self.snapshot = None;
        Ok(())
    }
    pub fn start(&mut self, binding: Binding) -> u64 {
        self.id += 1;
        self.snapshot = Some(Snapshot {
            binding,
            id: self.id,
            when: Instant::now(),
            page: 0,
            scanning: true,
            scan: Err(tr!("Читаю каталог по SFTP…").into()),
            answer: String::new(),
        });
        self.id
    }
    pub fn scanned(&mut self, id: u64, scan: Result<Report, String>) {
        if let Some(s) = &mut self.snapshot
            && s.id == id
        {
            s.scan = scan;
            s.scanning = false;
            s.when = Instant::now();
        }
    }
    pub fn analyzing(&self) -> bool {
        self.pending.is_some()
    }
    pub fn analyze(
        &mut self,
        hwnd: HWND,
        endpoint: api::Endpoint,
        key: Zeroizing<String>,
    ) -> Result<(), String> {
        if self.pending.is_some() {
            return Err(tr!("Дождитесь ответа на предыдущий запрос").into());
        }
        let Some(snapshot) = &mut self.snapshot else {
            return Err(tr!("Сначала проверьте каталог").into());
        };
        let id = snapshot.id;
        let system = api::msg_prompt();
        let hints = snapshot.hints();
        if hints.is_empty() {
            return Err(tr!("Нет данных для анализа").into());
        }
        let model = self.model.clone();
        let (send, recv) = mpsc::sync_channel(1);
        let window = hwnd.0 as usize;
        std::thread::Builder::new()
            .name("veyra-api".into())
            .spawn(move || {
                let answer =
                    api::analyze(system, endpoint, model, key, hints).unwrap_or_else(|e| e);
                if send.send(answer).is_ok() {
                    unsafe {
                        let _ = PostMessageW(
                            Some(HWND(window as *mut _)),
                            crate::NETWORK,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        self.pending = Some((id, recv));
        snapshot.answer = tr!("Ожидаю ответ API…").into();
        Ok(())
    }
    pub fn poll(&mut self) {
        let Some((id, rx)) = &self.pending else {
            return;
        };
        let answer = match rx.try_recv() {
            Ok(answer) => answer,
            Err(TryRecvError::Disconnected) => tr!("Обработка запроса прервалась.").into(),
            Err(TryRecvError::Empty) => return,
        };
        if let Some(s) = &mut self.snapshot
            && *id == s.id
        {
            s.answer = answer;
        }
        self.pending = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn refuses_oversized_book_even_after_valid_json() {
        let mut file = tempfile::NamedTempFile::new().unwrap();
        file.write_all(b"[]").unwrap();
        file.write_all(&vec![b' '; MAX_FILE as usize - 2]).unwrap();
        assert!(load(file.path()).unwrap().is_empty());
        file.write_all(b" ").unwrap();
        assert!(load(file.path()).is_err());
    }
    #[test]
    fn disconnected_and_late_analysis_cannot_block_next_scan() {
        let mut projects = Projects::default();
        let binding = Binding {
            name: "test".into(),
            path: "/test".into(),
            server: "host".into(),
        };
        let id = projects.start(binding.clone());
        projects.scanned(id, Ok(Report::default()));
        assert!(!projects.snapshot.as_ref().unwrap().scanning);
        let (tx, rx) = mpsc::sync_channel(1);
        projects.pending = Some((id, rx));
        projects.poll();
        assert!(projects.analyzing());
        drop(tx);
        projects.poll();
        assert!(!projects.analyzing());
        assert!(
            projects
                .snapshot
                .as_ref()
                .unwrap()
                .answer
                .contains("прервалась")
        );
        let (tx, rx) = mpsc::sync_channel(1);
        projects.pending = Some((id, rx));
        projects.start(binding);
        tx.send("старый ответ".into()).unwrap();
        projects.poll();
        let current = projects.snapshot.unwrap();
        assert!(current.scanning && current.answer.is_empty());
    }
    #[test]
    fn host_scoping_and_late_results() {
        let a = Binding {
            server: "user@example · 22".into(),
            name: "project".into(),
            path: "/opt/test".into(),
        };
        let mut projects = Projects {
            entries: vec![a.clone()],
            ..Default::default()
        };
        assert_eq!(projects.current("user@example · 2200"), None);
        assert_eq!(projects.current(&a.server), Some(0));
        let id = projects.start(a.clone());
        projects.start(a);
        projects.scanned(id, Ok(Report::default()));
        assert!(projects.snapshot.unwrap().scan.is_err());
    }
}
