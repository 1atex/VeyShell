//! VeyShell sync v1 and v2. Keep the wire format aligned with portable/lib/vault.dart.
//! Only the explicit profile whitelist crosses the encrypted boundary.
use base64ct::{Base64UrlUnpadded as B64, Encoding};
use chacha20poly1305::{
    KeyInit, XChaCha20Poly1305, XNonce,
    aead::{Aead, Payload},
};
use hkdf::Hkdf;
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use std::{collections::HashSet, ffi::c_void, ptr::null_mut, time::Instant};
use veyra_i18n::tr;
use windows::{
    Win32::Networking::WinHttp::*,
    core::{HRESULT, HSTRING, w},
};
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

pub(crate) mod devices;
mod endpoint;
use endpoint::Endpoint;
pub(crate) use endpoint::Setup;

const DOMAIN: &str = "VeyShell sync v1";
const MAX_BLOB: usize = 1 << 20;
const MAX_REV: u64 = 9_999_999_999_999_999; // 16 decimal digits on portable clients

#[derive(Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Credentials {
    pub password: String,
    pub private_key: String,
    pub passphrase: String,
}

impl Drop for Credentials {
    fn drop(&mut self) {
        self.password.zeroize();
        self.private_key.zeroize();
        self.passphrase.zeroize();
    }
}
impl ZeroizeOnDrop for Credentials {}

// Missing credentials means v1. A JSON null must never stand in for either
// the absent field or a complete, explicitly requested v2 credentials object.
fn present<'de, D: serde::Deserializer<'de>>(input: D) -> Result<Option<Credentials>, D::Error> {
    Credentials::deserialize(input).map(Some)
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub id: String,
    pub name: String,
    pub host: String,
    pub user: String,
    pub port: u16,
    pub group: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub credentials: Option<Credentials>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Book<T> {
    schema: u8,
    hosts: T,
}

fn invalid() -> String {
    tr!("Не удалось проверить данные синхронизации.").into()
}
fn too_large() -> String {
    tr!("Превышен лимит хранилища.").into()
}
fn offline() -> String {
    tr!("Сервер синхронизации недоступен. Повторите позже.").into()
}
fn conflict() -> String {
    tr!("Версия на сервере изменилась. Сверьте списки перед заменой.").into()
}

fn valid_text(s: &str, max: usize) -> bool {
    s.encode_utf16().count() <= max
        && !s.chars().any(|c| {
            c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
}

pub(crate) fn validate(hosts: &[Profile]) -> Result<(), String> {
    if hosts.len() > 4096 {
        return Err(too_large());
    }
    let mut ids = HashSet::new();
    let mut names = HashSet::new();
    for p in hosts {
        if let Some(c) = &p.credentials {
            if c.password.len() > 2560 || c.passphrase.len() > 2560 || c.private_key.len() > 65536 {
                return Err(too_large());
            }
            if c.password.contains('\0')
                || c.passphrase.contains('\0')
                || (c.private_key.is_empty() && !c.passphrase.is_empty())
            {
                return Err(invalid());
            }
            if !c.private_key.is_empty() {
                crate::auth::sync_secrets::parse_key(c)?;
            }
        }
        if !(1..=64).contains(&p.id.len())
            || !p
                .id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
            || !(1..=253).contains(&p.host.len())
            || !p
                .host
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b".:_-".contains(&c))
            || p.port == 0
            || p.name
                .trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}')
                .is_empty()
            || !valid_text(&p.name, 80)
            || !valid_text(&p.group, 256)
            || p.user.is_empty()
            || p.user
                .contains(|c: char| c.is_whitespace() || c == '\u{feff}')
            || !valid_text(&p.user, 128)
            || !ids.insert(&p.id)
            || !names.insert((p.group.to_lowercase(), p.name.to_lowercase()))
        {
            return Err(tr!(
                "Проверьте имена, адреса и логины серверов. Уберите повторы в группах."
            )
            .into());
        }
    }
    Ok(())
}

pub(crate) fn new_key(setup: Option<&Setup>) -> Zeroizing<String> {
    let mut raw = Zeroizing::new([0u8; 32]);
    getrandom::fill(&mut raw[..]).expect("OS RNG unavailable");
    let mut key = Zeroizing::new(match setup {
        Some(s) => format!("vsh1.{}.", s.authority()),
        None => "vs1.".to_owned(),
    });
    let mut encoded = Zeroizing::new([0u8; 43]);
    key.push_str(B64::encode(&raw[..], &mut encoded[..]).expect("32-byte base64url"));
    key
}

pub fn new_id() -> String {
    let mut id = [0; 16];
    getrandom::fill(&mut id).expect("OS RNG unavailable");
    B64::encode_string(&id)
}

struct Keys {
    endpoint: Endpoint,
    id: String,
    token: Zeroizing<String>,
    cipher: XChaCha20Poly1305,
    device: Option<devices::Access>,
}

impl Keys {
    fn derive(key: &str) -> Result<Self, String> {
        if devices::role(key) != devices::Role::Legacy {
            return devices::derive(key);
        }
        let bad_key = || tr!("Проверьте ключ восстановления.").to_string();
        let (endpoint, code) = endpoint::split_key(key)
            .filter(|(_, s)| s.len() == 43)
            .ok_or_else(bad_key)?;
        let mut master = Zeroizing::new([0u8; 32]);
        // Base64ct rejects padding and non-canonical trailing bits.
        if B64::decode(code, &mut master[..])
            .map_err(|_| bad_key())?
            .len()
            != 32
        {
            return Err(bad_key());
        }
        let kdf = Hkdf::<Sha256>::new(Some(endpoint.salt().as_bytes()), &master[..]);
        drop(master);
        let mut raw = Zeroizing::new([0u8; 32]);
        kdf.expand(b"id", &mut raw[..]).map_err(|_| invalid())?;
        let id = B64::encode_string(&raw[..]);
        kdf.expand(b"auth", &mut raw[..]).map_err(|_| invalid())?;
        let token = Zeroizing::new(B64::encode_string(&raw[..]));
        kdf.expand(b"content", &mut raw[..])
            .map_err(|_| invalid())?;
        let cipher = XChaCha20Poly1305::new_from_slice(&raw[..]).map_err(|_| invalid())?;
        Ok(Self {
            endpoint,
            id,
            token,
            cipher,
            device: None,
        })
    }

    fn aad(&self, revision: u64) -> String {
        format!("{DOMAIN}|{}|{revision}", self.id)
    }

    fn seal(
        &self,
        hosts: &[Profile],
        revision: u64,
        nonce: [u8; 24],
        include_secrets: bool,
    ) -> Result<Vec<u8>, String> {
        let plain = Self::encode_book(hosts, include_secrets)?;
        let ciphertext = self
            .cipher
            .encrypt(
                &XNonce::from(nonce),
                Payload {
                    msg: &plain,
                    aad: self.aad(revision).as_bytes(),
                },
            )
            .map_err(|_| invalid())?;
        Ok([nonce.as_slice(), &ciphertext].concat())
    }

    fn encode_book(hosts: &[Profile], include_secrets: bool) -> Result<Zeroizing<Vec<u8>>, String> {
        if hosts
            .iter()
            .any(|p| p.credentials.is_some() != include_secrets)
        {
            return Err(invalid());
        }
        validate(hosts)?;
        // Never reallocate the serialized secret-bearing buffer. A fixed-size
        // writer also stops oversized books before they can exhaust memory.
        let mut plain = Zeroizing::new(vec![0u8; MAX_BLOB - 40]);
        let mut writer = std::io::Cursor::new(&mut plain[..]);
        let schema = if include_secrets { 2 } else { 1 };
        serde_json::to_writer(&mut writer, &Book { schema, hosts }).map_err(|_| too_large())?;
        let len = writer.position() as usize;
        plain.truncate(len);
        Ok(plain)
    }
    fn open(&self, blob: &[u8], revision: u64) -> Result<(Vec<Profile>, bool), String> {
        if !(40..=MAX_BLOB).contains(&blob.len()) || !(1..=MAX_REV).contains(&revision) {
            return Err(invalid());
        }
        let nonce: [u8; 24] = blob[..24].try_into().map_err(|_| invalid())?;
        let plain = Zeroizing::new(
            self.cipher
                .decrypt(
                    &XNonce::from(nonce),
                    Payload {
                        msg: &blob[24..],
                        aad: self.aad(revision).as_bytes(),
                    },
                )
                .map_err(|_| invalid())?,
        );
        Self::decode_book(&plain)
    }
    fn decode_book(plain: &[u8]) -> Result<(Vec<Profile>, bool), String> {
        let book: Book<Vec<Profile>> = serde_json::from_slice(plain).map_err(|_| invalid())?;
        let secrets = book.schema == 2;
        if !matches!(book.schema, 1 | 2)
            || book
                .hosts
                .iter()
                .any(|p| p.credentials.is_some() != secrets)
        {
            return Err(invalid());
        }
        validate(&book.hosts)?;
        Ok((book.hosts, secrets))
    }
}

pub fn vault_id(key: &str) -> Result<String, String> {
    Ok(Keys::derive(key)?.id)
}

pub(crate) fn private_host(key: &str) -> Result<Option<String>, String> {
    let target = Keys::derive(key)?.endpoint;
    Ok(target.hosted().then(|| target.authority()))
}

pub fn get(key: &str) -> Result<(u64, Vec<Profile>, bool), String> {
    let keys = Keys::derive(key)?;
    let (version, blob) = exchange(&keys, Request::Get)?;
    let (hosts, secrets) = if keys.device.is_some() {
        devices::open(&keys, &blob, version)?.rows
    } else {
        keys.open(&blob, version)?
    };
    Ok((version, hosts, secrets))
}

pub fn put(
    key: &str,
    expected: u64,
    hosts: &[Profile],
    include_secrets: bool,
    setup: Option<&Setup>,
) -> Result<u64, String> {
    if expected >= MAX_REV {
        return Err(conflict());
    }
    let keys = Keys::derive(key)?;
    if keys.device.is_some() {
        if setup.is_some() || expected == 0 {
            return Err(invalid());
        }
        return devices::update(&keys, expected, hosts, include_secrets);
    }
    let mut nonce = [0u8; 24];
    getrandom::fill(&mut nonce).map_err(|_| invalid())?;
    let body = keys.seal(hosts, expected + 1, nonce, include_secrets)?;
    let (version, _) = exchange(&keys, Request::Put(expected, &body, setup))?;
    Ok(version)
}

pub fn delete(key: &str, expected: u64) -> Result<(), String> {
    if !(1..=MAX_REV).contains(&expected) {
        return Err(conflict());
    }
    if devices::role(key) == devices::Role::Member {
        return Err(invalid());
    }
    exchange(&Keys::derive(key)?, Request::Delete(expected))?;
    Ok(())
}

enum Request<'a> {
    Get,
    Put(u64, &'a [u8], Option<&'a Setup>),
    Delete(u64),
}

struct Handle(*mut c_void);
impl Handle {
    fn new(raw: *mut c_void) -> Result<Self, String> {
        if raw.is_null() {
            Err(offline())
        } else {
            Ok(Self(raw))
        }
    }

    fn revision(&self) -> Result<u64, String> {
        let mut tag = [0u16; 20];
        let mut index = 0u32;
        let mut size = size_of_val(&tag) as u32;
        // WinHTTP counts bytes and excludes the terminator on successful reads.
        unsafe {
            WinHttpQueryHeaders(
                self.0,
                WINHTTP_QUERY_ETAG,
                None,
                Some(tag.as_mut_ptr().cast()),
                &mut size,
                &mut index,
            )
            .map_err(|_| invalid())?;
            if size > 36 || !size.is_multiple_of(2) {
                return Err(invalid());
            }
            let value = String::from_utf16(&tag[..size as usize / 2]).map_err(|_| invalid())?;
            size = size_of_val(&tag) as u32;
            match WinHttpQueryHeaders(
                self.0,
                WINHTTP_QUERY_ETAG,
                None,
                Some(tag.as_mut_ptr().cast()),
                &mut size,
                &mut index,
            ) {
                Err(e) if e.code() == HRESULT::from_win32(ERROR_WINHTTP_HEADER_NOT_FOUND) => {
                    parse_etag(&value)
                }
                _ => Err(invalid()),
            }
        }
    }
}
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}

fn parse_etag(tag: &str) -> Result<u64, String> {
    let digits = tag
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .ok_or_else(invalid)?;
    if !(1..=16).contains(&digits.len())
        || digits.starts_with('0')
        || !digits.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(invalid());
    }
    digits.parse().map_err(|_| invalid())
}

fn request_headers(keys: &Keys, call: &Request<'_>) -> Result<Zeroizing<Vec<u16>>, String> {
    let mut headers = Zeroizing::new(Vec::<u16>::with_capacity(320));
    headers.extend("Cache-Control: no-store\r\nAuthorization: Bearer ".encode_utf16());
    headers.extend(keys.token.encode_utf16());
    headers.extend("\r\n".encode_utf16());
    match *call {
        Request::Get => {}
        Request::Put(0, _, setup) => {
            headers.extend("If-None-Match: *\r\n".encode_utf16());
            match setup {
                Some(s) if s.endpoint == keys.endpoint => {
                    headers.extend("X-VeyShell-Create: ".encode_utf16());
                    headers.extend(s.token.encode_utf16());
                    headers.extend("\r\n".encode_utf16());
                }
                None if !keys.endpoint.hosted() => {}
                _ => return Err(tr!("Проверьте адрес и токен создания хранилища.").into()),
            }
        }
        Request::Put(_, _, Some(_)) => return Err(invalid()),
        Request::Put(v, _, None) | Request::Delete(v) => {
            headers.extend(format!("If-Match: \"{v}\"\r\n").encode_utf16())
        }
    }
    Ok(headers)
}

fn exchange(keys: &Keys, call: Request<'_>) -> Result<(u64, Vec<u8>), String> {
    exchange_on(keys, call, keys.device.is_some())
}
fn exchange_on(keys: &Keys, call: Request<'_>, v2: bool) -> Result<(u64, Vec<u8>), String> {
    let mut headers = request_headers(keys, &call)?;
    let (method, body, want) = match call {
        Request::Get => (w!("GET"), None, 200),
        Request::Put(v, data, _) => {
            headers.extend("Content-Type: application/octet-stream\r\n".encode_utf16());
            (w!("PUT"), Some(data), if v == 0 { 201 } else { 200 })
        }
        Request::Delete(_) => (w!("DELETE"), None, 204),
    };
    let started = Instant::now();
    let (req, _conn, _session, status) = send(
        &keys.endpoint,
        method,
        &format!("/sync/v{}/vault/{}", if v2 { 2 } else { 1 }, keys.id),
        headers,
        body,
    )?;
    match status {
        401 | 403 | 404 if matches!(call, Request::Put(0, _, Some(_))) => {
            return Err(tr!("Проверьте адрес и токен создания хранилища.").into());
        }
        401 | 403 | 404 if v2 => {
            return Err(tr!(
                "Доступ отозван или хранилище недоступно. Запросите новый код у владельца."
            )
            .into());
        }
        401 | 404 => return Err(tr!("Хранилище не найдено. Проверьте ключ.").into()),
        412 => return Err(conflict()),
        413 => return Err(too_large()),
        429 => {
            return Err(
                tr!("Достигнут лимит создания хранилищ. Повторите отправку через час.").into(),
            );
        }
        _ if status != want => return Err(offline()),
        204 => return Ok((0, Vec::new())),
        _ => {}
    }
    let revision = req.revision()?;
    if let Request::Put(expected, _, _) = call {
        return if revision == expected + 1 {
            Ok((revision, Vec::new()))
        } else {
            Err(conflict())
        };
    }
    read_response(&req, started, MAX_BLOB).map(|blob| (revision, blob))
}

fn send(
    endpoint: &Endpoint,
    method: windows::core::PCWSTR,
    path: &str,
    headers: Zeroizing<Vec<u16>>,
    body: Option<&[u8]>,
) -> Result<(Handle, Handle, Handle, u32), String> {
    let fail = |_: windows::core::Error| offline();
    // Synchronous handles stay on the worker. WinHTTP validates the certificate
    // and hostname. Never follow redirects, forward credentials, or reuse cookies.
    unsafe {
        let session = Handle::new(WinHttpOpen(
            w!("VeyShell"),
            WINHTTP_ACCESS_TYPE_NO_PROXY,
            None,
            None,
            0,
        ))?;
        WinHttpSetTimeouts(session.0, 5000, 7000, 10000, 15000).map_err(fail)?;
        let tls = WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2 | WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_3;
        WinHttpSetOption(
            Some(session.0),
            WINHTTP_OPTION_SECURE_PROTOCOLS,
            Some(&tls.to_ne_bytes()),
        )
        .or_else(|_| {
            WinHttpSetOption(
                Some(session.0),
                WINHTTP_OPTION_SECURE_PROTOCOLS,
                Some(&WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2.to_ne_bytes()),
            )
        })
        .map_err(fail)?;
        let host = HSTRING::from(endpoint.host.as_str());
        let conn = Handle::new(WinHttpConnect(session.0, &host, endpoint.port, 0))?;
        let path = HSTRING::from(path);
        let req = Handle::new(WinHttpOpenRequest(
            conn.0,
            method,
            &path,
            None,
            None,
            std::ptr::null(),
            WINHTTP_FLAG_SECURE | WINHTTP_FLAG_REFRESH,
        ))?;
        let disabled =
            WINHTTP_DISABLE_REDIRECTS | WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_AUTHENTICATION;
        WinHttpSetOption(
            Some(req.0),
            WINHTTP_OPTION_DISABLE_FEATURE,
            Some(&disabled.to_ne_bytes()),
        )
        .map_err(fail)?;
        let len = body.map_or(0, |b| b.len() as u32);
        WinHttpSendRequest(
            req.0,
            Some(&headers),
            body.map(|b| b.as_ptr().cast()),
            len,
            len,
            0,
        )
        .map_err(fail)?;
        drop(headers);
        WinHttpReceiveResponse(req.0, null_mut()).map_err(fail)?;
        let mut status = 0u32;
        WinHttpQueryHeaders(
            req.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            None,
            Some((&raw mut status).cast()),
            &mut 4u32,
            null_mut(),
        )
        .map_err(fail)?;
        Ok((req, conn, session, status))
    }
}

fn read_response(req: &Handle, started: Instant, limit: usize) -> Result<Vec<u8>, String> {
    let fail = |_: windows::core::Error| offline();
    unsafe {
        let mut blob = Vec::with_capacity(limit.min(4096));
        let mut chunk = Zeroizing::new([0u8; 8192]);
        loop {
            if started.elapsed().as_secs() >= 35 {
                return Err(offline());
            }
            let mut n = 0u32;
            WinHttpReadData(req.0, chunk.as_mut_ptr().cast(), chunk.len() as u32, &mut n)
                .map_err(fail)?;
            if n == 0 {
                return Ok(blob);
            }
            if blob.len() + n as usize > limit {
                return Err(too_large());
            }
            blob.extend_from_slice(&chunk[..n as usize]);
        }
    }
}

pub(crate) fn account_request(
    action: &str,
    body: &[u8],
) -> Result<(u32, Zeroizing<Vec<u8>>), String> {
    let started = Instant::now();
    let headers = Zeroizing::new(
        "Content-Type: application/json\r\nCache-Control: no-store\r\n"
            .encode_utf16()
            .collect(),
    );
    let (req, _conn, _session, status) = send(
        &Endpoint::cloud(),
        w!("POST"),
        &format!("/account/{action}"),
        headers,
        Some(body),
    )?;
    let data = if status == 200 {
        read_response(&req, started, 4096)?
    } else {
        Vec::new()
    };
    Ok((status, Zeroizing::new(data)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile() -> Profile {
        Profile {
            id: "AAECAwQFBgcICQoLDA0ODw".into(),
            name: "Demo".into(),
            host: "server.example".into(),
            user: "demo".into(),
            port: 22,
            group: "Lab".into(),
            credentials: None,
        }
    }

    #[test]
    #[ignore = "Creates a disposable vault on veyshell.tech. Run manually."]
    fn disposable_vault_round_trip() {
        let key = new_key(None);
        let demo = [profile()];
        let rev = put(&key, 0, &demo, false, None).unwrap();
        let result = std::panic::catch_unwind(|| -> Result<(), String> {
            let (n, cloud, false) = get(&key)? else {
                return Err(invalid());
            };
            assert!(rev == 1 && n == rev && cloud == demo);
            let next = put(&key, rev, &[], true, None)?;
            assert_eq!(next, 2);
            assert_eq!(put(&key, rev, &demo, false, None).unwrap_err(), conflict());
            let (n, cloud, true) = get(&key)? else {
                return Err(invalid());
            };
            assert!(n == next && cloud.is_empty());
            Ok(())
        });
        delete(&key, 2).or_else(|_| delete(&key, 1)).unwrap();
        result.unwrap().unwrap();
        assert!(get(&key).is_err());
    }

    #[test]
    fn portable_fixture_and_authentication() {
        // Shared synthetic fixture from portable/windows-bridge/vault_test.go.
        // Master bytes 00..1f, nonce 00..17, revision 1. No network calls.
        let master: [u8; 32] = std::array::from_fn(|i| i as u8);
        let key = format!("vs1.{}", B64::encode_string(&master));
        let k = Keys::derive(&key).unwrap();
        assert_eq!(k.id, "zJYu_PKdimuNnX0DccPRHJC4zlieMpf_RFXlrkQXt8I");
        assert!(k.token.as_str() == "7FEh8F2TKi_x2f708KLKPfwMQ9eew_eZ6705OG0RKCg");
        let mut data = B64::decode_vec("AAECAwQFBgcICQoLDA0ODxAREhMUFRYX6RHxty6GP6RSr6UZQuyiaBV9vQwowTUwf_ZdlQ8WLIO1c_Z_hWKtB5eO2I3U5mI3xJafVRbavSqWED6f2RlIZuoV4BbIEpFfKcazjIj8gOXLtCXLYgYfNARRst3J6oHahFPZEoggdMiE222ngpf9lJIp7ah5EoDdv71179a9MpjYf6vq3xRyYJy8A-QzraQwO_0").unwrap();
        let expected = [profile()];
        let (cloud, with_secrets) = k.open(&data, 1).unwrap();
        assert!(cloud == expected && !with_secrets);
        assert_eq!(
            k.seal(&expected, 1, std::array::from_fn(|i| i as u8), false)
                .unwrap(),
            data
        );
        assert!(k.open(&data, 2).is_err());
        data[30] ^= 1;
        assert!(k.open(&data, 1).is_err());
        assert!(k.open(&data[..39], 1).is_err());
    }

    #[test]
    fn self_hosted_portable_fixture() {
        let secret = "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8";
        let code = format!("vsh1.sync.example.org:8443.{secret}");
        let keys = Keys::derive(&code).unwrap();
        assert_eq!(keys.endpoint.host, "sync.example.org");
        assert_eq!(keys.endpoint.port, 8443);
        assert_eq!(keys.id, "D0HLjJsJFGSDj6PybO4c7m9GwntWyS1CvEyLKqKgLeM");
        assert!(keys.token.as_str() == "Jybb56jQtTzfpWADa6F1_nbXFIimWTBWO9kLR_-isIc");
        let data = keys.seal(&[profile()], 1, [1; 24], false).unwrap();
        for other in [
            format!("vs1.{secret}"),
            format!("vsh1.sync.example.org.{secret}"),
        ] {
            let other = Keys::derive(&other).unwrap();
            assert_ne!(other.id, keys.id);
            assert!(other.token != keys.token);
            assert!(other.open(&data, 1).is_err());
        }
    }

    #[test]
    fn self_hosted_address_validation_and_pairing() {
        let token = "A".repeat(43);
        let setup = Setup::parse(&format!(" https://Sync.EXAMPLE.org:443#{token} ")).unwrap();
        assert_eq!(setup.authority(), "sync.example.org");
        let key = new_key(Some(&setup));
        assert_eq!(
            private_host(&key).unwrap().as_deref(),
            Some("sync.example.org")
        );
        assert!(!key.contains(&token));
        for host in [
            "http://example.org",
            "user@example.org",
            "example.org/",
            "example.org?",
            "localhost",
            "127.0.0.1",
            "x:1",
            "foo..org",
            "a-.b",
            "-a.b",
            "a.b.",
            "evil.org\\path",
            "a.b:01",
            "a.b:65536",
            "a.b:",
            "a.b:0",
            "a.b:+80",
            "a.b:8:9",
            "a.b\n",
            "a.б",
            "veyshell.tech",
            "VeyShell.tech:80",
            "example.org#x",
            &format!("{}.com", "x".repeat(64)),
            &format!("{}.{}.com", "a".repeat(60), "b".repeat(56)),
        ] {
            assert!(Setup::parse(&format!("{host}#{token}")).is_err());
            assert!(private_host(&format!("vsh1.{host}.{token}")).is_err());
        }
        for host in ["example.org:443", "EXAMPLE.org", "https://example.org"] {
            assert!(private_host(&format!("vsh1.{host}.{token}")).is_err());
        }
        assert!(Setup::parse(&format!("example.org#{}B", "A".repeat(42))).is_err());
        assert!(Setup::parse(&format!("example.org#{token}\r\nX: abc")).is_err());
        let max = Setup::parse(&format!(
            "{}.{}.test:65535#{token}",
            "a".repeat(60),
            "b".repeat(54)
        ))
        .unwrap();
        let max_key = new_key(Some(&max));
        assert_eq!(max_key.len(), 175);
        let payload = format!("veyshell:link:{}", max_key.as_str());
        let qr =
            qrcode::QrCode::with_error_correction_level(payload.as_bytes(), qrcode::EcLevel::M)
                .unwrap();
        assert!((qr.width() + 8) * 3 <= 244);
    }

    #[test]
    fn self_hosted_creation_header_never_leaves_its_destination() {
        let token = "A".repeat(43);
        let setup = Setup::parse(&format!("sync.example.org#{token}")).unwrap();
        let keys = Keys::derive(&new_key(Some(&setup))).unwrap();
        let other = Setup::parse(&format!("sync.example.org:123#{token}")).unwrap();
        let cloud = Keys::derive(&new_key(None)).unwrap();
        let initial = Request::Put(0, &[], Some(&setup));
        let headers = request_headers(&keys, &initial).unwrap();
        let text = String::from_utf16(&headers).unwrap();
        assert!(text.contains(&format!(
            "If-None-Match: *\r\nX-VeyShell-Create: {token}\r\n"
        )));
        assert!(request_headers(&keys, &Request::Put(0, &[], Some(&other))).is_err());
        assert!(request_headers(&keys, &Request::Put(0, &[], None)).is_err());
        assert!(request_headers(&cloud, &initial).is_err());
        assert!(request_headers(&keys, &Request::Put(1, &[], Some(&setup))).is_err());
        for call in [Request::Get, Request::Delete(1), Request::Put(1, &[], None)] {
            let headers = request_headers(&keys, &call).unwrap();
            assert!(
                !String::from_utf16(&headers)
                    .unwrap()
                    .contains("X-VeyShell-Create")
            );
        }
    }

    #[test]
    fn secret_schema_requires_explicit_opt_in_even_for_empty_lists() {
        let k = Keys::derive(&new_key(None)).unwrap();
        let mut row = profile();
        let mut c = Credentials::default();
        c.password = "synthetic-only 🔑".into();
        assert!(k.seal(&[row.clone()], 1, [1; 24], true).is_err());
        row.credentials = Some(c);
        let hosts = [row];
        assert!(k.seal(&hosts, 1, [2; 24], false).is_err());
        let blob = k.seal(&hosts, 1, [3; 24], true).unwrap();
        let (decoded, enabled) = k.open(&blob, 1).unwrap();
        assert!(enabled && decoded == hosts);
        let empty = k.seal(&[], 2, [4; 24], true).unwrap();
        let (decoded, enabled) = k.open(&empty, 2).unwrap();
        assert!(enabled && decoded.is_empty());
        let mut value = serde_json::to_value(profile()).unwrap();
        value["credentials"] = serde_json::Value::Null;
        assert!(serde_json::from_value::<Profile>(value).is_err());
        let value = serde_json::to_value(&hosts[0]).unwrap();
        assert!(value["credentials"].get("privateKey").is_some());
        assert!(value["credentials"].get("private_key").is_none());
    }

    #[test]
    fn strict_codes_and_versions() {
        let code = new_key(None);
        assert_eq!(code.len(), 47);
        assert_eq!(vault_id(&code).unwrap().len(), 43);
        assert_eq!(new_id().len(), 22);
        assert!(vault_id("vs1.invalid").is_err());
        assert!(vault_id(&format!("vs1.{}B", "A".repeat(42))).is_err());
        assert_eq!(parse_etag("\"1\"").unwrap(), 1);
        for value in [
            "1",
            "\"0\"",
            "\"01\"",
            "\"+2\"",
            "W/\"3\"",
            "\"4\", \"5\"",
            "\"10000000000000000\"",
        ] {
            assert!(parse_etag(value).is_err());
        }
    }

    #[test]
    fn profiles_match_portable_limits() {
        assert!(validate(&[]).is_ok());
        let mut other = profile();
        other.id = new_id();
        other.name = "demo".into();
        other.group = "LAB".into();
        assert!(validate(&[profile(), other.clone()]).is_err());
        other.name = "🦀".repeat(40);
        assert!(validate(&[profile(), other.clone()]).is_ok());
        other.name.push('x');
        assert!(validate(&[other]).is_err());
        assert!(validate(&[profile(), profile()]).is_err());
        for host in ["", "a/b", "one\ntwo", "https://server.example"] {
            assert!(
                validate(&[Profile {
                    host: host.into(),
                    ..profile()
                }])
                .is_err()
            );
        }
        let mut value = serde_json::to_value(profile()).unwrap();
        value["password"] = serde_json::Value::Null;
        assert!(serde_json::from_value::<Profile>(value).is_err());
    }
}
