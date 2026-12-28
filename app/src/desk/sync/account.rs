use super::*;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Duration;
use windows::{
    Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
    core::{HSTRING, w},
};

// Browser login and local decryption are cancellable. Once a change has been
// sent, wait for the definitive reply before presenting the next action.
fn account_job<T: Send + 'static>(
    hwnd: HWND,
    message: &str,
    write: bool,
    job: impl FnOnce(mpsc::Receiver<()>) -> Result<T, String> + Send + 'static,
) -> Result<Option<T>, String> {
    let (cancel, rx) = mpsc::channel();
    let worker = std::thread::Builder::new()
        .name("vault-account".into())
        .spawn(move || job(rx))
        .map_err(|e| e.to_string())?;
    if !native::progress(hwnd, message, || worker.is_finished()) && !write {
        drop(cancel);
        return Ok(None);
    }
    worker
        .join()
        .map_err(|_| tr!("Синхронизация прервана."))?
        .map(Some)
}

fn logout(session: google::Session) {
    // Drop the UI's token even when offline. The server session is short-lived.
    let _ = std::thread::Builder::new()
        .name("vault-logout".into())
        .spawn(move || session.logout());
}

fn sign_in(hwnd: HWND) -> Result<Option<google::Session>, String> {
    let Some(ticket) = account_job(
        hwnd,
        tr!("Открываем вход в браузере…"),
        false,
        |_| google::start(),
    )?
    else {
        return Ok(None);
    };
    let url = HSTRING::from(ticket.url.as_str());
    let result = unsafe { ShellExecuteW(None, w!("open"), &url, None, None, SW_SHOWNORMAL) };
    if result.0 as usize <= 32 {
        return Err(tr!("Не удалось открыть браузер для входа.").into());
    }
    let pending = tr!(
        "Завершите вход в Google в браузере и вернитесь в VeyShell. Ожидание до 5 минут. Закройте это окно для отмены."
    );
    let session = account_job(hwnd, pending, false, move |rx| {
        while let Err(RecvTimeoutError::Timeout) = rx.recv_timeout(Duration::from_millis(2500)) {
            if let Some(session) = ticket.poll()? {
                return Ok(Some(session));
            }
        }
        Ok(None)
    })?
    .flatten();
    let Some(session) = session else {
        return Ok(None);
    };
    let email = &session.email;
    if !approve(
        hwnd,
        &tr!(format!(
            "Это ваш аккаунт Google?\n\n{email}\n\nЕсли вы не узнаёте адрес, нажмите «Нет». Вход действует 15 минут."
        )),
    ) {
        logout(session);
        return Ok(None);
    }
    Ok(Some(session))
}

impl View {
    fn signed_in(&self) -> Result<google::Session, String> {
        self.session
            .as_ref()
            .filter(|s| !s.expired())
            .cloned()
            .ok_or_else(|| tr!("Войдите в Google ещё раз.").to_owned())
    }

    pub(super) fn account_action(&mut self, hwnd: HWND, op: Command) -> Result<(), String> {
        match op {
            Command::GoogleLogin => {
                if self.signed_in().is_err() {
                    self.session = sign_in(hwnd)?;
                }
            }
            Command::GoogleLogout => {
                if let Some(session) = self.session.take() {
                    logout(session);
                }
            }
            Command::GoogleRemove => {
                let session = self.signed_in()?;
                if !session.has_backup() {
                    return Err(conflict());
                }
                let email = &session.email;
                if approve(
                    hwnd,
                    &tr!(format!(
                        "Удалить копию ключа для {email}?\n\nХранилище и подключения сохранятся. Для нового устройства понадобится QR-код или ключ восстановления."
                    )),
                ) {
                    self.session = account_job(
                        hwnd,
                        tr!("Удаляем копию ключа…"),
                        true,
                        move |_| session.remove(),
                    )?;
                }
            }
            _ => return Err(conflict()),
        }
        Ok(())
    }

    pub(super) fn back_up_key(&mut self, hwnd: HWND, key: &str) -> Result<(), String> {
        let session = self.signed_in()?;
        if session.has_backup() {
            return Err(conflict());
        }
        let email = &session.email;
        let Some(passphrase) = native::account_passphrase(
            hwnd,
            &tr!(format!(
                "Сохранить зашифрованную копию ключа для {email}\n\nПридумайте отдельную фразу из 12 символов или больше. Она потребуется на новом устройстве. Не вводите пароль Google."
            )),
        ) else {
            return Ok(());
        };
        if passphrase.chars().count() < 12 {
            return Err(tr!("Нужно не менее 12 символов.").into());
        }
        let Some(confirm) = native::account_passphrase(
            hwnd,
            tr!("Повторите парольную фразу для защиты ключа. Запишите её в менеджер паролей."),
        ) else {
            return Ok(());
        };
        if confirm != passphrase {
            return Err(tr!("Фразы не совпадают. Копия ключа не отправлена.").into());
        }
        drop(confirm);
        let key = Zeroizing::new(key.to_owned());
        self.session = account_job(
            hwnd,
            tr!("Шифруем и сохраняем копию ключа…"),
            true,
            move |_| session.save(&passphrase, &key),
        )?;
        Ok(())
    }

    pub(super) fn restore_key(&self, hwnd: HWND) -> Result<Option<Zeroizing<String>>, String> {
        let session = self.signed_in()?;
        if !session.has_backup() {
            return Err(conflict());
        }
        let email = &session.email;
        let Some(passphrase) = native::account_passphrase(
            hwnd,
            &tr!(format!(
                "Введите фразу, которой вы защитили ключ для {email}. Не вводите пароль Google. Перед импортом вы увидите изменения."
            )),
        ) else {
            return Ok(None);
        };
        account_job(
            hwnd,
            tr!("Расшифровываем ключ на этом ПК…"),
            false,
            move |_| session.restore(&passphrase),
        )
    }
}
