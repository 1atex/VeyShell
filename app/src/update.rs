mod online;
pub(crate) type Check = Result<Option<Offer>, String>;
pub(crate) use online::{Offer, check, finish_restart, share_first_launch};
use ring::signature::{RSA_PKCS1_2048_8192_SHA256, UnparsedPublicKey};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::Read;
use std::os::windows::fs::OpenOptionsExt;
use std::path::Path;
use veyra_i18n::tr;

const PIN: &str = "7b818345bc904b28b3e66b4dc773bd2aba5d5558053f52ce176406a633b57138";
fn msg_bad() -> &'static str {
    tr!("Подпись, версия или содержимое установщика не прошли проверку.")
}
const CURRENT: &str = env!("CARGO_PKG_VERSION");

fn version(s: &str) -> Option<[u32; 3]> {
    let mut v = s.split('.');
    let result = [
        v.next()?.parse().ok()?,
        v.next()?.parse().ok()?,
        v.next()?.parse().ok()?,
    ];
    v.next().is_none().then_some(result)
}
fn verify(signature: &[u8], sum: &[u8]) -> Result<String, String> {
    if signature.len() < 782 {
        return Err(msg_bad().into());
    }
    let (key, rest) = signature.split_at(398);
    let (sig, data) = rest.split_at(384);
    if hex::encode(Sha256::digest(key)) != PIN {
        return Err(msg_bad().into());
    }
    UnparsedPublicKey::new(&RSA_PKCS1_2048_8192_SHA256, key)
        .verify(data, sig)
        .map_err(|_| msg_bad())?;
    let fields = std::str::from_utf8(data).map_err(|_| msg_bad())?;
    let mut lines = fields.lines();
    if lines.next() != Some("Veyra Windows x64") {
        return Err(msg_bad().into());
    }
    let release = lines.next().ok_or(msg_bad())?;
    if lines.next() != Some(hex::encode(sum).as_str()) || lines.next().is_some() {
        return Err(msg_bad().into());
    }
    if version(release).ok_or(msg_bad())? < version(CURRENT).ok_or(msg_bad())? {
        return Err(tr!("Версия старее установленной.").into());
    }
    Ok(release.to_owned())
}

pub fn inspect(path: &Path) -> Result<(String, File), String> {
    use std::path::{Component, Prefix};
    if !path.is_absolute()
        || !matches!(path.components().next(),Some(Component::Prefix(p)) if matches!(p.kind(),Prefix::Disk(_)))
        || !path
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("exe"))
        || !path.symlink_metadata().is_ok_and(|m| m.is_file())
    {
        return Err(tr!("Выберите локальный установщик .exe").into());
    }
    let mut sig = vec![];
    File::open(path.with_extension("exe.sig"))
        .and_then(|f| f.take(1025).read_to_end(&mut sig))
        .map_err(|_| tr!("Поместите рядом с установщиком файл .exe.sig"))?;
    if sig.len() > 1024 {
        return Err(msg_bad().into());
    }
    let mut exe = File::options()
        .read(true)
        .share_mode(1)
        .open(path)
        .map_err(|_| msg_bad())?;
    if exe.metadata().map_err(|_| msg_bad())?.len() > 128 * 1024 * 1024 {
        return Err(msg_bad().into());
    }
    let mut hash = Sha256::new();
    let mut buf = [0; 32768];
    loop {
        let n = exe.read(&mut buf).map_err(|_| msg_bad())?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    Ok((verify(&sig, &hash.finalize())?, exe))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_fake_or_missing_signature_and_compares_numerically() {
        assert!(verify(&[0; 880], &[0; 32]).is_err());
        assert!(verify(&[0; 10], &[0; 32]).is_err());
        assert!(version("2.12.0") > version("2.9.9"));
        assert!(version("2.0.1.1").is_none());
    }
}
