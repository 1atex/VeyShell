use super::*;
use crate::profiles::Book;
use windows::Win32::UI::WindowsAndMessaging::MB_ICONWARNING;

impl Workspace {
    pub(super) fn rename_profile(&mut self, index: usize) {
        let d = &mut self.desk;
        if d.page != Servers || d.selected != index {
            return;
        }
        let Some(old) = self.book.entries.get(index).cloned() else {
            return;
        };
        let name = &d.edit[0];
        if name.trim() == old.name {
            return;
        }
        let selected = match self.book.rename(index, name) {
            Ok(i) => i,
            Err(error) => {
                d.panel = Some(Panel::Editor);
                d.select_all = true;
                crate::native::dialog(self.hwnd, &error.to_string(), MB_ICONWARNING);
                return;
            }
        };
        let updated = self.book.entries[selected].clone();
        self.remember_names(vec![(old.clone(), updated.clone())]);
        self.update_profile_tabs(&old, &updated);
        self.desk.sync_rename(&self.book, selected);
        self.save_preferences();
    }
}

impl Desk {
    fn sync_rename(&mut self, book: &Book, selected: usize) {
        self.follow_profile(self.selected, &book.entries[selected]);
        self.sync_profiles(book);
        self.selected = selected;
        if !self.saved[selected].matches_query(&self.query) {
            self.query.clear();
        }
        self.offset = if self.scope == 0 && self.query.is_empty() {
            let rows = self.host_rows(&self.saved);
            let pos = rows
                .iter()
                .position(
                    |row| matches!(row, folders::Row::Host { index, .. } if *index == selected),
                )
                .unwrap_or_default();
            self.offset.clamp(pos.saturating_sub(3), pos)
        } else {
            0
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_and_pins_follow_the_renamed_profile() -> std::io::Result<()> {
        let path = std::env::temp_dir().join(format!("veyra-pins-{}.tsv", std::process::id()));
        std::fs::write(
            &path,
            "a\tdev\t::1\t22\tguest\nb\tdev\t::1\t22\tguest\nc\tdev\t::1\t22\tguest\n",
        )?;
        let mut book = Book::open(path.clone())?;
        let mut desk = Desk::new();
        desk.sync_profiles(&book);
        desk.pins = [0, 2].into();
        desk.query = "a".into();
        let selected = book.rename(0, "z")?;
        desk.sync_rename(&book, selected);
        assert_eq!(desk.selected, 2);
        assert_eq!(desk.saved[desk.selected].name, "z");
        assert_eq!(desk.pins, [1, 2].into());
        assert!(desk.query.is_empty());
        std::fs::remove_file(path)
    }
}
