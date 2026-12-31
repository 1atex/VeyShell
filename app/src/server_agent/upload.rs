use super::*;
use std::os::windows::io::AsRawHandle;
use windows::Win32::{
    Foundation::HANDLE,
    Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_NAME_NORMALIZED, GetFileInformationByHandle,
        GetFinalPathNameByHandleW, GetLongPathNameW,
    },
    System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree},
    UI::Shell::{
        FOS_FORCEFILESYSTEM, FOS_PATHMUSTEXIST, FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog,
        SIGDN_FILESYSPATH,
    },
};

pub fn pick_folder(hwnd: HWND) -> Result<Option<PathBuf>, String> {
    let error = tr!("Путь недоступен");
    // OLE is initialized on the GUI thread. Copy and free the shell-owned string.
    let path = unsafe {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).map_err(|_| error)?;
        dialog
            .SetOptions(FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST)
            .map_err(|_| error)?;
        if dialog.Show(Some(hwnd)).is_err() {
            return Ok(None);
        }
        let item = dialog.GetResult().map_err(|_| error)?;
        let ptr = item.GetDisplayName(SIGDN_FILESYSPATH).map_err(|_| error)?;
        let value = ptr.to_string();
        CoTaskMemFree(Some(ptr.0.cast()));
        PathBuf::from(value.map_err(|_| error)?)
    };
    approved_folder(&path).map(Some)
}

// Record the on-disk spelling at grant time. A picker (or TEMP on Windows CI)
// can use different casing or short names from GetFinalPathNameByHandleW.
// Never re-resolve the stored grant on upload: a junction could replace it.
fn approved_folder(path: &Path) -> Result<PathBuf, String> {
    use std::{
        os::windows::fs::MetadataExt,
        path::{Component, Prefix},
    };
    if !matches!(path.components().next(),Some(Component::Prefix(c)) if matches!(c.kind(),Prefix::Disk(_)))
        || path.parent().is_none()
        || !path.is_dir()
        || path.ancestors().any(|d| {
            !d.symlink_metadata()
                .is_ok_and(|m| m.file_attributes() & 0x400 == 0)
        })
    {
        return Err(tr!("Выберите локальную папку без ссылок, не корень диска.").into());
    }
    let error = tr!("Путь недоступен");
    // Expand component names without resolving a junction to its target.
    let input = windows::core::HSTRING::from(path.as_os_str());
    let mut buf = vec![0u16; 32768];
    let len = unsafe { GetLongPathNameW(&input, Some(&mut buf)) } as usize;
    if len == 0 || len >= buf.len() {
        return Err(error.into());
    }
    let expanded = String::from_utf16(&buf[..len]).map_err(|_| error)?;
    // GetLongPathNameW may preserve the supplied case of a long component.
    // Take the final spelling only if it still names the selected path.
    let normalized = fs::canonicalize(path).map_err(|_| error)?;
    let local = normalized
        .to_str()
        .and_then(|s| s.strip_prefix(r"\\?\"))
        .filter(|s| s.eq_ignore_ascii_case(&expanded))
        .ok_or(error)?;
    Ok(PathBuf::from(local))
}

// Check the actual handle that will be read. A path-only check races replacement.
// Require a single hard link and a component boundary under the approved directory.
pub(super) fn validate(file: &fs::File, root: &Path) -> Result<(), String> {
    let error = tr!("Разрешены только файлы из выбранной папки SFTP без ссылок.");
    let h = HANDLE(file.as_raw_handle());
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    let mut buf = vec![0u16; 32768];
    let len = unsafe {
        GetFileInformationByHandle(h, &mut info).map_err(|_| error)?;
        GetFinalPathNameByHandleW(h, &mut buf, FILE_NAME_NORMALIZED)
    } as usize;
    if len == 0 || len >= buf.len() || info.nNumberOfLinks != 1 {
        return Err(error.into());
    }
    let actual = PathBuf::from(String::from_utf16(&buf[..len]).map_err(|_| error)?);
    let allowed = PathBuf::from(format!(r"\\?\{}", root.display()));
    if !actual.starts_with(&allowed) || actual == allowed {
        return Err(error.into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn upload_boundary_checks_the_open_handle() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("release");
        fs::create_dir(&root).unwrap();
        let root = approved_folder(&root).unwrap();
        let file = root.join("app.zip");
        fs::write(&file, b"ok").unwrap();
        let handle = fs::File::open(&file).unwrap();
        assert!(validate(&handle, &root).is_ok());
        assert!(validate(&handle, &root.with_file_name("rel")).is_err());
        let other = tmp.path().join("release.old");
        fs::write(&other, b"private").unwrap();
        assert!(validate(&fs::File::open(other).unwrap(), &root).is_err());
        fs::hard_link(&file, tmp.path().join("other")).unwrap();
        assert!(validate(&handle, &root).is_err());
    }

    #[test]
    fn grant_records_disk_casing_before_checking_file_handles() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("ReleaseFiles");
        fs::create_dir(&root).unwrap();
        let alias = tmp.path().join("RELEASEFILES");
        if !alias.exists() {
            // Directories with case sensitivity enabled have no such alias.
            assert!(approved_folder(&alias).is_err());
            return;
        }
        let granted = approved_folder(&alias).unwrap();
        assert_eq!(granted.file_name().unwrap(), "ReleaseFiles");
        let file = root.join("app.zip");
        fs::write(&file, b"ok").unwrap();
        assert!(validate(&fs::File::open(file).unwrap(), &granted).is_ok());
    }
}
