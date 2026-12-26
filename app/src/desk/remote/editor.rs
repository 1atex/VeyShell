use super::*;
use crate::toolbox::approve;
use veyra_i18n::tr;
use veyra_ssh::sftp::{Edit, EditResult};
use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::MB_ICONINFORMATION};

impl Browser {
    fn send_edit(&mut self, s: &Session, action: Edit) {
        self.editing = s.files(Request::Edit(action));
        if !self.editing {
            self.error = tr!("Очередь SFTP заполнена").into()
        }
    }

    pub(super) fn edit_action(&mut self, action: Act, s: &Session, hwnd: HWND, target: &str) {
        if self.editing {
            return;
        }
        if action == EditRemote && self.draft.is_none() && !self.loading[1] {
            let f = &self.files;
            let Some((1, j)) = f.single() else { return };
            let item = self.items[1][j];
            if item.link || item.size.is_none() {
                return;
            }
            let dir = f.paths[1].clone();
            let name = f.data[1][&dir][j].0.clone();
            let prompt = tr!(format!(
                "{target}\n{}\n\nОткрыть файл для редактирования? Черновик и резервные копии останутся на этом ПК в %LOCALAPPDATA%\\Veyra\\Edits. Не используйте для секретов.\n\nСохраните изменения в редакторе и выберите в SFTP по ПКМ «Сохранить правки…».",
                child(1, &dir, &name)
            ));
            if approve(hwnd, &prompt) {
                self.send_edit(s, Edit::Begin(dir, name));
            }
        } else if let Some(draft) = &self.draft {
            match action {
                ReviewRemote => self.send_edit(s, Edit::Review(draft.clone())),
                ReopenDraft => {
                    if let Err(e) = crate::viewer::open(draft.path()) {
                        self.error = e
                    }
                }
                CloseDraft => {
                    let msg = tr!(format!(
                        "{target}\n{}\n\nЗавершить редактирование без отправки? Файл останется по адресу\n{}",
                        draft.remote(),
                        draft.path().display()
                    ));
                    if approve(hwnd, &msg) {
                        self.draft = None;
                    }
                }
                _ => {}
            }
        }
    }

    pub(super) fn edit_result(
        &mut self,
        result: Result<EditResult, String>,
        s: &Session,
        visible: bool,
        hwnd: HWND,
        target: &str,
    ) {
        self.editing = false;
        match result {
            Ok(EditResult::Opened(draft)) => {
                self.draft = Some(draft.clone());
                if visible && let Err(e) = crate::viewer::open(draft.path()) {
                    self.error = e
                }
            }
            Ok(EditResult::Reviewed(review)) => {
                if visible && approve(hwnd, &format!("{target}\n{}", review.summary())) {
                    self.send_edit(s, Edit::Publish(review));
                }
            }
            Ok(EditResult::Saved(draft, backup)) => {
                self.draft = Some(draft.clone());
                self.refresh(s, 1);
                if visible {
                    dialog(
                        hwnd,
                        &tr!(format!(
                            "{target}\n{}\n\nФайл заменён и проверен. Резервная копия на ПК\n{}",
                            draft.remote(),
                            backup.display()
                        )),
                        MB_ICONINFORMATION,
                    );
                }
            }
            Err(e) => {
                let mut msg = tr!(format!("Правки SFTP · {target}\n{e}"));
                if let Some(draft) = &self.draft {
                    msg.push_str(&tr!(format!("\nЧерновик\n{}", draft.path().display())));
                }
                if visible {
                    dialog(hwnd, &msg, MB_ICONWARNING);
                } else {
                    self.error = msg;
                }
            }
        }
    }
}
