use super::vault;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::{Component, Path, PathBuf, Prefix},
};
use tempfile::NamedTempFile;
use veyra_i18n::tr;
use veyra_ssh::authkey;
use zeroize::Zeroizing;

const PREFIX: &str = "id_ed25519_";
const MAX_KEY: u64 = 65536;
pub(super) const FILE_TAG: &str = "file:";
fn msg_file_error() -> &'static str {
    tr!("Выберите локальный файл закрытого SSH-ключа до 1 МиБ.")
}
fn msg_changed() -> &'static str {
    tr!("Привязка ключа изменилась. Выберите профиль или файл заново.")
}

pub(super) fn directory() -> Result<PathBuf, String> {
    let root = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|root| root.is_absolute())
        .ok_or(tr!("Недоступен LOCALAPPDATA"))?;
    Ok(root.join("Veyra").join("keys"))
}

pub(super) fn digest(key: &[u8]) -> String {
    hex::encode(Sha256::digest(key))
}

fn filename(id: &str) -> String {
    format!("{PREFIX}{}", &id[..32])
}

pub(super) fn target(id: &str) -> String {
    format!("Veyra/ssh/key/{id}")
}

pub(super) fn binding(user: &str, host: &str, port: u16) -> String {
    format!("Veyra/ssh/binding/{}", super::endpoint(user, host, port))
}

// Keep a single endpoint slot. Old 64-character IDs are never parsed as paths.
pub(super) fn file_path(value: &str) -> Result<&Path, String> {
    let path = Path::new(value);
    if path.is_absolute()
        && matches!(path.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_)))
        && path
            .components()
            .skip(2)
            .all(|c| matches!(c, Component::Normal(_)))
        && !value[2..].contains(':')
        && !value.chars().any(|c| {
            c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        && !value.to_ascii_lowercase().ends_with(".pub")
    {
        return Ok(path);
    }
    Err(msg_file_error().into())
}

fn check_file(path: &Path) -> Result<(), String> {
    if path
        .symlink_metadata()
        .is_ok_and(|m| m.is_file() && (1..=1024 * 1024).contains(&m.len()))
    {
        Ok(())
    } else {
        Err(tr!("Файл ключа недоступен, пуст или слишком велик. Выберите файл заново.").into())
    }
}

pub(super) fn file_binding(path: &Path) -> Result<String, String> {
    let value = path.to_str().ok_or(msg_file_error())?;
    check_file(file_path(value)?)?;
    let record = format!("{FILE_TAG}{value}");
    vault::validate(&record).map_err(|_| tr!("Путь к ключу слишком длинный для Windows"))?;
    Ok(record)
}

pub fn external(user: &str, host: &str, port: u16) -> Result<Option<PathBuf>, String> {
    let entry = vault::read(&binding(user, host, port))?;
    entry
        .as_ref()
        .and_then(|s| s.strip_prefix(FILE_TAG))
        .map(|s| file_path(s).map(Path::to_owned))
        .transpose()
}

pub fn check_external(user: &str, host: &str, port: u16, path: &Path) -> Result<(), String> {
    if external(user, host, port)?.as_deref() != Some(path) {
        return Err(msg_changed().into());
    }
    check_file(path)
}

pub fn forget_external(user: &str, host: &str, port: u16, path: &Path) -> Result<(), String> {
    let _guard = vault::lock()?;
    if external(user, host, port)?.as_deref() != Some(path) {
        return Err(msg_changed().into());
    }
    vault::remove(&binding(user, host, port))
}

pub(super) fn available(user: &str, host: &str, port: u16) -> Result<bool, String> {
    let Some(entry) = vault::read(&binding(user, host, port))? else {
        return Ok(false);
    };
    if let Some(value) = entry.strip_prefix(FILE_TAG) {
        check_file(file_path(value)?)?;
    } else {
        check_file(&managed_path(&directory()?, &entry)?)?;
        if !vault::exists(&target(&entry))? {
            return Err(tr!("Не найдена парольная фраза ключа VeyShell").into());
        }
    }
    Ok(true)
}

pub fn bind(user: &str, host: &str, port: u16, path: &Path) -> Result<(), String> {
    let (id, _) = generated(path)?;
    let _guard = vault::lock()?;
    vault::write(&binding(user, host, port), &id)
}

pub fn bound(user: &str, host: &str, port: u16) -> Result<Option<PathBuf>, String> {
    let Some(id) = vault::read(&binding(user, host, port))? else {
        return Ok(None);
    };
    resolve(&directory()?, &id)
}

pub fn unbind(user: &str, host: &str, port: u16) -> Result<(), String> {
    let _guard = vault::lock()?;
    vault::remove(&binding(user, host, port))
}

pub fn public(path: &Path) -> Result<String, String> {
    // Never read a sidecar into the clipboard, even if it has the expected name.
    let (_, public) = generated(path)?;
    Ok(public)
}

fn generated(path: &Path) -> Result<(String, String), String> {
    let key = local_key(&directory()?, path)?.ok_or(tr!("Выберите ключ, созданный в VeyShell"))?;
    if vault::read(&target(&key.id))?.is_none() {
        return Err(tr!("Не найдена парольная фраза ключа VeyShell").into());
    }
    Ok((key.id, authkey::public(&key.data)?))
}

pub(super) fn managed_path(dir: &Path, id: &str) -> Result<PathBuf, String> {
    if id.starts_with(FILE_TAG) {
        return Err(
            tr!("Уже привязан внешний ключ. Сначала отвяжите его в разделе «SSH-ключ».").into(),
        );
    }
    if id.len() != 64 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(tr!("Некорректная привязка ключа VeyShell").into());
    }
    Ok(dir.join(filename(id)))
}

fn resolve(dir: &Path, id: &str) -> Result<Option<PathBuf>, String> {
    let path = managed_path(dir, id)?;
    Ok(local_key(dir, &path)?
        .filter(|key| key.id == id)
        .map(|_| path))
}

pub fn generate() -> Result<PathBuf, String> {
    let dir = directory()?;
    fs::create_dir_all(&dir).map_err(|_| tr!("Не удалось создать папку ключей VeyShell"))?;
    let mut random = Zeroizing::new([0u8; 32]);
    getrandom::fill(&mut random[..]).map_err(|_| tr!("Не удалось создать парольную фразу"))?;
    let passphrase = Zeroizing::new(hex::encode(&random[..]));
    let pair = authkey::generate(&passphrase)?;
    let id = digest(pair.encrypted.as_bytes());
    let path = dir.join(filename(&id));
    publish(&path, &pair, || vault::write(&target(&id), &passphrase))?;
    Ok(path)
}

pub fn discard(path: &Path) -> Result<(), String> {
    let (id, public) = generated(path)?;
    let side = path.with_extension("pub");
    if side
        .symlink_metadata()
        .is_ok_and(|m| m.is_file() && m.len() < 512)
        && fs::read_to_string(&side).is_ok_and(|text| text.trim_end() == public)
    {
        fs::remove_file(side).map_err(|_| tr!("Не удалось удалить временный открытый ключ"))?;
    }
    fs::remove_file(path).map_err(|_| tr!("Не удалось удалить временный ключ"))?;
    vault::remove(&target(&id))
}

pub(super) fn stage(dir: &Path, contents: &[u8]) -> io::Result<NamedTempFile> {
    let mut file = NamedTempFile::new_in(dir)?;
    file.write_all(contents)?;
    file.as_file().sync_all()?;
    Ok(file)
}

fn publish(
    path: &Path,
    pair: &authkey::KeyPair,
    save: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    let dir = path.parent().ok_or(tr!("Неверный путь к ключу"))?;
    let public = path.with_extension("pub");
    let private_file =
        stage(dir, pair.encrypted.as_bytes()).map_err(|_| tr!("Не удалось записать ключ"))?;
    let public_file =
        stage(dir, pair.public.as_bytes()).map_err(|_| tr!("Не удалось записать открытый ключ"))?;
    private_file
        .persist_noclobber(path)
        .map_err(|_| tr!("Не удалось создать файл ключа"))?;
    if public_file.persist_noclobber(&public).is_err() {
        let _ = fs::remove_file(path);
        return Err(tr!("Не удалось создать файл открытого ключа").into());
    }
    if let Err(error) = save() {
        let _ = fs::remove_file(path);
        let _ = fs::remove_file(public);
        return Err(error);
    }
    Ok(())
}

fn key_filename(path: &Path) -> bool {
    path.file_name()
        .and_then(|s| s.to_str())
        .and_then(|name| name.strip_prefix(PREFIX))
        .is_some_and(|suffix| suffix.len() == 32 && suffix.bytes().all(|b| b.is_ascii_hexdigit()))
}

pub fn unlock(path: &Path) -> Result<Option<Zeroizing<String>>, String> {
    if !key_filename(path) {
        return Ok(None);
    }
    let Some(key) = local_key(&directory()?, path)? else {
        return Ok(None);
    };
    vault::read(&target(&key.id))
}

struct LocalKey {
    id: String,
    data: Zeroizing<Vec<u8>>,
}

fn local_key(dir: &Path, path: &Path) -> Result<Option<LocalKey>, String> {
    match read_key(dir, path) {
        Ok(key) => Ok(key),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(tr!("Не удалось прочитать ключ VeyShell").into()),
    }
}

fn read_key(dir: &Path, path: &Path) -> io::Result<Option<LocalKey>> {
    if !key_filename(path) || path.parent() != Some(dir) || !path.symlink_metadata()?.is_file() {
        return Ok(None);
    }
    // Only the exact encrypted file created here may select its vault entry.
    let mut data = Zeroizing::new(Vec::new());
    File::open(path)?.take(MAX_KEY + 1).read_to_end(&mut data)?;
    if data.len() as u64 > MAX_KEY {
        return Ok(None);
    }
    let id = digest(&data);
    Ok((path == dir.join(filename(&id))).then_some(LocalKey { id, data }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn external_binding_stores_only_an_explicit_file_path() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("Личный ключ");
        assert!(file_binding(&path).is_err());
        assert!(file_binding(temp.path()).is_err());
        fs::write(&path, "synthetic input").unwrap();
        let record = file_binding(&path).unwrap();
        assert_eq!(record, format!("file:{}", path.display()));
        assert!(resolve(temp.path(), &record).is_err());
        assert_eq!(
            file_path(record.strip_prefix(FILE_TAG).unwrap()).unwrap(),
            path
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), "synthetic input");
        assert_eq!(temp.path().read_dir().unwrap().count(), 1);
        for invalid in [
            "id_rsa",
            r"~\.ssh\id_ed25519",
            r"\\server\share\key",
            r"\\?\C:\key",
            r"C:\folder\..\key",
            r"C:\key:stream",
            r"C:\key.PUB",
            "C:\\a\nkey",
        ] {
            assert!(file_path(invalid).is_err());
        }
        fs::write(&path, "").unwrap();
        assert!(file_binding(&path).is_err());
        File::create(&path)
            .unwrap()
            .set_len(1024 * 1024 + 1)
            .unwrap();
        assert!(file_binding(&path).is_err());
    }

    #[test]
    fn publication_preserves_existing_files_and_rolls_back_on_failure() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let pair = authkey::generate("test only").unwrap();
        let id = digest(pair.encrypted.as_bytes());
        let path = dir.join(filename(&id));
        let public = path.with_extension("pub");
        fs::write(&public, "existing").unwrap();
        assert!(publish(&path, &pair, || unreachable!()).is_err());
        assert_eq!(fs::read_to_string(&public).unwrap(), "existing");
        assert!(!path.exists());
        fs::remove_file(&public).unwrap();
        assert!(publish(&path, &pair, || Err("failed".into())).is_err());
        assert!(!path.exists() && !public.exists());
        publish(&path, &pair, || Ok(())).unwrap();
        assert!(publish(&path, &pair, || unreachable!()).is_err());
        assert_eq!(fs::read_to_string(public).unwrap(), pair.public);
        assert_eq!(resolve(dir, &id).unwrap().as_deref(), Some(path.as_path()));
        assert!(local_key(&dir.join("other"), &path).unwrap().is_none());
        fs::write(path.with_extension("pub"), pair.encrypted.as_bytes()).unwrap();
        let key = local_key(dir, &path).unwrap().unwrap();
        assert_eq!(authkey::public(&key.data).unwrap(), pair.public.trim_end());
        let mut forged = id.clone();
        let last = forged.pop().unwrap();
        forged.push(if last == '0' { '1' } else { '0' });
        assert!(resolve(dir, &forged).unwrap().is_none());
        fs::write(&path, "replaced").unwrap();
        assert!(resolve(dir, &id).unwrap().is_none());
        fs::remove_file(path).unwrap();
        assert!(resolve(dir, &id).unwrap().is_none());
    }

    #[test]
    fn bindings_are_scoped_and_never_treated_as_paths() {
        let id = binding("Dev", "Host", 22);
        assert_eq!(id, binding("Dev", "host", 22));
        assert_ne!(id, binding("dev", "host", 22));
        assert_ne!(id, binding("Dev", "host", 2222));
        assert_ne!(id, super::super::target("Dev", "host", 22));
        let temp = tempfile::tempdir().unwrap();
        for value in ["", "../key", &"/".repeat(64), &"я".repeat(32)] {
            assert!(resolve(temp.path(), value).is_err());
        }
    }
}
