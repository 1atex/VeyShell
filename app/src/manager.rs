use crate::{layout::Button, native::*, profiles::Profile, workspace::Workspace};
use std::io;
use veyra_i18n::tr;
use windows::Win32::UI::WindowsAndMessaging::*;
impl Workspace {
    fn load_profile(&mut self, p: Option<Profile>) {
        self.fields.clear_secret();
        let tab = &mut self.tabs[self.current];
        tab.key = None;
        tab.view.key = false;
        tab.view.filename = None;
        tab.view.focus = None;
        let blank = Profile {
            badge: Default::default(),
            name: String::new(),
            group: String::new(),
            host: String::new(),
            port: 22,
            user: String::new(),
        };
        let row = p.as_ref().unwrap_or(&blank);
        let port = row.port.to_string();
        for (i, val) in [
            (0, &row.host),
            (1, &port),
            (2, &row.user),
            (4, &row.name),
            (5, &row.group),
        ] {
            self.fields.set(i, val)
        }
        tab.selected = p;
        if let Err(e) = tab.restore_access() {
            dialog(self.hwnd, &e, MB_ICONWARNING);
        }
        self.layout();
        self.restore_focus()
    }
    pub(crate) fn update_profile_tabs(&mut self, old: &Profile, new: &Profile) {
        self.follow_country(old, new);
        if self.tabs[self.current].selected.as_ref() == Some(old) && self.fields.text(4) == old.name
        {
            self.fields.set(4, &new.name);
        }
        if self.tabs[self.current].selected.as_ref() == Some(old)
            && self.fields.text(5) == old.group
        {
            self.fields.set(5, &new.group);
        }
        for t in self.tabs.iter_mut().chain(self.closed.tabs_mut()) {
            t.update_profile(old, new);
        }
    }
    pub(crate) fn current_profile(&self) -> Profile {
        let field = |i| self.fields.text(i).trim().to_owned();
        let host = field(0);
        let mut name = field(4);
        let mut group = field(5);
        if name.is_empty() {
            name = host.clone()
        }
        if group.is_empty() {
            group = tr!("Личные").into()
        }
        Profile {
            badge: self.tabs[self.current]
                .selected
                .as_ref()
                .map(|p| p.badge)
                .unwrap_or_default(),
            host,
            name,
            group,
            user: field(2),
            port: field(1).parse().unwrap_or(0),
        }
    }
    fn save_profile(&mut self) -> io::Result<()> {
        let profile = self.current_profile();
        let previous = self.tabs[self.current].selected.clone();
        let index = previous
            .as_ref()
            .and_then(|p| self.book.entries.iter().position(|v| v == p));
        let i = self.book.change(index, profile.clone())?;

        if let Some(index) = index {
            self.desk.follow_profile(index, &profile);
        }
        self.save_access(&profile);
        if let Some(old) = previous {
            if old.same_endpoint(&profile) {
                self.remember_names(vec![(old.clone(), profile.clone())]);
                self.update_profile_tabs(&old, &profile);
            } else {
                self.cancel_country(&old);
                self.release_access(&old);
            }
        }
        self.desk.selected = i;
        self.fields.set(4, &profile.name);
        self.fields.set(5, &profile.group);
        if index.is_none() {
            self.offer_labels(vec![profile.clone()]);
            self.find_country(&profile);
        }
        self.tabs[self.current].selected = Some(profile);
        Ok(())
    }
    pub fn manage(&mut self, id: Button) -> io::Result<()> {
        match id {
            Button::Select(i) => self.load_profile(Some(self.book.entries[i].clone())),
            Button::NewProfile => self.load_profile(None),
            Button::Save => self.save_profile()?,
            Button::Delete(i) => {
                let p = self.book.entries[i].clone();
                if dialog(
                    self.hwnd,
                    &tr!(format!(
                        "Удалить профиль «{}» из группы «{}»?\n\nCtrl+Z вернёт профиль в течение 12 секунд. Затем удалим его сохранённый пароль и привязку ключа, если ими не пользуется другой профиль.",
                        p.name, p.group
                    )),
                    MB_YESNO | MB_DEFBUTTON2 | MB_ICONWARNING,
                ) == IDYES
                {
                    self.remove_profiles(&[i])?;
                    return Ok(());
                }
            }
            _ => return Ok(()),
        }
        if matches!(id, Button::Save | Button::Delete(_)) {
            self.desk.sync_profiles(&self.book);
            self.save_preferences();
        }
        self.layout();
        Ok(())
    }
}
