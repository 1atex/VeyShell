use crate::{
    auth,
    import::Report,
    profiles::{MAX, Profile},
};
use std::{
    collections::{HashMap, HashSet},
    fmt::Write,
};
use veyra_i18n::tr;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    New,
    Alias,
    Renamed,
    Existing,
    Duplicate,
    Conflict,
    Limit,
}
impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Self::New => tr!("Новый"),
            Self::Alias => tr!("Другой профиль"),
            Self::Renamed => tr!("Переименован"),
            Self::Existing => tr!("В книге"),
            Self::Duplicate => tr!("Дубликат"),
            Self::Conflict => tr!("Конфликт имён"),
            Self::Limit => tr!("Лимит книги"),
        }
    }
    pub fn adds(self) -> bool {
        matches!(self, Self::New | Self::Renamed | Self::Alias)
    }
    pub fn eligible(self) -> bool {
        self.adds() || self == Self::Existing
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Access {
    Pending,
    Login,
    Password,
    Key,
    Missing,
    Error,
}
impl Access {
    pub fn check(p: &Profile) -> Self {
        if p.user.is_empty() {
            return Self::Login;
        }
        match auth::status(p) {
            Ok(auth::Status::Password) => Self::Password,
            Ok(auth::Status::Key) => Self::Key,
            Ok(auth::Status::Missing) => Self::Missing,
            Err(_) => Self::Error,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Pending => tr!("Проверка…"),
            Self::Login => tr!("Нет логина"),
            Self::Missing => tr!("Нужен доступ"),
            Self::Password => tr!("Пароль"),
            Self::Key => tr!("Ключ SSH"),
            Self::Error => tr!("Проверить ключ / Windows"),
        }
    }
    pub fn ready(self) -> bool {
        matches!(self, Self::Password | Self::Key)
    }
}
pub(super) struct Item {
    pub profile: Profile,
    pub kind: Kind,
    pub selected: bool,
    pub included: bool,
    pub access: Access,
}
impl Item {
    pub fn selectable(&self, saved: bool) -> bool {
        if saved {
            self.included && self.access == Access::Missing
        } else {
            self.kind.eligible()
        }
    }
    pub fn status(&self, saved: bool) -> &'static str {
        if saved && self.included {
            self.access.label()
        } else if saved && self.kind.eligible() {
            tr!("Не выбран")
        } else {
            self.kind.label()
        }
    }
}

fn identity(p: &Profile) -> (String, String) {
    (p.group.to_lowercase(), p.name.to_lowercase())
}
fn account(p: &Profile) -> (String, String, u16) {
    (p.user.clone(), p.host.to_ascii_lowercase(), p.port)
}
fn suffixed(name: &str, n: usize) -> String {
    let suffix = format!(" ({n})");
    let mut budget = 80 - suffix.len();
    let mut value: String = name
        .chars()
        .take_while(|c| {
            if let Some(left) = budget.checked_sub(c.len_utf16()) {
                budget = left;
                true
            } else {
                false
            }
        })
        .collect();
    value.push_str(&suffix);
    value
}
pub(super) fn classify(book: &[Profile], data: &Report, login: &str, rename: bool) -> Vec<Item> {
    let mut names: HashMap<_, _> = book.iter().map(|p| (identity(p), p.clone())).collect();
    let mut known: HashSet<_> = book.iter().map(account).collect();
    let mut seen = HashSet::new();
    let mut suffixes = HashMap::new();
    let mut items = Vec::with_capacity(data.items.len());
    for src in &data.items {
        let mut p = src.clone();
        if p.user.is_empty() {
            p.user = login.to_owned()
        }
        let id = identity(&p);
        let address = account(&p);
        let repeated = !seen.insert((id.clone(), address.clone()));
        let mut kind = Kind::New;
        if repeated {
            kind = Kind::Duplicate
        } else if let Some(old) = names.get(&id) {
            if account(old) == address {
                kind = Kind::Existing;
                p = old.clone();
            } else if !rename {
                kind = Kind::Conflict
            } else {
                let n = suffixes.entry(id).or_insert(1);
                loop {
                    *n += 1;
                    p.name = suffixed(&src.name, *n);
                    match names.get(&identity(&p)) {
                        None => {
                            kind = Kind::Renamed;
                            break;
                        }
                        Some(existing) if account(existing) == address => {
                            p = existing.clone();
                            kind = Kind::Existing;
                            break;
                        }
                        _ => {}
                    }
                }
            }
        }
        if kind.adds() {
            if names.len() >= MAX {
                kind = Kind::Limit
            } else {
                names.insert(identity(&p), p.clone());
                if !known.insert(address) && kind == Kind::New {
                    kind = Kind::Alias;
                }
            }
        }
        items.push(Item {
            profile: p,
            kind,
            selected: kind.adds(),
            included: false,
            access: Access::Pending,
        })
    }
    items
}
pub(super) fn summary(items: &[Item], data: &Report, saved: bool) -> String {
    let mut text = String::new();
    for row in items {
        let p = &row.profile;
        let _ = tr!(writeln!(
            text,
            "{} · {} / {} · {} · {}",
            row.kind.label(),
            p.group,
            p.name,
            p.endpoint(),
            if saved {
                row.status(true)
            } else if row.selected {
                "Выбран"
            } else {
                "Пропуск"
            }
        ));
    }
    for line in &data.issues {
        let _ = writeln!(text, "{line}");
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    fn p(name: &str, host: &str) -> Profile {
        Profile {
            name: name.into(),
            host: host.into(),
            user: "".into(),
            group: "Кластер".into(),
            port: 22,
            badge: Default::default(),
        }
    }
    #[test]
    fn conflicts_rename_is_repeatable_and_keeps_distinct_accounts() {
        let mut book = vec![p("db", "a")];
        let r = Report {
            items: vec![p("DB", "a"), p("db", "b"), p("db", "b"), p("mirror", "B")],
            ..Default::default()
        };
        let rows = classify(&book, &r, "", false);
        assert_eq!(rows[1].kind, Kind::Conflict);
        let rows = classify(&book, &r, "", true);
        assert_eq!(
            rows.iter().map(|r| r.kind).collect::<Vec<_>>(),
            [Kind::Existing, Kind::Renamed, Kind::Duplicate, Kind::Alias]
        );
        assert_eq!(rows[1].profile.name, "db (2)");
        book.extend(rows.into_iter().filter(|r| r.selected).map(|r| r.profile));
        assert!(classify(&book, &r, "", true).iter().all(|r| !r.selected));
    }
    #[test]
    fn login_is_applied_before_classification_and_paths_stay_private() {
        let mut a = p("db", "fixture.test");
        a.user = "ops".into();
        let data = Report {
            items: vec![p("db", "FIXTURE.test")],
            keys: vec![Some("private-key-path".into())],
            ..Default::default()
        };
        let items = classify(&[a], &data, "ops", false);
        assert_eq!(items[0].kind, Kind::Existing);
        assert!(!summary(&items, &data, true).contains("private-key-path"));
        assert!(suffixed(&"🚀".repeat(40), 20).encode_utf16().count() <= 80);
    }
    #[test]
    fn handles_thousand_profiles_and_reports_only_checked_access() {
        let data = Report {
            items: (0..1000)
                .map(|i| p(&format!("db{i}"), &format!("db{i}.test")))
                .collect(),
            ..Default::default()
        };
        let mut items = classify(&[], &data, "ops", false);
        assert_eq!(items.iter().filter(|p| p.selected).count(), 1000);
        items[0].included = true;
        items[0].access = Access::Missing;
        assert!(items[0].selectable(true));
        assert!(!items[1].selectable(true));
        items[0].access = Access::Key;
        assert!(!items[0].selectable(true));
    }
}
