use super::*;
use std::collections::{BTreeMap, HashMap};
use std::io::Read;
use std::path::{Component, Path, PathBuf, Prefix};
use veyra_i18n::tr;

fn paths(raw: &str, source: &Path, home: &Path, folder: Option<&Path>) -> Vec<PathBuf> {
    let value = raw.replace('/', "\\");
    let path = Path::new(&value);
    let Some(name) = path.file_name() else {
        return vec![];
    };
    if path.components().any(|c| matches!(c, Component::ParentDir)) || value.starts_with('\\') {
        return vec![];
    }
    if let Some(dir) = folder {
        return vec![dir.join(name)];
    }
    if path.is_absolute() {
        return vec![path.into()];
    }
    if let Some(tail) = value.strip_prefix("_CurrentDrive_:\\")
        && !tail.starts_with('\\')
        && let Some(disk) = source.ancestors().last()
    {
        return vec![disk.join(tail)];
    }
    if value.contains(':') {
        return vec![];
    }
    for (prefix, dir) in [
        ("_ProfileDir_\\", home),
        ("_MobaXtermDir_\\", source),
        ("~\\", home),
    ] {
        if value
            .get(..prefix.len())
            .is_some_and(|s| s.eq_ignore_ascii_case(prefix))
        {
            let tail = &value[prefix.len()..];
            return if tail.starts_with('\\') {
                vec![]
            } else {
                vec![dir.join(tail)]
            };
        }
    }
    let mut list = vec![source.join(path), home.join(path)];
    if path.parent() == Some(Path::new("")) {
        list.push(home.join(".ssh").join(path))
    }
    list
}

fn ordinary(path: &Path) -> bool {
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return false;
    };
    if !matches!(prefix.kind(), Prefix::Disk(_))
        || !path.is_absolute()
        || path.to_string_lossy()[2..].contains(':')
        || path
            .to_string_lossy()
            .to_ascii_lowercase()
            .ends_with(".pub")
    {
        return false;
    }
    path.ancestors().skip(1).all(|p| {
        p.symlink_metadata()
            .is_ok_and(|m| m.is_dir() && !reparse(&m))
    }) && path
        .symlink_metadata()
        .is_ok_and(|m| m.is_file() && !reparse(&m) && (1..=1048576).contains(&m.len()))
}

fn reparse(meta: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    meta.file_attributes() & 0x400 != 0
}

fn private_header(path: &Path) -> bool {
    let mut data = zeroize::Zeroizing::new([0u8; 64]);
    let Ok(n) = std::fs::File::open(path).and_then(|mut file| file.read(&mut *data)) else {
        return false;
    };
    [
        "OPENSSH PRIVATE KEY",
        "RSA PRIVATE KEY",
        "EC PRIVATE KEY",
        "PRIVATE KEY",
        "ENCRYPTED PRIVATE KEY",
    ]
    .iter()
    .any(|kind| data[..n].starts_with(format!("-----BEGIN {kind}-----").as_bytes()))
}

impl Wizard {
    pub(super) fn find_links(
        &self,
        hwnd: windows::Win32::Foundation::HWND,
        folder: Option<&Path>,
    ) -> Result<bool, String> {
        let home = PathBuf::from(
            std::env::var_os("USERPROFILE").ok_or(tr!("Недоступен профиль Windows"))?,
        );
        let mut files = BTreeMap::<PathBuf, Vec<&Profile>>::new();
        let mut cache = HashMap::new();
        let (mut absent, mut missing, mut ambiguous) = (0, 0, 0);
        let mut endpoints = HashMap::new();
        for &i in &self.visible {
            let item = &self.rows[i];
            if !item.selected || !item.selectable(true) {
                continue;
            }
            let Some(raw) = self.data.keys[i].as_deref() else {
                absent += 1;
                continue;
            };
            let matches = cache.entry(raw).or_insert_with(|| {
                let mut candidates = paths(raw, &self.directory, &home, folder);
                candidates.retain(|p| ordinary(p));
                candidates.sort();
                candidates.dedup();
                candidates
            });
            match matches.as_slice() {
                [path] => {
                    let p = &item.profile;
                    let id = (&p.user, p.host.to_ascii_lowercase(), p.port);
                    if let Some(prev) = endpoints.insert(id, path.clone()) {
                        if prev != *path {
                            return Err(tr!("Для одного подключения выбраны разные ключи. Отберите один путь через фильтр.").into());
                        }
                    } else {
                        files.entry(path.clone()).or_default().push(p)
                    }
                }
                [] => missing += 1,
                _ => ambiguous += 1,
            }
        }
        let mut msg = tr!(format!(
            "Без пути к ключу · {absent}\nФайл недоступен · {missing}\nНесколько совпадений · {ambiguous}\n"
        ));
        if files.is_empty() {
            return Err(tr!(format!(
                "{msg}\nВыберите строки без доступа. Для перенесённых файлов нажмите «Из папки». Если в сеансах сохранены только пароли, используйте CSV или общий пароль."
            )));
        }
        for (path, profiles) in &files {
            msg.push_str(&format!("\n{}\n", path.display()));
            for p in profiles {
                msg.push_str(&format!(
                    "  {} · {}@{}:{}\n",
                    p.name, p.user, p.host, p.port
                ))
            }
            if msg.len() > 48000 {
                return Err(tr!("Сузьте выбор через фильтр для проверки всех путей.").into());
            }
        }
        msg.push_str(tr!("\nПроверить формат и привязать указанные файлы в Windows? Существующий доступ сохранится. Ключи останутся на месте. Проверка входа потребует подключения."));
        if !approve(hwnd, &msg) {
            return Ok(false);
        }
        let (mut saved, mut failed) = (0, 0);
        for (path, profiles) in files {
            if !ordinary(&path) || !private_header(&path) {
                failed += profiles.len();
                continue;
            }
            let rows: Vec<_> = profiles.into_iter().cloned().collect();
            let report = crate::auth::assign_key(&rows, &path)?;
            saved += report.saved;
            failed += rows.len() - report.saved;
        }
        dialog(
            hwnd,
            &tr!(format!(
                "Привязано · {saved}\nПропущено при записи · {failed}\nПоддерживаются приватные ключи OpenSSH и PEM. Для PPK экспортируйте ключ в OpenSSH через PuTTYgen."
            )),
            MB_ICONINFORMATION,
        );
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn resolves_moba_placeholders_and_rejects_non_local_references() {
        let src = Path::new(r"C:\import");
        let home = Path::new(r"C:\home");
        assert_eq!(
            paths(r"_ProfileDir_\.ssh\id_ed25519", src, home, None),
            [home.join(r".ssh\id_ed25519")]
        );
        assert_eq!(
            paths(r"_MobaXtermDir_\keys\demo", src, home, None),
            [src.join(r"keys\demo")]
        );
        assert_eq!(paths("ключ", src, home, Some(src)), [src.join("ключ")]);
        for invalid in [r"..\file", r"\\example\test", r"C:relative", r"~\\host"] {
            assert!(paths(invalid, src, home, None).is_empty())
        }
    }
    #[test]
    fn key_detection_only_recognizes_private_formats() {
        let temp = tempfile::tempdir().unwrap();
        let f = temp.path().join("key");
        std::fs::write(&f, "ssh-ed25519 public").unwrap();
        assert!(!private_header(&f));
        std::fs::write(&f, "-----BEGIN OPENSSH PRIVATE KEY-----\nfixture").unwrap();
        assert!(private_header(&f));
    }
}
