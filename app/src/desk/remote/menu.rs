use super::*;
use veyra_i18n::tr;
use veyra_ssh::sftp::Snapshot;

impl Browser {
    pub(in crate::desk) fn target_context(&mut self, side: usize, hit: Option<Act>) -> bool {
        if self.loading[side] || self.files.paths[side].is_empty() {
            return false;
        }
        self.files.pick = match hit {
            Some(Select(i, j) | PickEntry(i, j)) if i == side && j < self.items[i].len() => {
                if self.files.selected(i, j) {
                    return true;
                }
                Some(files::Selection::one(i, j))
            }
            Some(DropArea(i)) if i == side => None,
            _ => return false,
        };
        true
    }

    pub(super) fn request_preview(&mut self, s: &Session) {
        let f = &self.files;
        let Some((i, j)) = f.single() else { return };
        let item = self.items[i][j];
        if item.link || item.size.is_none() || self.loading[i] {
            return;
        }
        if self.opening {
            self.error = tr!("Дождитесь загрузки предыдущего файла").into();
            return;
        }
        self.opening = s.files(Request::Preview {
            remote: i == 1,
            dir: f.paths[i].clone(),
            name: f.data[i][&f.paths[i]][j].0.clone(),
        });
        if !self.opening {
            self.error = tr!("Очередь SFTP заполнена").into();
        }
    }

    pub(super) fn open_preview(&mut self, result: Result<Snapshot, String>, visible: bool) {
        self.opening = false;
        if !visible {
            return;
        }
        let result = result.and_then(|snapshot| {
            crate::viewer::open(snapshot.path())?;
            if self.previews.len() >= 3 {
                self.previews.pop_front();
            }
            self.previews.push_back(snapshot);
            Ok(())
        });
        if let Err(e) = result {
            self.error = tr!(format!("Просмотр · {e}"));
        }
    }
}

impl Frame<'_> {
    pub(in crate::desk) fn file_menu(&self, side: usize, x: f32, y: f32) {
        let Some(b) = self.app.tabs[self.app.current].browser.as_ref() else {
            return;
        };
        let f = &b.files;
        let mut title = &f.paths[side];
        let mut entries = Vec::with_capacity(12);
        if let Some((i, j)) = f.single().filter(|(i, _)| *i == side) {
            let item = b.items[i][j];
            title = &f.data[i][title][j].0;
            if item.link {
                entries.push((Permissions, "link", tr!("Цель ссылки")));
            } else if item.size.is_none() {
                entries.push((Select(i, j), "folder_open", tr!("Открыть папку")));
            } else if b.opening {
                entries.push((Surface, "sync", tr!("Загрузка…")));
            } else {
                entries.push((ReadFile, "article", tr!("Открыть копию")));
                if i == 1 && !b.editing && b.draft.is_none() {
                    entries.push((EditRemote, "edit", tr!("В редактор…")));
                }
            }
            entries.push(if i == 1 {
                (Transfer, "download", tr!("Скачать"))
            } else {
                (Transfer, "north_east", tr!("Загрузить на сервер"))
            });
            entries.push((Rename, "edit", tr!("Переименовать")));
            if i == 1 && !item.link && item.mode.is_some() {
                entries.push((Permissions, "lock", tr!("Права доступа")));
            }
            entries.push((Remove, "delete", tr!("Удалить…")));
        }
        if side == 1 {
            if f.pick.as_ref().is_some_and(|p| p.side == 1) {
                entries.push((
                    RemoteCopy(false),
                    "content_copy",
                    tr!("Копировать на сервере"),
                ));
                entries.push((RemoteCopy(true), "folder_open", tr!("Вырезать")));
            }
            if b.can_paste() {
                entries.push((RemotePaste, "content_copy", tr!("Вставить сюда")));
            }
        }
        let caption;
        if side == 1
            && !b.editing
            && let Some(draft) = &b.draft
        {
            caption = tr!(format!("Правки · {}", tail(draft.remote(), 17)));
            entries.push((Surface, "", caption.as_str()));
            entries.push((ReviewRemote, "north_east", tr!("Сохранить правки…")));
            entries.push((ReopenDraft, "edit", tr!("Открыть черновик")));
            entries.push((CloseDraft, "close", tr!("Закончить правки")));
        }
        entries.push((NewFile(side), "add", tr!("Новый файл")));
        entries.push((MakeDir(side), "create_new_folder", tr!("Новая папка")));
        entries.push((Refresh(side), "sync", tr!("Обновить")));
        let icon = if side == 1 { "dns" } else { "computer" };
        self.context_menu(x, y, icon, title, &entries, None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn context_targets_only_the_clicked_item_and_rejects_stale_rows() {
        let mut b = Browser::new();
        b.files.paths[1] = "/tmp".into();
        b.items[1] = vec![
            Info {
                size: Some(0),
                mode: None,
                link: false
            };
            3
        ];
        b.files.pick = Some(files::Selection::one(1, 0));
        assert!(b.target_context(1, Some(Select(1, 2))));
        assert_eq!(b.files.single(), Some((1, 2)));
        assert!(!b.target_context(1, Some(Select(1, 3))));
        assert!(!b.target_context(1, Some(Select(0, 0))));
        assert!(b.target_context(1, Some(DropArea(1))));
        assert!(b.files.pick.is_none());
        b.loading[1] = true;
        assert!(!b.target_context(1, Some(PickEntry(1, 0))));
    }
}
