use std::{
    fs, io,
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    process::Command,
};
use tempfile::TempDir;
use veyra_i18n::tr;

pub(crate) struct Prepared {
    stage: TempDir,
    root: PathBuf,
    version: String,
}
impl Prepared {
    pub(super) fn new(version: String) -> io::Result<Self> {
        let exe = std::env::current_exe()?;
        let root = exe.parent().ok_or(io::ErrorKind::InvalidInput)?.to_owned();
        if !exe
            .file_name()
            .is_some_and(|s| s.eq_ignore_ascii_case("Veyra.exe"))
            || !root.join("veyra-mcp.exe").is_file()
        {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let stage = tempfile::Builder::new()
            .prefix(".veyshell-update-")
            .tempdir_in(&root)?;
        fs::create_dir(stage.path().join("new"))?;
        Ok(Self {
            stage,
            root,
            version,
        })
    }
    pub(super) fn payload(&self) -> PathBuf {
        self.stage.path().join("new")
    }
    pub(crate) fn apply(mut self) -> Result<(), String> {
        // NSIS writes Guide/ for installed copies. ZIP builds keep guides next to the executable.
        let installed = self.root.join("Uninstall.exe").is_file();
        let nested = installed || self.root.join("Guide").is_dir();
        let root = self.root.clone();
        let token = self.stage.path().file_name().unwrap().to_owned();
        let result = self.replace(nested, || {
            Command::new(root.join("Veyra.exe"))
                .current_dir(&root)
                .arg("--updated")
                .arg(token)
                .spawn()
                .map(|_| ())
        });
        if result.is_err() {
            return Err(tr!("Не удалось заменить файлы. Закройте другие окна VeyShell и MCP, проверьте права на папку и повторите попытку.").into());
        }
        if installed {
            record_version(&root, &self.version)
        }
        Ok(())
    }
    fn replace(
        &mut self,
        nested: bool,
        restart: impl FnOnce() -> io::Result<()>,
    ) -> io::Result<()> {
        use windows::Win32::Storage::FileSystem::FILE_FLAG_DELETE_ON_CLOSE;
        let _lock = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .share_mode(0)
            .custom_flags(FILE_FLAG_DELETE_ON_CLOSE.0)
            .open(self.root.join(".veyshell-update.lock"))?;
        let payload = self.payload();
        let guide = self.root.join("Guide");
        if nested && guide.symlink_metadata()?.file_type().is_symlink() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let mut files = vec![];
        for dir in [payload.clone(), payload.join("Guide")] {
            for entry in fs::read_dir(&dir)? {
                let file = entry?;
                if file.path() == payload.join("Guide") && file.file_type()?.is_dir() {
                    continue;
                }
                if !file.file_type()?.is_file() {
                    return Err(io::ErrorKind::InvalidInput.into());
                }
                let target = if nested && dir != payload {
                    &guide
                } else {
                    &self.root
                };
                files.push((file.path(), target.join(file.file_name())));
            }
        }
        let app = self.root.join("Veyra.exe");
        for name in ["Veyra.exe", "veyra-mcp.exe"] {
            if !payload.join(name).is_file() {
                return Err(io::ErrorKind::InvalidData.into());
            }
        }
        // Keep the main executable available until the last move. Restore the old set on failure.
        files.sort_by_key(|(_, dst)| *dst == app);
        let mut undo = Vec::new();
        let result = (|| {
            for (idx, (src, dst)) in files.iter().enumerate() {
                if dst.try_exists()? {
                    if !dst.symlink_metadata()?.is_file() {
                        return Err(io::ErrorKind::InvalidInput.into());
                    }
                    let backup = self.stage.path().join(format!("old-{idx}"));
                    fs::rename(dst, &backup)?;
                    undo.push((backup, dst.clone()));
                }
                fs::rename(src, dst)?;
                undo.push((dst.clone(), src.clone()));
            }
            restart()
        })();
        if result.is_err() {
            let mut failed = false;
            for (from, to) in undo.into_iter().rev() {
                failed |= fs::rename(from, to).is_err()
            }
            if failed {
                // Never discard backups when a file became locked during rollback.
                self.stage.disable_cleanup(true);
            }
        }
        result
    }
}

// A running image can be renamed, but Windows may keep it locked until exit.
// Only the replacement process retries the named transaction's numbered backups.
pub(crate) fn finish_restart() {
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref() != Some(std::ffi::OsStr::new("--updated")) {
        return;
    }
    let Some(name) = args.next().and_then(|a| a.into_string().ok()) else {
        return;
    };
    if !name
        .strip_prefix(".veyshell-update-")
        .is_some_and(|s| s.len() == 6 && s.bytes().all(|c| c.is_ascii_alphanumeric()))
    {
        return;
    }
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let dir = exe.with_file_name(name);
    let _ = std::thread::Builder::new()
        .name("release-cleanup".into())
        .spawn(move || {
            for _ in 0..30 {
                std::thread::sleep(std::time::Duration::from_millis(200));
                if !dir.symlink_metadata().is_ok_and(|m| m.is_dir()) {
                    return;
                }
                let Ok(entries) = fs::read_dir(&dir) else {
                    return;
                };
                for file in entries.flatten() {
                    if file.file_type().is_ok_and(|t| t.is_file())
                        && file
                            .file_name()
                            .to_string_lossy()
                            .strip_prefix("old-")
                            .is_some_and(|s| s.parse::<usize>().is_ok())
                    {
                        let _ = fs::remove_file(file.path());
                    }
                }
                if fs::remove_dir(&dir).is_ok() {
                    return;
                }
            }
        });
}

fn record_version(root: &Path, version: &str) {
    use windows::{Win32::System::Registry::*, core::w};
    let key = w!(r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Veyra");
    let mut path = [0u16; 512];
    let mut size = std::mem::size_of_val(&path) as u32;
    unsafe {
        if RegGetValueW(
            HKEY_CURRENT_USER,
            key,
            w!("InstallLocation"),
            RRF_RT_REG_SZ,
            None,
            Some(path.as_mut_ptr().cast()),
            Some(&mut size),
        )
        .is_ok()
            && Path::new(&String::from_utf16_lossy(
                &path[..(size as usize / 2).saturating_sub(1)],
            )) == root
        {
            let value: Vec<u16> = version.encode_utf16().chain([0]).collect();
            let _ = RegSetKeyValueW(
                HKEY_CURRENT_USER,
                key,
                w!("DisplayVersion"),
                REG_SZ.0,
                Some(value.as_ptr().cast()),
                (value.len() * 2) as u32,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn restart_failure_restores_both_layouts() -> io::Result<()> {
        for nested in [true, false] {
            let tmp = tempfile::tempdir()?;
            let root = tmp.path().to_owned();
            let stage = tempfile::tempdir_in(&root)?;
            let mut u = Prepared {
                root: root.clone(),
                stage,
                version: "9.0.0".into(),
            };
            fs::create_dir_all(u.payload().join("Guide"))?;
            if nested {
                fs::create_dir(root.join("Guide"))?
            }
            for file in ["Veyra.exe", "veyra-mcp.exe"] {
                fs::write(root.join(file), "old")?;
                fs::write(u.payload().join(file), "new")?
            }
            fs::write(u.payload().join("Guide/test.md"), "guide")?;
            let dest = root.join(if nested { "Guide/test.md" } else { "test.md" });
            let mut attempted = false;
            assert!(
                u.replace(nested, || {
                    attempted = true;
                    Err(io::ErrorKind::PermissionDenied.into())
                })
                .is_err()
            );
            assert!(attempted && !dest.exists());
            assert_eq!(fs::read_to_string(root.join("Veyra.exe"))?, "old");
            assert_eq!(fs::read_to_string(root.join("veyra-mcp.exe"))?, "old");
            u.replace(nested, || Ok(()))?;
            assert_eq!(fs::read_to_string(root.join("Veyra.exe"))?, "new");
            assert_eq!(fs::read_to_string(dest)?, "guide");
        }
        Ok(())
    }
}
