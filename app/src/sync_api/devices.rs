//! Device-scoped vault access. Only the owner holds the root derivation seed.
//! Data writes retain the authenticated prefix. Only an explicit ACL edit rotates
//! the content key and rewraps it for the surviving devices.
use super::*;
use sha2::Digest;

pub(crate) const MAX: usize = 16;
const RECORD: usize = 224;
const ROOT: Tag = [0; 16];
pub(crate) type Tag = [u8; 16];
type Secret = Zeroizing<[u8; 32]>;
type Cipher = XChaCha20Poly1305;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Role {
    #[default]
    Legacy,
    Owner,
    Member,
}

pub(crate) fn role(key: &str) -> Role {
    match key.split_once('.').map(|s| s.0) {
        Some("vs2" | "vsh2") => Role::Owner,
        Some("vd2" | "vdh2") => Role::Member,
        _ => Role::Legacy,
    }
}
pub(super) struct Access {
    salt: String,
    tag: Tag,
    seed: Secret,
    auth_hash: [u8; 32],
}
pub(crate) struct Device {
    pub tag: Tag,
    pub label: String,
}

fn random<const N: usize>() -> Result<Zeroizing<[u8; N]>, String> {
    let mut bytes = Zeroizing::new([0; N]);
    getrandom::fill(&mut bytes[..]).map_err(|_| invalid())?;
    Ok(bytes)
}
fn decode<const N: usize>(encoded: &str) -> Result<Zeroizing<[u8; N]>, String> {
    let mut b = Zeroizing::new([0; N]);
    if B64::decode(encoded, &mut b[..])
        .map_err(|_| invalid())?
        .len()
        != N
    {
        return Err(invalid());
    }
    Ok(b)
}
fn expand(salt: &str, seed: &Secret, info: &str) -> Result<Secret, String> {
    let mut b = Zeroizing::new([0; 32]);
    Hkdf::<Sha256>::new(Some(salt.as_bytes()), &seed[..])
        .expand(info.as_bytes(), &mut b[..])
        .map_err(|_| invalid())?;
    Ok(b)
}
fn cipher(raw: &Secret) -> Result<Cipher, String> {
    Cipher::new_from_slice(&raw[..]).map_err(|_| invalid())
}
fn encode_secret(mut prefix: String, seed: &Secret) -> Zeroizing<String> {
    prefix.reserve(43);
    let mut code = Zeroizing::new(prefix);
    let mut buf = Zeroizing::new([0; 43]);
    code.push_str(B64::encode(&seed[..], &mut buf[..]).expect("32-byte base64url"));
    code
}
fn code(keys: &Keys, tag: Tag, seed: &Secret) -> Zeroizing<String> {
    let member = tag != ROOT;
    let prefix = match (keys.endpoint.hosted(), member) {
        (false, false) => "vs2.".to_owned(),
        (false, true) => "vd2.".to_owned(),
        (true, false) => format!("vsh2.{}.", keys.endpoint.authority()),
        (true, true) => format!("vdh2.{}.", keys.endpoint.authority()),
    };
    let mut prefix = format!("{}{}.", prefix, keys.id);
    if member {
        prefix.push_str(&B64::encode_string(&tag));
        prefix.push('.');
    }
    encode_secret(prefix, seed)
}
pub(super) fn derive(key: &str) -> Result<Keys, String> {
    let Some((kind, rest)) = key.split_once('.') else {
        return Err(invalid());
    };
    let (rest, secret) = rest.rsplit_once('.').ok_or_else(invalid)?;
    let seed = decode::<32>(secret)?;
    let (rest, tag) = if role(key) == Role::Member {
        let (before, tag) = rest.rsplit_once('.').ok_or_else(invalid)?;
        let tag = *decode::<16>(tag)?;
        if tag == ROOT {
            return Err(invalid());
        }
        (before, tag)
    } else {
        (rest, ROOT)
    };
    let (endpoint, id) = match kind {
        "vsh2" | "vdh2" => {
            let (authority, id) = rest.rsplit_once('.').ok_or_else(invalid)?;
            let target = Endpoint::parse(authority).ok_or_else(invalid)?;
            if target.authority() != authority {
                return Err(invalid());
            }
            (target, id)
        }
        "vs2" | "vd2" => (Endpoint::cloud(), rest),
        _ => return Err(invalid()),
    };
    decode::<32>(id)?;
    let salt = format!("VeyShell sync v2|https://{}|{id}", endpoint.authority());
    let auth = expand(&salt, &seed, "auth")?;
    let token = encode_secret(String::new(), &auth);
    let auth_hash = Sha256::digest(&auth[..]).into();
    let cipher = cipher(&expand(&salt, &seed, "wrap")?)?;
    Ok(Keys {
        endpoint,
        id: id.into(),
        token,
        cipher,
        device: Some(Access {
            salt,
            tag,
            seed,
            auth_hash,
        }),
    })
}
fn access(keys: &Keys) -> Result<&Access, String> {
    keys.device.as_ref().ok_or_else(invalid)
}
fn owner(keys: &Keys) -> Result<&Access, String> {
    keys.device
        .as_ref()
        .filter(|a| a.tag == ROOT)
        .ok_or_else(invalid)
}
fn member_seed(root: &Access, tag: &Tag) -> Result<Secret, String> {
    if root.tag != ROOT || *tag == ROOT {
        return Err(invalid());
    }
    expand(
        &root.salt,
        &root.seed,
        &format!("device|{}", B64::encode_string(tag)),
    )
}
pub(crate) fn member_code(key: &str, tag: Tag) -> Result<Zeroizing<String>, String> {
    let keys = derive(key)?;
    Ok(code(&keys, tag, &member_seed(owner(&keys)?, &tag)?))
}
pub(crate) fn owner_code(legacy: &str) -> Result<Zeroizing<String>, String> {
    if role(legacy) != Role::Legacy {
        return Err(invalid());
    }
    Ok(code(&Keys::derive(legacy)?, ROOT, &random()?))
}
fn aad(salt: &str, what: &str, tag: &Tag) -> String {
    format!("{salt}|{what}|{}", B64::encode_string(tag))
}
fn book_aad(salt: &str, revision: u64, prefix: &[u8]) -> String {
    format!(
        "{salt}|book|{revision}|{}",
        B64::encode_string(&Sha256::digest(prefix))
    )
}
fn encrypt(c: &Cipher, aad: &str, data: &[u8]) -> Result<Vec<u8>, String> {
    let nonce = random::<24>()?;
    let encrypted = c
        .encrypt(
            &XNonce::from(*nonce),
            Payload {
                msg: data,
                aad: aad.as_bytes(),
            },
        )
        .map_err(|_| invalid())?;
    Ok([&nonce[..], &encrypted].concat())
}
fn decrypt(c: &Cipher, aad: &str, bytes: &[u8]) -> Result<Zeroizing<Vec<u8>>, String> {
    if bytes.len() < 40 {
        return Err(invalid());
    }
    let nonce: [u8; 24] = bytes[..24].try_into().map_err(|_| invalid())?;
    c.decrypt(
        &XNonce::from(nonce),
        Payload {
            msg: &bytes[24..],
            aad: aad.as_bytes(),
        },
    )
    .map(Zeroizing::new)
    .map_err(|_| invalid())
}
fn check_label(label: &str) -> Result<(), String> {
    if label.is_empty() || label.trim() != label || label.len() > 64 || !valid_text(label, 64) {
        return Err(tr!("Проверьте имя устройства. Максимум 64 байта UTF-8.").into());
    }
    Ok(())
}
fn acl(keys: &Keys, devices: &[Device]) -> Result<(Vec<u8>, Secret), String> {
    let root = owner(keys)?;
    if devices.len() >= MAX {
        return Err(invalid());
    }
    let label_key = cipher(&expand(&root.salt, &root.seed, "label")?)?;
    let content = random::<32>()?;
    let mut prefix = b"VSD2".to_vec();
    prefix.push((devices.len() + 1) as u8);
    let mut tags = HashSet::new();
    for (tag, label) in
        std::iter::once((ROOT, "Owner")).chain(devices.iter().map(|d| (d.tag, d.label.as_str())))
    {
        check_label(label)?;
        if !tags.insert(tag) {
            return Err(invalid());
        }
        let seed = if tag == ROOT {
            root.seed.clone()
        } else {
            member_seed(root, &tag)?
        };
        let auth = expand(&root.salt, &seed, "auth")?;
        let wrap = cipher(&expand(&root.salt, &seed, "wrap")?)?;
        let mut padded = Zeroizing::new([0; 64]);
        padded[..label.len()].copy_from_slice(label.as_bytes());
        prefix.extend_from_slice(&tag);
        prefix.extend_from_slice(&Sha256::digest(&auth[..]));
        prefix.extend(encrypt(
            &wrap,
            &aad(&root.salt, "wrap", &tag),
            &content[..],
        )?);
        prefix.extend(encrypt(
            &label_key,
            &aad(&root.salt, "label", &tag),
            &padded[..],
        )?);
    }
    Ok((prefix, content))
}
pub(super) struct Snapshot {
    pub(super) rows: (Vec<Profile>, bool),
    prefix: Vec<u8>,
    content: Secret,
    devices: Vec<Device>,
}
pub(super) fn open(keys: &Keys, blob: &[u8], version: u64) -> Result<Snapshot, String> {
    let a = access(keys)?;
    if !(1..=MAX_REV).contains(&version) || blob.len() > MAX_BLOB || !blob.starts_with(b"VSD2") {
        return Err(invalid());
    }
    let n = usize::from(*blob.get(4).ok_or_else(invalid)?);
    let offset = 5 + n * RECORD;
    if !(1..=MAX).contains(&n) || blob.len() < offset + 40 {
        return Err(invalid());
    }
    let (prefix, body) = blob.split_at(offset);
    let mut tags = HashSet::new();
    let mut hashes = HashSet::new();
    let mut content = None;
    let mut devices = vec![];
    let label_key = if a.tag == ROOT {
        Some(cipher(&expand(&a.salt, &a.seed, "label")?)?)
    } else {
        None
    };
    for (i, r) in prefix[5..].chunks_exact(RECORD).enumerate() {
        let tag: Tag = r[..16].try_into().map_err(|_| invalid())?;
        if (tag == ROOT) != (i == 0) || !tags.insert(tag) || !hashes.insert(&r[16..48]) {
            return Err(invalid());
        }
        if a.tag == tag {
            if r[16..48] != a.auth_hash {
                return Err(invalid());
            }
            let raw = decrypt(&keys.cipher, &aad(&a.salt, "wrap", &tag), &r[48..120])?;
            let mut k = Zeroizing::new([0; 32]);
            k.copy_from_slice(&raw);
            content = Some(k);
        }
        if let Some(label_key) = label_key.as_ref() {
            let plain = decrypt(label_key, &aad(&a.salt, "label", &tag), &r[120..])?;
            let label = std::str::from_utf8(&plain)
                .map_err(|_| invalid())?
                .trim_end_matches('\0');
            check_label(label)?;
            if tag != ROOT {
                devices.push(Device {
                    tag,
                    label: label.to_owned(),
                });
            } else if label != "Owner" {
                return Err(invalid());
            }
        }
    }
    let content = content.ok_or_else(invalid)?;
    let plain = decrypt(
        &cipher(&content)?,
        &book_aad(&a.salt, version, prefix),
        body,
    )?;
    Ok(Snapshot {
        rows: Keys::decode_book(&plain)?,
        prefix: prefix.to_vec(),
        content,
        devices,
    })
}
fn seal(
    keys: &Keys,
    mut prefix: Vec<u8>,
    content: &Secret,
    version: u64,
    hosts: &[Profile],
    secrets: bool,
) -> Result<Vec<u8>, String> {
    if !(1..=MAX_REV).contains(&version) {
        return Err(conflict());
    }
    let plain = Keys::encode_book(hosts, secrets)?;
    if prefix.len() + plain.len() + 40 > MAX_BLOB {
        return Err(too_large());
    }
    let aad = book_aad(&access(keys)?.salt, version, &prefix);
    prefix.extend(encrypt(&cipher(content)?, &aad, &plain)?);
    Ok(prefix)
}
fn fetch(keys: &Keys, expected: u64) -> Result<Snapshot, String> {
    let (revision, blob) = exchange(keys, Request::Get)?;
    if revision != expected {
        return Err(conflict());
    }
    open(keys, &blob, revision)
}
pub(super) fn update(
    keys: &Keys,
    expected: u64,
    hosts: &[Profile],
    secrets: bool,
) -> Result<u64, String> {
    let snap = fetch(keys, expected)?;
    let body = seal(
        keys,
        snap.prefix,
        &snap.content,
        expected + 1,
        hosts,
        secrets,
    )?;
    exchange(keys, Request::Put(expected, &body, None)).map(|r| r.0)
}
pub(crate) fn list(key: &str, minimum: u64) -> Result<(u64, Vec<Device>), String> {
    let keys = derive(key)?;
    owner(&keys)?;
    let (version, blob) = exchange(&keys, Request::Get)?;
    if version < minimum {
        return Err(conflict());
    }
    Ok((version, open(&keys, &blob, version)?.devices))
}
pub(crate) enum Change {
    Add(String),
    Revoke(Tag),
}
pub(crate) fn change(
    key: &str,
    expected: u64,
    action: Change,
) -> Result<(u64, Vec<Device>), String> {
    let keys = derive(key)?;
    owner(&keys)?;
    if !(1..MAX_REV).contains(&expected) {
        return Err(conflict());
    }
    let Snapshot {
        rows: (rows, secrets),
        mut devices,
        ..
    } = fetch(&keys, expected)?;
    match action {
        Change::Add(label) => {
            check_label(&label)?;
            if devices
                .iter()
                .any(|d| d.label.to_lowercase() == label.to_lowercase())
                || label.eq_ignore_ascii_case("owner")
            {
                return Err(tr!("Устройство с таким именем уже есть.").into());
            }
            devices.push(Device {
                tag: *random()?,
                label,
            });
        }
        Change::Revoke(tag) => {
            let i = devices
                .iter()
                .position(|d| d.tag == tag)
                .ok_or_else(conflict)?;
            devices.remove(i);
        }
    }
    let (prefix, content) = acl(&keys, &devices)?;
    let body = seal(&keys, prefix, &content, expected + 1, &rows, secrets)?;
    let (revision, _) = exchange(&keys, Request::Put(expected, &body, None))?;
    Ok((revision, devices))
}
pub(crate) fn migrate(legacy: &str, new_key: &str, expected: u64) -> Result<u64, String> {
    if !(1..MAX_REV).contains(&expected) || role(legacy) != Role::Legacy {
        return Err(conflict());
    }
    let old = Keys::derive(legacy)?;
    let new = derive(new_key)?;
    if old.endpoint != new.endpoint || old.id != new.id {
        return Err(invalid());
    }
    let (version, rows, secrets) = get(legacy)?;
    if version != expected {
        return Err(conflict());
    }
    let (prefix, content) = acl(&new, &[])?;
    let body = seal(&new, prefix, &content, expected + 1, &rows, secrets)?;
    exchange_on(&old, Request::Put(expected, &body, None), true).map(|r| r.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> (Keys, Zeroizing<String>, Zeroizing<String>) {
        let legacy = Keys::derive(&format!("vs1.{}", "A".repeat(43))).unwrap();
        let k = Keys {
            id: B64::encode_string(&[1; 32]),
            ..legacy
        };
        let root = code(&k, ROOT, &Zeroizing::new([2; 32]));
        let member = member_code(&root, [3; 16]).unwrap();
        (derive(&root).unwrap(), root, member)
    }
    fn book() -> Vec<Profile> {
        vec![Profile {
            id: "a".into(),
            name: "Test".into(),
            group: "Lab".into(),
            host: "demo.invalid".into(),
            user: "demo".into(),
            port: 22,
            credentials: None,
        }]
    }
    #[test]
    fn device_access_and_rotation() {
        let (keys, root, member) = fixture();
        let device = derive(&member).unwrap();
        let devices = [Device {
            tag: [3; 16],
            label: "Office".into(),
        }];
        let (prefix, secret) = acl(&keys, &devices).unwrap();
        let body = seal(&keys, prefix, &secret, 2, &book(), false).unwrap();
        // Interop fixture shared with portable/test. Fixed test credentials only.
        let sample=B64::decode_vec("VlNEMgIAAAAAAAAAAAAAAAAAAAAArTXrxqDw_pTNyimDTbJeEuUtnOPeTOefAfAx5oYWQc9bYEhmycvUQW8-nWAasEfwylbIjNYp2_HY_uABx6XBspEAzA19vdG_9EZwCkMqKZ7Yb9_qrX02Feu5GTvfvYOg0jz-yACQzvvL2NhLha7gfYGZWA_V68oi-e_7xiWmCN3F5YOvyQ5KfGD03zC2gROpGg1bxcNeam50_FsRIVTaolxChwiWntdr4hI-5jsnx37PkrwkiYfG8TX9VxCOoRXOzFgXam4c4w-l4RZt9y8dNgMDAwMDAwMDAwMDAwMDAwM061AuELhENYtCziha0eaFKCxrCNMmZt7MTl8M203r-Qnom2Jqp7lbkpUivMzHg2fTzAObmrbYPoDv2b19gRnukau6WvG8ni6hKvToSaFJjSm78jv5dWG-XSnxQKsR0CxHmowXfkjEANh1C9yHQGo6iUw-6MGwEsXio1fWDXi7-Z7cXzZyLvmMzq2RC259q5LRw9ChUzkyn8MVXOV3zLDRBFmmGmuONNRkdq-6b3l4ZtbuM5czvrN6uNdfYYoMXmr3iK6DMoeg6zZ45vC3DRyOxuR-cJvs4iiZK_mHzCIt1BzdByrTHeq4aIk2jiaDRd2TzEFM6B-tHkXeV7L-Rx1OvsgtiJmng8yB8F_PLPgigOVupqw4koiwHs9aiyV__zwxhpv9eh_e-el1abgAjVeohZTmGpG9ChRZQxMtLk1q4FC9IirVq3KIBGCXwqlKVfPW05HE9ekncZMQd9YUsxyDHTeI").unwrap();
        assert!(open(&device, &sample, 2).unwrap().rows.0 == book());
        assert_eq!(open(&keys, &sample, 2).unwrap().devices[0].label, "Office");
        assert_eq!(open(&keys, &body, 2).unwrap().devices[0].label, "Office");
        assert!(open(&device, &body, 2).unwrap().rows.0 == book());
        assert!(member_code(&member, [4; 16]).is_err());
        assert!(member_code(&root, ROOT).is_err());
        assert!(acl(&device, &[]).is_err());
        assert!(open(&keys, &body, 3).is_err());
        let (new_prefix, new_key) = acl(&keys, &[]).unwrap();
        assert_ne!(&secret[..], &new_key[..]);
        let next = seal(&keys, new_prefix, &new_key, 3, &book(), false).unwrap();
        assert!(open(&keys, &next, 3).is_ok());
        assert!(open(&device, &next, 3).is_err());
        for pos in [0, 4, 10, 40, 120, 255, 350, body.len() - 1] {
            let mut changed = body.clone();
            changed[pos] ^= 1;
            assert!(open(&keys, &changed, 2).is_err());
            assert!(open(&device, &changed, 2).is_err());
        }
    }

    #[test]
    fn private_vault_keeps_surviving_device_access() {
        let legacy = format!("vsh1.sync.example.org:8443.{}", "A".repeat(43));
        let root = owner_code(&legacy).unwrap();
        let k = derive(&root).unwrap();
        assert_eq!(k.id, vault_id(&legacy).unwrap());
        let lost = member_code(&root, [6; 16]).unwrap();
        let ok = member_code(&root, [7; 16]).unwrap();
        let keep = derive(&ok).unwrap();
        assert_eq!(
            private_host(&ok).unwrap().as_deref(),
            Some("sync.example.org:8443")
        );
        assert!(ok.starts_with("vdh2."));
        assert!(root.starts_with("vsh2."));
        assert!(owner_code(&ok).is_err());
        let devices = [
            Device {
                tag: [6; 16],
                label: "Old".into(),
            },
            Device {
                tag: [7; 16],
                label: "Keep".into(),
            },
        ];
        let mut data = book();
        data[0].credentials = Some(Credentials {
            password: "test".into(),
            passphrase: String::new(),
            private_key: String::new(),
        });
        let (prefix, secret) = acl(&k, &devices).unwrap();
        let v2 = seal(&k, prefix, &secret, 2, &data, true).unwrap();
        assert!(open(&derive(&lost).unwrap(), &v2, 2).is_ok());
        let before = open(&keep, &v2, 2).unwrap();
        let (prefix, secret) = acl(&k, &devices[1..]).unwrap();
        let v3 = seal(&k, prefix, &secret, 3, &data, true).unwrap();
        let after = open(&keep, &v3, 3).unwrap();
        assert!(after.rows.0 == data && after.rows.1);
        assert!(open(&derive(&lost).unwrap(), &v3, 3).is_err());
        assert_ne!(&before.content[..], &after.content[..]);
        assert!(
            open(
                &derive(&ok.replace("sync.example.org", "demo.example.org")).unwrap(),
                &v3,
                3
            )
            .is_err()
        );
        let v4 = seal(&keep, after.prefix.clone(), &after.content, 4, &data, true).unwrap();
        assert!(v4.starts_with(&after.prefix));
        assert!(open(&k, &v4, 4).unwrap().rows.0 == data);
    }
    #[test]
    fn reject_invalid_identifiers_and_labels() {
        let (_, root, member) = fixture();
        for code in [
            member.replacen("vd2.", "vs2.", 1),
            member.replace(&B64::encode_string(&[3; 16]), &B64::encode_string(&ROOT)),
            format!("{}=", root.as_str()),
            root.replacen("vs2.", "vsh2.veyshell.tech.", 1),
        ] {
            assert!(Keys::derive(&code).is_err());
        }
        for label in [
            "",
            "a\nb",
            " a",
            "a ",
            "a\u{202e}b",
            "a\0b",
            &"x".repeat(65),
        ] {
            assert!(check_label(label).is_err());
        }
        assert!(check_label(&"x".repeat(64)).is_ok());
    }
}
