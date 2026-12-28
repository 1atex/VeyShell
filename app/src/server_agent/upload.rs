use super::*;
use std::os::windows::io::AsRawHandle;
use windows::Win32::{
    Foundation::HANDLE,
    Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_NAME_NORMALIZED, GetFileInformationByHandle,
        GetFinalPathNameByHandleW,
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
    Ok(Some(path))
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
        let file = root.join("app.zip");
        fs::write(&file, b"ok").unwrap();
        let handle = fs::File::open(&file).unwrap();
        assert!(validate(&handle, &root).is_ok());
        assert!(validate(&handle, &tmp.path().join("rel")).is_err());
        let other = tmp.path().join("release.old");
        fs::write(&other, b"private").unwrap();
        assert!(validate(&fs::File::open(other).unwrap(), &root).is_err());
        fs::hard_link(&file, tmp.path().join("other")).unwrap();
        assert!(validate(&handle, &root).is_err());
    }
}
