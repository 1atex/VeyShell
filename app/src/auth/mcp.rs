//! One revocable registration per Windows user and exact SSH account.
use super::{endpoint, vault};
use crate::profiles::{Profile, normalized_group};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use veyra_i18n::tr;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum UploadPolicy {
    Disabled,
    #[default]
    Ask,
    Folder(std::path::PathBuf),
}

impl UploadPolicy {
    pub fn describe(&self) -> serde_json::Value {
        match self {
            Self::Ask => serde_json::json!({"mode":"ask"}),
            Self::Disabled => serde_json::json!({"mode":"disabled"}),
            Self::Folder(path) => serde_json::json!({"mode":"folder","local_root":path}),
        }
    }
}

fn policy_key(id: &str) -> String {
    format!(
        "Veyra/mcp/upload/{}",
        hex::encode(Sha256::digest(id.as_bytes()))
    )
}

pub fn upload_policy(id: &str) -> Result<UploadPolicy, String> {
    let Some(value) = vault::read(&policy_key(id))? else {
        return Ok(UploadPolicy::Ask);
    };
    match value.strip_prefix("folder:") {
        Some(dir) if std::path::Path::new(dir).is_absolute() => {
            Ok(UploadPolicy::Folder(dir.into()))
        }
        _ => Ok(UploadPolicy::Disabled),
    }
}

pub fn binding_id(host: Option<&Profile>, folder: Option<&str>) -> Result<String, String> {
    let fail =
        tr!("Привязка MCP отозвана или параметры сервера изменились. Скопируйте MCP заново.");
    let key = match (host, folder) {
        (Some(p), None) => target(p),
        (None, Some(f)) => group_key(&group_id(f)),
        _ => return Err(fail.into()),
    };
    let entry = vault::read(&key)?.ok_or(fail)?;
    let (_, id) = entry.split_once(':').ok_or(fail)?;
    if id.len() != 32 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(fail.into());
    }
    Ok(id.into())
}

pub fn set_upload_policy(id: &str, mode: &UploadPolicy) -> Result<(), String> {
    let _guard = vault::lock()?;
    let key = policy_key(id);
    match mode {
        UploadPolicy::Ask => vault::remove(&key),
        UploadPolicy::Disabled => vault::write(&key, "disabled"),
        UploadPolicy::Folder(dir) => vault::write(
            &key,
            &format!("folder:{}", dir.to_str().ok_or(tr!("Путь недоступен"))?),
        ),
    }
}

fn remove_binding(key: &str) -> Result<(), String> {
    let old = vault::read(key)?;
    vault::remove(key)?;
    if let Some(record) = old
        && let Some((_, id)) = record.split_once(':')
    {
        vault::remove(&policy_key(id))?;
    }
    Ok(())
}

fn target(p: &Profile) -> String {
    format!("Veyra/mcp/server/{}", endpoint(&p.user, &p.host, p.port))
}

pub fn active(p: &Profile) -> bool {
    vault::exists(&target(p)).unwrap_or(false)
}

pub fn revoke(p: &Profile) -> Result<(), String> {
    let _guard = vault::lock()?;
    remove_binding(&target(p))
}

// Deleting the last alias must not let an old registration come back on reimport.
pub fn retire_removed(before: &[Profile], after: &[Profile]) -> Result<(), String> {
    let membership = |book: &[Profile]| {
        book.iter()
            .map(|p| (normalized_group(&p.group), target(p)))
            .collect::<BTreeSet<_>>()
    };
    let old = membership(before);
    let new = membership(after);
    let mut affected = BTreeSet::new();
    for (path, _) in old.symmetric_difference(&new) {
        for folder in ancestors(path) {
            affected.insert(folder);
        }
    }
    for folder in affected {
        let key = group_key(&group_id(folder));
        if vault::exists(&key)? {
            group_revoke(folder)?;
        }
    }
    let accounts: std::collections::HashSet<_> = after.iter().map(target).collect();
    for p in before {
        let name = target(p);
        if !accounts.contains(&name) && vault::exists(&name)? {
            revoke(p)?;
        }
    }
    Ok(())
}

pub fn check(p: &Profile, scope: &str, id: &str) -> Result<(), String> {
    if vault::read(&target(p))?.is_some_and(|s| *s == format!("{scope}:{id}")) {
        Ok(())
    } else {
        Err(
            tr!("Привязка MCP отозвана или параметры сервера изменились. Скопируйте MCP заново.")
                .into(),
        )
    }
}

// Commit only once the clipboard accepted the instruction. A repeat copy keeps
// the old registration working. After revocation even old chats stay invalid.
pub fn issue(
    p: &Profile,
    scope: &str,
    copy: impl FnOnce(&str) -> Result<(), String>,
) -> Result<(), String> {
    issue_key(&target(p), scope, copy)
}

pub fn ancestors(path: &str) -> impl Iterator<Item = &str> {
    path.match_indices('\\')
        .map(|(i, _)| &path[..i])
        .chain(std::iter::once(path))
        .filter(|p| !p.is_empty())
}

pub fn group_id(path: &str) -> String {
    hex::encode(&Sha256::digest(path.as_bytes())[..16])
}

fn group_key(group: &str) -> String {
    format!("Veyra/mcp/group/{group}")
}

pub fn group_active(path: &str) -> bool {
    vault::exists(&group_key(&group_id(path))).unwrap_or(false)
}

pub fn group_revoke(path: &str) -> Result<(), String> {
    let _guard = vault::lock()?;
    remove_binding(&group_key(&group_id(path)))
}

pub fn group_issue(
    group: &str,
    scope: &str,
    copy: impl FnOnce(&str) -> Result<(), String>,
) -> Result<(), String> {
    issue_key(&group_key(group), scope, copy)
}

// The first digest binds the complete sorted set of accounts. The following
// digests pin each account's route and authentication options independently.
pub fn group_scope(group: &str, id: &str) -> Result<String, String> {
    if let Some(record) = vault::read(&group_key(group))?
        && let Some((scope, nonce)) = record.split_once(':')
        && nonce == id
    {
        return Ok(scope.to_owned());
    }
    Err(tr!("Доступ к группе отозван. Скопируйте MCP группы заново.").into())
}

fn issue_key(
    key: &str,
    scope: &str,
    copy: impl FnOnce(&str) -> Result<(), String>,
) -> Result<(), String> {
    let _guard = vault::lock()?;
    if let Some(record) = vault::read(key)?
        && let Some((old, id)) = record.split_once(':')
        && old == scope
        && id.len() == 32
        && id.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return copy(id);
    }
    let mut nonce = [0u8; 16];
    getrandom::fill(&mut nonce).map_err(|_| tr!("Не удалось создать идентификатор MCP"))?;
    let id = hex::encode(nonce);
    copy(&id)?;
    vault::write(key, &format!("{scope}:{id}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn registration_is_repeatable_and_old_chats_stay_revoked() {
        let d = tempfile::tempdir().unwrap();
        let p = Profile {
            name: "Test".into(),
            group: String::new(),
            badge: Default::default(),
            user: "example".into(),
            host: format!(
                "{}.invalid",
                d.path()
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .trim_start_matches('.')
            ),
            port: 22,
        };
        struct Cleanup<'a>(&'a Profile);
        impl Drop for Cleanup<'_> {
            fn drop(&mut self) {
                let _ = revoke(self.0);
            }
        }
        assert!(!active(&p));
        let _cleanup = Cleanup(&p);
        assert!(issue(&p, "one", |_| Err("clipboard".into())).is_err());
        assert!(!active(&p));
        let mut first = String::new();
        issue(&p, "one", |id| {
            first = id.into();
            Ok(())
        })
        .unwrap();
        issue(&p, "one", |id| {
            assert_eq!(id, first);
            Ok(())
        })
        .unwrap();
        assert!(check(&p, "one", &first).is_ok());
        assert!(check(&p, "two", &first).is_err());
        let alias = Profile {
            name: "Other".into(),
            ..p.clone()
        };
        retire_removed(std::slice::from_ref(&p), &[alias]).unwrap();
        assert!(active(&p));
        retire_removed(std::slice::from_ref(&p), &[]).unwrap();
        assert!(check(&p, "one", &first).is_err());
        issue(&p, "one", |id| {
            assert_ne!(id, first);
            Ok(())
        })
        .unwrap();
        assert!(check(&p, "one", &first).is_err());
    }
}
