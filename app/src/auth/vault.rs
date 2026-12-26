use std::{fs::File, path::PathBuf};
use veyra_i18n::tr;
use windows::{
    Win32::{
        Foundation::ERROR_NOT_FOUND,
        Security::Credentials::{
            CRED_MAX_CREDENTIAL_BLOB_SIZE, CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC,
            CREDENTIALW, CredDeleteW, CredFree, CredReadW, CredWriteW,
        },
    },
    core::{HRESULT, PCWSTR, PWSTR},
};
use zeroize::{Zeroize, Zeroizing};

const MISSING: HRESULT = HRESULT::from_win32(ERROR_NOT_FOUND.0);

fn wide(name: &str) -> Vec<u16> {
    name.encode_utf16().chain([0]).collect()
}

// CredWriteW replaces an existing record. Serialize the check and write with
// other Veyra writers for one account at a time, never an entire import.
pub(super) fn lock() -> Result<File, String> {
    let dir = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|root| root.is_absolute())
        .ok_or(tr!("Недоступен LOCALAPPDATA"))?
        .join("Veyra");
    std::fs::create_dir_all(&dir).map_err(|_| tr!("Недоступна папка Veyra"))?;
    let file = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("access.lock"))
        .map_err(|_| tr!("Не удалось открыть блокировку хранилища"))?;
    file.lock()
        .map_err(|_| tr!("Не удалось заблокировать хранилище"))?;
    Ok(file)
}

pub(super) fn validate(secret: &str) -> Result<(), String> {
    if secret.is_empty() || secret.len() > CRED_MAX_CREDENTIAL_BLOB_SIZE as usize {
        return Err(tr!("Пароль пуст или слишком длинный для хранилища Windows").into());
    }
    Ok(())
}

pub(super) fn write(name: &str, secret: &str) -> Result<(), String> {
    validate(secret)?;
    let mut name = wide(name);
    let credential = CREDENTIALW {
        Type: CRED_TYPE_GENERIC,
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        TargetName: PWSTR(name.as_mut_ptr()),
        CredentialBlob: secret.as_ptr().cast_mut(),
        CredentialBlobSize: secret.len() as u32,
        ..Default::default()
    };
    // CredWriteW only reads the input blob, which remains borrowed for this call.
    unsafe { CredWriteW(&credential, 0) }.map_err(|e| {
        tr!(format!(
            "Не удалось сохранить запись в Windows ({})",
            e.code()
        ))
    })
}

pub(super) fn read(name: &str) -> Result<Option<Zeroizing<String>>, String> {
    lookup(name, |bytes| {
        std::str::from_utf8(bytes)
            .ok()
            .map(|s| Zeroizing::new(s.to_owned()))
    })
}

pub(super) fn exists(name: &str) -> Result<bool, String> {
    // CredReadW returns the blob even for presence checks. Never decode or copy it.
    Ok(lookup(name, |_| Some(()))?.is_some())
}

fn lookup<T>(name: &str, decode: impl FnOnce(&[u8]) -> Option<T>) -> Result<Option<T>, String> {
    let name = wide(name);
    let mut raw = std::ptr::null_mut();
    match unsafe { CredReadW(PCWSTR(name.as_ptr()), CRED_TYPE_GENERIC, None, &mut raw) } {
        Err(e) if e.code() == MISSING => return Ok(None),
        Err(e) => {
            return Err(tr!(format!(
                "Не удалось прочитать запись из Windows ({})",
                e.code()
            )));
        }
        Ok(()) => {}
    }
    // CredReadW owns one allocation, including the mutable generic blob.
    let entry = unsafe { &*raw };
    let result = if entry.CredentialBlob.is_null() || entry.CredentialBlobSize == 0 {
        None
    } else {
        let bytes = unsafe {
            std::slice::from_raw_parts_mut(entry.CredentialBlob, entry.CredentialBlobSize as usize)
        };
        let secret = decode(bytes);
        bytes.zeroize();
        secret
    };
    unsafe { CredFree(raw.cast()) };
    result
        .map(Some)
        .ok_or_else(|| tr!("Повреждена запись в хранилище Windows").into())
}

pub(super) fn remove(name: &str) -> Result<(), String> {
    let name = wide(name);
    match unsafe { CredDeleteW(PCWSTR(name.as_ptr()), CRED_TYPE_GENERIC, None) } {
        Err(e) if e.code() != MISSING => Err(tr!(format!(
            "Не удалось удалить запись из Windows ({})",
            e.code()
        ))),
        _ => Ok(()),
    }
}
