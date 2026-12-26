use super::*;
use crate::{
    auth,
    native::{choose_passwords, dialog},
    profiles::Profile,
    toolbox::approve,
};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use veyra_i18n::tr;
use windows::Win32::UI::WindowsAndMessaging::{MB_ICONINFORMATION, MB_ICONWARNING};
use zeroize::{Zeroize, Zeroizing};

#[derive(Default)]
pub(crate) struct Batch {
    profiles: Vec<Profile>,
    job: Option<Receiver<Result<auth::BatchReport, String>>>,
}

impl Batch {
    pub(crate) fn busy(&self) -> bool {
        self.job.is_some()
    }

    pub(super) fn set_targets(&mut self, profiles: Vec<Profile>) {
        self.profiles = profiles;
    }
    pub(super) fn clear(&mut self) {
        self.profiles = Vec::new();
    }
    pub(super) fn missing(&self) -> bool {
        self.profiles.iter().any(|p| p.user.is_empty())
    }
    pub(super) fn count(&self) -> usize {
        self.profiles.len()
    }
}

fn preview(profiles: &[Profile], title: &str) -> String {
    let mut msg = tr!(format!("{title} · профилей {}\n", profiles.len()));
    for p in profiles.iter().take(10) {
        msg.push_str(&format!("\n{} / {}  —  {}", p.group, p.name, p.endpoint()));
    }
    if profiles.len() > 10 {
        msg.push_str(&tr!(format!("\n… и ещё {}", profiles.len() - 10)))
    }
    msg
}

pub(super) fn save_template(
    hwnd: windows::Win32::Foundation::HWND,
    profiles: &[Profile],
) -> Result<(), String> {
    let text = auth::PasswordImport::template(profiles)?;
    crate::native::save_password_template(hwnd, &text)
}

impl Workspace {
    pub(super) fn save_template(&self) {
        if !self.bulk.busy()
            && let Err(message) = save_template(self.hwnd, &self.bulk.profiles)
        {
            dialog(self.hwnd, &message, MB_ICONWARNING);
        }
    }

    pub(super) fn bulk_access(&mut self, indices: Vec<usize>) {
        if self.bulk.busy() {
            return;
        }
        let targets = indices
            .into_iter()
            .filter_map(|i| self.book.entries.get(i).cloned())
            .collect();
        self.show_batch(targets);
    }

    pub(crate) fn show_batch(&mut self, targets: Vec<Profile>) {
        if targets.is_empty() {
            self.desk
                .info(tr!("Нет подходящих серверов. Проверьте поиск и фильтры."));
            return;
        }
        self.bulk.profiles = targets;
        self.desk.panel = Some(Panel::Access);
    }

    pub(super) fn fill_logins(&mut self) {
        self.apply_logins();
        if self.migration.is_some() && self.desk.panel != Some(Panel::Editor) {
            self.bulk.clear();
            self.refresh_migration();
        }
    }

    fn apply_logins(&mut self) {
        self.desk.panel = Some(Panel::Access);
        let user = self.desk.edit[0].trim();
        if user.is_empty()
            || user.chars().any(char::is_whitespace)
            || user.encode_utf16().count() > 128
        {
            self.desk.panel = Some(Panel::Editor);
            dialog(
                self.hwnd,
                tr!("Введите логин без пробелов, до 128 символов."),
                MB_ICONWARNING,
            );
            return;
        }
        let mut next = self.book.entries.clone();
        let mut updated = Vec::new();
        for p in self.bulk.profiles.iter().filter(|p| p.user.is_empty()) {
            let Some(i) = next.iter().position(|row| row == p) else {
                self.bulk.clear();
                self.desk
                    .info(tr!("Список изменился. Выберите серверы заново."));
                return;
            };
            next[i].user = user.to_owned();
            updated.push((p.clone(), next[i].clone()));
        }
        if updated.is_empty()
            || !approve(
                self.hwnd,
                &tr!(format!(
                    "Заполнить пустые логины значением «{user}»?\n\nПрофилей без логина в выборке — {}. Заданные логины сохранятся. Подключений к серверам не будет.",
                    updated.len()
                )),
            )
        {
            return;
        }
        if let Err(e) = self.book.save(next) {
            dialog(self.hwnd, &e.to_string(), MB_ICONWARNING);
            return;
        }
        for (old, new) in &updated {
            self.migration_login(old, new);
            for rows in [&mut self.bulk.profiles, &mut self.toolbox.offer] {
                if let Some(item) = rows.iter_mut().find(|r| *r == old) {
                    item.user.clone_from(&new.user)
                }
            }
            for t in &mut self.tabs {
                if t.selected.as_ref() == Some(old) && t.session.is_none() {
                    t.selected = None;
                }
            }
        }
        self.desk.sync_profiles(&self.book);
    }

    pub(super) fn prepare_key(&mut self) {
        let profiles = std::mem::take(&mut self.bulk.profiles);
        if profiles.is_empty() || self.bulk.busy() {
            return;
        }
        let Some(path) = crate::native::choose_file(self.hwnd, false) else {
            return;
        };
        let msg = tr!(format!(
            "{}\n\nФайл ключа SSH\n{}\n\nСохранить привязку к файлу в Windows? Ключ останется на диске. Парольная фраза вводится при входе. Профили без логина, с сохранённым паролем или ключом пропускаются. Одинаковые логин, адрес и порт используют одну привязку во всех папках.",
            preview(&profiles, "Ключ SSH"),
            path.display()
        ));
        if approve(self.hwnd, &msg)
            && let Err(e) = self.run_batch(move || auth::assign_key(&profiles, &path))
        {
            dialog(self.hwnd, &e, MB_ICONWARNING);
        }
    }

    pub(super) fn prepare_batch(&mut self, csv: bool) {
        if let Err(e) = self.confirm_batch(csv) {
            dialog(self.hwnd, &e, MB_ICONWARNING);
        }
        if self.migration.is_some() && self.desk.panel.is_none() {
            self.desk.panel = Some(Panel::Migration);
        }
    }

    fn confirm_batch(&mut self, csv: bool) -> Result<(), String> {
        let d = &mut self.desk;
        let secret = if !csv && d.kind == SharedPassword && d.edit.len() == 2 {
            let value = Zeroizing::new(std::mem::take(&mut d.edit[0]));
            let same = *value == d.edit[1];
            d.edit.zeroize();
            if !same || value.is_empty() {
                d.edit(SharedPassword, vec![String::new(), String::new()]);
                return Err(tr!("Введите один и тот же непустой пароль в оба поля.").into());
            }
            Some(value)
        } else {
            None
        };
        let profiles = std::mem::take(&mut self.bulk.profiles);
        if profiles.is_empty() || self.bulk.busy() {
            return Ok(());
        }
        let (msg, import) = if csv {
            let Some(path) = choose_passwords(self.hwnd) else {
                return Ok(());
            };
            let import = auth::PasswordImport::read(&profiles, &self.book.entries, &path)?;
            (import.summary(), Some(import))
        } else {
            if secret.is_none() {
                return Ok(());
            }
            if profiles.iter().all(|p| p.user.is_empty()) {
                return Err(tr!("Укажите логин в профиле сервера.").into());
            }
            (preview(&profiles, tr!("Общий пароль")), None)
        };
        let question = tr!(format!(
            "{msg}\n\nСохранить в диспетчере учётных данных Windows? Совпадающие логин, адрес и порт используют один пароль во всех папках. Пропускаются профили без логина, с паролем или привязанным ключом. Подключений к серверам не будет."
        ));
        if !approve(self.hwnd, &question) {
            return Ok(());
        }
        self.run_batch(move || match (import, secret) {
            (Some(input), None) => input.apply(),
            (None, Some(password)) => auth::assign_password(&profiles, &password),
            _ => Err(tr!("Не выбран способ сохранения.").into()),
        })
    }

    fn run_batch(
        &mut self,
        job: impl FnOnce() -> Result<auth::BatchReport, String> + Send + 'static,
    ) -> Result<(), String> {
        let (tx, rx) = mpsc::channel();
        let wake = self.wake_network();
        std::thread::Builder::new()
            .name("veyra-access".into())
            .spawn(move || {
                let _ = tx.send(job());
                wake();
            })
            .map_err(|_| tr!("Не удалось начать сохранение."))?;
        self.bulk.job = Some(rx);
        self.desk.panel = Some(Panel::Access);
        Ok(())
    }

    pub(crate) fn poll_batch(&mut self) {
        let Some(rx) = &self.bulk.job else { return };
        let result = match rx.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Disconnected) => {
                Err(tr!("Сохранение прервано. Проверьте профили.").into())
            }
            Err(TryRecvError::Empty) => return,
        };
        self.bulk.job = None;
        if self.desk.panel == Some(Panel::Access) {
            self.desk.panel = None;
        }
        match result {
            Ok(report) => {
                dialog(
                    self.hwnd,
                    &report.summary(),
                    if report.failed == 0 {
                        MB_ICONINFORMATION
                    } else {
                        MB_ICONWARNING
                    },
                );
            }
            Err(error) => {
                dialog(self.hwnd, &error, MB_ICONWARNING);
            }
        }
        if self.migration.is_some() {
            self.refresh_migration();
        }
        self.layout();
        self.redraw();
    }
}
