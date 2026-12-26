use super::*;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{Read, Write},
    os::windows::fs::FileExt,
};
use veyra_i18n::tr;

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq)]
pub struct Spec {
    pub local: PathBuf,
    pub remote: String,
    pub name: String,
    pub upload: bool,
    pub folder: bool,
    #[serde(default)]
    pub merge: bool,
}
impl Spec {
    pub fn validate(&self) -> Result<()> {
        check_disk(&self.local)?;
        local_child(&self.local, &self.name)?;
        check_remote(&self.remote)?;
        remote_child(&self.remote, &self.name)?;
        Ok(())
    }
}

pub struct Store(PathBuf, pub(super) Option<direct::Peer>);
pub struct Record {
    pub spec: Spec,
    path: PathBuf,
    _lease: File,
    pub progress: Option<(u64, u64)>,
}
impl Store {
    pub(crate) fn new(home: PathBuf, address: &str, user: &str, key: &str) -> Self {
        let hash = Sha256::digest(format!("v1\0{address}\0{user}\0{key}"));
        Self(home.join(hex::encode(hash)), None)
    }
    // Session metadata only. Never written to the resumable transfer queue.
    pub(crate) fn with_peer(mut self, login: &crate::Login, public_key: String) -> Self {
        self.1 = Some(direct::Peer::new(login, public_key));
        self
    }
    pub(super) fn save_batch(
        &self,
        mut specs: Vec<Spec>,
        from_shell: bool,
    ) -> Result<Vec<Arc<Record>>> {
        tr!(ensure!(
            (1..=32).contains(&specs.len()),
            "Выберите от 1 до 32 файлов или папок"
        ));
        for spec in &mut specs {
            spec.validate()?;
            if from_shell {
                use std::os::windows::fs::MetadataExt;
                let path = spec.local.join(&spec.name);
                let meta = fs::symlink_metadata(path)
                    .context(tr!("Не удалось открыть перетащенный файл"))?;
                tr!(ensure!(
                    meta.file_attributes() & 0x400 == 0 && (meta.is_file() || meta.is_dir()),
                    "Перетащите обычный файл или папку без перенаправления"
                ));
                spec.folder = meta.is_dir();
            }
        }
        let mut jobs = Vec::with_capacity(specs.len());
        for spec in specs {
            match self.save(spec) {
                Ok(job) => jobs.push(job),
                Err(e) => {
                    for job in jobs {
                        let _ = job.forget();
                    }
                    return Err(e);
                }
            }
        }
        Ok(jobs)
    }

    pub(super) fn save(&self, spec: Spec) -> Result<Arc<Record>> {
        spec.validate()?;
        fs::create_dir_all(&self.0)?;
        let mut id = [0; 16];
        getrandom::fill(&mut id).map_err(|e| anyhow::anyhow!("{e}"))?;
        let path = self.0.join(format!("{}.json", hex::encode(id)));
        let file = write_new(&path, &spec, true)?;
        Ok(Arc::new(Record {
            spec,
            path,
            _lease: file,
            progress: None,
        }))
    }
    pub(super) fn load(&self) -> Result<Vec<Arc<Record>>> {
        if !self.0.try_exists()? {
            return Ok(vec![]);
        }
        let mut paths = Vec::new();
        for row in fs::read_dir(&self.0)? {
            let item = row?;
            let path = item.path();
            if path.extension().is_some_and(|s| s == "json")
                && item.file_type()?.is_file()
                && path
                    .file_stem()
                    .and_then(|v| v.to_str())
                    .is_some_and(|s| s.len() == 32 && s.bytes().all(|c| c.is_ascii_hexdigit()))
            {
                paths.push((item.metadata()?.modified()?, path));
            }
        }
        paths.sort_unstable();
        let mut records = vec![];
        for (_, path) in paths {
            let mut file = match File::options().read(true).write(true).open(&path) {
                Ok(f) => f,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e.into()),
            };
            match file.try_lock() {
                Ok(()) => {}
                Err(std::fs::TryLockError::WouldBlock) => continue,
                Err(e) => return Err(e.into()),
            }
            let spec: Spec =
                serde_json::from_reader(std::io::BufReader::new((&mut file).take(128 * 1024)))?;
            spec.validate()?;
            let mut record = Record {
                spec,
                path,
                _lease: file,
                progress: None,
            };
            record.progress = record.summary().ok().flatten();
            records.push(Arc::new(record));
            if records.len() == 32 {
                break;
            }
        }
        Ok(records)
    }
}
fn write_new(path: &Path, data: &impl Serialize, lease: bool) -> Result<File> {
    let mut tmp = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
    {
        let mut w = std::io::BufWriter::new(tmp.as_file_mut());
        serde_json::to_writer(&mut w, data)?;
        w.flush()?;
    }
    tmp.as_file().sync_data()?;
    // Another tab can restore the manifest as soon as the rename completes.
    if lease {
        tmp.as_file().try_lock()?;
    }
    Ok(tmp.persist_noclobber(path)?)
}
impl Record {
    fn summary(&self) -> Result<Option<(u64, u64)>> {
        let mut positions = std::io::BufReader::new(File::open(self.path.with_extension("pos"))?);
        let mut done = 0u64;
        let mut total = 0u64;
        let mut eof = false;
        let count = self.visit_snapshot(|_, e| {
            let size = e.size.unwrap_or_default();
            total = total.saturating_add(size);
            if !eof {
                let mut pair = [0; 16];
                match positions.read_exact(&mut pair) {
                    Ok(()) => done = done.saturating_add(decode(&pair).min(size)),
                    Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => eof = true,
                    Err(e) => return Err(e.into()),
                }
            }
            Ok(())
        })?;
        Ok(count.map(|_| (done, total)))
    }
    pub fn stage(&self) -> String {
        format!(
            ".veyra-{}.part",
            self.path.file_stem().unwrap().to_string_lossy()
        )
    }
    pub(super) fn snapshot(&self) -> Result<Option<Vec<tree::Entry>>> {
        let mut entries = Vec::new();
        let count = self.visit_snapshot(|_, e| {
            entries.push(e);
            Ok(())
        })?;
        Ok(count.map(|_| entries))
    }
    pub(super) fn prepare_snapshot(&self, tree: &[tree::Entry]) -> Result<bool> {
        fn msg_changed() -> &'static str {
            tr!("Источник изменился. Отмените задание и начните заново.")
        }
        let count = self.visit_snapshot(|i, e| {
            ensure!(
                tree.get(i).is_some_and(|new| e.same_source(new)),
                msg_changed()
            );
            Ok(())
        })?;
        if let Some(n) = count {
            ensure!(n == tree.len(), msg_changed());
            Ok(true)
        } else {
            self.save_tree(tree)?;
            Ok(false)
        }
    }
    fn visit_snapshot(
        &self,
        visit: impl FnMut(usize, tree::Entry) -> Result<()>,
    ) -> Result<Option<usize>> {
        use serde::de::{Deserializer, Error, SeqAccess, Visitor};
        struct Entries<F>(F);
        impl<'de, F: FnMut(usize, tree::Entry) -> Result<()>> Visitor<'de> for Entries<F> {
            type Value = usize;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(tr!("список файлов"))
            }
            fn visit_seq<A: SeqAccess<'de>>(mut self, mut seq: A) -> Result<usize, A::Error> {
                let mut count = 0;
                let mut names = 0;
                while let Some(e) = seq.next_element::<tree::Entry>()? {
                    names += e.path.len() + e.link.as_ref().map_or(0, String::len);
                    if count >= tree::MAX_NODES || names > tree::MAX_NAMES {
                        return Err(A::Error::custom(tr!("Превышен лимит дерева файлов")));
                    }
                    (self.0)(count, e).map_err(A::Error::custom)?;
                    count += 1;
                }
                Ok(count)
            }
        }
        let p = self.path.with_extension("tree");
        if !p.try_exists()? {
            return Ok(None);
        }
        let f = File::open(p)?;
        tr!(ensure!(
            f.metadata()?.len() <= 48 * 1024 * 1024,
            "Повреждён список файлов"
        ));
        let mut json = serde_json::Deserializer::from_reader(std::io::BufReader::new(f));
        let count = json.deserialize_seq(Entries(visit))?;
        json.end()?;
        Ok(Some(count))
    }
    pub(super) fn save_tree(&self, tree: &[tree::Entry]) -> Result<()> {
        write_new(&self.path.with_extension("tree"), &tree, false)?;
        Ok(())
    }
    pub(super) fn offsets(&self) -> Result<Offsets> {
        Ok(Offsets(
            File::options()
                .create(true)
                .truncate(false)
                .read(true)
                .write(true)
                .open(self.path.with_extension("pos"))?,
        ))
    }
    pub(super) fn forget(&self) -> Result<()> {
        fs::remove_file(&self.path)?;
        for ext in ["pos", "tree"] {
            let _ = fs::remove_file(self.path.with_extension(ext));
        }
        Ok(())
    }
}

fn decode(pair: &[u8]) -> u64 {
    let x = u64::from_le_bytes(pair[..8].try_into().unwrap());
    if pair[8..] == (!x).to_le_bytes() {
        x
    } else {
        0
    }
}
pub(super) struct Offsets(File);
impl Offsets {
    pub fn resume_at(&self, i: usize, available: u64) -> Result<u64> {
        let saved = self.read(i)?;
        let start = saved.min(available);
        // A pipelined write can grow a recreated file before its first ACK.
        if start != saved {
            self.save(i, start)?;
        }
        Ok(start)
    }
    pub fn read(&self, i: usize) -> Result<u64> {
        let mut pair = [0; 16];
        let n = self.0.seek_read(&mut pair, i as u64 * 16)?;
        Ok(if n == 16 { decode(&pair) } else { 0 })
    }
    pub fn save(&self, i: usize, bytes: u64) -> Result<()> {
        let mut pair = [0; 16];
        pair[..8].copy_from_slice(&bytes.to_le_bytes());
        pair[8..].copy_from_slice(&(!bytes).to_le_bytes());
        tr!(ensure!(
            self.0.seek_write(&pair, i as u64 * 16)? == 16,
            "Не удалось сохранить позицию передачи"
        ));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn batch_rejects_invalid_tail_and_detects_external_directory_type() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let store = Store::new(tmp.path().into(), "[host]:22", "user", "key");
        let spec = |name: &str| Spec {
            remote: "/tmp".into(),
            local: tmp.path().into(),
            name: name.into(),
            upload: true,
            folder: false,
            merge: false,
        };
        fs::create_dir(tmp.path().join("dir"))?;
        assert!(
            store
                .save_batch(vec![spec("dir"), spec("../outside")], false)
                .is_err()
        );
        assert!(
            store
                .save_batch(vec![spec("dir"), spec("missing")], true)
                .is_err()
        );
        assert!(store.load()?.is_empty());
        fs::write(tmp.path().join("file"), b"ok")?;
        let jobs = store.save_batch(vec![spec("dir"), spec("file")], true)?;
        assert_eq!(jobs.len(), 2);
        assert!(jobs[0].spec.folder && !jobs[1].spec.folder);
        drop(jobs);
        assert_eq!(store.load()?.len(), 2);
        Ok(())
    }
    #[test]
    fn shorter_or_missing_stage_invalidates_stale_positions() -> Result<()> {
        let pos = Offsets(tempfile::tempfile()?);
        pos.save(1, 900)?;
        pos.save(2, 600)?;
        assert_eq!(pos.resume_at(1, 300)?, 300);
        assert_eq!(pos.resume_at(2, 0)?, 0);
        assert_eq!(pos.resume_at(1, 900)?, 300);
        assert_eq!(pos.resume_at(2, 600)?, 0);
        Ok(())
    }
    #[test]
    fn torn_offset_restarts_from_zero() -> Result<()> {
        let tmp = tempfile::tempfile()?;
        let pos = Offsets(tmp);
        pos.save(0, 456)?;
        pos.0.seek_write(&[0xAA], 4)?;
        assert_eq!(pos.read(0)?, 0);
        pos.0.set_len(11)?;
        assert_eq!(pos.read(0)?, 0);
        Ok(())
    }
    #[test]
    fn local_tree_snapshot_preserves_offsets_and_rejects_escape() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::new(dir.path().into(), "[host]:22", "root", "key");
        let job = store.save(Spec {
            local: PathBuf::from("C:\\work"),
            remote: "/tmp".into(),
            name: "project".into(),
            folder: true,
            merge: false,
            upload: false,
        })?;
        let staged = job.paths("data/тест.csv", true)?;
        assert_eq!(staged.remote, "/tmp/project/data/тест.csv");
        assert!(staged.local.starts_with(job.spec.local.join(job.stage())));
        for path in [
            "../other",
            "data//archive",
            "data/COM1",
            "/absolute",
            "data/..",
            "dir\\file",
        ] {
            assert!(job.paths(path, true).is_err());
        }
        let src = dir.path().join("input");
        fs::write(&src, b"test")?;
        job.save_tree(&[
            tree::Entry::local("".into(), &dir.path().metadata()?)?,
            tree::Entry::local("input".into(), &src.metadata()?)?,
        ])?;
        let mut original = job.snapshot()?.unwrap();
        assert!(job.prepare_snapshot(&original)?);
        assert!(job.prepare_snapshot(&original[..1]).is_err());
        original[1].size = Some(8);
        assert!(job.prepare_snapshot(&original).is_err());
        original.push(tree::Entry::local("extra".into(), &src.metadata()?)?);
        original[1].size = Some(4);
        assert!(job.prepare_snapshot(&original).is_err());
        job.offsets()?.save(1, 3)?;
        drop(job);
        let jobs = store.load()?;
        assert_eq!(jobs[0].progress, Some((3, 4)));
        fs::write(&src, b"changed")?;
        assert!(
            jobs[0].snapshot()?.unwrap()[1]
                .matches_local(&src.metadata()?)
                .is_err()
        );
        Ok(())
    }
    #[test]
    fn leases_scope_and_checkpoints() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let store = Store::new(tmp.path().into(), "host", "user", "key");
        let job = store.save(Spec {
            local: PathBuf::from("C:\\test"),
            remote: "/tmp".into(),
            name: "1.bin".into(),
            upload: true,
            folder: false,
            merge: false,
        })?;
        let pos = job.offsets()?;
        assert_eq!(pos.read(0)?, 0);
        pos.save(1, 1u64 << 35)?;
        assert_eq!(pos.read(1)?, 1u64 << 35);
        assert_eq!(pos.read(0)?, 0);
        assert!(store.load()?.is_empty());
        drop((job, pos));
        assert!(
            Store::new(tmp.path().into(), "host", "user", "other")
                .load()?
                .is_empty()
        );
        assert!(
            Store::new(tmp.path().into(), "host", "another", "key")
                .load()?
                .is_empty()
        );
        let jobs = store.load()?;
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].offsets()?.read(1)?, 1u64 << 35);
        jobs[0].forget()?;
        drop(jobs);
        assert!(store.load()?.is_empty());
        Ok(())
    }
}
