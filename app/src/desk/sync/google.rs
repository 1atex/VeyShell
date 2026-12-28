//! Google authorizes temporary access to an opaque, password-protected backup.
//! Neither the vault key nor the master password is a request parameter.
use crate::sync_api;
use base64ct::{Base64UrlUnpadded as B64, Encoding};
use ring::{aead, pbkdf2};
use serde::Deserialize;
use std::{num::NonZeroU32, time::Instant};
use veyra_i18n::tr;
use zeroize::Zeroizing;

pub(super) struct Ticket {
    pub url: String,
    id: String,
    secret: Zeroizing<String>,
    issued: Instant,
}
#[derive(Clone)]
pub(super) struct Session {
    pub email: String,
    token: Zeroizing<String>,
    backup: String,
    issued: Instant,
}
fn failed() -> String {
    tr!("Не удалось связаться с сервисом входа.").into()
}
fn expired() -> String {
    tr!("Сеанс Google истёк. Войдите снова.").into()
}
fn password_error() -> String {
    tr!("Проверьте мастер-пароль и целостность копии.").into()
}
fn valid(s: &str) -> bool {
    s.len() == 43
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
}

fn request(action: &str, fields: &[(&str, &str)]) -> Result<Option<Zeroizing<Vec<u8>>>, String> {
    let body = Zeroizing::new(
        serde_json::to_vec(
            &fields
                .iter()
                .copied()
                .collect::<std::collections::BTreeMap<_, _>>(),
        )
        .map_err(|_| failed())?,
    );
    match sync_api::account_request(action, &body)? {
        (200, result) => Ok(Some(result)),
        (202, _) if action == "poll" => Ok(None),
        (401 | 410, _) => Err(expired()),
        (409, _) => Err(tr!("Копия ключа изменилась. Войдите снова.").into()),
        (503, _) => {
            Err(tr!("Вход через Google пока недоступен. Используйте QR-код или ключ.").into())
        }
        _ => Err(failed()),
    }
}

pub(super) fn start() -> Result<Ticket, String> {
    #[derive(Deserialize)]
    struct Start<'a> {
        id: &'a str,
        secret: &'a str,
    }
    let bytes = request("start", &[])?.ok_or_else(failed)?;
    let start: Start<'_> = serde_json::from_slice(&bytes).map_err(|_| failed())?;
    if !valid(start.id) || !valid(start.secret) {
        return Err(failed());
    }
    Ok(Ticket {
        url: format!("https://veyshell.tech/account/#{}", start.id),
        id: start.id.into(),
        secret: Zeroizing::new(start.secret.into()),
        issued: Instant::now(),
    })
}
impl Ticket {
    pub fn poll(&self) -> Result<Option<Session>, String> {
        #[derive(Deserialize)]
        struct Reply<'a> {
            email: String,
            token: &'a str,
            r#box: String,
        }
        if self.issued.elapsed().as_secs() >= 300 {
            return Err(expired());
        }
        let Some(bytes) = request("poll", &[("id", &self.id), ("secret", &self.secret)])? else {
            return Ok(None);
        };
        let r: Reply<'_> = serde_json::from_slice(&bytes).map_err(|_| failed())?;
        if !valid(r.token)
            || !r.email.contains('@')
            || r.email.len() > 320
            || r.email.chars().any(char::is_control)
            || !matches!(r.r#box.len(), 0 | 122 | 180)
        {
            return Err(failed());
        }
        Ok(Some(Session {
            email: r.email,
            token: Zeroizing::new(r.token.into()),
            backup: r.r#box,
            issued: Instant::now(),
        }))
    }
}
impl Session {
    pub fn has_backup(&self) -> bool {
        !self.backup.is_empty()
    }
    pub fn expired(&self) -> bool {
        self.issued.elapsed().as_secs() >= 900
    }
    pub fn logout(&self) {
        let _ = request("logout", &[("token", &self.token)]);
    }
    pub fn save(&self, passphrase: &str, key: &str) -> Result<Self, String> {
        if self.expired() {
            return Err(expired());
        }
        if self.has_backup() {
            return Err(failed());
        }
        let backup = seal(passphrase, key)?;
        request("save", &[("token", &self.token), ("box", &backup)])?;
        Ok(Self {
            backup,
            ..self.clone()
        })
    }
    pub fn restore(&self, passphrase: &str) -> Result<Zeroizing<String>, String> {
        if self.expired() {
            return Err(expired());
        }
        open(passphrase, &self.backup)
    }
    pub fn remove(&self) -> Result<Self, String> {
        if self.expired() {
            return Err(expired());
        }
        request("remove", &[("token", &self.token), ("box", &self.backup)])?;
        Ok(Self {
            backup: String::new(),
            ..self.clone()
        })
    }
}

fn cipher(passphrase: &str, salt: &[u8]) -> Result<aead::LessSafeKey, String> {
    if passphrase.len() > 1024 || passphrase.chars().count() < 12 {
        return Err(password_error());
    }
    let mut raw = Zeroizing::new([0u8; 32]);
    pbkdf2::derive(
        pbkdf2::PBKDF2_HMAC_SHA256,
        NonZeroU32::new(600_000).unwrap(),
        salt,
        passphrase.as_bytes(),
        &mut raw[..],
    );
    Ok(aead::LessSafeKey::new(
        aead::UnboundKey::new(&aead::AES_256_GCM, &raw[..]).map_err(|_| failed())?,
    ))
}
const AAD: &[u8] = b"VeyShell account v1";
fn seal(passphrase: &str, key: &str) -> Result<String, String> {
    if sync_api::private_host(key)?.is_some()
        || sync_api::devices::role(key) == sync_api::devices::Role::Member
    {
        return Err(failed());
    }
    let mut prefix = [0u8; 28];
    getrandom::fill(&mut prefix).map_err(|_| failed())?;
    let nonce = aead::Nonce::try_assume_unique_for_key(&prefix[16..]).map_err(|_| failed())?;
    let mut data = Zeroizing::new(Vec::with_capacity(key.len() + 16));
    data.extend_from_slice(key.as_bytes());
    cipher(passphrase, &prefix[..16])?
        .seal_in_place_append_tag(nonce, aead::Aad::from(AAD), &mut *data)
        .map_err(|_| failed())?;
    Ok(B64::encode_string(&[&prefix[..], &data[..]].concat()))
}
fn open(passphrase: &str, backup: &str) -> Result<Zeroizing<String>, String> {
    let mut bytes = Zeroizing::new(B64::decode_vec(backup).map_err(|_| password_error())?);
    if !matches!(bytes.len(), 91 | 135) {
        return Err(password_error());
    }
    let nonce =
        aead::Nonce::try_assume_unique_for_key(&bytes[16..28]).map_err(|_| password_error())?;
    let plain = cipher(passphrase, &bytes[..16])?
        .open_in_place(nonce, aead::Aad::from(AAD), &mut bytes[28..])
        .map_err(|_| password_error())?;
    let key = std::str::from_utf8(plain).map_err(|_| password_error())?;
    if sync_api::private_host(key)?.is_some()
        || sync_api::devices::role(key) == sync_api::devices::Role::Member
    {
        return Err(failed());
    }
    Ok(Zeroizing::new(key.to_owned()))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn private_keys_are_never_backed_up_through_google() {
        let key = format!("vsh1.sync.example.org.{}", "A".repeat(43));
        assert!(sync_api::vault_id(&key).is_ok());
        assert!(seal("demo-passphrase", &key).is_err());
    }
    #[test]
    fn compatible_with_portable() {
        let fixture = "AAECAwQFBgcICQoLDA0ODwABAgMEBQYHCAkKC2whJd6lDZQUo3oPpzYjt9B2zVB5Y73ae4YFOqcw7BFeWhWaY6EgwO8O5WQeCoViZM3ryGFK0dOPjWjf28sbRQ";
        assert_eq!(
            *open("demo-passphrase", fixture).unwrap(),
            format!("vs1.{}", "A".repeat(43))
        );
        assert!(open("wrong-password", fixture).is_err());
        let key = sync_api::new_key(None);
        let owner = sync_api::devices::owner_code(&key).unwrap();
        let data = seal("demo-passphrase", &owner).unwrap();
        assert_eq!(data.len(), 180);
        assert_eq!(*open("demo-passphrase", &data).unwrap(), *owner);
        let device = sync_api::devices::member_code(&owner, [4; 16]).unwrap();
        assert!(seal("demo-passphrase", &device).is_err());
        let blob = seal("пример пароля для теста", &key).unwrap();
        assert_eq!(*open("пример пароля для теста", &blob).unwrap(), *key);
    }
}
