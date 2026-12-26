//! Same-server SFTP operations. No shell, local staging or implicit overwrites.
use super::*;
use std::collections::BTreeSet;

fn destination_ok(src: &str, dest: &str) -> bool {
    src != dest
        && !dest
            .strip_prefix(src)
            .is_some_and(|tail| tail.starts_with('/'))
}

async fn exact_dir(s: &Remote, path: &str) -> Result<()> {
    check_remote(path)?;
    let names = s.realpath(path).await?.files;
    tr!(ensure!(
        names.len() == 1 && names[0].filename == path && s.lstat(path).await?.attrs.is_dir(),
        "Папка изменилась или является ссылкой"
    ));
    Ok(())
}

pub(super) async fn apply(
    s: &Remote,
    from: String,
    dir: &str,
    folder: Option<String>,
    names: Vec<String>,
    cut: bool,
) -> Result<()> {
    let dest = match folder {
        Some(name) => remote_child(dir, &name)?,
        None => dir.to_owned(),
    };
    exact_dir(s, &from).await?;
    exact_dir(s, &dest).await?;
    tr!(ensure!(
        (1..=32).contains(&names.len())
            && names.iter().collect::<BTreeSet<_>>().len() == names.len(),
        "Выберите от 1 до 32 разных объектов"
    ));
    let mut plan = Vec::new();
    for name in names {
        let src = remote_child(&from, &name)?;
        let target = remote_child(&dest, &name)?;
        tr!(ensure!(
            destination_ok(&src, &target),
            "Нельзя вставить объект в себя или в его подпапку"
        ));
        free_name(s, &target).await?;
        let attrs = s.lstat(&src).await?.attrs;
        tr!(ensure!(
            attrs.is_dir() || attrs.is_regular(),
            "Копирование ссылок и специальных файлов не поддерживается"
        ));
        plan.push((src, target));
    }
    for (src, target) in plan {
        if cut {
            s.rename(&src, &target).await.with_context(|| {
                tr!(format!(
                    "Не удалось переместить {src}. Между дисками используйте копирование."
                ))
            })?;
        } else {
            copy_tree(s, &src, &target).await.with_context(|| {
                tr!(format!(
                    "Копирование {src} прервано. Проверьте уже созданные файлы."
                ))
            })?;
        }
    }
    Ok(())
}

async fn copy_tree(s: &Remote, src: &str, target: &str) -> Result<()> {
    let mut stack = vec![(src.to_owned(), target.to_owned())];
    let mut count = 1;
    while let Some((from, to)) = stack.pop() {
        let attrs = s.lstat(&from).await?.attrs;
        if attrs.is_dir() {
            exact_dir(s, &from).await?;
            let entries = remote_entries(s, &from, true).await?;
            count += entries.len();
            tr!(ensure!(count <= MAX_ROWS, "Слишком много объектов в папке"));
            for (name, _) in entries {
                stack.push((remote_child(&from, &name)?, remote_child(&to, &name)?));
            }
            let mut mode = FileAttributes::empty();
            mode.permissions = Some(0o700);
            s.mkdir(&to, mode).await?;
            exact_dir(s, &to).await?;
        } else {
            tr!(ensure!(
                attrs.is_regular(),
                "Копирование ссылок и специальных файлов не поддерживается"
            ));
            copy_file(s, &from, &to, &attrs).await?;
        }
    }
    Ok(())
}

async fn copy_file(s: &Remote, src: &str, dest: &str, meta: &FileAttributes) -> Result<()> {
    let size = meta.size.context(tr!("Нет размера файла"))?;
    let mut token = [0; 12];
    getrandom::fill(&mut token).map_err(|e| anyhow::anyhow!("{e}"))?;
    let tmp = remote_child(
        dest.rsplit_once('/').unwrap().0,
        &format!(".veyra-{}.part", hex::encode(token)),
    )?;
    let input = s
        .open(src, OpenFlags::READ, FileAttributes::empty())
        .await?
        .handle;
    let mut mode = FileAttributes::empty();
    mode.permissions = Some(0o600 | (meta.permissions.unwrap_or(0) & 0o100));
    let out = s
        .open(
            &tmp,
            OpenFlags::WRITE | OpenFlags::CREATE | OpenFlags::EXCLUDE,
            mode,
        )
        .await;
    let out = match out {
        Ok(h) => h.handle,
        Err(e) => {
            s.close(input).await?;
            return Err(e.into());
        }
    };
    let transfer = async {
        let mut offset = 0;
        while offset < size {
            let n = (size - offset).min(s.read.min(s.write) as u64) as u32;
            let block = s.read(&input, offset, n).await?.data;
            tr!(ensure!(
                !block.is_empty() && block.len() <= n as usize,
                "Элемент изменился"
            ));
            let len = block.len();
            s.write(&out, offset, block).await?;
            offset += len as u64;
        }
        let after = s.fstat(&input).await?.attrs;
        tr!(ensure!(
            after.size == Some(size)
                && after.mtime == meta.mtime
                && s.fstat(&out).await?.attrs.size == Some(size),
            "Элемент изменился"
        ));
        Ok::<(), anyhow::Error>(())
    }
    .await;
    let (a, b) = tokio::join!(s.close(input), s.close(out));
    let publish = async {
        transfer?;
        a?;
        b?;
        free_name(s, dest).await?;
        s.rename(&tmp, dest).await?;
        Ok(())
    }
    .await;
    if publish.is_err() {
        let _ = s.remove(&tmp).await;
    }
    publish
}

#[cfg(test)]
mod tests {
    #[test]
    fn rejects_recursive_and_same_path() {
        assert!(!super::destination_ok("/d", "/d"));
        assert!(!super::destination_ok("/d", "/d/x/d"));
        assert!(super::destination_ok("/d", "/dev/d"));
    }
}
