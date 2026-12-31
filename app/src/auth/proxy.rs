//! Proxy secrets are local WinCred records, separate from SSH password sync.
use super::vault;
use sha2::{Digest, Sha256};
use veyra_i18n::tr;
use veyra_ssh::Proxy;
use zeroize::Zeroizing;

pub(crate) fn new_id() -> Result<String, String> {
    let mut nonce = [0u8; 16];
    getrandom::fill(&mut nonce).map_err(|e| e.to_string())?;
    Ok(hex::encode(nonce))
}

pub(crate) fn name(endpoint: &str, proxy: &Proxy, id: &str) -> String {
    let input = format!(
        "{endpoint}\n{}\n{}\n{id}",
        proxy.kind.label(),
        proxy.address()
    );
    format!(
        "Veyra/proxy/{}",
        hex::encode(Sha256::digest(input.as_bytes()))
    )
}

pub(crate) fn load(key: &str) -> Result<Zeroizing<String>, String> {
    vault::read(key)?
        .ok_or_else(|| tr!("Не найден пароль прокси. Введите его заново в настройках SSH.").into())
}

pub(crate) fn commit(
    file: &std::path::Path,
    old: Option<&str>,
    new: Option<&str>,
    pending: Option<&str>,
    persist: impl FnOnce(&std::path::Path) -> std::io::Result<()>,
) -> Result<(), String> {
    if let Some(value) = pending {
        let key = new.ok_or(tr!("Проверьте параметры SSH"))?;
        if vault::exists(key)? {
            return Err(tr!("Профиль изменился. Откройте настройки заново.").into());
        }
        vault::write(key, value)?;
    }
    if let Err(e) = persist(file) {
        if let Some(key) = new
            && pending.is_some()
        {
            vault::remove(key)?;
        }
        return Err(e.to_string());
    }
    if let Some(key) = old
        && Some(key) != new
    {
        vault::remove(key)?;
    }
    Ok(())
}
