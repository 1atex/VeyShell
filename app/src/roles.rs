use crate::toolbox::catalog::PACKS;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
};
use veyra_i18n::tr;
use veyra_ssh::monitor::apps::Checks;

pub const MAX_CUSTOM: usize = 24;
const MAX_FILE: u64 = 32 * 1024;
fn msg_invalid() -> &'static str {
    tr!("Файл ролей повреждён или создан другой версией VeyShell.")
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Assignment {
    pub names: Vec<String>,
    pub packs: Vec<usize>,
    pub render: bool,
    pub checks: Checks,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Template {
    pub name: String,
    pub packs: Vec<usize>,
    pub render: bool,
    pub http: bool,
    pub job: bool,
}

impl Template {
    pub fn runner() -> Self {
        Self {
            name: "CI/CD".into(),
            packs: vec![2, 9],
            render: true,
            job: true,
            http: false,
        }
    }

    pub fn valid_name(name: &str) -> bool {
        !name.is_empty()
            && name == name.trim()
            && name.chars().count() <= 32
            && name
                .chars()
                .all(|c| c.is_alphanumeric() || " -_./()+#".contains(c))
    }
    fn valid(&self) -> bool {
        Self::valid_name(&self.name)
            && self
                .packs
                .iter()
                .enumerate()
                .all(|(i, p)| *p < PACKS.len() && !self.packs[..i].contains(p))
    }
}

pub static DEFAULTS: veyra_i18n::Pair<[(&str, &str, &str); 5]> = veyra_i18n::pair!([
    ("Web", "language", "HTTP на /health · Nginx"),
    ("Монтаж", "play_arrow", "Ход задачи · без тревог CPU"),
    ("VPN", "lan", "Маршруты · TCP и UDP"),
    ("Kubernetes", "deployed_code", "Кластер · приложения"),
    ("База данных", "database", "Соединения · ресурсы"),
]);

pub fn defaults() -> Vec<Template> {
    let packs = [[6, 7], [8, 9], [0, 1], [4, 5], [1, 2]];
    DEFAULTS
        .iter()
        .enumerate()
        .map(|(i, (name, _, _))| Template {
            name: name.to_string(),
            packs: packs[i].to_vec(),
            render: i == 1,
            job: i == 1,
            http: i == 0,
        })
        .collect()
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Set {
    pub roles: Vec<Template>,
    pub port: u16,
}

impl Default for Set {
    fn default() -> Self {
        Self {
            roles: vec![],
            port: 8080,
        }
    }
}

impl Set {
    pub fn assignment(&self) -> Assignment {
        let mut a = Assignment::default();
        for r in &self.roles {
            a.names.push(r.name.clone());
            a.render |= r.render;
            a.checks.job |= r.job;
            if r.http {
                a.checks.port = self.port;
            }
            for &p in &r.packs {
                if !a.packs.contains(&p) {
                    a.packs.push(p);
                }
            }
        }
        a.packs.sort_unstable();
        a
    }

    fn validate(&self, library: bool) -> Result<(), String> {
        let cap = MAX_CUSTOM + if library { 0 } else { DEFAULTS.len() };
        if self.port == 0 || self.roles.len() > cap {
            return Err(msg_invalid().into());
        }
        for (i, r) in self.roles.iter().enumerate() {
            if !r.valid() {
                return Err(msg_invalid().into());
            }
            if self.roles[..i]
                .iter()
                .any(|other| other.name.to_lowercase() == r.name.to_lowercase())
                || library
                    && DEFAULTS
                        .iter()
                        .any(|(name, _, _)| name.to_lowercase() == r.name.to_lowercase())
            {
                return Err(tr!("Роль с таким именем уже есть.").into());
            }
        }
        Ok(())
    }
}

fn root() -> Result<PathBuf, String> {
    Ok(
        PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or(tr!("Недоступен LOCALAPPDATA"))?)
            .join("Veyra/roles"),
    )
}

pub fn endpoint(user: &str, host: &str, port: u16) -> Result<PathBuf, String> {
    let id = format!("{user}\0{}\0{port}", host.to_ascii_lowercase());
    Ok(root()?.join(format!("{}.json", hex::encode(Sha256::digest(id)))))
}

pub fn library() -> Result<PathBuf, String> {
    Ok(root()?.join("library.json"))
}

fn is_library(path: &Path) -> bool {
    path.file_name().and_then(|f| f.to_str()) == Some("library.json")
}

pub fn read(path: &Path) -> Result<Set, String> {
    let f = match File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Set::default()),
        Err(e) => return Err(e.to_string()),
    };
    let mut buffer = vec![];
    f.take(MAX_FILE + 1)
        .read_to_end(&mut buffer)
        .map_err(|e| e.to_string())?;
    if buffer.len() as u64 > MAX_FILE {
        return Err(msg_invalid().into());
    }
    let set: Set = serde_json::from_slice(&buffer).map_err(|_| msg_invalid())?;
    set.validate(is_library(path))?;
    Ok(set)
}

// Compare the displayed snapshot under the same lock used for atomic replacement.
pub fn replace(path: &Path, original: &Set, next: &Set) -> Result<(), String> {
    next.validate(is_library(path))?;
    let dir = path.parent().ok_or(tr!("Недоступен каталог ролей"))?;
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let lock = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("roles.lock"))
        .map_err(|e| e.to_string())?;
    lock.try_lock()
        .map_err(|_| tr!("В другом окне сохраняются роли. Попробуйте ещё раз."))?;
    if &read(path)? != original {
        return Err(tr!("Роли изменились в другом окне. Откройте их заново.").into());
    }
    let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
    serde_json::to_writer(&mut tmp, next).map_err(|e| e.to_string())?;
    tmp.flush().map_err(|e| e.to_string())?;
    tmp.persist(path).map_err(|e| e.error.to_string())?;
    Ok(())
}

pub fn load(user: &str, host: &str, port: u16) -> Result<Assignment, String> {
    Ok(read(&endpoint(user, host, port)?)?.assignment())
}

#[cfg(test)]
#[test]
fn runner_composes_with_web_without_enabling_http_on_its_own() {
    let mut group = Set {
        roles: vec![Template::runner()],
        ..Default::default()
    };
    let worker = group.assignment();
    assert!(worker.render && worker.checks.job);
    assert_eq!(worker.checks.port, 0);
    group.roles.push(defaults().remove(0));
    let web = group.assignment();
    assert_eq!(web.checks.port, 8080);
    assert!(web.render && web.checks.job);
    assert_eq!(web.packs, [2, 6, 7, 9]);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn combine_roles_and_restore_ordinary_checks() {
        let mut s = Set {
            roles: defaults(),
            port: 9010,
        };
        s.roles.push(Template {
            name: "Свой API".into(),
            http: true,
            packs: vec![0, 7],
            ..Default::default()
        });
        let a = s.assignment();
        assert_eq!(a.packs, [0, 1, 2, 4, 5, 6, 7, 8, 9]);
        assert_eq!(a.names.len(), 6);
        assert!(a.render && a.checks.job);
        assert_eq!(a.checks.port, 9010);
        s.roles.remove(1);
        assert!(!s.assignment().render && !s.assignment().checks.job);
        s.roles.clear();
        assert_eq!(s.assignment(), Assignment::default());
    }
    #[test]
    fn library_change_never_mutates_an_assignment() {
        let dir = tempfile::tempdir().unwrap();
        let lib = dir.path().join("library.json");
        let account = dir.path().join("account.json");
        let empty = Set::default();
        let first = Set {
            roles: vec![Template {
                name: "Воркер".into(),
                job: true,
                ..Default::default()
            }],
            port: 8080,
        };
        replace(&lib, &empty, &first).unwrap();
        replace(&account, &empty, &first).unwrap();
        assert!(replace(&lib, &empty, &empty).is_err());
        replace(&lib, &first, &empty).unwrap();
        assert!(read(&account).unwrap().assignment().checks.job);
        assert!(read(&lib).unwrap().roles.is_empty());
    }
    #[test]
    fn reject_ambiguous_names_and_corruption() {
        let mut s = Set::default();
        let mut custom = Template {
            name: "WeB".into(),
            ..Default::default()
        };
        s.roles.push(custom.clone());
        assert!(s.validate(true).is_err());
        custom.name = "Резерв".into();
        custom.packs = vec![PACKS.len()];
        assert!(!custom.valid());
        assert!(!Template::valid_name("a\u{202e}b"));
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bad.json");
        fs::write(&path, b"{").unwrap();
        assert!(read(&path).is_err());
        fs::write(&path, vec![b' '; MAX_FILE as usize + 1]).unwrap();
        assert!(read(&path).is_err());
    }
}
