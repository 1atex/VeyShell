pub(crate) mod ai;
mod batch;
mod keys;
pub(crate) mod mcp;
mod password_import;
pub(crate) mod proxy;
pub(crate) mod sync;
pub(crate) mod sync_secrets;
mod vault;

pub use batch::{BatchReport, assign_key, assign_password};
pub use keys::{
    bind, bound, check_external, discard, external, forget_external, generate, public, unbind,
    unlock,
};
pub use password_import::PasswordImport;
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

pub(crate) fn endpoint(user: &str, host: &str, port: u16) -> String {
    // WinCred folds target names to one case, but SSH usernames are case-sensitive.
    let mut hash = Sha256::new();
    hash.update(port.to_be_bytes());
    hash.update((user.len() as u64).to_be_bytes());
    hash.update(user.as_bytes());
    hash.update(host.to_ascii_lowercase().as_bytes());
    hex::encode(hash.finalize())
}

fn target(user: &str, host: &str, port: u16) -> String {
    format!("Veyra/ssh/password/{}", endpoint(user, host, port))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Status {
    Missing,
    Password,
    Key,
}

pub fn has_password(p: &crate::profiles::Profile) -> Result<bool, String> {
    vault::exists(&target(&p.user, &p.host, p.port))
}

pub fn status(p: &crate::profiles::Profile) -> Result<Status, String> {
    if p.user.is_empty() {
        return Ok(Status::Missing);
    }
    if keys::available(&p.user, &p.host, p.port)? {
        Ok(Status::Key)
    } else if has_password(p)? {
        Ok(Status::Password)
    } else {
        Ok(Status::Missing)
    }
}

pub fn load(user: &str, host: &str, port: u16) -> Result<Option<Zeroizing<String>>, String> {
    vault::read(&target(user, host, port))
}

pub fn save(user: &str, host: &str, port: u16, secret: &str) -> Result<(), String> {
    let _guard = vault::lock()?;
    vault::write(&target(user, host, port), secret)
}

pub fn forget(user: &str, host: &str, port: u16) -> Result<(), String> {
    let _guard = vault::lock()?;
    vault::remove(&target(user, host, port))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passwords_belong_to_an_exact_endpoint() {
        let id = target("Dev", "Host", 22);
        assert_eq!(id, target("Dev", "host", 22));
        assert_ne!(id, target("dev", "host", 22));
        assert_ne!(id, target("Dev", "host", 2222));
        assert_ne!(id, target("Dev", "other", 22));
        assert_ne!(id, target("Devh", "ost", 22));
    }

    #[test]
    fn disposable_windows_credential() {
        struct Cleanup(String);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = forget("Test", &self.0, 22);
            }
        }
        let mut nonce = [0; 16];
        getrandom::fill(&mut nonce).unwrap();
        let host = format!("veyra-vault-test-{}.invalid", hex::encode(nonce));
        assert!(load("Test", &host, 22).unwrap().is_none());
        save("Test", &host, 22, " временный 🔑 ").unwrap();
        let _cleanup = Cleanup(host.clone());
        let value = load("Test", &host.to_ascii_uppercase(), 22)
            .unwrap()
            .unwrap();
        assert!(value.as_str() == " временный 🔑 ");
        save("Test", &host, 22, "updated").unwrap();
        assert!(load("Test", &host, 22).unwrap().unwrap().as_str() == "updated");
        forget("Test", &host, 22).unwrap();
        assert!(load("Test", &host, 22).unwrap().is_none());
    }
}
