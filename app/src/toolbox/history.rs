use super::{Profile, Proposal};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, VecDeque},
    fs,
    io::{self, Write},
    path::Path,
};
use veyra_i18n::tr;

const LIMIT: u64 = 8 * 1024 * 1024;

#[derive(Default, Serialize, Deserialize)]
pub struct History(VecDeque<Vec<Delta>>);

#[derive(Serialize, Deserialize)]
struct Delta {
    endpoint: String,
    name: String,
    group: String,
    old_name: String,
    old_group: String,
}

fn key(p: &Profile) -> String {
    use sha2::{Digest, Sha256};
    let hash = Sha256::new()
        .chain_update(p.user.as_bytes())
        .chain_update([0])
        .chain_update(p.host.as_bytes())
        .chain_update(p.port.to_be_bytes())
        .finalize();
    hex::encode(&hash[..16])
}

impl History {
    pub fn load(dir: &Path) -> Self {
        let read = || -> Option<Self> {
            let file = fs::File::open(dir.join("book-history.json")).ok()?;
            if file.metadata().ok()?.len() > LIMIT {
                return None;
            }
            let history: Self = serde_json::from_reader(io::BufReader::new(file)).ok()?;
            (history.0.len() <= 10
                && history
                    .0
                    .iter()
                    .all(|v| !v.is_empty() && v.len() <= crate::profiles::MAX))
            .then_some(history)
        };
        read().unwrap_or_default()
    }

    pub fn save(&mut self, dir: &Path) -> io::Result<()> {
        let mut bytes = Vec::new();
        loop {
            bytes.clear();
            serde_json::to_writer(&mut bytes, &self)?;
            if bytes.len() as u64 <= LIMIT {
                break;
            }
            self.0.pop_front();
        }
        let mut file = tempfile::NamedTempFile::new_in(dir)?;
        file.write_all(&bytes)?;
        file.persist(dir.join("book-history.json"))?;
        Ok(())
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub fn done(&mut self) {
        self.0.pop_back();
    }

    pub fn remember(&mut self, pairs: Proposal) {
        let step: Vec<_> = pairs
            .into_iter()
            .filter(|(old, new)| {
                old.same_endpoint(new) && (old.name != new.name || old.group != new.group)
            })
            .map(|(old, new)| Delta {
                endpoint: key(&new),
                name: new.name,
                group: new.group,
                old_name: old.name,
                old_group: old.group,
            })
            .collect();
        if step.is_empty() {
            return;
        }
        if self.0.len() == 10 {
            self.0.pop_front();
        }
        self.0.push_back(step);
    }

    pub fn restore(&self, book: &[Profile]) -> Result<Proposal, String> {
        let Some(step) = self.0.back() else {
            return Ok(vec![]);
        };
        let index: HashMap<_, _> = book.iter().map(|p| ((&p.group, &p.name), p)).collect();
        step.iter()
            .map(|delta| {
                let p = *index
                    .get(&(&delta.group, &delta.name))
                    .filter(|p| key(p) == delta.endpoint)
                    .ok_or(tr!("Состав серверов изменился. Возврат невозможен."))?;
                let old = Profile {
                    name: delta.old_name.clone(),
                    group: delta.old_group.clone(),
                    ..p.clone()
                };
                Ok((p.clone(), old))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn survives_restart_without_serializing_connection_details() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let mut history = History::default();
        let mut p = Profile {
            name: "old".into(),
            group: "prev".into(),
            host: "localhost".into(),
            port: 22,
            user: "fixture".into(),
            badge: Default::default(),
        };
        for i in 0..12 {
            let old = p.clone();
            p.group = i.to_string();
            history.remember(vec![(old, p.clone())]);
        }
        history.save(dir.path())?;
        let json = fs::read_to_string(dir.path().join("book-history.json"))?;
        assert!(!json.contains("localhost") && !json.contains("fixture"));
        let mut history = History::load(dir.path());
        assert_eq!(history.0.len(), 10);
        let mut other = p.clone();
        other.port = 23;
        assert!(history.restore(&[other]).is_err());
        for i in (2..12).rev() {
            let mut pairs = history.restore(&[p]).unwrap();
            p = pairs.pop().unwrap().1;
            assert_eq!(p.group, (i - 1).to_string());
            history.done();
        }
        assert!(history.is_empty());
        Ok(())
    }
}
