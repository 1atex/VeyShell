use super::vault;
use crate::sync_api;
use sha2::{Digest, Sha256};
use std::{fs::File, path::PathBuf};
use veyra_i18n::tr;
use zeroize::Zeroizing;

pub(crate) struct Link {
    pub key: Zeroizing<String>,
    pub revision: u64,
}

impl Link {
    pub fn identity(&self) -> Result<(String, u64), String> {
        Ok((sync_api::vault_id(&self.key)?, self.revision))
    }

    fn decode(value: &str) -> Result<Self, String> {
        let invalid = || tr!("Не удалось проверить данные синхронизации.").to_owned();
        let (key, version) = value.split_once('|').ok_or_else(invalid)?;
        sync_api::vault_id(key)?;
        Ok(Self {
            key: Zeroizing::new(key.to_owned()),
            revision: version.parse().map_err(|_| invalid())?,
        })
    }
}

// One operation per book across windows, including the review dialog. No
// credentials in the file; Windows Credential Manager owns the only saved key.
pub(crate) struct Store {
    pub root: PathBuf,
    target: String,
    _guard: File,
}

impl Store {
    pub fn open() -> Result<Self, String> {
        let root = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .ok_or(tr!("Недоступен LOCALAPPDATA"))?
            .join("Veyra");
        std::fs::create_dir_all(&root).map_err(|_| tr!("Недоступна папка Veyra"))?;
        let guard = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(root.join("sync.lock"))
            .map_err(|_| tr!("Не удалось открыть блокировку хранилища"))?;
        guard
            .try_lock()
            .map_err(|_| tr!("Не удалось заблокировать хранилище"))?;
        let hash = Sha256::digest(root.as_os_str().as_encoded_bytes());
        Ok(Self {
            root,
            target: format!("Veyra/sync/v1/{}", hex::encode(hash)),
            _guard: guard,
        })
    }

    pub fn read(&self) -> Result<Option<Link>, String> {
        vault::read(&self.target)?
            .map(|s| Link::decode(&s))
            .transpose()
    }

    pub fn save(&self, link: &Link) -> Result<(), String> {
        let value = Zeroizing::new(format!("{}|{}", link.key.as_str(), link.revision));
        vault::write(&self.target, &value)?;
        if vault::read(&self.target)?.as_deref() != Some(&*value) {
            return Err(tr!("Не удалось проверить данные синхронизации.").into());
        }
        Ok(())
    }

    pub fn forget(&self) -> Result<(), String> {
        vault::remove(&self.target)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn protected_record_has_valid_key_and_counter() {
        let key = sync_api::new_key();
        let input = |rev: &str| format!("{}|{rev}", key.as_str());
        assert_eq!(Link::decode(&input("18")).unwrap().revision, 18);
        for bad in [input("-1"), input("2|4"), "bad|1".into()] {
            assert!(Link::decode(&bad).is_err());
        }
    }
}
