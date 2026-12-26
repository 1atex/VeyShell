use veyra_i18n::tr;
pub mod catalog;
pub mod deck;
pub mod prompt;
pub mod recommend;

use crate::{native::dialog, profiles::Profile, tabs::Tab};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::mpsc::Receiver,
};
use veyra_ssh::monitor::shell::{Output, Script};
use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::*};
use zeroize::Zeroizing;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Open,
    Pick(u64),
    Results,
    Tmux,
    All,
    Compose,
    Attach,
    Detach,
    Run,
    Output(usize),
    Organize,
    Group,
    RequestNames,
    Library,
    FromRoles,
    Section(usize),
    PromptShell(bool),
    PromptStyle(prompt::Style),
    PromptGit,
    PromptCompletion,
    PromptTools,
    ReviewPrompt(bool),
    Pack(usize),
    Step(usize, usize),
    Change(usize, usize),
    Restore(usize, usize),
    Describe(bool),
    Reset,
    Remember,
    Review,
}

pub struct ResultRow {
    pub id: u64,
    pub epoch: u64,
    pub target: String,
    pub output: Option<Output>,
    pub issue: Option<&'static str>,
}
impl ResultRow {
    pub fn pending(&self) -> bool {
        self.output.is_none() && self.issue.is_none()
    }
    pub fn status(&self) -> String {
        if let Some(issue) = self.issue {
            return issue.into();
        }
        match &self.output {
            Some(r) => r.code.map_or_else(
                || tr!("Итог неизвестен").into(),
                |c| tr!(format!("Код {c}")),
            ),
            None => tr!("Выполняется…").into(),
        }
    }
    pub fn show(&self, hwnd: HWND) {
        let mut msg = format!("{}\n{}\n", self.target, self.status());
        if let Some(out) = &self.output {
            for (name, s) in [
                ("stdout", &out.stdout),
                ("stderr", &out.stderr),
                (tr!("Статус"), &out.note),
            ] {
                if !s.is_empty() {
                    msg.push_str(&format!("\n{name}\n{s}\n"))
                }
            }
            if out.truncated {
                msg.push_str(tr!("\nВывод сокращён."))
            }
        }
        dialog(hwnd, &msg, MB_ICONINFORMATION);
    }
}
pub mod history;
type Proposal = Vec<(Profile, Profile)>;
#[derive(Default)]
pub struct Toolbox {
    pub undo: history::History,
    pub picked: Vec<u64>,
    pub rows: Vec<ResultRow>,
    pub counter: u64,
    pub batch: Option<crate::organize::Batch>,
    pub reply: Option<Receiver<Result<Proposal, String>>>,
    pub offer: Vec<Profile>,
    pub preset: Option<PathBuf>,
    pub gallery: bool,
    pub deck: deck::Deck,
    pub editing: Vec<u64>,
}
impl Toolbox {
    pub fn finish(&mut self, id: u64, output: Output) {
        if let Some(row) = self.rows.iter_mut().find(|r| r.id == id && r.pending()) {
            row.output = Some(output);
        }
    }
    pub fn refresh(&mut self, tabs: &[Tab]) {
        let active = |e: u64| {
            tabs.iter()
                .any(|t| t.has_terminal() && t.epoch == e && e != 0)
        };
        self.picked.retain(|e| active(*e));
        for row in &mut self.rows {
            if row.pending() && !active(row.epoch) {
                row.issue = Some(tr!("Связь потеряна · итог неизвестен"))
            }
        }
    }
    pub fn busy(&self) -> bool {
        self.rows.iter().any(ResultRow::pending)
    }
}
pub fn approve(hwnd: HWND, text: &str) -> bool {
    dialog(hwnd, text, MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2) == IDYES
}
pub fn endpoint(tab: &Tab) -> String {
    format!(
        "{} · {}",
        tab.view.account,
        tab.view.endpoint.rsplit_once(" · ").map_or("", |(_, p)| p)
    )
}
pub fn target(i: usize, t: &Tab) -> String {
    tr!(format!("Вкладка {} · {}", i + 1, endpoint(t)))
}

fn binding(server: &str) -> Result<PathBuf, String> {
    let dir =
        PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or(tr!("Недоступен LOCALAPPDATA"))?)
            .join("Veyra/presets");
    Ok(dir.join(format!("{}.json", hex::encode(Sha256::digest(server)))))
}
pub fn preset(server: &str) -> Result<Option<PathBuf>, String> {
    let f = match fs::File::open(binding(server)?) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        r => r.map_err(|e| e.to_string())?,
    };
    let path: PathBuf =
        serde_json::from_reader(f.take(131072)).map_err(|_| tr!("Повреждена привязка пресета"))?;
    Ok(Some(path))
}
pub fn bind_preset(server: &str, path: Option<&Path>) -> Result<(), String> {
    let dest = binding(server)?;
    let Some(path) = path else {
        return fs::remove_file(dest).map_err(|e| e.to_string());
    };
    let parent = dest.parent().ok_or(tr!("Недоступна папка настроек"))?;
    fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    serde_json::to_writer(&mut tmp, path).map_err(|e| e.to_string())?;
    tmp.flush().map_err(|e| e.to_string())?;
    tmp.persist(dest).map_err(|e| e.error.to_string())?;
    Ok(())
}
pub fn read_preset(path: &Path) -> Result<Script, String> {
    if !matches!(path.components().next(),Some(std::path::Component::Prefix(p)) if matches!(p.kind(),std::path::Prefix::Disk(_) | std::path::Prefix::VerbatimDisk(_)))
        || !path.is_absolute()
    {
        return Err(tr!("Выберите локальный файл с буквой диска.").into());
    }
    let file = fs::File::open(path).map_err(|e| e.to_string())?;
    if !file
        .metadata()
        .is_ok_and(|m| m.is_file() && m.len() <= 32768)
    {
        return Err(tr!("Нужен обычный файл до 32 КиБ.").into());
    }
    let mut raw = Zeroizing::new(String::new());
    file.take(32769)
        .read_to_string(&mut raw)
        .map_err(|_| tr!("Не удалось прочитать файл в UTF-8."))?;
    Script::parse(&raw)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_current_pending_row_accepts_output() {
        let output = || Output {
            code: Some(0),
            stdout: "ok".into(),
            stderr: String::new(),
            note: String::new(),
            truncated: false,
        };
        let row = |id| ResultRow {
            id,
            epoch: 1,
            target: "one".into(),
            issue: None,
            output: None,
        };
        let mut b = Toolbox {
            rows: vec![row(2), row(3)],
            ..Default::default()
        };
        b.finish(1, output());
        assert!(b.rows[0].pending());
        b.finish(2, output());
        b.refresh(&[]);
        b.finish(3, output());
        assert_eq!(b.rows[0].output.as_ref().unwrap().stdout, "ok");
        assert!(b.rows[1].issue.is_some() && b.rows[1].output.is_none());
        assert!(!b.busy());
    }
    #[test]
    fn preset_preview_is_frozen_and_read_is_bounded() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.sh");
        fs::write(&path, "echo test\r\n").unwrap();
        let snapshot = read_preset(&path).unwrap();
        fs::write(&path, [b'a'; 32769]).unwrap();
        assert_eq!(snapshot.text(), "echo test\n");
        assert!(read_preset(&path).is_err());
        assert!(read_preset(Path::new(r"\\example.invalid\test.sh")).is_err());
    }
}
