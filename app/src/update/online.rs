use super::{CURRENT, verify, version};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    ffi::c_void, fs, io::Write, os::windows::process::CommandExt, process::Command, ptr::null_mut,
    time::Instant,
};
use veyra_i18n::tr;
use windows::{
    Win32::Networking::WinHttp::*,
    core::{HSTRING, w},
};

mod install;
pub(crate) use install::{Prepared, finish_restart};

#[derive(Deserialize)]
struct Artifact {
    url: String,
    bytes: usize,
    sha256: String,
}
#[derive(Deserialize)]
struct Files {
    installer: Artifact,
    signature: Artifact,
}
#[derive(Deserialize)]
struct Manifest {
    product: String,
    platform: String,
    version: String,
    files: Files,
}

pub(crate) struct Offer {
    pub version: String,
    installer: Artifact,
    signature: Vec<u8>,
}
fn invalid() -> String {
    super::msg_bad().into()
}
fn offline() -> String {
    tr!(
        "Не удалось получить обновление с veyshell.tech. Проверьте подключение и повторите попытку."
    )
    .into()
}
fn local_error() -> String {
    tr!("Не удалось подготовить обновление. Проверьте свободное место и права на папку VeyShell.")
        .into()
}

impl Artifact {
    fn validate(&self, path: &str, max: usize) -> Result<(), String> {
        if self.url != format!("https://veyshell.tech{path}")
            || self.bytes == 0
            || self.bytes > max
            || self.sha256.len() != 64
            || !self.sha256.bytes().all(|c| c.is_ascii_hexdigit())
        {
            return Err(invalid());
        }
        Ok(())
    }
    fn fetch(&self) -> Result<Vec<u8>, String> {
        let path = self
            .url
            .strip_prefix("https://veyshell.tech")
            .ok_or_else(invalid)?;
        let data = get(path, self.bytes).ok_or_else(offline)?;
        if data.len() != self.bytes || hex::encode(Sha256::digest(&data)) != self.sha256 {
            return Err(invalid());
        }
        Ok(data)
    }
}
fn parse(bytes: &[u8]) -> Result<Option<Manifest>, String> {
    let m: Manifest = serde_json::from_slice(bytes).map_err(|_| invalid())?;
    let v = version(&m.version).ok_or_else(invalid)?;
    if m.product != "VeyShell"
        || m.platform != "windows-x64"
        || m.version != format!("{}.{}.{}", v[0], v[1], v[2])
    {
        return Err(invalid());
    }
    if v <= version(CURRENT).ok_or_else(invalid)? {
        return Ok(None);
    }
    let path = format!("/downloads/{0}/Veyra-{0}-Setup-x64.exe", m.version);
    m.files.installer.validate(&path, 128 * 1024 * 1024)?;
    m.files.signature.validate(&format!("{path}.sig"), 1024)?;
    Ok(Some(m))
}
pub(crate) fn check() -> super::Check {
    let Some(m) = parse(&get("/downloads/latest.json", 16 * 1024).ok_or_else(offline)?)? else {
        return Ok(None);
    };
    // Authenticate the advertised version and executable hash BEFORE prompting.
    let signature = m.files.signature.fetch()?;
    let hash = hex::decode(&m.files.installer.sha256).map_err(|_| invalid())?;
    if verify(&signature, &hash)? != m.version {
        return Err(invalid());
    }
    Ok(Some(Offer {
        version: m.version,
        installer: m.files.installer,
        signature,
    }))
}
impl Offer {
    pub fn prepare(self) -> Result<Prepared, String> {
        let tmp = tempfile::Builder::new()
            .prefix("VeyShell-")
            .tempdir()
            .map_err(|_| local_error())?;
        let path = tmp.path().join("Setup.exe");
        let bytes = self.installer.fetch()?;
        fs::File::create_new(&path)
            .and_then(|mut f| f.write_all(&bytes))
            .map_err(|_| local_error())?;
        drop(bytes);
        fs::write(path.with_extension("exe.sig"), self.signature).map_err(|_| local_error())?;
        let (actual, _lock) = super::inspect(&path)?;
        if actual != self.version {
            return Err(invalid());
        }
        // Extract into an empty directory on the installation volume, no registry or shortcuts.
        let ready = Prepared::new(actual).map_err(|_| local_error())?;
        let mut dest = std::ffi::OsString::from("/D=");
        dest.push(ready.payload());
        let result = Command::new(path)
            .current_dir(tmp.path())
            .args(["/S", "/PORTABLE"])
            .raw_arg(dest)
            .status()
            .map_err(|_| local_error())?;
        if !result.success() {
            return Err(local_error());
        }
        Ok(ready)
    }
}
struct Http(*mut c_void);
impl Http {
    fn new(handle: *mut c_void) -> Option<Self> {
        if handle.is_null() {
            None
        } else {
            Some(Self(handle))
        }
    }
}
impl Drop for Http {
    fn drop(&mut self) {
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}
pub(crate) fn share_first_launch() {
    let path = concat!("/events/first-launch/", env!("CARGO_PKG_VERSION"));
    let _ = request(path, 0, true);
}

fn get(path: &str, limit: usize) -> Option<Vec<u8>> {
    request(path, limit, false)
}

fn request(path: &str, limit: usize, first_launch: bool) -> Option<Vec<u8>> {
    let start = Instant::now();
    unsafe {
        let session = Http::new(WinHttpOpen(
            w!("VeyShell"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            None,
            None,
            0,
        ))?;
        WinHttpSetTimeouts(session.0, 5000, 5000, 5000, 10000).ok()?;
        let conn = Http::new(WinHttpConnect(session.0, w!("veyshell.tech"), 443, 0))?;
        let req = Http::new(WinHttpOpenRequest(
            conn.0,
            if first_launch { w!("POST") } else { w!("GET") },
            &HSTRING::from(path),
            None,
            None,
            std::ptr::null(),
            WINHTTP_FLAG_SECURE | WINHTTP_FLAG_REFRESH,
        ))?;
        let disable =
            WINHTTP_DISABLE_REDIRECTS | WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_AUTHENTICATION;
        WinHttpSetOption(
            Some(req.0),
            WINHTTP_OPTION_DISABLE_FEATURE,
            Some(&disable.to_ne_bytes()),
        )
        .ok()?;
        WinHttpSendRequest(req.0, None, None, 0, 0, 0).ok()?;
        WinHttpReceiveResponse(req.0, null_mut()).ok()?;
        let mut status = 0u32;
        WinHttpQueryHeaders(
            req.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            None,
            Some((&raw mut status).cast()),
            &mut 4u32,
            null_mut(),
        )
        .ok()?;
        if first_launch {
            return (status == 204).then(Vec::new);
        }
        if status != 200 {
            return None;
        }
        let mut bytes = Vec::new();
        let mut buf = [0u8; 16384];
        while start.elapsed().as_secs() < 120 {
            let mut n = 0;
            WinHttpReadData(req.0, buf.as_mut_ptr().cast(), buf.len() as u32, &mut n).ok()?;
            if n == 0 {
                return Some(bytes);
            }
            if bytes.len() + n as usize > limit {
                return None;
            }
            bytes.extend_from_slice(&buf[..n as usize])
        }
        None
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn feed(v: &str) -> String {
        let url = format!("https://veyshell.tech/downloads/{v}/Veyra-{v}-Setup-x64.exe");
        let item = |url: String| serde_json::json!({"url":url,"sha256":"a".repeat(64),"bytes":870});
        serde_json::json!({"product":"VeyShell","version":v,"platform":"windows-x64","files":{"installer":item(url.clone()),"signature":item(url+".sig")}}).to_string()
    }
    #[test]
    fn update_feed_is_versioned_and_origin_bound() {
        for v in [CURRENT, "1.0.0"] {
            assert!(parse(feed(v).as_bytes()).unwrap().is_none())
        }
        let good = feed("999.0.0");
        assert!(parse(good.as_bytes()).unwrap().is_some());
        for bad in [
            feed("999.00.0"),
            feed("999.0.0/x"),
            good.replace("https:", "http:"),
            good.replace("veyshell.tech", "veyshell.tech.example"),
            good.replace("870", "999999999"),
            good.replace("windows-x64", "windows-x86"),
        ] {
            assert!(parse(bad.as_bytes()).is_err())
        }
    }
}
