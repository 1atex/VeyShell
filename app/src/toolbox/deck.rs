use super::{binding, catalog::PACKS};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{Read, Write},
    sync::mpsc::Receiver,
};
use veyra_i18n::tr;
use veyra_ssh::monitor::shell::{Command, Script};

#[derive(Default)]
pub struct Deck {
    pub epoch: u64,
    pub section: usize,
    pub prompt: super::prompt::Prompt,
    pub waiting: Option<Receiver<Result<Vec<usize>, String>>>,
    pub hint: String,
    choices: Vec<Choice>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Choice {
    pack: usize,
    step: usize,
    original: String,
    enabled: bool,
    edit: Option<String>,
}

fn msg_invalid() -> &'static str {
    tr!("Состав сохранённых пресетов изменился. Проверьте и сохраните набор заново.")
}

impl Deck {
    pub fn empty(epoch: u64) -> Self {
        Self {
            epoch,
            ..Default::default()
        }
    }
    pub fn load(server: &str, epoch: u64) -> Result<Self, String> {
        let mut deck = Self {
            epoch,
            ..Default::default()
        };
        let file = match fs::File::open(binding(server)?.with_extension("packs.json")) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(deck),
            Err(e) => return Err(e.to_string()),
        };
        let choices: Vec<Choice> =
            serde_json::from_reader(file.take(131072)).map_err(|_| msg_invalid())?;
        for v in choices {
            let original = PACKS
                .get(v.pack)
                .and_then(|p| p.steps.get(v.step))
                .ok_or(msg_invalid())?
                .1;
            if original != v.original || deck.choice(v.pack, v.step).is_some() {
                return Err(msg_invalid().into());
            }
            if let Some(line) = &v.edit {
                Command::parse(line)?;
            }
            deck.choices.push(v);
        }
        deck.section = deck.choices.first().map_or(0, |v| v.pack / 2);
        Ok(deck)
    }

    pub fn save(&self, server: &str) -> Result<(), String> {
        let dest = binding(server)?.with_extension("packs.json");
        let parent = dest.parent().ok_or(tr!("Недоступна папка настроек"))?;
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        let mut tmp = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
        serde_json::to_writer(&mut tmp, &self.choices).map_err(|e| e.to_string())?;
        tmp.flush().map_err(|e| e.to_string())?;
        tmp.persist(dest).map_err(|e| e.error.to_string())?;
        Ok(())
    }

    fn choice(&self, p: usize, s: usize) -> Option<&Choice> {
        self.choices.iter().find(|c| (c.pack, c.step) == (p, s))
    }
    pub fn enabled(&self, p: usize, s: usize) -> bool {
        self.choice(p, s).is_some_and(|c| c.enabled)
    }
    pub fn line(&self, p: usize, s: usize) -> &str {
        self.choice(p, s)
            .and_then(|c| c.edit.as_deref())
            .unwrap_or(PACKS[p].steps[s].1)
    }
    pub fn set(&mut self, p: usize, s: usize, on: bool, line: &str) {
        self.hint.clear();
        let original = PACKS[p].steps[s].1;
        self.choices.retain(|c| (c.pack, c.step) != (p, s));
        let edit = (line != original).then(|| line.to_owned());
        if on || edit.is_some() {
            self.choices.push(Choice {
                pack: p,
                step: s,
                enabled: on,
                original: original.into(),
                edit,
            });
        }
    }
    pub fn count(&self, p: usize) -> usize {
        self.choices
            .iter()
            .filter(|c| c.pack == p && c.enabled)
            .count()
    }
    pub fn total(&self) -> usize {
        self.choices.iter().filter(|c| c.enabled).count()
    }
    pub fn select(&mut self, p: usize, on: bool) {
        for s in 0..PACKS[p].steps.len() {
            let line = self.line(p, s).to_owned();
            self.set(p, s, on, &line)
        }
    }
    pub fn recommend(&mut self, ids: &[usize]) -> String {
        let mut titles = vec![];
        if let Some(first) = ids.first() {
            self.section = first / 2;
        }
        for &p in ids {
            if self.count(p) == 0 {
                self.select(p, true);
            }
            titles.push(PACKS[p].title);
        }
        titles.join(" · ")
    }
    pub fn script(&self) -> Result<Script, String> {
        if self.total() == 0 {
            return Err(tr!("Выберите команды.").into());
        }
        let mut script = String::from("failed=0\n");
        for (p, pack) in PACKS.iter().enumerate() {
            for (s, (title, _)) in pack.steps.iter().enumerate() {
                if self.enabled(p, s) {
                    let label = format!("{} · {title}", pack.title);
                    let command = Command::parse(self.line(p, s))?;
                    script.push_str(&tr!(format!("printf '\\n%s\\n' {}\nbash -ec {} </dev/null || {{ echo 'Ошибка шага' >&2; failed=1; }}\n",quote(&label),quote(command.as_str()))));
                }
            }
        }
        script.push_str("exit \"$failed\"\n");
        Script::parse(&script)
    }
}

fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn combine_preserve_edits_and_freeze() {
        let mut d = Deck::default();
        assert!(d.script().is_err());
        d.set(1, 0, true, "echo 'hello'");
        d.recommend(&[1, 2]);
        assert_eq!(d.count(1), 1);
        assert_eq!(d.total(), 1 + PACKS[2].steps.len());
        let approved = d.script().unwrap();
        d.select(1, false);
        assert_eq!(d.line(1, 0), "echo 'hello'");
        assert!(approved.text().contains(r"echo '\''hello'\''"));
        assert!(!d.script().unwrap().text().contains("hello"));
        d.set(1, 0, true, "echo a\nid");
        assert!(d.script().is_err());
    }
    #[test]
    fn entire_catalog_fits_one_approval() {
        let mut d = Deck::default();
        for p in 0..PACKS.len() {
            d.select(p, true);
        }
        assert!(d.script().unwrap().text().ends_with("exit \"$failed\"\n"));
    }
}
