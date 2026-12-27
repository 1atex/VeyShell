//! A preview is bound to the exact local book the user reviewed. The TSV
//! contains no cloud IDs. Recover them from the last decrypted remote book.
use super::{Badge, Book, MAX, Profile, load};
use crate::sync_api::{self, Profile as Remote};
use std::{
    collections::{HashMap, HashSet},
    io,
    path::PathBuf,
};
use veyra_i18n::tr;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Changes {
    pub added: usize,
    pub removed: usize,
    pub updated: usize,
}

#[derive(Clone)]
pub(crate) struct Preview {
    pub pull: Changes,
    pub push: Changes,
    pub upload: Vec<Remote>,
    path: PathBuf,
    before: Vec<Profile>,
    after: Vec<Profile>,
}

fn invalid() -> io::Error {
    io::Error::other(tr!("Некорректный профиль"))
}

fn validate(rows: &[Profile]) -> io::Result<()> {
    let mut names = HashSet::new();
    for row in rows {
        if !row.valid() {
            return Err(invalid());
        }
        if row.user.is_empty() {
            return Err(io::Error::other(tr!(
                "Для синхронизации укажите имя пользователя SSH во всех профилях."
            )));
        }
        // Use the same character folding as Profile::conflicts.
        let lower = |s: &str| s.chars().flat_map(char::to_lowercase).collect::<String>();
        if !names.insert((lower(&row.group), lower(&row.name))) {
            return Err(io::Error::other(tr!("Имя уже используется в этой группе")));
        }
    }
    Ok(())
}

fn endpoint(p: &Profile) -> (&str, u16, &str) {
    (&p.host, p.port, &p.user)
}

fn new_id(ids: &mut HashSet<String>) -> String {
    loop {
        let id = sync_api::new_id();
        if ids.insert(id.clone()) {
            return id;
        }
    }
}

impl Book {
    pub(crate) fn sync_preview(&self, cloud: &[Remote]) -> io::Result<Preview> {
        if self.entries.len() > MAX {
            return Err(invalid());
        }
        sync_api::validate(cloud).map_err(io::Error::other)?;
        validate(&self.entries)?;
        let mut ids = HashSet::new();
        let mut after = Vec::with_capacity(cloud.len());
        let mut unique = HashMap::new();
        let mut exact = HashMap::new();
        for (i, row) in cloud.iter().enumerate() {
            ids.insert(row.id.clone());
            after.push(Profile {
                badge: Badge::default(),
                name: row.name.clone(),
                group: row.group.clone(),
                host: row.host.clone(),
                port: row.port,
                user: row.user.clone(),
            });
            let key = (row.host.as_str(), row.port, row.user.as_str());
            unique
                .entry(key)
                .and_modify(|v| *v = None)
                .or_insert(Some(i));
            exact.insert((key, row.name.as_str(), row.group.as_str()), i);
        }
        validate(&after)?;

        // Like portable/windows-bridge/book.go, allow a rename only for a
        // one-to-one endpoint. Aliases require exact, case-sensitive matches.
        let mut counts = HashMap::new();
        for p in &self.entries {
            *counts.entry(endpoint(p)).or_insert(0usize) += 1;
        }
        let mut upload = Vec::with_capacity(self.entries.len());
        let mut matched = 0;
        let mut updated = 0;
        for p in &self.entries {
            let key = endpoint(p);
            let index = match (counts[&key], unique.get(&key)) {
                (1, Some(Some(i))) => Some(*i),
                _ => exact
                    .get(&(key, p.name.as_str(), p.group.as_str()))
                    .copied(),
            };
            let id = if let Some(i) = index {
                matched += 1;
                after[i].badge = p.badge;
                if p.name != cloud[i].name || p.group != cloud[i].group {
                    updated += 1;
                }
                cloud[i].id.clone()
            } else {
                new_id(&mut ids)
            };
            upload.push(Remote {
                credentials: None,
                id,
                name: p.name.clone(),
                group: p.group.clone(),
                host: p.host.clone(),
                port: p.port,
                user: p.user.clone(),
            });
        }
        sync_api::validate(&upload).map_err(io::Error::other)?;
        after.sort_by(|a, b| (&a.group, &a.name).cmp(&(&b.group, &b.name)));
        let pull = Changes {
            added: cloud.len() - matched,
            removed: self.entries.len() - matched,
            updated,
        };
        Ok(Preview {
            pull,
            push: Changes {
                added: pull.removed,
                removed: pull.added,
                updated,
            },
            upload,
            path: self.path.clone(),
            before: self.entries.clone(),
            after,
        })
    }

    pub(crate) fn check_sync(&self, preview: &Preview) -> io::Result<()> {
        if self.path != preview.path
            || self.entries != preview.before
            || load(&self.path)? != self.entries
        {
            return Err(io::Error::other(tr!(
                "Список изменился. Откройте приложение заново."
            )));
        }
        Ok(())
    }

    pub(crate) fn apply_sync(&mut self, preview: &Preview) -> io::Result<()> {
        self.check_sync(preview)?;
        if preview.pull != Changes::default() {
            // Recheck disk contents after taking the normal writer lock, before
            // replacing either the backup or the active book.
            self.persist_with_backup(preview.after.clone(), true)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn remote(id: &str, name: &str) -> Remote {
        Remote {
            credentials: None,
            id: id.into(),
            name: name.into(),
            group: "QA".into(),
            user: "tester".into(),
            host: "srv.invalid".into(),
            port: 22,
        }
    }

    fn fixture(text: &str) -> io::Result<(tempfile::TempDir, Book)> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("profiles.tsv");
        fs::write(&path, text)?;
        Ok((dir, Book::open(path)?))
    }

    const ROW: &str = "Local\tQA\tsrv.invalid\t22\ttester\tDE\tdatabase\n";

    #[test]
    fn rename_preserves_badge_and_id_and_backs_up_only_profiles() -> io::Result<()> {
        let (dir, mut book) = fixture(ROW)?;
        fs::write(dir.path().join("settings.json"), "private settings")?;
        let before = book.entries.clone();
        let mut row = remote("mobile-id", "Renamed");
        row.group = "Moved".into();
        let plan = book.sync_preview(&[row])?;
        assert_eq!(
            plan.pull,
            Changes {
                updated: 1,
                ..Default::default()
            }
        );
        assert_eq!(plan.pull, plan.push);
        assert_eq!(plan.upload[0].id, "mobile-id");
        book.apply_sync(&plan)?;
        assert_eq!(book.entries[0].name, "Renamed");
        assert_eq!(book.entries[0].badge, before[0].badge);
        assert_eq!(load(&book.path)?, book.entries);
        let backup = dir.path().join("profiles-before-sync.tsv");
        assert_eq!(fs::read_to_string(&backup)?, ROW);
        let same = book.sync_preview(&[remote("mobile-id", "Local")])?;
        book.apply_sync(&same)?;
        assert_eq!(load(&backup)?[0].name, "Renamed");
        let noop = book.sync_preview(&[remote("mobile-id", "Local")])?;
        assert_eq!(noop.pull, Changes::default());
        book.apply_sync(&noop)?;
        assert_eq!(load(&backup)?[0].name, "Renamed");
        Ok(())
    }

    #[test]
    fn changed_account_cannot_inherit_id_or_badge() -> io::Result<()> {
        let (_dir, mut book) = fixture(ROW)?;
        let base = remote("other-id", "Local");
        for row in [
            Remote {
                host: "new.invalid".into(),
                ..base.clone()
            },
            Remote {
                user: "Tester".into(),
                ..base.clone()
            },
            Remote { port: 2022, ..base },
        ] {
            let plan = book.sync_preview(&[row])?;
            assert_ne!(plan.upload[0].id, "other-id");
            assert_eq!(plan.after[0].badge, Badge::default());
            assert_eq!(
                plan.pull,
                Changes {
                    added: 1,
                    removed: 1,
                    updated: 0
                }
            );
            let repeat = book.sync_preview(&plan.upload)?;
            assert_eq!(repeat.upload[0].id, plan.upload[0].id);
        }
        let clear = book.sync_preview(&[])?;
        assert_eq!(clear.pull.removed, 1);
        assert_eq!(clear.push.added, 1);
        book.apply_sync(&clear)?;
        assert!(book.entries.is_empty());
        Ok(())
    }

    #[test]
    fn alias_rename_never_guesses_an_id() -> io::Result<()> {
        let rows = format!("{ROW}Alias\tQA\tsrv.invalid\t22\ttester\t\tlan\n");
        let (_dir, book) = fixture(&rows)?;
        let previous = [remote("alias", "Alias"), remote("first", "Renamed")];
        let plan = book.sync_preview(&previous)?;
        assert_eq!(plan.upload[1].id, "alias");
        assert!(!previous.iter().any(|r| r.id == plan.upload[0].id));
        assert_eq!(plan.after[0].badge, book.entries[1].badge);
        assert_eq!(plan.after[1].badge, Badge::default());
        assert_eq!(
            plan.pull,
            Changes {
                added: 1,
                removed: 1,
                updated: 0
            }
        );
        Ok(())
    }

    #[test]
    fn reject_invalid_rows_stale_books_and_backup_failures() -> io::Result<()> {
        let (dir, mut book) = fixture(ROW)?;
        let unchanged = book.entries.clone();
        let row = remote("one", "New");
        for other in [
            remote("one", "Other"),
            remote("two", "nEW"),
            remote("/", "Other"),
            remote("two", "Bad\trow"),
            Remote {
                user: String::new(),
                ..remote("two", "Other")
            },
        ] {
            assert!(book.sync_preview(&[row.clone(), other]).is_err());
        }
        let plan = book.sync_preview(&[row])?;
        let backup = dir.path().join("profiles-before-sync.tsv");
        fs::write(&book.path, ROW.replace("Local", "Disk"))?;
        assert!(book.check_sync(&plan).is_err());
        assert!(book.apply_sync(&plan).is_err());
        assert!(!backup.exists());
        assert_eq!(book.entries, unchanged);
        assert_eq!(load(&book.path)?[0].name, "Disk");
        fs::write(&book.path, ROW)?;
        let lock = book.path.with_extension("tmp");
        fs::write(&lock, "another writer")?;
        assert!(book.apply_sync(&plan).is_err());
        assert!(!backup.exists());
        assert_eq!(fs::read_to_string(&lock)?, "another writer");
        fs::remove_file(lock)?;
        fs::create_dir(&backup)?;
        assert!(book.apply_sync(&plan).is_err());
        assert_eq!(book.entries, unchanged);
        assert_eq!(load(&book.path)?, unchanged);
        assert!(!book.path.with_extension("tmp").exists());
        book.rename(0, "InMemory")?;
        assert!(book.apply_sync(&plan).is_err());
        Ok(())
    }

    #[test]
    fn first_pull_never_copies_credentials_or_writes_empty_backup() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let mut book = Book::open(dir.path().join("profiles.tsv"))?;
        let plan = book.sync_preview(&[remote("id", "Local")])?;
        assert_eq!(plan.pull.added, 1);
        assert_eq!(plan.push.removed, 1);
        assert!(plan.upload.is_empty());
        book.apply_sync(&plan)?;
        assert_eq!(
            fs::read_to_string(&book.path)?,
            "Local\tQA\tsrv.invalid\t22\ttester\n"
        );
        assert!(!dir.path().join("profiles-before-sync.tsv").exists());
        assert_eq!(fs::read_dir(dir.path())?.count(), 1);
        Ok(())
    }
}
