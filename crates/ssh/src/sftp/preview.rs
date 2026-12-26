use super::*;
use futures_util::{StreamExt, stream::FuturesOrdered};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use veyra_i18n::tr;

pub(super) const LIMIT: u64 = 8 * 1024 * 1024;

pub struct Snapshot {
    _dir: tempfile::TempDir,
    path: PathBuf,
}
impl Snapshot {
    pub fn path(&self) -> &Path {
        &self.path
    }
}

fn check_size(size: u64) -> Result<()> {
    tr!(ensure!(
        size <= LIMIT,
        "Для просмотра доступны файлы до 8 МиБ."
    ));
    Ok(())
}

pub(super) async fn copy(s: Option<&Remote>, dir: &str, name: &str) -> Result<Snapshot> {
    let cache = tempfile::Builder::new().prefix("veyra-view-").tempdir()?;
    let path = local_child(cache.path(), name)?;
    let mut dst = fs::File::create_new(&path).await?;
    if let Some(s) = s {
        check_remote(dir)?;
        download(s, remote_child(dir, name)?, &mut dst).await?;
    } else {
        check_disk(Path::new(dir))?;
        let source = local_child(Path::new(dir), name)?;
        let meta = fs::symlink_metadata(&source).await?;
        tr!(ensure!(
            meta.is_file(),
            "Для просмотра выберите обычный файл"
        ));
        check_size(meta.len())?;
        let mut src = fs::File::open(source).await?.take(meta.len());
        let bytes = tokio::io::copy(&mut src, &mut dst).await?;
        tr!(ensure!(bytes == meta.len(), "Размер файла изменился"));
    }
    dst.flush().await?;
    Ok(Snapshot { _dir: cache, path })
}

pub(super) async fn download(
    s: &Remote,
    path: String,
    dst: &mut (impl tokio::io::AsyncWrite + Unpin),
) -> Result<(FileAttributes, [u8; 32])> {
    use sha2::{Digest, Sha256};
    let mut sha = Sha256::new();
    let meta = s.lstat(path.clone()).await?.attrs;
    tr!(ensure!(
        meta.is_regular(),
        "Для просмотра выберите обычный файл"
    ));
    let size = meta.size.context(tr!("Неизвестный размер файла"))?;
    check_size(size)?;
    let h = s
        .open(path, OpenFlags::READ, FileAttributes::empty())
        .await?
        .handle;
    let result = timeout(Duration::from_secs(30), async {
        let attrs = s.fstat(&h).await?.attrs;
        let unchanged = |a: &FileAttributes| {
            a.is_regular()
                && a.size == meta.size
                && a.uid == meta.uid
                && a.gid == meta.gid
                && a.permissions == meta.permissions
                && a.mtime == meta.mtime
        };
        tr!(ensure!(unchanged(&attrs), "Файл изменился"));
        let mut blocks = FuturesOrdered::new();
        let mut offset = 0;
        while offset < size || !blocks.is_empty() {
            while offset < size && blocks.len() < 4 {
                let n = s.read.min(65536).min((size - offset) as usize);
                blocks.push_back(transfer::read_block(s, &h, offset, n));
                offset += n as u64;
            }
            let (block, _) = blocks.next().await.context(tr!("Нет данных SFTP"))??;
            dst.write_all(&block).await?;
            sha.update(&block);
        }
        tr!(ensure!(
            unchanged(&s.fstat(&h).await?.attrs),
            "Файл изменился при чтении"
        ));
        Ok((attrs, sha.finalize().into()))
    })
    .await;
    s.close(h).await?;
    result.context(tr!("Истекло время загрузки файла"))?
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    #[tokio::test]
    async fn preview_is_isolated_bounded_and_ephemeral() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = temp.path().to_str().unwrap();
        let name = tr!("отчёт.log");
        let original = temp.path().join(name);
        fs::write(&original, b"log").await?;
        let view = copy(None, dir, name).await?;
        let path = view.path().to_owned();
        assert_eq!(fs::read(&path).await?, b"log");
        fs::write(&path, b"changed").await?;
        drop(view);
        assert!(!path.exists());
        assert_eq!(fs::read(&original).await?, b"log");
        assert!(
            local_list(dir.to_owned(), Change::NewFile(name.into()))
                .await
                .is_err()
        );
        assert_eq!(fs::read(&original).await?, b"log");
        fs::File::create(&original)
            .await?
            .set_len(LIMIT + 1)
            .await?;
        assert!(copy(None, dir, name).await.is_err());
        assert!(copy(None, dir, "..").await.is_err());
        Ok(())
    }
}
