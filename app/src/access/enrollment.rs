use super::{Access, matches_account};
use crate::{
    auth,
    native::dialog,
    profiles::{MAX, Profile},
    workspace::Workspace,
};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
};
use veyra_i18n::tr;
use windows::Win32::UI::WindowsAndMessaging::*;
use zeroize::Zeroizing;

#[derive(Default)]
struct Temporary {
    path: OnceLock<PathBuf>,
    keep: AtomicBool,
}

impl Drop for Temporary {
    fn drop(&mut self) {
        if let Some(path) = self.path.get()
            && !self.keep.load(Ordering::Acquire)
        {
            let _ = auth::discard(path);
        }
    }
}

pub struct Enrollment {
    pub status: &'static str,
    account: Profile,
    existing: Option<PathBuf>,
    temporary: Arc<Temporary>,
    bound: bool,
}

impl Drop for Enrollment {
    fn drop(&mut self) {
        let p = &self.account;
        if self.bound
            && self.existing.is_none()
            && let Ok(Some(current)) = auth::bound(&p.user, &p.host, p.port)
            && self.temporary.path.get() == Some(&current)
        {
            let _ = auth::unbind(&p.user, &p.host, p.port);
        }
    }
}

impl Enrollment {
    pub fn committing(&self) {
        // After COMMIT is sent the server can retain this key even if the reply is lost.
        self.temporary.keep.store(true, Ordering::Release);
    }

    pub fn generator(
        &self,
    ) -> impl FnOnce() -> Result<(PathBuf, Zeroizing<String>, String), String> + Send + 'static
    {
        let existing = self.existing.clone();
        let temporary = self.temporary.clone();
        move || {
            let path = match existing {
                Some(path) => path,
                None => {
                    let path = auth::generate()?;
                    temporary
                        .path
                        .set(path.clone())
                        .map_err(|_| tr!("Ключ уже создан"))?;
                    path
                }
            };
            let secret = auth::unlock(&path)?.ok_or(tr!("Недоступна парольная фраза ключа"))?;
            let public = auth::public(&path)?;
            Ok((path, secret, public))
        }
    }

    fn key(&self) -> Option<&PathBuf> {
        self.existing.as_ref().or_else(|| self.temporary.path.get())
    }
}

impl Access {
    pub fn finish_enrollment(&mut self) -> Option<PathBuf> {
        let mut job = self.enrollment.take()?;
        if !job.bound {
            return None;
        }
        job.bound = false;
        job.committing();
        job.key().cloned()
    }
}

impl Workspace {
    pub fn begin_enrollment(&mut self, p: &Profile) -> Result<bool, String> {
        let tab = &self.tabs[self.current];
        if tab.files_only || tab.view.key || tab.session.is_some() || !self.connecting_form() {
            return Err(tr!("Для установки ключа выберите SSH и вход по паролю").into());
        }
        if !p.valid() || p.user.is_empty() || p.user.contains('@') {
            return Err(tr!("Проверьте имя, адрес сервера, порт и пользователя").into());
        }
        if self.tabs.iter().any(|t| {
            t.access
                .enrollment
                .as_ref()
                .is_some_and(|job| matches_account(&job.account, p))
        }) {
            return Err(tr!("Для этого пользователя уже выполняется настройка входа").into());
        }
        if !self.book.entries.iter().any(|v| matches_account(v, p))
            && (self.book.entries.len() >= MAX || self.book.entries.iter().any(|v| p.conflicts(v)))
        {
            return Err(tr!(
                "Для нового сервера укажите свободное имя в группе и проверьте лимит профилей"
            )
            .into());
        }
        let existing = auth::bound(&p.user, &p.host, p.port)?;
        let action = if existing.is_some() {
            tr!("использует привязанный ключ Ed25519")
        } else {
            tr!("создаст локальный ключ Ed25519")
        };
        let msg = tr!(format!(
            "Настроить вход по ключу?\n\n{}@{} · порт {}\n\nVeyShell войдёт по паролю, {action} и добавит открытый ключ в ~/.ssh/authorized_keys. Потребуется Python 3 на сервере.\n\nКлюч даст постоянный доступ к этой учётной записи. VeyShell проверит вход в отдельном соединении и сохранит профиль. Вход по паролю останется доступен.",
            p.user, p.host, p.port
        ));
        if dialog(self.hwnd, &msg, MB_YESNO | MB_DEFBUTTON2 | MB_ICONQUESTION) != IDYES {
            return Ok(false);
        }
        self.tabs[self.current].access.enrollment = Some(Enrollment {
            account: p.clone(),
            existing,
            temporary: Arc::default(),
            bound: false,
            status: tr!("Вход по паролю…"),
        });
        Ok(true)
    }

    pub fn bind_verified(&mut self, i: usize, path: &Path) -> Result<(), String> {
        let t = &mut self.tabs[i];
        let job = t
            .access
            .enrollment
            .as_mut()
            .ok_or(tr!("Установка отменена"))?;
        let p = &job.account;
        if job.bound
            || job.key().map(PathBuf::as_path) != Some(path)
            || auth::bound(&p.user, &p.host, p.port)? != job.existing
        {
            return Err(tr!("Привязка ключа изменилась во время подключения").into());
        }
        if job.existing.is_none() {
            auth::bind(&p.user, &p.host, p.port, path)?;
        }
        job.bound = true;
        job.status = tr!("Сохранение проверенного ключа…");
        let profile = p.clone();
        self.ensure_login_profile(i, &profile)
    }
}
