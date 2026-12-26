use super::{FileAttributes, OpenFlags, Remote, free_name, subsystem};
use crate::{Events, Login, Method, authentication, connection};
use anyhow::{Context, Result, ensure};
use std::{collections::BTreeSet, io::Read, sync::Arc, time::Duration};
use tokio::time::timeout;
use veyra_i18n::tr;

const TYPES: &[&str] = &[
    "html",
    "css",
    "js",
    "mjs",
    "txt",
    "xml",
    "svg",
    "png",
    "jpg",
    "jpeg",
    "webp",
    "ico",
    "avif",
    "woff",
    "woff2",
    "ttf",
    "otf",
    "webmanifest",
    "json",
];

fn safe(path: &str) -> bool {
    path.len() <= 1024
        && path.split('/').count() <= 16
        && path.split('/').all(|part| {
            (1..=128).contains(&part.len())
                && !part.starts_with('.')
                && !part.ends_with('.')
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        })
}

fn plan<'a>(root: &str, files: &'a [(String, Vec<u8>)]) -> Result<BTreeSet<&'a str>> {
    tr!(ensure!(
        root.strip_prefix('/').is_some_and(safe),
        "Нужен абсолютный путь к новой папке"
    ));
    tr!(ensure!(
        (1..=1024).contains(&files.len()),
        "Нужно от 1 до 1024 файлов"
    ));
    let mut names = BTreeSet::new();
    let mut dirs = BTreeSet::new();
    let mut remaining = 64 * 1024 * 1024usize;
    for (name, bytes) in files {
        tr!(ensure!(
            safe(name)
                && name
                    .rsplit_once('.')
                    .is_some_and(|(_, ext)| TYPES.contains(&ext)),
            "Недопустимый путь или тип файла сайта"
        ));
        tr!(ensure!(
            names.insert(name.as_str()),
            "Повтор пути файла сайта"
        ));
        remaining = remaining
            .checked_sub(bytes.len())
            .context(tr!("Размер сайта превышает 64 МиБ"))?;
        for (i, _) in name.match_indices('/') {
            dirs.insert(&name[..i]);
        }
    }
    tr!(ensure!(
        names.is_disjoint(&dirs),
        "Файл и папка имеют одинаковый путь"
    ));
    Ok(dirs)
}

pub fn pin(login: &Login) -> Result<String> {
    let address = format!("[{}]:{}", login.host.to_ascii_lowercase(), login.port);
    let mut pins = String::new();
    let mut file = std::fs::File::open(&login.pins)?;
    // A concurrent host-key update can hold an exclusive lock briefly.
    // Retry only this local read lock. Never retry authentication or an SSH action.
    let mut remaining = 20;
    loop {
        match file.try_lock_shared() {
            Ok(()) => break,
            Err(std::fs::TryLockError::WouldBlock) if remaining > 0 => {
                remaining -= 1;
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(err) => return Err(err.into()),
        }
    }
    (&mut file)
        .take(1024 * 1024 + 1)
        .read_to_string(&mut pins)?;
    file.unlock()?;
    tr!(ensure!(
        pins.len() <= 1024 * 1024,
        "Слишком большой файл отпечатков"
    ));
    let mut matches = pins
        .lines()
        .filter_map(|line| line.split_once(' '))
        .filter(|(host, _)| *host == address);
    let (_, value) = matches
        .next()
        .context(tr!("Нет сохранённого отпечатка сервера"))?;
    tr!(ensure!(
        matches.next().is_none() && value.starts_with("SHA256:"),
        "Проверьте отпечаток сервера"
    ));
    Ok(value.to_owned())
}

async fn directory(s: &Remote, path: &str) -> Result<()> {
    tr!(ensure!(
        s.lstat(path).await?.attrs.is_dir(),
        "Путь не является обычной папкой"
    ));
    let resolved = s.realpath(path).await?.files;
    tr!(ensure!(
        resolved.len() == 1 && resolved[0].filename == path,
        "Укажите прямой путь без ссылок"
    ));
    Ok(())
}

fn mode(bits: u32) -> FileAttributes {
    FileAttributes {
        permissions: Some(bits),
        ..FileAttributes::empty()
    }
}

async fn create_dir(s: &Remote, path: &str) -> Result<()> {
    free_name(s, path).await?;
    s.mkdir(path, mode(0o755)).await?;
    directory(s, path).await
}

pub(crate) async fn upload(s: &Remote, path: &str, bytes: &[u8], permissions: u32) -> Result<()> {
    directory(s, path.rsplit_once('/').unwrap().0).await?;
    let flags = OpenFlags::READ | OpenFlags::WRITE | OpenFlags::CREATE | OpenFlags::EXCLUDE;
    let h = s.open(path, flags, mode(permissions)).await?.handle;
    let size = Some(bytes.len() as u64);
    let result = async {
        let initial = s.fstat(&h).await?.attrs;
        tr!(ensure!(
            initial.is_regular() && initial.size == Some(0),
            "Ожидался новый пустой файл"
        ));
        for (index, chunk) in bytes.chunks(s.write).enumerate() {
            s.write(&h, (index * s.write) as u64, chunk.to_vec())
                .await?;
        }
        if s.fsync {
            s.fsync(&h).await?;
        }
        tr!(ensure!(
            s.fstat(&h).await?.attrs.size == size,
            "Размер файла не совпадает"
        ));
        let mut offset = 0;
        while offset < bytes.len() {
            let n = s.read.min(bytes.len() - offset);
            let data = s.read(&h, offset as u64, n as u32).await?.data;
            tr!(ensure!(
                !data.is_empty() && data.len() <= n && bytes[offset..].starts_with(&data),
                "Содержимое файла не совпадает"
            ));
            offset += data.len();
        }
        Ok::<(), anyhow::Error>(())
    }
    .await;
    let close = s.close(h).await;
    result?;
    close?;
    let attr = s.lstat(path).await?.attrs;
    tr!(ensure!(
        attr.is_regular() && attr.size == size,
        "Файл изменился после записи"
    ));
    Ok(())
}

/// Blocking SFTP-only publication to a new absolute directory under a trusted,
/// existing parent. SFTP v3 cannot defend against concurrent ancestor swaps.
/// On failure a partial tree can remain. No cleanup or replacement is attempted.
pub fn publish_site(mut login: Login, root: &str, files: &[(String, Vec<u8>)]) -> Result<()> {
    let dirs = plan(root, files)?;
    login.validate()?;
    tr!(ensure!(
        login.jump.is_none() && login.method != Method::Interactive,
        "Требуется прямой вход без интерактивных запросов"
    ));
    tr!(ensure!(
        tokio::runtime::Handle::try_current().is_err(),
        "Запустите публикацию вне Tokio"
    ));
    let expected = pin(&login)?;
    // Closed receiver rejects any unexpected authentication challenge.
    let events = Events {
        tx: std::sync::mpsc::sync_channel(0).0,
        wake: Arc::new(|| {}),
        pending: Default::default(),
    };
    let publish = async {
        let ssh = timeout(Duration::from_secs(30), async {
            let (mut ssh, _, _, _) =
                connection::connect(&login, &events, Some(expected), false, None).await?;
            authentication::authenticate(&mut login, &mut ssh, &events, false).await?;
            Ok::<_, anyhow::Error>(ssh)
        })
        .await
        .context(tr!("Истекло время входа"))??;
        let s = subsystem(&ssh).await?;
        for (i, _) in root.match_indices('/') {
            directory(&s, if i == 0 { "/" } else { &root[..i] }).await?;
        }
        create_dir(&s, root)
            .await
            .context(tr!("Не удалось создать каталог выпуска"))?;
        for dir in dirs {
            let path = format!("{root}/{dir}");
            directory(&s, path.rsplit_once('/').unwrap().0).await?;
            create_dir(&s, &path)
                .await
                .with_context(|| tr!(format!("Папка {dir}")))?;
        }
        for (name, bytes) in files {
            upload(&s, &format!("{root}/{name}"), bytes, 0o644)
                .await
                .with_context(|| tr!(format!("Файл {name}")))?;
        }
        directory(&s, root).await
    };
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            timeout(Duration::from_secs(300), Box::pin(publish))
                .await
                .context(tr!("Истекло время публикации"))?
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_entire_plan_before_connecting() {
        let root = "/srv/www/veyra-1";
        let files = |paths: &[&str]| {
            paths
                .iter()
                .map(|p| (p.to_string(), vec![]))
                .collect::<Vec<_>>()
        };
        let ok = files(&["index.html", "privacy/index.html", "static/fonts/a.woff2"]);
        let dirs = plan(root, &ok).unwrap();
        assert_eq!(
            dirs.into_iter().collect::<Vec<_>>(),
            ["privacy", "static", "static/fonts"]
        );
        for bad in [
            "",
            "/",
            "relative",
            "/srv//x",
            "/srv/../test",
            "/srv/.hidden",
            "/test/",
        ] {
            assert!(plan(bad, &ok).is_err());
        }
        for bad in [
            "",
            "/a.html",
            "../a.css",
            "x/./a.css",
            "x//a.png",
            "x\\a.css",
            "x/.git/a.txt",
            "x/.secret.txt",
            "a.txt:foo.txt",
            "a.php",
            "x%2fa.css",
            "x;.js",
            "тест.html",
        ] {
            assert!(plan(root, &files(&[bad])).is_err(), "{bad}");
        }
        assert!(plan(root, &files(&["a.js", "a.js"])).is_err());
        assert!(plan(root, &files(&["a.js/x.css", "a.js"])).is_err());
        assert!(plan(root, &[]).is_err());
    }
}
