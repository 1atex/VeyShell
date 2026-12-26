use super::vault;
use crate::projects::api::Endpoint;
use sha2::{Digest, Sha256};
use veyra_i18n::tr;
use zeroize::Zeroizing;

pub struct Provider {
    pub url: String,
    pub model: String,
    pub key: Zeroizing<String>,
}

impl Provider {
    pub fn new(url: &str, model: &str, key: Zeroizing<String>) -> Result<Self, String> {
        let endpoint = Endpoint::parse(url).ok_or(tr!("Проверьте адрес Chat Completions."))?;
        let key = endpoint.credentials(model, key)?;
        if key.is_empty() {
            return Err(tr!("Введите ключ API.").into());
        }
        Ok(Self {
            url: url.into(),
            model: model.into(),
            key,
        })
    }
}

// One credential keeps the provider and its key together even on interrupted updates.
fn target() -> Result<String, String> {
    let dir = std::env::var_os("LOCALAPPDATA").ok_or(tr!("Недоступен LOCALAPPDATA"))?;
    let profile = Sha256::digest(dir.as_encoded_bytes());
    Ok(format!("Veyra/ai/{}", hex::encode(&profile[..16])))
}
pub fn load() -> Result<Option<Provider>, String> {
    let Some(value) = vault::read(&target()?)? else {
        return Ok(None);
    };
    let mut fields = value.splitn(3, '\n');
    let url = fields.next().unwrap_or_default();
    let model = fields.next().unwrap_or_default();
    let key = Zeroizing::new(fields.next().unwrap_or_default().to_owned());
    Provider::new(url, model, key).map(Some)
}
pub fn save(provider: &Provider) -> Result<(), String> {
    let _guard = vault::lock()?;
    let mut value = Zeroizing::new(String::with_capacity(
        provider.url.len() + provider.model.len() + provider.key.len() + 2,
    ));
    value.push_str(&provider.url);
    value.push('\n');
    value.push_str(&provider.model);
    value.push('\n');
    value.push_str(&provider.key);
    vault::validate(&value).map_err(|_| tr!("Ключ слишком длинный для хранилища Windows."))?;
    vault::write(&target()?, &value)
}
pub fn forget() -> Result<(), String> {
    let _guard = vault::lock()?;
    vault::remove(&target()?)
}
