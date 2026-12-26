use super::{
    tree::{Entry, Paths},
    *,
};
use std::{
    fs as disk,
    io::{Read, Write},
    os::windows::fs::{FileTypeExt, OpenOptionsExt},
};
use veyra_i18n::tr;

const STREAM: &str = ":Veyra.Unix";
const REPARSE: u32 = 0x00200000;
#[derive(serde::Serialize, serde::Deserialize, Default)]
struct Extra {
    mode: Option<u32>,
    link: Option<String>,
}
fn stream_path(p: &Path) -> PathBuf {
    let mut name = p.as_os_str().to_owned();
    name.push(STREAM);
    name.into()
}
fn load(p: &Path) -> Result<Extra> {
    let file = match disk::OpenOptions::new()
        .read(true)
        .custom_flags(REPARSE)
        .open(stream_path(p))
    {
        Ok(f) => f,
        Err(e)
            if e.kind() == std::io::ErrorKind::NotFound
                || matches!(e.raw_os_error(), Some(123 | 50 | 87)) =>
        {
            return Ok(Extra::default());
        }
        Err(e) => return Err(e.into()),
    };
    let mut data = Vec::new();
    file.take(32768).read_to_end(&mut data)?;
    serde_json::from_slice(&data).context(tr!("Повреждены метаданные Veyra"))
}
fn save(p: &Path, meta: Extra) -> Result<()> {
    let data = serde_json::to_vec(&meta)?;
    let mut f = disk::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .custom_flags(REPARSE)
        .open(stream_path(p))
        .context(tr!(
            "Для сохранения метаданных Veyra нужен том с поддержкой потоков NTFS"
        ))?;
    f.write_all(&data)?;
    Ok(())
}
pub(super) fn permissions(bits: u32, dir: bool) -> u32 {
    bits & if dir { 0o1777 } else { 0o777 }
}
pub(super) fn local(p: &Path, path: String, m: &disk::Metadata) -> Result<Entry> {
    let mut e = Entry::local(path, m)?;
    if e.link.is_some() {
        let target = disk::read_link(p)?;
        tr!(ensure!(
            target.is_relative() && !target.has_root(),
            "Абсолютный путь Windows нельзя перенести на сервер · {}",
            p.display()
        ));
        let target = target
            .to_str()
            .context(tr!("Цель ссылки не представима в UTF-8"))?
            .replace('\\', "/");
        e.link = Some(target);
    } else {
        let meta = load(p)?;
        if let Some(target) = meta.link {
            tr!(ensure!(
                e.size == Some(0),
                "Локальный файл ссылки изменён · {}",
                p.display()
            ));
            e.link = Some(target);
            e.modified = None;
        } else {
            e.mode = meta.mode.map(|bits| permissions(bits, e.is_dir()));
        }
    }
    if let Some(target) = &e.link {
        check_target(target)?;
    }
    Ok(e)
}
pub(super) async fn remote(s: &Remote, p: &str, path: String, m: &FileAttributes) -> Result<Entry> {
    let mut entry = Entry::remote(path, m)?;
    if entry.link.is_some() {
        let name = s
            .readlink(p)
            .await?
            .files
            .into_iter()
            .next()
            .context(tr!("Сервер не вернул цель ссылки"))?;
        check_target(&name.filename)?;
        entry.link = Some(name.filename);
    }
    Ok(entry)
}
pub(super) fn local_info(p: &Path, m: &disk::Metadata) -> Result<Info> {
    if m.is_symlink() {
        return Ok(Info::link());
    }
    let meta = load(p)?;
    if m.is_file() && m.len() == 0 && meta.link.is_some() {
        return Ok(Info::link());
    }
    Ok(Info {
        size: m.is_file().then_some(m.len()),
        link: false,
        mode: meta.mode.map(|bits| permissions(bits, m.is_dir())),
    })
}
pub(super) async fn set_mode(s: &Remote, p: &str, bits: u32) -> Result<()> {
    let meta = s.lstat(p).await?.attrs;
    tr!(ensure!(
        meta.is_dir() || meta.is_regular(),
        "Нельзя менять права через ссылку"
    ));
    let mode = permissions(bits, meta.is_dir());
    tr!(ensure!(bits == mode, "Проверьте восьмеричные права"));
    if meta.permissions.map(|v| v & 0o7777) != Some(mode) {
        s.setstat(
            p,
            FileAttributes {
                permissions: Some(mode),
                ..FileAttributes::empty()
            },
        )
        .await?;
    }
    Ok(())
}
pub(super) async fn apply(s: &Remote, p: Paths, upload: bool, mode: u32) -> Result<()> {
    if upload {
        set_mode(s, &p.remote, mode).await
    } else {
        tokio::task::spawn_blocking(move || {
            save(
                &p.local,
                Extra {
                    mode: Some(mode),
                    link: None,
                },
            )
        })
        .await?
    }
}
pub(super) fn remove_local(p: &Path) -> Result<()> {
    let ty = disk::symlink_metadata(p)?.file_type();
    if ty.is_symlink_dir() || ty.is_dir() {
        disk::remove_dir(p)?
    } else {
        disk::remove_file(p)?
    }
    Ok(())
}
fn internal_path(relative: &str, target: &str) -> Option<String> {
    if target.starts_with('/') || target.contains('\\') {
        return None;
    }
    let mut parts: Vec<_> = relative.split('/').collect();
    parts.pop();
    for part in target.split('/') {
        match part {
            "." | "" => {}
            ".." => {
                parts.pop()?;
            }
            name => {
                local_child(Path::new(""), name).ok()?;
                parts.push(name);
            }
        }
    }
    Some(parts.join("/"))
}
fn check_target(target: &str) -> Result<()> {
    tr!(ensure!(
        !target.is_empty() && target.len() <= 4096 && !target.contains('\0'),
        "Недопустимая цель ссылки"
    ));
    Ok(())
}
pub(super) async fn create_link(s: &Remote, path: String, target: String) -> Result<()> {
    check_target(&target)?;
    // OpenSSH v3 carries target before link name on the wire.
    s.symlink(target, path).await?;
    Ok(())
}
pub(super) async fn copy_link(
    s: &Remote,
    job: &Record,
    e: &Entry,
    targets: &std::collections::HashMap<&str, bool>,
    resume: bool,
) -> Result<()> {
    let target = e.link.as_ref().unwrap();
    let p = job.paths(&e.path, true)?;
    if resume && let Some(previous) = tree::destination(s, &p, job.spec.upload).await? {
        let same = if job.spec.upload {
            previous.link.is_some()
                && s.readlink(p.remote.clone())
                    .await?
                    .files
                    .first()
                    .is_some_and(|f| f.filename == *target)
        } else {
            let m = fs::symlink_metadata(&p.local).await?;
            local(&p.local, e.path.clone(), &m)?.link.as_ref() == Some(target)
        };
        tr!(ensure!(same, "Временная ссылка была изменена"));
        return Ok(());
    }
    if job.spec.upload {
        create_link(s, p.remote, target.clone()).await?;
    } else {
        let kind =
            internal_path(&e.path, target).and_then(|path| targets.get(path.as_str()).copied());
        let target = target.clone();
        let e_is_root = e.path.is_empty();
        tokio::task::spawn_blocking(move || -> Result<()> {
            let kind = kind.or_else(|| {
                if !e_is_root || local_child(Path::new(""), &target).is_err() {
                    return None;
                }
                let other = p.local.parent()?.join(&target);
                let meta = disk::symlink_metadata(other).ok()?;
                let item = Entry::local(String::new(), &meta).ok()?;
                item.link.is_none().then_some(item.is_dir())
            });
            if let Some(dir) = kind {
                let link = if dir {
                    std::os::windows::fs::symlink_dir
                } else {
                    std::os::windows::fs::symlink_file
                };
                match link(target.replace('/', "\\"), &p.local) {
                    Ok(()) => return Ok(()),
                    Err(err) if matches!(err.raw_os_error(), Some(1314 | 50 | 1)) => {}
                    Err(err) => return Err(err.into()),
                }
            }
            disk::File::create_new(&p.local)?;
            if let Err(e) = save(
                &p.local,
                Extra {
                    mode: None,
                    link: Some(target),
                },
            ) {
                let _ = disk::remove_file(&p.local);
                return Err(e);
            }
            Ok(())
        })
        .await??;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn links_stay_in_tree() {
        assert_eq!(internal_path("a/b/alias", "../../test").unwrap(), "test");
        for bad in [
            "../../../outside",
            "/etc/passwd",
            "C:/dir",
            "\\\\srv\\share",
            "aux.txt",
            "a:b",
        ] {
            assert!(internal_path("a/b/alias", bad).is_none());
        }
    }
    #[test]
    fn fallback_link_requires_an_empty_file_and_valid_target() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let p = dir.path().join("link");
        disk::write(&p, [])?;
        let read = || local(&p, String::new(), &disk::symlink_metadata(&p)?);
        let write = |target: &str| {
            save(
                &p,
                Extra {
                    mode: None,
                    link: Some(target.into()),
                },
            )
        };
        for target in ["", "a\0b", &"x".repeat(4097)] {
            write(target)?;
            assert!(read().is_err());
        }
        write("../other")?;
        assert_eq!(read()?.link.as_deref(), Some("../other"));
        disk::OpenOptions::new()
            .append(true)
            .open(&p)?
            .write_all(b"changed")?;
        assert!(read().is_err());
        Ok(())
    }
    #[test]
    fn unix_metadata_survives_rename() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let a = dir.path().join("a");
        let b = dir.path().join("b");
        disk::write(&a, b"program")?;
        save(
            &a,
            Extra {
                mode: Some(0o751),
                link: None,
            },
        )?;
        disk::rename(a, &b)?;
        assert_eq!(load(&b)?.mode, Some(0o751));
        assert_eq!(disk::read(&b)?, b"program");
        assert_eq!(permissions(0o106755, false), 0o755);
        assert_eq!(permissions(0o41770, true), 0o1770);
        Ok(())
    }
}
