use veyra_i18n::tr;
mod enrollment;

use crate::{
    auth,
    native::{copy, dialog},
    profiles::Profile,
    tabs::Tab,
    workspace::Workspace,
};
use std::{
    path::PathBuf,
    sync::mpsc::{self, Receiver, TryRecvError},
};
use windows::Win32::{
    Foundation::{HWND, LPARAM, WPARAM},
    UI::WindowsAndMessaging::*,
};
use zeroize::Zeroizing;

#[derive(Default)]
pub struct Access {
    pub remember: bool,
    pub stored: bool,
    pub generated: bool,
    pub external: bool,
    pub enrollment: Option<enrollment::Enrollment>,
    pending: Option<(Profile, Credential)>,
    job: Option<Receiver<Result<PathBuf, String>>>,
}

enum Credential {
    Password(Zeroizing<String>),
    Key(PathBuf),
}

impl Credential {
    fn save(self, p: &Profile) -> Result<(), String> {
        match self {
            Self::Password(secret) => auth::save(&p.user, &p.host, p.port, &secret),
            Self::Key(path) => auth::bind(&p.user, &p.host, p.port, &path),
        }
    }
}

pub(crate) fn matches_account(a: &Profile, b: &Profile) -> bool {
    a.user == b.user && a.port == b.port && a.host.eq_ignore_ascii_case(&b.host)
}

impl Access {
    pub fn generating(&self) -> bool {
        self.job.is_some()
    }
    pub fn cancel(&mut self) {
        self.pending = None;
        self.enrollment = None;
    }
    pub fn secret(
        &mut self,
        p: Profile,
        key: Option<&PathBuf>,
        mut input: Zeroizing<String>,
    ) -> Result<Zeroizing<String>, String> {
        self.cancel();
        if let Some(path) = key {
            if self.external {
                auth::check_external(&p.user, &p.host, p.port, path)?;
            } else if self.generated {
                input = auth::unlock(path)?
                    .ok_or(tr!("Ключ изменён или Windows не нашла парольную фразу"))?;
                self.pending = Some((p, Credential::Key(path.clone())));
            }
        } else if self.remember {
            if input.is_empty() {
                input = auth::load(&p.user, &p.host, p.port)?.ok_or(tr!(
                    "Для этого пользователя, адреса и порта нет сохранённого пароля"
                ))?;
            } else {
                self.pending = Some((p, Credential::Password(input.clone())));
            }
        }
        Ok(input)
    }
}

impl Tab {
    pub fn managed_key(&self) -> bool {
        self.view.key && self.access.generated
    }
    pub fn select_key(&mut self, path: PathBuf, generated: bool) {
        self.access.external = false;
        self.access.generated = generated;
        self.view.filename = path.file_name().map(|name| {
            let name = name.to_string_lossy();
            if generated {
                format!("Ed25519 · {}", &name[name.len().saturating_sub(8)..])
            } else {
                name.into_owned()
            }
        });
        self.key = Some(path);
        self.view.key = true;
    }

    pub fn restore_access(&mut self) -> Result<(), String> {
        self.access = Access::default();
        let Some(p) = &self.selected else {
            return Ok(());
        };
        self.access.stored = auth::has_password(p)?;
        self.access.remember = self.access.stored;
        if let Some(path) = auth::external(&p.user, &p.host, p.port)? {
            self.select_key(path, false);
            self.access.external = true;
        } else if let Some(path) = auth::bound(&p.user, &p.host, p.port)? {
            self.select_key(path, true);
        }
        Ok(())
    }
}

impl Workspace {
    pub fn release_access(&mut self, p: &Profile) {
        if self
            .book
            .entries
            .iter()
            .any(|other| matches_account(p, other))
        {
            return;
        }
        let result =
            auth::forget(&p.user, &p.host, p.port).and(auth::unbind(&p.user, &p.host, p.port));
        if let Err(e) = result {
            dialog(self.hwnd, &e, MB_ICONWARNING);
        }
        for t in &mut self.tabs {
            if t.selected.as_ref().is_some_and(|s| matches_account(p, s)) {
                t.access = Access::default();
                t.key = None;
                t.view.key = false;
                t.view.filename = None;
            }
        }
    }

    pub fn forget_password(&mut self) {
        let current = &self.tabs[self.current];
        let Some(p) = current.selected.clone() else {
            return;
        };
        let external = current.view.key && current.access.external;
        if !matches_account(&p, &self.current_profile()) {
            dialog(
                self.hwnd,
                tr!("Верните исходный адрес, порт и пользователя."),
                MB_ICONWARNING,
            );
            return;
        }
        let message = if external {
            tr!(format!(
                "Отвязать ключ от {}?\nФайл останется на диске.",
                p.endpoint()
            ))
        } else {
            tr!(format!("Удалить пароль {} из Windows?", p.endpoint()))
        };
        if dialog(
            self.hwnd,
            &tr!(format!(
                "{message}\nЭто затронет все профили с такими данными."
            )),
            MB_YESNO | MB_DEFBUTTON2 | MB_ICONWARNING,
        ) != IDYES
        {
            return;
        }
        let result = if external {
            let Some(path) = current.key.as_ref() else {
                return;
            };
            auth::forget_external(&p.user, &p.host, p.port, path)
        } else {
            auth::forget(&p.user, &p.host, p.port)
        };
        if let Err(e) = result {
            dialog(self.hwnd, &e, MB_ICONWARNING);
            return;
        }
        for (i, t) in self.tabs.iter_mut().enumerate() {
            if external {
                if t.access.external && t.selected.as_ref().is_some_and(|s| matches_account(s, &p))
                {
                    t.access.external = false;
                    t.key = None;
                    t.view.filename = None;
                }
                continue;
            }
            if t.access
                .pending
                .as_ref()
                .is_some_and(|(account, _)| matches_account(account, &p))
            {
                t.access.cancel();
            }
            if i == self.current || t.selected.as_ref().is_some_and(|s| matches_account(s, &p)) {
                t.access.remember = false;
                t.access.stored = false;
            }
        }
        self.fields.clear_secret();
        self.layout();
    }

    pub fn save_access(&mut self, p: &Profile) {
        let t = &self.tabs[self.current];
        let result = if t.view.key && t.access.external {
            // Renaming keeps the binding. Endpoint changes never migrate it.
            Ok(())
        } else if t.view.key && t.access.generated {
            t.key
                .clone()
                .ok_or_else(|| tr!("Выберите ключ").to_owned())
                .and_then(|path| Credential::Key(path).save(p))
        } else {
            let secret = Zeroizing::new(self.fields.text(3));
            let result = if !t.view.key && t.access.remember && !secret.is_empty() {
                Credential::Password(secret).save(p)
            } else {
                Ok(())
            };
            result.and_then(|_| auth::unbind(&p.user, &p.host, p.port))
        };
        if let Err(e) = result {
            dialog(
                self.hwnd,
                &tr!(format!(
                    "Профиль сохранён. Не удалось сохранить параметры входа.\n{e}"
                )),
                MB_ICONWARNING,
            );
        }
    }

    fn ensure_login_profile(&mut self, i: usize, p: &Profile) -> Result<(), String> {
        let t = &mut self.tabs[i];
        if let Some(found) = self
            .book
            .entries
            .iter()
            .find(|other| matches_account(other, p))
        {
            if !t.selected.as_ref().is_some_and(|v| matches_account(v, p)) {
                t.selected = Some(found.clone());
            }
        } else {
            let index = self
                .book
                .change(None, p.clone())
                .map_err(|e| e.to_string())?;
            t.selected = Some(p.clone());
            self.desk.selected = index;
            self.desk.sync_profiles(&self.book);
            self.offer_labels(vec![p.clone()]);
            self.find_country(p);
        }
        Ok(())
    }

    pub fn commit_login(&mut self, i: usize) {
        let Some((p, cred)) = self.tabs[i].access.pending.take() else {
            return;
        };
        if let Err(e) = self.ensure_login_profile(i, &p) {
            dialog(
                self.hwnd,
                &tr!(format!(
                    "Подключено. Профиль и данные входа не сохранены.\n{e}"
                )),
                MB_ICONWARNING,
            );
            return;
        }
        let password = matches!(cred, Credential::Password(_));
        if let Err(e) = cred.save(&p) {
            dialog(
                self.hwnd,
                &tr!(format!("Подключено. Параметры входа не сохранены.\n{e}")),
                MB_ICONWARNING,
            );
        } else if password {
            self.tabs[i].access.stored = true;
        }
    }

    pub fn generate_key(&mut self) {
        let (tx, rx) = mpsc::sync_channel(1);
        let hwnd = self.hwnd.0 as usize;
        let job = std::thread::Builder::new()
            .name("keygen".into())
            .spawn(move || {
                if tx.send(auth::generate()).is_ok() {
                    unsafe {
                        let _ = PostMessageW(
                            Some(HWND(hwnd as *mut _)),
                            crate::NETWORK,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    }
                }
            });
        if job.is_err() {
            dialog(
                self.hwnd,
                tr!("Не удалось запустить генератор ключей"),
                MB_ICONWARNING,
            );
        } else {
            self.fields.clear_secret();
            self.tabs[self.current].access.job = Some(rx);
            self.layout();
        }
    }

    pub fn poll_keys(&mut self) {
        for i in 0..self.tabs.len() {
            let Some(rx) = &self.tabs[i].access.job else {
                continue;
            };
            let result = match rx.try_recv() {
                Err(TryRecvError::Empty) => continue,
                Err(TryRecvError::Disconnected) => Err(tr!("Создание ключа прервано").to_owned()),
                Ok(r) => r,
            };
            self.tabs[i].access.job = None;
            match result {
                Err(e) => {
                    dialog(self.hwnd, &e, MB_ICONWARNING);
                }
                Ok(path) => {
                    let msg = tr!(format!(
                        "Создан локальный ключ Ed25519.\n{}\n\nСохраните профиль, чтобы привязать ключ. Для входа добавьте открытый ключ в ~/.ssh/authorized_keys на сервере.\n\nСкопировать открытый ключ?",
                        path.with_extension("pub").display()
                    ));
                    self.tabs[i].select_key(path, true);
                    if i == self.current {
                        self.fields.clear_secret();
                    }
                    if dialog(self.hwnd, &msg, MB_YESNO | MB_DEFBUTTON2 | MB_ICONQUESTION) == IDYES
                    {
                        self.copy_public(i);
                    }
                }
            }
            self.layout();
        }
    }

    pub fn copy_public(&self, i: usize) {
        let Some(path) = &self.tabs[i].key else {
            return;
        };
        match auth::public(path).and_then(|text| copy(self.hwnd, &text).map_err(|e| e.to_string()))
        {
            Ok(()) => {
                dialog(
                    self.hwnd,
                    tr!("Открытый ключ скопирован."),
                    MB_ICONINFORMATION,
                );
            }
            Err(e) => {
                dialog(self.hwnd, &e, MB_ICONWARNING);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_opted_in_passwords_wait_for_success() {
        let p = Profile {
            name: "Local".into(),
            group: "Test".into(),
            user: "guest".into(),
            host: "example.invalid".into(),
            port: 22,
            badge: Default::default(),
        };
        let mut a = Access::default();
        let typed = || Zeroizing::new("temporary".to_owned());
        a.secret(p.clone(), None, typed()).unwrap();
        assert!(a.pending.is_none());
        a.remember = true;
        a.secret(p.clone(), None, typed()).unwrap();
        assert!(matches!(a.pending, Some((_, Credential::Password(_)))));
        a.cancel();
        assert!(a.pending.is_none());
        a.secret(p, Some(&PathBuf::from("external")), typed())
            .unwrap();
        assert!(a.pending.is_none());
    }
}
