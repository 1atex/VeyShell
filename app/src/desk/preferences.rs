use super::Desk;
use crate::{
    native::dialog,
    profiles::{Book, MAX, Profile},
    workspace::Workspace,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{self, Read},
    path::Path,
};
use veyra_i18n::tr;
use windows::Win32::UI::WindowsAndMessaging::MB_ICONWARNING;

#[derive(Serialize, Deserialize)]
struct Preferences {
    #[serde(default)]
    sort: super::folders::Sort,
    #[serde(default)]
    host_order: Vec<String>,
    light: bool,
    accent: usize,
    #[serde(default)]
    custom: super::settings::Custom,
    #[serde(default)]
    background: super::background::Background,
    #[serde(default)]
    containers: super::containers::Containers,
    #[serde(default)]
    typography: super::typography::Typography,
    compact: bool,
    motion: bool,
    #[serde(default = "yes")]
    reconnect: bool,
    #[serde(default)]
    tmux: bool,
    #[serde(default)]
    auto_group: bool,
    #[serde(default)]
    auto_country: bool,
    #[serde(default)]
    notifications: super::journal::Settings,
    collapse: bool,
    inspector: bool,
    #[serde(default)]
    dock_left: bool,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    environments: BTreeMap<String, super::marks::Environment>,
    favorites: BTreeSet<String>,
}

fn yes() -> bool {
    true
}

pub(super) fn identity(group: &str, name: &str) -> String {
    let digest = Sha256::new()
        .chain_update(group)
        .chain_update([0])
        .chain_update(name)
        .finalize();
    hex::encode(&digest[..16])
}

impl Preferences {
    fn from_desk(d: &Desk) -> Self {
        let pins = &d.pins;
        Self {
            sort: d.sort,
            host_order: d.host_order.clone(),
            light: d.light,
            accent: d.accent,
            custom: d.custom,
            background: d.background,
            containers: d.containers,
            typography: d.typography,
            compact: d.compact,
            motion: d.motion,
            reconnect: d.reconnect,
            tmux: d.tmux,
            auto_group: d.auto_group,
            auto_country: d.auto_country,
            notifications: d.notifications,
            collapse: d.collapse,
            inspector: d.inspector,
            dock_left: d.dock_left,
            environments: d
                .environments
                .iter()
                .filter_map(|(&i, &env)| {
                    let h = d.saved.get(i)?;
                    Some((identity(&h.group, &h.name), env))
                })
                .collect(),
            favorites: pins
                .iter()
                .filter_map(|&i| d.saved.get(i))
                .map(|h| identity(&h.group, &h.name))
                .collect(),
        }
    }

    fn save(&self, dir: &Path) -> io::Result<()> {
        fs::create_dir_all(dir)?;
        let mut file = tempfile::NamedTempFile::new_in(dir)?;
        serde_json::to_writer(&mut file, self)?;
        file.as_file().sync_all()?;
        file.persist(dir.join("preferences.json"))?;
        Ok(())
    }
}

impl Desk {
    pub fn load_preferences(&mut self, dir: &Path) {
        self.load_hardware(dir);
        let Ok(file) = fs::File::open(dir.join("preferences.json")) else {
            return;
        };
        let Ok(p) =
            serde_json::from_reader::<_, Preferences>(io::BufReader::new(file.take(512 * 1024)))
        else {
            return;
        };
        if p.accent >= super::components::ACCENT_NAMES.len()
            || p.favorites.len() > MAX
            || p.environments.len() > MAX
        {
            return;
        }
        self.light = p.light;
        self.accent = p.accent;
        self.containers = p.containers.validated();
        self.custom = p.custom.validated();
        self.background = p.background.validated();
        self.typography = p.typography.validated();
        self.compact = p.compact;
        self.motion = p.motion;
        self.reconnect = p.reconnect;
        self.tmux = p.tmux;
        self.auto_group = p.auto_group;
        self.auto_country = p.auto_country;
        self.notifications = p.notifications;
        if p.host_order.len() <= MAX
            && p.host_order
                .iter()
                .all(|s| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            self.host_order = p.host_order;
        }
        if self.sort != p.sort || self.sort == super::folders::Sort::MANUAL {
            self.sort = p.sort;
            self.rebuild_directory();
            self.selected = self.directory.first_host();
        }
        self.collapse = p.collapse;
        self.inspector = p.inspector;
        self.dock_left = p.dock_left;
        let pins = &mut self.pins;
        pins.clear();
        self.environments.clear();
        if !p.favorites.is_empty() || !p.environments.is_empty() {
            for (i, h) in self.saved.iter().enumerate() {
                let key = identity(&h.group, &h.name);
                if p.favorites.contains(&key) {
                    pins.insert(i);
                }
                if let Some(&env) = p.environments.get(&key) {
                    self.environments.insert(i, env);
                }
            }
        }
    }

    pub fn follow_profile(&mut self, index: usize, new: &Profile) {
        if let Some(old) = self.saved.get_mut(index) {
            if !self.host_order.is_empty() {
                let key = identity(&old.group, &old.name);
                if let Some(slot) = self.host_order.iter_mut().find(|id| **id == key) {
                    *slot = identity(&new.group, &new.name);
                }
            }
            old.name.clone_from(&new.name);
            old.group.clone_from(&new.group);
        }
    }

    pub(super) fn remap_markers(&mut self, book: &Book) {
        let remap = |&i: &usize| {
            let h = self.saved.get(i)?;
            book.entries
                .binary_search_by(|p| (&p.group, &p.name).cmp(&(&h.group, &h.name)))
                .ok()
        };
        self.pins = self.pins.iter().filter_map(remap).collect();
        self.environments = self
            .environments
            .iter()
            .filter_map(|(i, &env)| Some((remap(i)?, env)))
            .collect();
    }
}

impl Workspace {
    pub fn save_preferences(&self) {
        if let Some(data) = std::env::var_os("LOCALAPPDATA")
            && let Err(error) =
                Preferences::from_desk(&self.desk).save(&Path::new(&data).join("Veyra"))
        {
            dialog(
                self.hwnd,
                &tr!(format!("Не удалось сохранить настройки.\n{error}")),
                MB_ICONWARNING,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn favorites_survive_restart_and_sort() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("profiles.tsv");
        fs::write(&path, "db\tLabs\tlocalhost\t22\tguest\n")?;
        let mut book = Book::open(path)?;
        let mut desk = Desk::new();
        desk.sync_profiles(&book);
        desk.pins.insert(0);
        desk.light = true;
        desk.compact = true;
        desk.dock_left = true;
        desk.accent = 2;
        desk.set_containers(super::super::SurfaceColor(0x84b0ff));
        desk.set_containers(super::super::SurfaceTint(2));
        desk.set_containers(super::super::SurfaceLight(0));
        desk.typography = desk.typography.change(super::super::FontFace(1));
        desk.background.area = 1;
        desk.background.level = 2;
        desk.motion = false;
        desk.sort = super::super::folders::Sort::pick(3, true);
        Preferences::from_desk(&desk).save(temp.path())?;
        let mut row = book.entries[0].clone();
        row.name = "api".into();
        book.change(None, row)?;
        let mut restored = Desk::new();
        restored.sync_profiles(&book);
        restored.load_preferences(temp.path());
        assert_eq!(restored.pins, [1].into());
        assert!(restored.light && restored.compact && !restored.motion);
        assert!(restored.dock_left && !restored.docked);
        assert_eq!(restored.accent, 2);
        assert!(restored.containers == desk.containers);
        assert!(restored.background == desk.background);
        assert!(restored.typography == desk.typography);
        assert!(restored.sort == super::super::folders::Sort::pick(3, true));
        book.save(vec![book.entries[1].clone()])?;
        restored.sync_profiles(&book);
        assert_eq!(restored.pins, [0].into());
        book.save(vec![])?;
        restored.sync_profiles(&book);
        assert!(restored.pins.is_empty());
        Ok(())
    }

    #[test]
    fn environment_follows_profile_across_folders_and_restart() -> io::Result<()> {
        use super::super::marks::Environment;
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("profiles.tsv");
        fs::write(
            &path,
            "db\tAlpha\tlocalhost\t22\tguest\napi\tBeta\tlocalhost\t22\tguest\n",
        )?;
        let mut book = Book::open(path)?;
        let mut d = Desk::new();
        d.sync_profiles(&book);
        d.environments.insert(0, Environment::Prod);
        let mut new = book.entries[0].clone();
        new.group = "Gamma".into();
        new.name = "renamed".into();
        let index = book.change(Some(0), new)?;
        d.follow_profile(0, &book.entries[index]);
        d.sync_profiles(&book);
        assert!(d.environments.len() == 1 && d.environments.get(&1) == Some(&Environment::Prod));
        Preferences::from_desk(&d).save(temp.path())?;
        let mut restored = Desk::new();
        restored.sync_profiles(&book);
        restored.load_preferences(temp.path());
        assert!(restored.environments == d.environments);
        book.save(vec![book.entries[0].clone()])?;
        restored.sync_profiles(&book);
        assert!(restored.environments.is_empty());
        Ok(())
    }

    #[test]
    fn one_zero_preferences_migrate_without_enabling_automatic_actions() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("preferences.json"),r#"{"light":true,"accent":2,"compact":true,"motion":false,"collapse":false,"inspector":true,"favorites":[]}"#).unwrap();
        let mut d = Desk::new();
        d.load_preferences(dir.path());
        assert!(d.light && d.compact && d.reconnect && !d.tmux && !d.auto_group);
        assert!(!d.auto_country);
        d.tmux = true;
        d.auto_group = true;
        d.auto_country = true;
        d.reconnect = false;
        Preferences::from_desk(&d).save(dir.path()).unwrap();
        let mut next = Desk::new();
        next.load_preferences(dir.path());
        assert!(next.tmux && next.auto_group && !next.reconnect);
        assert!(next.auto_country);
    }
    #[test]
    fn invalid_settings_keep_defaults() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let mut desk = Desk::new();
        let mut p = Preferences::from_desk(&desk);
        p.accent = usize::MAX;
        p.light = true;
        p.save(dir.path())?;
        desk.load_preferences(dir.path());
        assert!(!desk.light && desk.accent == 0);
        fs::write(dir.path().join("preferences.json"), "{")?;
        desk.load_preferences(dir.path());
        assert!(desk.motion);
        Ok(())
    }
}
