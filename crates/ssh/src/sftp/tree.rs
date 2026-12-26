use super::*;
use futures_util::{StreamExt, stream};
use serde::{Deserialize, Serialize};
use std::os::windows::fs::MetadataExt;
use std::sync::atomic::{AtomicUsize, Ordering};
use veyra_i18n::tr;

pub(super) const MAX_NODES: usize = 65_536;
pub(super) const MAX_NAMES: usize = 8 * 1024 * 1024;

#[derive(Default)]
struct Budget {
    nodes: AtomicUsize,
    names: AtomicUsize,
}
impl Budget {
    fn push(&self, rows: &mut Vec<Entry>, e: Entry) -> Result<()> {
        tr!(ensure!(
            rows.len() < MAX_ROWS,
            "В каталоге больше {MAX_ROWS} элементов"
        ));
        let bytes = e.path.len() + e.link.as_ref().map_or(0, String::len);
        tr!(ensure!(
            self.nodes.fetch_add(1, Ordering::Relaxed) < MAX_NODES
                && self.names.fetch_add(bytes, Ordering::Relaxed) + bytes <= MAX_NAMES,
            "Превышен лимит дерева файлов"
        ));
        rows.push(e);
        Ok(())
    }
}

#[derive(Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct Entry {
    pub path: String,
    pub size: Option<u64>,
    pub modified: Option<u64>,
    #[serde(default)]
    pub mode: Option<u32>,
    #[serde(default)]
    pub link: Option<String>,
}
impl Entry {
    pub fn is_dir(&self) -> bool {
        self.size.is_none()
    }
    pub fn same_source(&self, other: &Entry) -> bool {
        self.path == other.path
            && self.modified == other.modified
            && self.size == other.size
            && self.link == other.link
            && (self.mode.is_none() || self.mode == other.mode)
    }
    fn link(path: String) -> Self {
        Self {
            path,
            size: Some(0),
            mode: None,
            link: Some(String::new()),
            modified: None,
        }
    }
    pub fn local(path: String, m: &std::fs::Metadata) -> Result<Self> {
        if m.is_symlink() {
            return Ok(Self::link(path));
        }
        tr!(ensure!(
            m.file_attributes() & 0x400 == 0 && (m.is_file() || m.is_dir()),
            "Ссылка или особый файл · {path}"
        ));
        Ok(Self {
            path,
            size: m.is_file().then_some(m.len()),
            mode: None,
            link: None,
            modified: m.is_file().then_some(m.last_write_time()),
        })
    }
    pub fn remote(path: String, m: &FileAttributes) -> Result<Self> {
        if m.is_symlink() {
            return Ok(Self::link(path));
        }
        tr!(ensure!(
            m.is_regular() || m.is_dir(),
            "Ссылка или особый файл · {path}"
        ));
        let size = if m.is_dir() {
            None
        } else {
            Some(m.size.context(tr!("Сервер не сообщил размер"))?)
        };
        Ok(Self {
            path,
            size,
            mode: m
                .permissions
                .map(|bits| metadata::permissions(bits, m.is_dir())),
            link: None,
            modified: if m.is_dir() {
                None
            } else {
                m.mtime.map(u64::from)
            },
        })
    }
    pub fn matches_local(&self, m: &std::fs::Metadata) -> Result<()> {
        tr!(ensure!(
            {
                let now = Self::local(self.path.clone(), m)?;
                now.same_source(self)
            },
            "Локальный файл изменился · {}",
            self.path
        ));
        Ok(())
    }
    pub fn matches_remote(&self, m: &FileAttributes) -> Result<()> {
        tr!(ensure!(
            self.same_source(&Self::remote(self.path.clone(), m)?),
            "Файл на сервере изменился · {}",
            self.path
        ));
        Ok(())
    }
}
pub(super) struct Paths {
    pub local: PathBuf,
    pub remote: String,
}
impl Record {
    pub(super) fn paths(&self, relative: &str, stage: bool) -> Result<Paths> {
        let spec = &self.spec;
        let temp = self.stage();
        let mut local = local_child(
            &spec.local,
            if !spec.upload && stage {
                &temp
            } else {
                &spec.name
            },
        )?;
        let mut remote = remote_child(
            &spec.remote,
            if spec.upload && stage {
                &temp
            } else {
                &spec.name
            },
        )?;
        if !relative.is_empty() {
            for name in relative.split('/') {
                local = local_child(&local, name)?;
                remote = remote_child(&remote, name)?;
            }
        }
        tr!(ensure!(
            remote.len() <= 4096,
            "Слишком длинный путь · {relative}"
        ));
        Ok(Paths { local, remote })
    }
}
async fn local_info(path: &Path) -> Result<Option<std::fs::Metadata>> {
    match fs::symlink_metadata(path).await {
        Ok(m) => Ok(Some(m)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}
pub(super) async fn destination(s: &Remote, p: &Paths, upload: bool) -> Result<Option<Entry>> {
    if upload {
        match s.lstat(p.remote.clone()).await {
            Ok(m) => Ok(Some(Entry::remote(String::new(), &m.attrs)?)),
            Err(Error::Status(status)) if status.status_code == StatusCode::NoSuchFile => Ok(None),
            Err(e) => Err(e.into()),
        }
    } else {
        local_info(&p.local)
            .await?
            .map(|m| Entry::local(String::new(), &m))
            .transpose()
    }
}
pub(super) async fn scan(s: &Remote, record: &Record, task: &Transfer) -> Result<Vec<Entry>> {
    let spec = &record.spec;
    let r = record.paths("", false)?;
    let root = if spec.upload {
        let path = r.local;
        tokio::task::spawn_blocking(move || {
            metadata::local(&path, String::new(), &std::fs::symlink_metadata(&path)?)
        })
        .await??
    } else {
        metadata::remote(
            s,
            &r.remote,
            String::new(),
            &s.lstat(r.remote.clone()).await?.attrs,
        )
        .await?
    };
    tr!(ensure!(
        root.size.is_none() == spec.folder,
        "Тип источника изменился"
    ));
    // Account for entries while parallel folders are being read, before collecting a level.
    let budget = Arc::new(Budget::default());
    let mut list = Vec::new();
    budget.push(&mut list, root)?;
    let mut first = 0;
    while first < list.len() {
        let end = list.len();
        let mut next = Vec::new();
        {
            let folders = stream::iter(first..end)
                .filter(|&i| std::future::ready(list[i].size.is_none()))
                .map(|i| children(s, record, &list[i].path, budget.clone()))
                .buffered(s.parallel.min(4));
            tokio::pin!(folders);
            while let Some(group) = folders.next().await {
                task.ready().await?;
                next.extend(group?);
            }
        }
        list.extend(next);
        first = end;
    }
    Ok(list)
}
async fn children(s: &Remote, job: &Record, dir: &str, budget: Arc<Budget>) -> Result<Vec<Entry>> {
    let p = job.paths(dir, false)?;
    let prefix = if dir.is_empty() {
        String::new()
    } else {
        format!("{dir}/")
    };
    let mut entries = if job.spec.upload {
        tokio::task::spawn_blocking(move || -> Result<Vec<Entry>> {
            let mut rows = Vec::new();
            for item in std::fs::read_dir(p.local)? {
                let e = item?;
                let name = e
                    .file_name()
                    .into_string()
                    .map_err(|_| tr!(anyhow::anyhow!("Имя файла не представимо в UTF-8")))?;
                local_child(Path::new(""), &name)?;
                budget.push(
                    &mut rows,
                    metadata::local(&e.path(), format!("{prefix}{name}"), &e.metadata()?)?,
                )?;
            }
            Ok(rows)
        })
        .await??
    } else {
        let mut seen = std::collections::HashSet::new();
        let mut rows = Vec::new();
        for (name, meta) in remote_entries(s, &p.remote, true).await? {
            local_child(Path::new(""), &name)?;
            tr!(ensure!(
                seen.insert(name.to_uppercase()),
                "Совпадающие имена в Windows · {prefix}{name}"
            ));
            budget.push(
                &mut rows,
                metadata::remote(
                    s,
                    &remote_child(&p.remote, &name)?,
                    format!("{prefix}{name}"),
                    &meta,
                )
                .await?,
            )?;
        }
        rows
    };
    entries.sort_unstable_by(|a, b| a.path.cmp(&b.path));
    Ok(entries)
}
pub(super) async fn mkdir(s: &Remote, p: Paths, upload: bool, resume: bool) -> Result<()> {
    if resume && let Some(entry) = destination(s, &p, upload).await? {
        tr!(ensure!(
            entry.size.is_none(),
            "Временная папка заменена файлом"
        ));
        return Ok(());
    }
    if upload {
        s.mkdir(
            p.remote,
            FileAttributes {
                permissions: Some(0o700),
                ..FileAttributes::empty()
            },
        )
        .await?;
    } else {
        fs::create_dir(p.local).await?
    }
    Ok(())
}
pub(super) async fn discard(s: &Remote, job: &Arc<Record>) -> Result<()> {
    let record = job.clone();
    if let Some(tree) = tokio::task::spawn_blocking(move || record.snapshot()).await?? {
        return discard_tree(s, job, &tree).await;
    }
    job.forget()
}
pub(super) async fn discard_tree(s: &Remote, job: &Record, tree: &[Entry]) -> Result<()> {
    let mut owned = vec![];
    for e in tree {
        let p = job.paths(&e.path, true)?;
        if let Some(found) = destination(s, &p, job.spec.upload).await? {
            tr!(ensure!(
                found.size.is_none() == e.size.is_none(),
                "Тип временной копии изменился"
            ));
            owned.push(e);
        } else if e.path.is_empty() {
            return job.forget();
        }
    }
    for e in owned.into_iter().rev() {
        let p = job.paths(&e.path, true)?;
        if job.spec.upload {
            if e.is_dir() {
                s.rmdir(p.remote).await?;
            } else {
                s.remove(p.remote).await?;
            }
        } else {
            tokio::task::spawn_blocking(move || metadata::remove_local(&p.local)).await??;
        }
    }
    job.forget()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pending_directories_share_the_scan_budget() -> Result<()> {
        let budget = Budget::default();
        budget.names.store(MAX_NAMES - 6, Ordering::Relaxed);
        let mut a = Vec::new();
        let mut b = Vec::new();
        let mut entry = Entry::link("dir/a".into());
        entry.link = Some("b".into());
        budget.push(&mut a, entry)?;
        assert!(budget.push(&mut b, Entry::link("dir/b".into())).is_err());
        assert!(b.is_empty());
        Ok(())
    }
}
