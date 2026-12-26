use super::{keys, target, vault};
use crate::profiles::{MAX, Profile};
use std::{collections::HashSet, path::Path};
use veyra_i18n::tr;

#[derive(Default)]
pub struct BatchReport {
    pub saved: usize,
    pub existing: usize,
    pub keys: usize,
    pub duplicates: usize,
    pub missing_user: usize,
    pub failed: usize,
    errors: Vec<String>,
}

impl BatchReport {
    pub fn summary(&self) -> String {
        let mut text = tr!(format!(
            "Сохранено в Windows: {}\nУже был пароль: {}   ·   Привязан ключ: {}\nПовторных профилей: {}   ·   Без логина: {}\nОшибок: {}",
            self.saved, self.existing, self.keys, self.duplicates, self.missing_user, self.failed
        ));
        for error in &self.errors {
            text.push('\n');
            text.push_str(error);
        }
        text
    }

    pub(super) fn select<'a>(
        &mut self,
        profiles: &'a [Profile],
    ) -> Result<Vec<&'a Profile>, String> {
        if profiles.is_empty() || profiles.len() > MAX || profiles.iter().any(|p| !p.valid()) {
            return Err(tr!("Проверьте выбранные профили").into());
        }
        let mut seen = HashSet::new();
        let mut selected = Vec::new();
        for p in profiles {
            if p.user.is_empty() {
                self.missing_user += 1;
            } else if seen.insert(super::endpoint(&p.user, &p.host, p.port)) {
                selected.push(p);
            } else {
                self.duplicates += 1;
            }
        }
        Ok(selected)
    }

    pub(super) fn apply<'a>(
        mut self,
        accounts: impl Iterator<Item = (&'a Profile, &'a str)>,
        mut store: impl FnMut(&Profile, &str) -> Result<Outcome, String>,
    ) -> Self {
        for (profile, secret) in accounts {
            match store(profile, secret) {
                Ok(Outcome::Saved) => self.saved += 1,
                Ok(Outcome::Existing) => self.existing += 1,
                Ok(Outcome::Key) => self.keys += 1,
                Err(error) => {
                    self.failed += 1;
                    if self.errors.len() < 3 {
                        self.errors
                            .push(format!("{} — {error}", profile.endpoint()));
                    }
                }
            }
        }
        self
    }
}

pub(super) enum Outcome {
    Saved,
    Existing,
    Key,
}

fn insert(
    p: &Profile,
    value: &str,
    kind: Entry,
    exists: impl Fn(&str) -> Result<bool, String>,
    write: impl FnOnce(&str, &str) -> Result<(), String>,
) -> Result<Outcome, String> {
    // A missing local key file does not invalidate the user's binding.
    let key = keys::binding(&p.user, &p.host, p.port);
    if exists(&key)? {
        return Ok(Outcome::Key);
    }
    let name = target(&p.user, &p.host, p.port);
    if exists(&name)? {
        return Ok(Outcome::Existing);
    }
    let slot = match kind {
        Entry::Password => name,
        Entry::File => key,
    };
    write(&slot, value)?;
    Ok(Outcome::Saved)
}

enum Entry {
    Password,
    File,
}

pub(super) fn store(p: &Profile, secret: &str) -> Result<Outcome, String> {
    let _guard = vault::lock()?;
    insert(p, secret, Entry::Password, vault::exists, vault::write)
}

pub fn assign_key(profiles: &[Profile], path: &Path) -> Result<BatchReport, String> {
    let binding = keys::file_binding(path)?;
    assign_with(profiles, &binding, |p, value| {
        let _guard = vault::lock()?;
        insert(p, value, Entry::File, vault::exists, vault::write)
    })
}

pub fn assign_password(profiles: &[Profile], secret: &str) -> Result<BatchReport, String> {
    assign_with(profiles, secret, store)
}

fn assign_with(
    profiles: &[Profile],
    secret: &str,
    store: impl FnMut(&Profile, &str) -> Result<Outcome, String>,
) -> Result<BatchReport, String> {
    vault::validate(secret)?;
    let mut report = BatchReport::default();
    let selected = report.select(profiles)?;
    Ok(report.apply(selected.into_iter().map(|p| (p, secret)), store))
}

#[cfg(test)]
pub(super) fn sample(host: &str) -> Profile {
    Profile {
        name: "Test".into(),
        group: "Fixtures".into(),
        host: host.into(),
        port: 22,
        user: "Test".into(),
        badge: Default::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn confirmed_file_assignment_and_password_import_share_one_key_slot() {
        use std::{cell::RefCell, collections::HashMap};
        let file = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(file.path(), b"fixture").unwrap();
        let value = keys::file_binding(file.path()).unwrap();
        let profiles = [
            sample("new.invalid"),
            sample("NEW.invalid"),
            sample("password.invalid"),
            sample("generated.invalid"),
            sample("external.invalid"),
            Profile {
                user: String::new(),
                ..sample("empty.invalid")
            },
        ];
        let records = RefCell::new(HashMap::from([
            (target("Test", "password.invalid", 22), "old".to_owned()),
            (
                keys::binding("Test", "generated.invalid", 22),
                "a".repeat(64),
            ),
            (
                keys::binding("Test", "external.invalid", 22),
                "file:missing".into(),
            ),
        ]));
        let exists = |name: &str| Ok(records.borrow().contains_key(name));
        let report = assign_with(&profiles, &value, |p, s| {
            insert(p, s, Entry::File, exists, |name, value| {
                assert!(
                    records
                        .borrow_mut()
                        .insert(name.into(), value.into())
                        .is_none()
                );
                Ok(())
            })
        })
        .unwrap();
        assert_eq!((report.saved, report.existing, report.keys), (1, 1, 2));
        assert_eq!((report.duplicates, report.missing_user), (1, 1));
        assert_eq!(
            records.borrow()[&keys::binding("Test", "new.invalid", 22)],
            value
        );
        let report = assign_with(&profiles, "fixture", |p, s| {
            insert(p, s, Entry::Password, exists, |_, _| unreachable!())
        })
        .unwrap();
        assert_eq!((report.saved, report.existing, report.keys), (0, 1, 3));
    }

    #[test]
    fn shared_password_only_fills_unoccupied_accounts() {
        let profiles = [
            sample("a.invalid"),
            sample("A.invalid"),
            Profile {
                user: "test".into(),
                ..sample("a.invalid")
            },
            Profile {
                port: 2222,
                ..sample("a.invalid")
            },
            Profile {
                user: String::new(),
                ..sample("a.invalid")
            },
            sample("key.invalid"),
            sample("old.invalid"),
            sample("read.invalid"),
            sample("write.invalid"),
            sample("last.invalid"),
        ];
        let mut written = Vec::new();
        let exists = |name: &str| {
            if name == target("Test", "read.invalid", 22) {
                return Err("read failed".into());
            }
            Ok(name == keys::binding("Test", "key.invalid", 22)
                || name == target("Test", "old.invalid", 22))
        };
        let password = "  fixture 🔐  ";
        let report = assign_with(&profiles, password, |p, s| {
            insert(p, s, Entry::Password, exists, |name, value| {
                assert_eq!(value, password);
                if name == target("Test", "write.invalid", 22) {
                    return Err("write failed".into());
                }
                written.push(name.to_owned());
                Ok(())
            })
        })
        .unwrap();
        assert_eq!(
            written,
            [
                target("Test", "a.invalid", 22),
                target("test", "a.invalid", 22),
                target("Test", "a.invalid", 2222),
                target("Test", "last.invalid", 22),
            ]
        );
        assert_eq!((report.saved, report.existing, report.keys), (4, 1, 1));
        assert_eq!(
            (report.duplicates, report.missing_user, report.failed),
            (1, 1, 2)
        );
        assert!(!report.summary().contains(password));
    }

    #[test]
    fn invalid_inputs_never_reach_the_vault() {
        let rejected = |profiles: &[Profile], secret: &str| {
            assign_with(profiles, secret, |_, _| unreachable!()).is_err()
        };
        assert!(rejected(&[sample("test.invalid")], ""));
        assert!(rejected(&[sample("test.invalid")], &"x".repeat(4096)));
        assert!(rejected(&[], "test"));
        assert!(rejected(&[sample("")], "test"));
    }
}
