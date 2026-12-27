use super::*;
use crate::{
    auth::sync::{Link, Store},
    native,
    profiles::sync::Changes,
    sync_api,
    toolbox::approve,
};
use veyra_i18n::tr;
use windows::Win32::{
    Foundation::HWND,
    UI::WindowsAndMessaging::{MB_ICONINFORMATION, MB_ICONWARNING},
};
use zeroize::Zeroizing;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Open,
    Create,
    LinkDevice,
    Pull,
    Push,
    CopyKey,
    Forget,
    Delete,
}

fn conflict() -> String {
    tr!("Версия на сервере изменилась. Сверьте списки перед заменой.").into()
}

fn run<T: Send + 'static>(
    hwnd: HWND,
    write: bool,
    job: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<Option<T>, String> {
    let worker = std::thread::Builder::new()
        .name("vault-sync".into())
        .spawn(job)
        .map_err(|e| e.to_string())?;
    let done = native::progress(
        hwnd,
        if write {
            tr!("Обновляем хранилище. Отмена закроет окно, но запись уже отправлена.")
        } else {
            tr!("Получаем и проверяем список серверов…")
        },
        || worker.is_finished(),
    );
    // A read can be discarded. A write must finish before releasing the
    // per-book lock and committing its new revision, even if dismissed.
    if !done && !write {
        return Ok(None);
    }
    worker
        .join()
        .map_err(|_| tr!("Синхронизация прервана."))?
        .map(Some)
}

fn review(
    hwnd: HWND,
    pull: bool,
    delta: Changes,
    local: usize,
    remote: usize,
    version: u64,
    changed: bool,
) -> bool {
    let title = if pull {
        tr!("Заменить список на этом ПК?")
    } else {
        tr!("Заменить список в хранилище?")
    };
    let note = if pull && local == 0 {
        tr!("Для входа на серверы понадобятся локальные пароли или SSH-ключи.")
    } else if pull {
        tr!(
            "Прежний список сохранится в profiles-before-sync.tsv. Пароли и ключи останутся на этом ПК."
        )
    } else if changed {
        tr!("Другое устройство обновило список. При замене его изменения могут быть потеряны.")
    } else {
        tr!("На других устройствах скачайте список вручную.")
    };
    approve(
        hwnd,
        &tr!(format!(
            "{title}\n\nНа ПК · {local}     В хранилище · {remote}     Версия · {version}\n\nДобавится · {}     Изменится · {}     Удалится · {}\n\n{note}",
            delta.added, delta.updated, delta.removed
        )),
    )
}

impl Workspace {
    pub(super) fn sync_action(&mut self, op: Command) {
        let result = Store::open().and_then(|store| {
            let link = store.read()?;
            let current = link.as_ref().map(Link::identity).transpose()?;
            if op == Command::Open {
                self.desk.linked_vault = current;
                return Ok(None);
            }
            if self.desk.linked_vault != current {
                self.desk.linked_vault = current;
                return Err(conflict());
            }
            let result = self.change_vault(op, &store, link);
            self.desk.linked_vault = store.read()?.as_ref().map(Link::identity).transpose()?;
            result
        });
        self.desk.panel = Some(Panel::Sync);
        match result {
            Ok(Some(msg)) => {
                native::dialog(self.hwnd, msg, MB_ICONINFORMATION);
            }
            Err(e) => {
                native::dialog(self.hwnd, &e, MB_ICONWARNING);
            }
            Ok(None) => {}
        }
    }

    fn change_vault(
        &mut self,
        op: Command,
        store: &Store,
        link: Option<Link>,
    ) -> Result<Option<&'static str>, String> {
        use Command::*;
        let hwnd = self.hwnd;
        let local = self.book.entries.len();
        if matches!(op, Pull | LinkDevice) && self.cannot_restart() {
            return Err(tr!("Сначала завершите подключения и фоновые операции.").into());
        }
        let (mut link, joining) = match (op, link) {
            (Create, None) => {
                let preview = self.book.sync_preview(&[]).map_err(|e| e.to_string())?;
                if !approve(
                    hwnd,
                    &tr!(format!(
                        "Создать зашифрованное хранилище на veyshell.tech?\n\nСерверов · {local}\nПередаются имена, группы, адреса, порты и логины. Сохраните ключ восстановления в менеджере паролей."
                    )),
                ) {
                    return Ok(None);
                }
                self.book.check_sync(&preview).map_err(|e| e.to_string())?;
                let link = Link {
                    key: sync_api::new_key(),
                    revision: 0,
                };
                store.save(&link)?;
                self.send_profiles(store, link, preview.upload, 0)?;
                return Ok(Some(tr!(
                    "Хранилище создано. Скопируйте ключ для подключения других устройств."
                )));
            }
            (LinkDevice, None) => {
                let Some(key) = native::recovery_key(
                    hwnd,
                    tr!(
                        "Введите ключ восстановления с другого устройства (vs1.…). Перед заменой списка вы увидите изменения."
                    ),
                ) else {
                    return Ok(None);
                };
                let key = Zeroizing::new(key.trim().to_owned());
                sync_api::vault_id(&key)?;
                (Link { key, revision: 0 }, true)
            }
            (Create | LinkDevice, Some(_)) | (_, None) => return Err(conflict()),
            (_, Some(link)) => (link, false),
        };
        match op {
            CopyKey => {
                if approve(
                    hwnd,
                    tr!(
                        "Скопировать ключ восстановления?\n\nОн даёт полный доступ к хранилищу. Вставьте его только на доверенном устройстве или в менеджере паролей. Оставьте VeyShell открытым на 60 секунд для очистки буфера."
                    ),
                ) {
                    native::copy_sync_key(hwnd, &link.key)
                        .map_err(|_| tr!("Не удалось скопировать ключ."))?;
                    return Ok(Some(tr!("Ключ скопирован. Не пересылайте его в чаты.")));
                }
                return Ok(None);
            }
            Forget => {
                if approve(
                    hwnd,
                    tr!(
                        "Удалить ключ с этого ПК? Списки серверов сохранятся. Для повторного подключения понадобится ключ восстановления."
                    ),
                ) {
                    store.forget()?;
                }
                return Ok(None);
            }
            Delete => {
                if link.revision == 0 {
                    return Err(conflict());
                }
                if approve(
                    hwnd,
                    tr!(
                        "Удалить зашифрованную копию для всех устройств навсегда? Локальные списки сохранятся."
                    ),
                ) {
                    run(hwnd, true, move || {
                        sync_api::delete(&link.key, link.revision)
                    })?;
                    store.forget()?;
                    return Ok(Some(tr!("Хранилище удалено.")));
                }
                return Ok(None);
            }
            Pull | Push | LinkDevice => {}
            _ => return Err(conflict()),
        }
        let (version, cloud) = if op == Push && link.revision == 0 {
            (0, vec![])
        } else {
            let key = link.key.clone();
            let Some(data) = run(hwnd, false, move || sync_api::get(&key))? else {
                return Ok(None);
            };
            data
        };
        if version < link.revision {
            return Err(conflict());
        }
        let preview = self.book.sync_preview(&cloud).map_err(|e| e.to_string())?;
        let pull = op != Push;
        let delta = if pull { preview.pull } else { preview.push };
        if delta == Changes::default() && version != 0 {
            self.book.check_sync(&preview).map_err(|e| e.to_string())?;
            link.revision = version;
            store.save(&link)?;
            return Ok(Some(tr!("Списки серверов совпадают.")));
        }
        if !review(
            hwnd,
            pull,
            delta,
            local,
            cloud.len(),
            version,
            version != link.revision,
        ) {
            return Ok(None);
        }
        self.book.check_sync(&preview).map_err(|e| e.to_string())?;
        if pull {
            if self.cannot_restart() {
                return Err(tr!("Сначала завершите подключения и фоновые операции.").into());
            }
            if joining {
                store.save(&link)?;
            }
            if let Err(e) = self.book.apply_sync(&preview) {
                if joining {
                    store.forget()?;
                }
                return Err(e.to_string());
            }
            for t in self.tabs.iter_mut().chain(self.closed.tabs_mut()) {
                t.selected = None;
                t.key = None;
                t.view.key = false;
                t.view.filename = None;
                t.access = Default::default();
            }
            self.fields.clear_secret();
            self.changes = Default::default();
            self.desk = Desk::new();
            self.desk.sync_profiles(&self.book);
            self.desk.load_preferences(&store.root);
            self.reload_background();
            self.load_typography();
            self.layout();
            link.revision = version;
            store.save(&link)?;
            Ok(Some(tr!("Список на этом ПК обновлён.")))
        } else {
            self.send_profiles(store, link, preview.upload, version)?;
            Ok(Some(tr!("Список в хранилище обновлён.")))
        }
    }
    fn send_profiles(
        &self,
        store: &Store,
        mut link: Link,
        upload: Vec<sync_api::Profile>,
        version: u64,
    ) -> Result<(), String> {
        let key = link.key.clone();
        link.revision = run(self.hwnd, true, move || {
            sync_api::put(&key, version, &upload)
        })?
        .ok_or_else(conflict)?;
        store.save(&link)
    }
}

impl Frame<'_> {
    pub(super) fn sync_panel(&self) {
        use Command::*;
        let (p, d, c) = (&self.p, self.d, self.c);
        let revision = d.linked_vault.as_ref().map(|(_, r)| *r);
        let h = if revision.is_some() { 366. } else { 302. };
        let (x, y) = ((d.width - 526.) / 2., (d.height - h) / 2.);
        let area = rect(x, y, 526., h);
        self.dialog_surface(area);
        self.bind(area, Surface);
        self.dialog_header(
            rect(x + 22., y + 10., 482., 46.),
            tr!("Синхронизация серверов"),
            "sync",
        );
        let num = self.app.book.entries.len();
        let card = rect(x + 20., y + 66., 486., 116.);
        c.fill(card, 20., p.high);
        c.label(
            rect(x + 36., y + 76., 204., 28.),
            &tr!(format!("На этом ПК · {num}")),
            Font::Heavy,
            p.ink,
        );
        let status = match revision {
            None => tr!("Не подключено").to_owned(),
            Some(0) => tr!("Ожидает подтверждения").to_owned(),
            Some(r) => tr!(format!("Версия · {r}")),
        };
        let chip = rect(x + 289., y + 76., 200., 28.);
        c.fill(chip, 14., p.sel);
        c.center(chip, &status, Font::Heavy, p.fg);
        self.small(
            rect(x + 36., y + 110., 458., 24.),
            tr!("Вручную · имена, группы, адреса, порты и логины."),
        );
        self.small(
            rect(x + 36., y + 136., 458., 24.),
            tr!("Сквозное шифрование · пароли и SSH-ключи остаются на ПК."),
        );
        if let Some(rev) = revision {
            self.button(
                rect(x + 20., y + 198., 238., 44.),
                Cloud(Pull),
                tr!("Скачать на ПК"),
                "download",
                true,
            );
            self.button(
                rect(x + 268., y + 198., 238., 44.),
                Cloud(Push),
                tr!("Отправить с ПК"),
                "arrow_upward",
                false,
            );
            self.button(
                rect(x + 20., y + 252., 238., 44.),
                Cloud(CopyKey),
                tr!("Скопировать ключ"),
                "key",
                false,
            );
            self.button(
                rect(x + 268., y + 252., 238., 44.),
                Cloud(Forget),
                tr!("Отключить ПК"),
                "close",
                false,
            );
            if rev > 0 {
                self.text_button(
                    rect(x + 20., y + 304., 486., 44.),
                    Cloud(Delete),
                    tr!("Удалить хранилище"),
                    "delete",
                );
            } else {
                self.small(
                    rect(x + 30., y + 305., 465., 42.),
                    tr!("Скачайте список или повторите отправку."),
                );
            }
        } else {
            self.button(
                rect(x + 20., y + 198., 486., 42.),
                Cloud(LinkDevice),
                tr!("Подключить по ключу"),
                "key",
                true,
            );
            self.button(
                rect(x + 20., y + 248., 486., 38.),
                Cloud(Create),
                tr!("Создать хранилище"),
                "add",
                false,
            );
        }
    }
}
