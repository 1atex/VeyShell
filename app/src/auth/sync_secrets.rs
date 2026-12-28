//! Opt-in v2 only. The caller supplies reviewed local profiles for export.
//! Never enumerate credentials, scan key directories or follow a remote path.
use super::{endpoint, keys, target, vault};
use crate::sync_api::{self, Credentials, Profile};
use ssh_key::{Algorithm, Kdf, LineEnding, PrivateKey};
use std::{
    collections::HashMap,
    fs::{self, File},
    io::Read,
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};
use veyra_i18n::tr;
use windows::{
    Win32::{
        Storage::FileSystem::{
            FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
            GetDriveTypeW,
        },
        System::WindowsProgramming::DRIVE_FIXED,
    },
    core::HSTRING,
};
use zeroize::Zeroizing;

const WRAP: &str = "VeyShell-local-v1.";
const MAX_KEY: usize = 65536;

fn bad_key() -> String {
    tr!("Проверьте закрытый ключ OpenSSH и парольную фразу.").into()
}
fn changed() -> String {
    tr!("Файл ключа изменился или не подтверждён для синхронизации.").into()
}
fn conflict() -> String {
    tr!("Для одного SSH-подключения сохранены разные данные входа. Устраните конфликт перед синхронизацией.").into()
}

/// Require a single OpenSSH envelope. In particular, do not export PEM
/// preambles, trailing text, extra objects, or unsupported key types.
pub(crate) fn parse_key(c: &Credentials) -> Result<PrivateKey, String> {
    let pem = &c.private_key;
    let mut lines = pem.lines();
    if pem.len() > MAX_KEY
        || lines.next() != Some(concat!("-----BEGIN ", "OPENSSH PRIVATE KEY", "-----"))
        || lines.next_back() != Some(concat!("-----END ", "OPENSSH PRIVATE KEY", "-----"))
        || lines.any(|line| {
            line.is_empty()
                || !line
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"+/=".contains(&b))
        })
    {
        return Err(bad_key());
    }
    let key = PrivateKey::from_openssh(pem.as_bytes()).map_err(|_| bad_key())?;
    if !matches!(
        key.algorithm(),
        Algorithm::Ed25519 | Algorithm::Rsa { .. } | Algorithm::Ecdsa { .. }
    ) || (!key.is_encrypted() && !c.passphrase.is_empty())
        || (key.is_encrypted()
            && (!matches!(
                key.kdf(),
                Kdf::Bcrypt { rounds: 1..=256, salt } if !salt.is_empty()
            ) || key
                .key_data()
                .encrypted()
                .is_none_or(|bytes| bytes.is_empty())))
    {
        return Err(bad_key());
    }
    Ok(key)
}

fn unwrapped(c: &Credentials) -> Option<PrivateKey> {
    let key = parse_key(c).ok()?;
    if !key.is_encrypted() {
        return Some(key);
    }
    let random = c.passphrase.strip_prefix(WRAP)?;
    if random.len() != 64 || !random.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    key.decrypt(c.passphrase.as_bytes()).ok()
}

fn same_key(a: &Credentials, b: &Credentials) -> bool {
    if a.passphrase == b.passphrase && a.private_key.lines().eq(b.private_key.lines()) {
        return true;
    }
    // A plaintext import is stored locally with a fresh WinCred-protected
    // passphrase. Compare the actual private material, not just its public part.
    matches!((unwrapped(a), unwrapped(b)), (Some(one), Some(two)) if one.key_data() == two.key_data())
}

pub fn equivalent(a: &Credentials, b: &Credentials) -> bool {
    a.password == b.password && same_key(a, b)
}

fn account(p: &Profile) -> String {
    endpoint(&p.user, &p.host, p.port)
}

fn pin(p: &Profile, binding: &str) -> String {
    format!(
        "Veyra/sync/key/{}/{}",
        account(p),
        keys::digest(binding.as_bytes())
    )
}

// Reject UNC paths, mounted network drives, devices, junctions and symlinks.
// Recheck the opened file and do not allow writers during the bounded read.
fn local_path(path: &Path) -> Result<(), String> {
    let path = keys::file_path(path.to_str().ok_or_else(changed)?)?;
    let mut components = path.components();
    let mut base = PathBuf::from(components.next().ok_or_else(changed)?.as_os_str());
    base.push(components.next().ok_or_else(changed)?.as_os_str());
    if unsafe { GetDriveTypeW(&HSTRING::from(base.as_os_str())) } != DRIVE_FIXED {
        return Err(changed());
    }
    for part in components {
        base.push(part);
        let meta = fs::symlink_metadata(&base).map_err(|_| changed())?;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
            return Err(changed());
        }
    }
    Ok(())
}

fn read_file(path: &Path) -> Result<Zeroizing<String>, String> {
    local_path(path)?;
    let file = File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ.0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)
        .map_err(|_| changed())?;
    let meta = file.metadata().map_err(|_| changed())?;
    if !meta.is_file()
        || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
        || !(1..=MAX_KEY as u64).contains(&meta.len())
    {
        return Err(changed());
    }
    let mut data = Zeroizing::new(String::with_capacity(meta.len() as usize + 1));
    file.take(MAX_KEY as u64 + 1)
        .read_to_string(&mut data)
        .map_err(|_| bad_key())?;
    if data.len() as u64 != meta.len() {
        return Err(changed());
    }
    Ok(data)
}

#[derive(Clone, Copy)]
enum Access {
    Approved,
    Explicit,
}

fn read_bound(p: &Profile, binding: &str, mode: Access) -> Result<Credentials, String> {
    let mut c = Credentials::default();
    if let Some(value) = binding.strip_prefix(keys::FILE_TAG) {
        let approval = pin(p, binding);
        let previous = vault::read(&approval)?;
        if matches!(mode, Access::Approved) && previous.is_none() {
            return Err(changed());
        }
        let mut text = read_file(keys::file_path(value)?)?;
        let digest = keys::digest(text.as_bytes());
        let pinned = previous.as_ref().is_some_and(|s| s.as_str() == digest);
        if matches!(mode, Access::Approved) && !pinned {
            return Err(changed());
        }
        c.private_key = std::mem::take(&mut *text);
        parse_key(&c)?;
        if matches!(mode, Access::Explicit) && !pinned {
            vault::write(&approval, &digest)?;
        }
    } else {
        let path = keys::managed_path(&keys::directory()?, binding)?;
        let mut text = read_file(&path)?;
        if keys::digest(text.as_bytes()) != binding {
            return Err(changed());
        }
        let mut phrase = vault::read(&keys::target(binding))?.ok_or_else(bad_key)?;
        c.private_key = std::mem::take(&mut *text);
        c.passphrase = std::mem::take(&mut *phrase);
        parse_key(&c)?;
    }
    Ok(c)
}

pub fn export(rows: &mut [Profile]) -> Result<(), String> {
    let _guard = vault::lock()?;
    collect(rows, Access::Approved)
}

/// Only after explicit user approval including new or replaced external files.
pub fn export_explicit(rows: &mut [Profile]) -> Result<(), String> {
    let _guard = vault::lock()?;
    collect(rows, Access::Explicit)
}

fn collect(rows: &mut [Profile], mode: Access) -> Result<(), String> {
    sync_api::validate(rows)?;
    let mut saved = HashMap::<String, Credentials>::new();
    let mut size = 0usize;
    for row in rows.iter() {
        let id = account(row);
        if !saved.contains_key(&id) {
            let mut c = match vault::read(&keys::binding(&row.user, &row.host, row.port))? {
                Some(binding) => read_bound(row, &binding, mode)?,
                None => Credentials::default(),
            };
            if let Some(mut password) = super::load(&row.user, &row.host, row.port)? {
                c.password = std::mem::take(&mut *password);
            }
            saved.insert(id.clone(), c);
        }
        let c = &saved[&id];
        size += c.password.len() + c.private_key.len() + c.passphrase.len();
        if size > 1 << 20 {
            return Err(tr!("Превышен лимит хранилища.").into());
        }
    }
    for row in rows.iter_mut() {
        row.credentials = Some(saved[&account(row)].clone());
    }
    sync_api::validate(rows)
}

/// No credential slot or key file from a received payload may replace a
/// different existing one. Verify the entire batch before performing writes.
#[derive(Default)]
struct Pending {
    slots: Vec<(String, Zeroizing<String>)>,
    files: HashMap<PathBuf, Zeroizing<String>>,
}

impl Pending {
    fn add(&mut self, slot: String, value: &str) -> Result<(), String> {
        vault::validate(value)?;
        if let Some(old) = vault::read(&slot)? {
            if old.as_str() != value {
                return Err(conflict());
            }
        } else if let Some((_, other)) = self.slots.iter().find(|(name, _)| name == &slot) {
            if other.as_str() != value {
                return Err(conflict());
            }
        } else {
            self.slots.push((slot, Zeroizing::new(value.to_owned())));
        }
        Ok(())
    }

    fn prepare(&mut self, p: &Profile, c: &Credentials) -> Result<(), String> {
        let password = target(&p.user, &p.host, p.port);
        if c.password.is_empty() {
            if vault::exists(&password)? {
                return Err(conflict());
            }
        } else {
            self.add(password, &c.password)?;
        }
        let slot = keys::binding(&p.user, &p.host, p.port);
        if c.private_key.is_empty() {
            return if vault::exists(&slot)? {
                Err(conflict())
            } else {
                Ok(())
            };
        }
        if let Some(binding) = vault::read(&slot)? {
            // Pull cannot authorize an external key for subsequent background
            // exports. Require its pin before any local changes are committed.
            let old = read_bound(p, &binding, Access::Approved)?;
            return if same_key(&old, c) {
                Ok(())
            } else {
                Err(conflict())
            };
        }
        let (pem, phrase) = protected(c)?;
        let id = keys::digest(pem.as_bytes());
        let path = keys::managed_path(&keys::directory()?, &id)?;
        if path.try_exists().map_err(|_| changed())? {
            if read_file(&path)?.as_str() != pem.as_str() {
                return Err(conflict());
            }
        } else {
            self.files.insert(path.clone(), pem);
        }
        if phrase.is_empty() {
            // The sender never saved a passphrase. Keep the encrypted file;
            // the existing external-key login flow prompts the user later.
            let external = format!("{}{}", keys::FILE_TAG, path.to_str().ok_or_else(changed)?);
            self.add(pin(p, &external), &id)?;
            self.add(slot, &external)
        } else {
            self.add(keys::target(&id), &phrase)?;
            self.add(slot, &id)
        }
    }

    fn commit(self) -> Result<Committed, String> {
        for (path, pem) in &self.files {
            let dir = path.parent().ok_or_else(changed)?;
            fs::create_dir_all(dir).map_err(|_| changed())?;
            local_path(dir)?;
            keys::stage(dir, pem.as_bytes())
                .map_err(|_| changed())?
                .persist_noclobber(path)
                .map_err(|_| changed())?;
        }
        // All files are encrypted and content-addressed. A failed batch may
        // leave an unbound encrypted file, reusable on retry. Never unlink a
        // path another process may have replaced in the meantime.
        for (index, (name, value)) in self.slots.iter().enumerate() {
            let result = vault::exists(name).and_then(|exists| {
                if exists {
                    Err(conflict())
                } else {
                    vault::write(name, value)
                }
            });
            if let Err(e) = result {
                rollback(&self.slots[..index]);
                return Err(e);
            }
        }
        Ok(Committed(self.slots))
    }
}

type Slot = (String, Zeroizing<String>);
fn rollback(slots: &[Slot]) {
    for (slot, written) in slots.iter().rev() {
        if vault::read(slot).is_ok_and(|old| old.as_deref() == Some(&**written)) {
            let _ = vault::remove(slot);
        }
    }
}

/// Keep only records that this operation created. A failed TSV replace can
/// still leave an encrypted, unbound file, but no usable new login should
/// remain in WinCred. Never remove someone else's concurrent changes.
pub(crate) struct Committed(Vec<Slot>);
impl Committed {
    pub fn undo(self) -> Result<(), String> {
        let _guard = vault::lock()?;
        rollback(&self.0);
        for (slot, written) in &self.0 {
            if vault::read(slot)?.as_deref() == Some(&**written) {
                return Err(changed());
            }
        }
        Ok(())
    }
}

fn protected(c: &Credentials) -> Result<(Zeroizing<String>, Zeroizing<String>), String> {
    let key = parse_key(c)?;
    if key.is_encrypted() {
        if !c.passphrase.is_empty() {
            key.decrypt(c.passphrase.as_bytes())
                .map_err(|_| bad_key())?;
        }
        return Ok((
            Zeroizing::new(c.private_key.clone()),
            Zeroizing::new(c.passphrase.clone()),
        ));
    }
    let mut random = Zeroizing::new([0u8; 32]);
    getrandom::fill(&mut random[..]).map_err(|_| bad_key())?;
    let mut phrase = Zeroizing::new(String::with_capacity(WRAP.len() + 64));
    phrase.push_str(WRAP);
    phrase.push_str(&Zeroizing::new(hex::encode(&random[..])));
    let pem = key
        .encrypt(&mut rand::rng(), phrase.as_bytes())
        .and_then(|v| v.to_openssh(LineEnding::LF))
        .map_err(|_| bad_key())?;
    if pem.len() > MAX_KEY {
        return Err(bad_key());
    }
    Ok((pem, phrase))
}

fn distinct(rows: &[Profile]) -> Result<Vec<(&Profile, &Credentials)>, String> {
    let mut first = HashMap::<String, &Credentials>::new();
    let mut unique = Vec::new();
    for row in rows {
        let c = row.credentials.as_ref().ok_or_else(bad_key)?;
        if let Some(previous) = first.insert(account(row), c) {
            if !equivalent(previous, c) {
                return Err(conflict());
            }
        } else {
            unique.push((row, c));
        }
    }
    Ok(unique)
}

// The UI only commits a prepared batch after rechecking the book.
// Keep the vault lock across the handoff so another editor cannot change slots.
pub struct Prepared {
    pending: Pending,
    _guard: File,
}
impl Prepared {
    pub fn snapshot(&self, rows: &mut [Profile]) -> Result<(), String> {
        collect(rows, Access::Approved)
    }
    pub fn commit(self) -> Result<Committed, String> {
        self.pending.commit()
    }
}
pub fn prepare(rows: &[Profile]) -> Result<Prepared, String> {
    sync_api::validate(rows)?;
    let unique = distinct(rows)?;
    let _guard = vault::lock()?;
    let mut pending = Pending::default();
    for (row, c) in unique {
        pending.prepare(row, c)?;
    }
    Ok(Prepared { pending, _guard })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synthetic() -> Credentials {
        let key = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519).unwrap();
        let mut pem = key.to_openssh(LineEnding::LF).unwrap();
        Credentials {
            password: String::new(),
            private_key: std::mem::take(&mut *pem),
            passphrase: String::new(),
        }
    }

    #[test]
    fn plaintext_is_wrapped_and_identity_survives_round_trip() {
        let input = synthetic();
        let (mut pem, mut phrase) = protected(&input).unwrap();
        let mut local = Credentials {
            password: String::new(),
            private_key: std::mem::take(&mut *pem),
            passphrase: std::mem::take(&mut *phrase),
        };
        assert!(parse_key(&local).unwrap().is_encrypted());
        assert!(equivalent(&input, &local));
        local.password = "synthetic-only".into();
        assert!(!equivalent(&input, &local));
        let mut external = local.clone();
        external.passphrase.clear();
        assert!(parse_key(&external).unwrap().is_encrypted());
        assert!(!equivalent(&local, &external));
    }

    #[test]
    fn only_a_single_key_is_accepted() {
        let c = synthetic();
        for value in [
            "arbitrary file".to_owned(),
            format!("preamble\n{}", c.private_key),
            format!("{}extra", c.private_key),
            format!("{}{}", c.private_key, c.private_key),
        ] {
            let mut bad = Credentials::default();
            bad.private_key = value;
            assert!(parse_key(&bad).is_err());
        }
    }

    #[test]
    fn conflicting_aliases_are_rejected_before_touching_windows() {
        let mut row = Profile {
            id: "a".into(),
            user: "User".into(),
            host: "server.example".into(),
            group: String::new(),
            name: "One".into(),
            port: 22,
            credentials: Some(Credentials::default()),
        };
        let other = row.clone();
        row.host.make_ascii_uppercase();
        assert_eq!(distinct(&[row.clone(), other.clone()]).unwrap().len(), 1);
        row.credentials.as_mut().unwrap().password = "only-demo".into();
        assert!(distinct(&[row.clone(), other.clone()]).is_err());
        row.user.make_ascii_lowercase();
        assert_eq!(distinct(&[row, other]).unwrap().len(), 2);
    }

    #[test]
    fn failed_import_undo_preserves_newer_values() {
        let name = format!("Veyra/test/sync/{}", sync_api::new_id());
        let stage = || {
            let _guard = vault::lock().unwrap();
            let mut pending = Pending::default();
            assert!(!vault::exists(&name).unwrap());
            pending.add(name.clone(), "temporary").unwrap();
            pending.commit().unwrap()
        };
        stage().undo().unwrap();
        assert!(!vault::exists(&name).unwrap());
        let changes = stage();
        // Match a real editor: serialize WinCred mutations with the other
        // writers before testing a later, independent rollback.
        {
            let _guard = vault::lock().unwrap();
            vault::write(&name, "edited").unwrap();
            assert!(vault::read(&name).unwrap().is_some_and(|s| *s == "edited"));
        }
        changes.undo().unwrap();
        let _guard = vault::lock().unwrap();
        let value = vault::read(&name).unwrap();
        vault::remove(&name).unwrap();
        assert_eq!(value.as_deref().map(String::as_str), Some("edited"));
    }
}
