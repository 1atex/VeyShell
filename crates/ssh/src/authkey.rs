use russh::keys::{Algorithm, PrivateKey, ssh_key::LineEnding};
use veyra_i18n::tr;
use zeroize::Zeroizing;

pub struct KeyPair {
    pub encrypted: Zeroizing<String>,
    pub public: String,
}

pub fn public(encrypted: &[u8]) -> Result<String, String> {
    let mut key = PrivateKey::from_openssh(encrypted)
        .map_err(|_| tr!("Не удалось прочитать ключ OpenSSH"))?;
    if !key.is_encrypted() || key.algorithm() != Algorithm::Ed25519 {
        return Err(tr!("Ожидался зашифрованный ключ Ed25519").into());
    }
    // The OpenSSH comment is inside the ciphertext. Use the fixed local label.
    key.set_comment("Veyra");
    key.public_key()
        .to_openssh()
        .map_err(|_| tr!("Ошибка открытого ключа").into())
}

pub fn generate(passphrase: &str) -> Result<KeyPair, String> {
    if passphrase.is_empty() {
        return Err(tr!("Для ключа нужна парольная фраза").into());
    }
    let mut rng = rand::rng();
    let mut key = PrivateKey::random(&mut rng, Algorithm::Ed25519)
        .map_err(|_| tr!("Не удалось создать ключ Ed25519"))?;
    key.set_comment("Veyra");
    let mut public = key
        .public_key()
        .to_openssh()
        .map_err(|_| tr!("Ошибка открытого ключа"))?;
    public.push('\n');
    let encrypted = key
        .encrypt(&mut rng, passphrase)
        .and_then(|key| key.to_openssh(LineEnding::LF))
        .map_err(|_| tr!("Не удалось зашифровать ключ OpenSSH"))?;
    Ok(KeyPair { encrypted, public })
}

#[cfg(test)]
mod tests {
    use super::*;
    use russh::keys::load_secret_key;

    #[test]
    fn encrypted_pair_round_trips_via_login_loader() {
        assert!(generate("").is_err());
        assert!(public(b"invalid").is_err());
        let pair = generate("test only").unwrap();
        assert_eq!(
            public(pair.encrypted.as_bytes()).unwrap(),
            pair.public.trim_end()
        );
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("id_ed25519");
        std::fs::write(&path, pair.encrypted.as_bytes()).unwrap();
        assert!(load_secret_key(&path, None).is_err());
        assert!(load_secret_key(&path, Some("wrong")).is_err());
        let key = load_secret_key(&path, Some("test only")).unwrap();
        assert!(public(key.to_openssh(LineEnding::LF).unwrap().as_bytes()).is_err());
        assert_eq!(key.algorithm(), Algorithm::Ed25519);
        assert_eq!(
            key.public_key().to_openssh().unwrap(),
            pair.public.trim_end()
        );
    }
}
