use super::*;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use veyra_i18n::tr;

pub enum Edit {
    Begin(String, String),
    Review(Arc<Draft>),
    Publish(Box<Review>),
}
pub enum EditResult {
    Opened(Arc<Draft>),
    Reviewed(Box<Review>),
    Saved(Arc<Draft>, PathBuf),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Blob {
    size: u64,
    hash: [u8; 32],
}

#[derive(Clone, Copy, Eq, PartialEq)]
struct Version {
    blob: Blob,
    modified: u32,
    mode: u32,
    uid: u32,
    gid: u32,
}

impl Version {
    fn new((attrs, hash): (FileAttributes, [u8; 32])) -> Result<Self> {
        let mode = attrs.permissions.context(tr!("Нет данных о правах"))?;
        tr!(ensure!(
            attrs.is_regular() && mode & 0o7000 == 0,
            "Поддерживаются только обычные файлы без специальных прав"
        ));
        Ok(Self {
            blob: Blob {
                size: attrs.size.context(tr!("Неизвестный размер"))?,
                hash,
            },
            modified: attrs.mtime.context(tr!("Нет времени изменения"))?,
            mode: mode & 0o777,
            uid: attrs.uid.context(tr!("Нет владельца"))?,
            gid: attrs.gid.context(tr!("Нет группы"))?,
        })
    }

    fn matches(&self, attrs: &FileAttributes) -> bool {
        attrs.is_regular()
            && attrs.size == Some(self.blob.size)
            && attrs.permissions.map(|p| p & 0o7777) == Some(self.mode)
            && attrs.uid == Some(self.uid)
            && attrs.gid == Some(self.gid)
            && attrs.mtime == Some(self.modified)
    }
}

pub struct Draft {
    path: PathBuf,
    remote: String,
    original: Version,
}
impl Draft {
    pub fn path(&self) -> &Path {
        &self.path
    }
    pub fn remote(&self) -> &str {
        &self.remote
    }

    async fn begin(s: &Remote, dir: String, name: String) -> Result<Arc<Self>> {
        check_remote(&dir)?;
        let remote = remote_child(&dir, &name)?;
        let root = PathBuf::from(
            std::env::var_os("LOCALAPPDATA").context(tr!("Недоступен каталог черновиков"))?,
        )
        .join("Veyra/Edits");
        check_disk(&root)?;
        fs::create_dir_all(&root).await?;
        let cache = tempfile::Builder::new().prefix("edit-").tempdir_in(root)?;
        let path = local_child(cache.path(), &name)?;
        let mut file = fs::File::create_new(&path).await?;
        let original = Version::new(preview::download(s, remote.clone(), &mut file).await?)?;
        file.flush().await?;
        file.sync_all().await?;
        let _ = cache.keep();
        Ok(Arc::new(Self {
            path,
            remote,
            original,
        }))
    }
}

pub struct Review {
    draft: Arc<Draft>,
    edited: Blob,
    frozen: fs::File,
}
impl Review {
    pub fn summary(&self) -> String {
        let d = &self.draft;
        tr!(format!(
            "{}\n\nЧерновик на ПК\n{}\n\n{} → {} Б · права {:04o}\nSHA-256 новой версии\n{}\n\nПроверить оригинал и заменить файл на сервере? Копия прежнего содержимого останется рядом с черновиком. Дополнительные ACL и атрибуты не переносятся.",
            d.remote,
            d.path.display(),
            d.original.blob.size,
            self.edited.size,
            d.original.mode,
            hex::encode(self.edited.hash)
        ))
    }
}

async fn local(path: &Path) -> Result<fs::File> {
    let mut options = fs::OpenOptions::new();
    #[cfg(windows)]
    options.custom_flags(0x00200000);
    let src = options.read(true).open(path).await?;
    let meta = src.metadata().await?;
    tr!(ensure!(
        meta.is_file() && meta.len() <= preview::LIMIT,
        "Нужен обычный файл до 8 МиБ"
    ));
    Ok(src)
}

async fn inspect(path: &Path) -> Result<Blob> {
    stream_local(path, &mut tokio::io::sink()).await
}

async fn stream_local(path: &Path, out: &mut (impl tokio::io::AsyncWrite + Unpin)) -> Result<Blob> {
    let mut file = local(path).await?;
    let mut hash = Sha256::new();
    let mut size = 0;
    let mut buf = vec![0; 65536];
    loop {
        let n = file.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        size += n as u64;
        tr!(ensure!(size <= preview::LIMIT, "Черновик больше 8 МиБ"));
        hash.update(&buf[..n]);
        out.write_all(&buf[..n]).await?;
    }
    Ok(Blob {
        size,
        hash: hash.finalize().into(),
    })
}

pub(super) async fn execute(s: &Remote, action: Edit) -> Result<EditResult> {
    tr!(ensure!(
        s.atomic_replace,
        "Нет posix-rename@openssh.com. Скачайте копию и загрузите под новым именем."
    ));
    match action {
        Edit::Begin(dir, name) => Ok(EditResult::Opened(Draft::begin(s, dir, name).await?)),
        Edit::Review(draft) => {
            let mut frozen =
                fs::File::from_std(tempfile::tempfile_in(draft.path.parent().unwrap())?);
            let edited = stream_local(&draft.path, &mut frozen).await?;
            frozen.flush().await?;
            frozen.rewind().await?;
            tr!(ensure!(
                edited != draft.original.blob,
                "Изменений нет. Сохраните файл в редакторе."
            ));
            Ok(EditResult::Reviewed(Box::new(Review {
                draft,
                edited,
                frozen,
            })))
        }
        Edit::Publish(mut review) => publish(s, &mut review).await,
    }
}

async fn stage(s: &Remote, review: &mut Review, temp: &str) -> Result<()> {
    let v = review.draft.original;
    tr!(ensure!(
        inspect(&review.draft.path).await? == review.edited,
        "Черновик изменился. Подтвердите заново."
    ));
    let src = &mut review.frozen;
    let mut attrs = FileAttributes::empty();
    attrs.permissions = Some(0o600);
    let flags = OpenFlags::WRITE | OpenFlags::CREATE | OpenFlags::EXCLUDE;
    let h = s.open(temp, flags, attrs).await?.handle;
    let write = async {
        let created = s.fstat(&h).await?.attrs;
        tr!(ensure!(
            created.uid == Some(v.uid) && created.gid == Some(v.gid),
            "Невозможно сохранить владельца или группу"
        ));
        let mut at = 0;
        while at < review.edited.size {
            let n = s.write.min(65536).min((review.edited.size - at) as usize);
            let mut chunk = vec![0; n];
            src.read_exact(&mut chunk).await?;
            s.write(&h, at, chunk).await?;
            at += n as u64;
        }
        let mut attrs = FileAttributes::empty();
        attrs.permissions = Some(v.mode);
        s.fsetstat(&h, attrs).await?;
        if s.fsync {
            s.fsync(&h).await?;
        }
        Ok::<(), anyhow::Error>(())
    }
    .await;
    let close = s.close(h).await;
    if write.is_err() || close.is_err() {
        let _ = s.remove(temp).await;
    }
    write?;
    close?;
    Ok(())
}

async fn publish(s: &Remote, review: &mut Review) -> Result<EditResult> {
    let d = review.draft.clone();
    let changed = tr!("Конфликт. Оригинал изменился на сервере. Черновик оставлен на ПК.");
    ensure!(
        d.original.matches(&s.lstat(&d.remote).await?.attrs),
        "{changed}"
    );
    let dir = d.remote.rsplit_once('/').context(tr!("Путь сервера"))?.0;
    let mut token = [0; 16];
    getrandom::fill(&mut token).map_err(|e| anyhow::anyhow!("{e}"))?;
    let temp = format!("{dir}/.veyra-{}.tmp", hex::encode(token));
    stage(s, review, &temp).await?;
    let check = async {
        let next = Version::new(preview::download(s, temp.clone(), &mut tokio::io::sink()).await?)?;
        tr!(ensure!(
            next.blob == review.edited
                && next.mode == d.original.mode
                && next.uid == d.original.uid
                && next.gid == d.original.gid,
            "Неверные данные или права временной копии"
        ));
        let backup = tempfile::Builder::new()
            .prefix("original-")
            .suffix(".bak")
            .tempfile_in(d.path.parent().unwrap())?;
        let mut out = fs::File::from_std(backup.reopen()?);
        let saved = Version::new(preview::download(s, d.remote.clone(), &mut out).await?)?;
        ensure!(saved == d.original, "{changed}");
        out.flush().await?;
        out.sync_all().await?;
        drop(out);
        tr!(ensure!(
            inspect(&d.path).await? == review.edited,
            "Черновик изменился. Подтвердите заново."
        ));
        tr!(ensure!(
            next.matches(&s.lstat(&temp).await?.attrs),
            "Изменился временный файл"
        ));
        ensure!(saved.matches(&s.lstat(&d.remote).await?.attrs), "{changed}");
        let (_, path) = backup.keep()?;
        Ok::<_, anyhow::Error>((next, path))
    }
    .await;
    let (next, backup) = match check {
        Ok(value) => value,
        Err(e) => {
            let _ = s.remove(&temp).await;
            return Err(e);
        }
    };
    let uncertain = || {
        tr!(format!(
            "Проверьте результат на сервере перед повтором. Резервная копия\n{}",
            backup.display()
        ))
    };
    if let Err(e) = s.posix_rename(&temp, &d.remote).await {
        if matches!(e, Error::Status(_)) {
            let _ = s.remove(&temp).await;
        }
        return Err(anyhow::Error::from(e).context(uncertain()));
    }
    let actual = Version::new(
        preview::download(s, d.remote.clone(), &mut tokio::io::sink())
            .await
            .with_context(uncertain)?,
    )
    .with_context(uncertain)?;
    ensure!(next == actual, "{}", uncertain());
    Ok(EditResult::Saved(
        Arc::new(Draft {
            path: d.path.clone(),
            remote: d.remote.clone(),
            original: next,
        }),
        backup,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn review_binds_even_same_length_local_changes() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("draft");
        fs::write(&path, "abc").await?;
        let mut frozen = vec![];
        let original = stream_local(&path, &mut frozen).await?;
        fs::write(&path, "def").await?;
        assert_ne!(inspect(&path).await?, original);
        assert_eq!(frozen, b"abc");
        fs::File::create(&path)
            .await?
            .set_len(preview::LIMIT + 1)
            .await?;
        assert!(inspect(&path).await.is_err());
        Ok(())
    }

    #[test]
    fn original_requires_same_bytes_owner_mode_and_timestamp() -> Result<()> {
        let mut a = FileAttributes::empty();
        a.size = Some(2);
        a.uid = Some(12);
        a.gid = Some(30);
        a.permissions = Some(0o100640);
        a.mtime = Some(11);
        let v = Version::new((a.clone(), [0; 32]))?;
        assert!(v.matches(&a));
        assert!(v != Version::new((a.clone(), [1; 32]))?);
        a.uid = Some(13);
        assert!(!v.matches(&a));
        a.uid = Some(12);
        a.mtime = Some(12);
        assert!(!v.matches(&a));
        a.mtime = Some(11);
        a.permissions = Some(0o100600);
        assert!(!v.matches(&a));
        a.permissions = Some(0o104644);
        assert!(Version::new((a.clone(), [0; 32])).is_err());
        a.permissions = Some(0o120777);
        assert!(Version::new((a, [0; 32])).is_err());
        Ok(())
    }
}
