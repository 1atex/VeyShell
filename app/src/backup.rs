use crate::profiles::Book;
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use veyra_i18n::tr;

const FILES: [&str; 5] = [
    "profiles.tsv",
    "preferences.json",
    "hardware.json",
    "book-history.json",
    "profiles-order.json",
];
const DIRS: [&str; 3] = ["profiles.icons", "roles", "ssh"];
const MAGIC: &[u8; 8] = b"VEYRAB01";
const MAX: u64 = 128 * 1024 * 1024;

fn invalid() -> io::Error {
    io::Error::other(tr!("Повреждённая или несовместимая копия VeyShell"))
}
fn allowed(name: &str) -> bool {
    if FILES.contains(&name) {
        return true;
    }
    let Some((folder, file)) = name.split_once('/') else {
        return false;
    };
    if folder == "roles" && file == "library.json" {
        return true;
    }
    let (size, ext) = match folder {
        "roles" | "ssh" => (64, ".json"),
        "profiles.icons" => (32, ".bgra"),
        _ => return false,
    };
    file.strip_suffix(ext).is_some_and(|id| {
        id.len() == size
            && id
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    })
}

fn check(path: &Path, is_dir: bool) -> io::Result<()> {
    let meta = path.symlink_metadata()?;
    if meta.file_attributes() & 0x400 != 0 || meta.is_dir() != is_dir {
        return Err(invalid());
    }
    Ok(())
}
fn names(dir: &Path) -> io::Result<Vec<String>> {
    let mut list = Vec::new();
    for file in FILES {
        if dir.join(file).try_exists()? {
            list.push(file.to_owned())
        }
    }
    for folder in DIRS {
        let path = dir.join(folder);
        if !path.try_exists()? {
            continue;
        }
        check(&path, true)?;
        for entry in path.read_dir()? {
            let name = format!("{folder}/{}", entry?.file_name().to_string_lossy());
            if allowed(&name) {
                list.push(name)
            }
            if list.len() > 16384 {
                return Err(invalid());
            }
        }
    }
    Ok(list)
}

fn digest(file: &mut File, n: u64) -> io::Result<[u8; 32]> {
    use std::io::{Seek, SeekFrom};
    file.seek(SeekFrom::Start(0))?;
    let mut h = Sha256::new();
    let mut remaining = n;
    let mut buf = [0; 32768];
    while remaining > 0 {
        let part = remaining.min(buf.len() as u64) as usize;
        file.read_exact(&mut buf[..part])?;
        h.update(&buf[..part]);
        remaining -= part as u64;
    }
    Ok(h.finalize().into())
}

pub fn export(dir: &Path, dest: &Path) -> io::Result<()> {
    use std::io::Seek;
    let mut tmp = tempfile::NamedTempFile::new_in(dest.parent().ok_or_else(invalid)?)?;
    let out = tmp.as_file_mut();
    let files = names(dir)?;
    if !files.iter().any(|f| f == "profiles.tsv") {
        return Err(io::Error::other(tr!("В книге ещё нет профилей")));
    }
    out.write_all(MAGIC)?;
    for name in files {
        let path = dir.join(&name);
        check(&path, false)?;
        let mut src = File::open(path)?;
        let n = src.metadata()?.len();
        if n > 8 * 1024 * 1024 || out.stream_position()? + n + 100 > MAX {
            return Err(io::Error::other(tr!("Превышен размер архива")));
        }
        out.write_all(&[name.len() as u8])?;
        out.write_all(name.as_bytes())?;
        out.write_all(&(n as u32).to_le_bytes())?;
        if io::copy(&mut (&mut src).take(n + 1), out)? != n {
            return Err(invalid());
        }
    }
    let len = out.stream_position()?;
    let sum = digest(out, len)?;
    out.write_all(&sum)?;
    out.sync_all()?;
    tmp.persist_noclobber(dest)?;
    Ok(())
}

pub struct Prepared {
    stage: tempfile::TempDir,
    pub count: usize,
}
fn read<const N: usize>(src: &mut File) -> io::Result<[u8; N]> {
    let mut buf = [0; N];
    src.read_exact(&mut buf)?;
    Ok(buf)
}
impl Prepared {
    pub fn open(dir: &Path, path: &Path) -> io::Result<Self> {
        use std::io::{Seek, SeekFrom};
        let mut src = File::open(path)?;
        let len = src.metadata()?.len();
        if !(40..=MAX + 32).contains(&len) {
            return Err(invalid());
        }
        let end = len - 32;
        let expected = digest(&mut src, end)?;
        if read::<32>(&mut src)? != expected {
            return Err(invalid());
        }
        src.seek(SeekFrom::Start(0))?;
        if &read::<8>(&mut src)? != MAGIC {
            return Err(invalid());
        }
        fs::create_dir_all(dir)?;
        let stage = tempfile::Builder::new()
            .prefix("restore-")
            .tempdir_in(dir)?;
        let mut entries = 0;
        while src.stream_position()? < end {
            entries += 1;
            let [size] = read(&mut src)?;
            let mut raw = vec![0; size as usize];
            src.read_exact(&mut raw)?;
            let name = String::from_utf8(raw).map_err(|_| invalid())?;
            let n = u32::from_le_bytes(read(&mut src)?) as u64;
            if entries > 16384
                || !allowed(&name)
                || n > 8 * 1024 * 1024
                || src.stream_position()? + n > end
            {
                return Err(invalid());
            }
            let dst = stage.path().join(&name);
            fs::create_dir_all(dst.parent().ok_or_else(invalid)?)?;
            let mut output = File::create_new(&dst)?;
            if io::copy(&mut (&mut src).take(n), &mut output)? != n {
                return Err(invalid());
            }
            output.sync_all()?;
            if name.ends_with(".json") {
                serde_json::from_reader::<_, serde::de::IgnoredAny>(File::open(&dst)?)
                    .map_err(|_| invalid())?;
            } else if name.ends_with(".bgra") && n != veyra_ui::THUMB_BYTES as u64 {
                return Err(invalid());
            }
        }
        let book = Book::open(stage.path().join("profiles.tsv"))?;
        if book.entries.is_empty() {
            return Err(invalid());
        }
        Ok(Self {
            stage,
            count: book.entries.len(),
        })
    }

    pub fn replace(self, dir: &Path, book: &Book) -> io::Result<Option<PathBuf>> {
        let lock = tempfile::Builder::new().prefix("book-").tempfile_in(dir)?;
        drop(lock.persist_noclobber(dir.join("profiles.tmp"))?);
        let _cleanup = Lock(dir.join("profiles.tmp"));
        if Book::open(dir.join("profiles.tsv"))?.entries != book.entries {
            return Err(io::Error::other(tr!(
                "Книга изменилась. Перезапустите VeyShell."
            )));
        }
        let rollback = tempfile::Builder::new()
            .prefix("before-restore-")
            .tempdir_in(dir)?;
        let mut moves = Vec::<(PathBuf, PathBuf)>::new();
        let mut previous = false;
        let mut swap = |src: PathBuf, dst: PathBuf| -> io::Result<()> {
            fs::rename(&src, &dst)?;
            moves.push((src, dst));
            Ok(())
        };
        let mut apply = || -> io::Result<()> {
            for name in FILES.into_iter().chain(DIRS) {
                let dst = dir.join(name);
                let from = self.stage.path().join(name);
                if dst.try_exists()? {
                    check(&dst, DIRS.contains(&name))?;
                    swap(dst.clone(), rollback.path().join(name))?;
                    previous = true;
                }
                if from.exists() {
                    swap(from, dst)?
                }
            }
            Ok(())
        };
        if let Err(e) = apply() {
            let mut failed = false;
            for (source, target) in moves.into_iter().rev() {
                failed |= fs::rename(target, source).is_err();
            }
            if failed {
                return Err(io::Error::other(tr!(format!(
                    "Сбой отката. Резервные данные в {}",
                    rollback.keep().display()
                ))));
            }
            return Err(e);
        }
        Ok(previous.then(|| rollback.keep()))
    }
}

struct Lock(PathBuf);
impl Drop for Lock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn portable_profiles_preserve_order_and_roles_and_exclude_secrets() -> io::Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path();
        let src = root.join("src");
        let dst = root.join("new");
        fs::create_dir_all(src.join("roles"))?;
        fs::write(
            src.join("profiles.tsv"),
            "Box\tEU/Test\tlocalhost\t22\tguest\n",
        )?;
        fs::write(src.join("preferences.json"), r#"{"favorites":[]}"#)?;
        fs::write(src.join("roles/library.json"), "{}")?;
        fs::write(src.join("viewers.json"), "sensitive")?;
        fs::write(src.join("known_hosts"), "sensitive")?;
        let archive = root.join("book.veyra");
        export(&src, &archive)?;
        assert!(export(&src, &archive).is_err());
        let mut data = fs::read(&archive)?;
        assert!(!data.windows(9).any(|s| s == b"sensitive"));
        let original = Book::open(dst.join("profiles.tsv"))?;
        Prepared::open(&dst, &archive)?.replace(&dst, &original)?;
        for file in ["profiles.tsv", "roles/library.json", "preferences.json"] {
            assert_eq!(fs::read(src.join(file))?, fs::read(dst.join(file))?)
        }
        assert!(!dst.join("profiles.tmp").exists());
        data[19] ^= 1;
        fs::write(&archive, data)?;
        assert!(Prepared::open(&dst, &archive).is_err());
        for path in [
            "../profiles.tsv",
            r"ssh\..\profiles.tsv",
            "roles/C:/x.json",
            "keys/secret",
            "viewers.json",
        ] {
            assert!(!allowed(path))
        }
        Ok(())
    }
}
