//! Shared stdio protocol and local site requests.
use veyra_i18n::tr;
mod protocol;
mod runner;
mod site;
mod snapshot;
pub use runner::{main, serve_agent};

pub trait Agent {
    fn is_group(&self) -> bool {
        false
    }
    fn schemas(&self) -> serde_json::Value;
    fn call(&mut self, params: &serde_json::Value) -> Option<serde_json::Value>;
}

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    io::{Read, Write},
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    created: u64,
    nonce: [u8; 16],
    args: Vec<String>,
}

fn location() -> Result<PathBuf> {
    let dir = PathBuf::from(env::var_os("LOCALAPPDATA").context(tr!("Нет профиля Windows"))?);
    tr!(ensure!(dir.is_absolute(), "Нужна локальная папка профиля"));
    Ok(dir.join("Veyra/site-task.json"))
}

fn now() -> Result<u64> {
    Ok(SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs())
}

fn validate(args: &[String]) -> Result<()> {
    tr!(ensure!(
        matches!(args, [_, _, _, _, _])
            || matches!(args, [_, _, _, _, _, key, _] if key == "--key"),
        "Допустим только SSH Agent или файл ключа"
    ));
    tr!(ensure!(
        !args.iter().any(|a| a.chars().any(char::is_control)),
        "Недопустимый символ"
    ));
    Ok(())
}

pub fn prepare(args: Vec<String>) -> Result<String> {
    validate(&args)?;
    let mut nonce = [0; 16];
    getrandom::fill(&mut nonce)
        .map_err(|_| tr!(anyhow::anyhow!("Нет источника случайных чисел")))?;
    let data = serde_json::to_vec(&Request {
        created: now()?,
        nonce,
        args,
    })?;
    tr!(ensure!(data.len() <= 65536, "Слишком длинные параметры"));
    let path = location()?;
    let dir = path.parent().unwrap();
    fs::create_dir_all(dir)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    tmp.write_all(&data)?;
    tmp.persist(path)?;
    Ok(hex::encode(Sha256::digest(data)))
}

fn decode(data: &[u8], id: &str, time: u64) -> Result<Vec<String>> {
    tr!(ensure!(
        id == hex::encode(Sha256::digest(data)),
        "Задание изменено. Скопируйте новое в VeyShell."
    ));
    let task: Request = serde_json::from_slice(data)?;
    tr!(ensure!(
        time.checked_sub(task.created).is_some_and(|age| age < 900),
        "Время задания истекло. Скопируйте новое в VeyShell."
    ));
    validate(&task.args)?;
    Ok(task.args)
}

pub fn load(id: &str) -> Result<Vec<String>> {
    let mut data = Vec::new();
    fs::File::open(location()?)
        .context(tr!("Нет задания. Скопируйте его в VeyShell на этом ПК."))?
        .take(65537)
        .read_to_end(&mut data)?;
    tr!(ensure!(data.len() <= 65536, "Неверное задание"));
    decode(&data, id, now()?)
}

pub fn revoke() -> Result<()> {
    match fs::remove_file(location()?) {
        Err(err) if err.kind() != std::io::ErrorKind::NotFound => Err(err.into()),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tasks_are_scoped_and_expire() {
        let mut req = Request {
            created: 100,
            nonce: [1; 16],
            args: vec![String::new(); 5],
        };
        let data = serde_json::to_vec(&req).unwrap();
        let id = hex::encode(Sha256::digest(&data));
        assert_eq!(decode(&data, &id, 999).unwrap(), req.args);
        assert!(decode(&data, &id, 1000).is_err());
        assert!(decode(&data, &id, 99).is_err());
        req.args[1] = "different".into();
        assert!(decode(&serde_json::to_vec(&req).unwrap(), &id, 100).is_err());
        req.args.push("--password-stdin".into());
        assert!(validate(&req.args).is_err());
    }
}
