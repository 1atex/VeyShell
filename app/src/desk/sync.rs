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
    Devices,
    DevicePage(usize),
    DeviceQr(usize),
    DeviceCopy(usize),
    RevokeDevice(usize),
    AddDevice,
    Upgrade,
    HideQr,
    GoogleLogin,
    GoogleLogout,
    GoogleSave,
    GoogleRestore,
    GoogleRemove,
    Details,
    Manage,
    ToggleAuto,
    ToggleSecrets,
    ShowCode,
    Create,
    CreatePrivate,
    ServerDetails,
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
    let note = if pull {
        tr!(
            "Прежний список сохранится в profiles-before-sync.tsv. Пароли и ключи останутся на этом ПК."
        )
    } else if changed {
        tr!("Другое устройство обновило список. При замене его изменения могут быть потеряны.")
    } else {
        tr!("Другие устройства с автообменом получат изменения.")
    };
    approve(
        hwnd,
        &tr!(format!(
            "{title}\n\nНа ПК · {local}     В хранилище · {remote}     Версия · {version}\n\nДобавится · {}     Изменится · {}     Удалится · {}\n\n{note}",
            delta.added, delta.updated, delta.removed
        )),
    )
}

mod account;
mod auto;
mod devices;
use sync_api::devices::Role;
mod google;
mod view;
use crate::auth::sync_secrets;
pub(crate) use auto::{QR_TIMER, Runtime, TIMER};
use view::Code;

pub(super) struct View {
    current: Option<(String, u64)>,
    private_host: Option<String>,
    role: Role,
    fingerprint: Option<[u8; 32]>,
    devices: Option<devices::List>,
    auto: bool,
    secrets: bool,
    manage: bool,
    code: Option<Code>,
    session: Option<google::Session>,
}
impl Default for View {
    fn default() -> Self {
        Self {
            current: None,
            private_host: None,
            role: Role::Legacy,
            devices: None,
            fingerprint: None,
            auto: true,
            secrets: false,
            manage: false,
            code: None,
            session: None,
        }
    }
}
impl View {
    fn reset(&mut self) {
        let session = self.session.take().filter(|s| !s.expired());
        *self = Self {
            session,
            ..Self::default()
        };
    }

    fn fingerprint(link: Option<&Link>) -> Option<[u8; 32]> {
        use sha2::{Digest, Sha256};
        link.map(|l| Sha256::digest(l.key.as_bytes()).into())
    }
    fn matches_link(&self, link: Option<&Link>) -> bool {
        self.fingerprint == Self::fingerprint(link)
            && link.is_none_or(|l| l.auto == self.auto && l.secrets == self.secrets)
    }
    fn refresh(&mut self, link: Option<&Link>) -> Result<(), String> {
        let fingerprint = Self::fingerprint(link);
        if self.fingerprint != fingerprint
            || self
                .devices
                .as_ref()
                .is_some_and(|d| link.is_none_or(|l| d.version != l.revision))
        {
            self.devices = None;
        }
        // An unlink from a second window must also clear the prior opt-in.
        if self.fingerprint.is_some() && fingerprint.is_none() {
            self.secrets = false;
            self.auto = true;
            self.code = None;
        }
        self.fingerprint = fingerprint;
        self.role = link
            .map(|l| sync_api::devices::role(&l.key))
            .unwrap_or_default();
        self.current = link.map(Link::identity).transpose()?;
        self.private_host = link
            .map(|l| sync_api::private_host(&l.key))
            .transpose()?
            .flatten();
        if self.private_host.is_some() || self.role == Role::Member {
            self.session = None;
        }
        if let Some(l) = link {
            self.auto = l.auto;
            self.secrets = l.secrets;
        } else {
            self.manage = false;
        }
        Ok(())
    }
}
fn consent(hwnd: HWND) -> bool {
    approve(
        hwnd,
        tr!(
            "Синхронизировать данные входа?\n\nВ зашифрованную копию войдут сохранённые пароли, привязанные ключи OpenSSH (включая файлы на диске) и сохранённые парольные фразы. Любой, у кого есть QR-код или ключ восстановления, получит к ним доступ."
        ),
    )
}

fn setup_code(hwnd: HWND) -> Result<Option<sync_api::Setup>, String> {
    native::setup_code(
        hwnd,
        tr!("Вставьте строку настройки с вашего сервера в формате sync.example.org#токен.\n\nТокен нужен только для создания. VeyShell не сохранит его на ПК."),
    ).map(|text| sync_api::Setup::parse(&text)).transpose()
}

enum Import {
    Manual { joining: bool },
    Auto(Option<sync_secrets::Prepared>),
}
impl Workspace {
    pub(super) fn sync_action(&mut self, op: Command) {
        self.desk.panel = Some(Panel::Sync);
        self.hide_code();
        if op == Command::HideQr {
            return;
        }
        if op == Command::Details {
            if let Some(msg) = self.vault_sync.warning.as_deref() {
                native::dialog(self.hwnd, msg, MB_ICONWARNING);
                self.desk.vault.manage = self.desk.vault.current.is_some();
            }
            return;
        }
        if op == Command::Open {
            self.desk.vault.reset();
            if let Err(e) = Store::snapshot().and_then(|l| self.desk.vault.refresh(l.as_ref())) {
                native::dialog(self.hwnd, &e, MB_ICONWARNING);
            }
            return;
        }
        if op == Command::ServerDetails {
            if let Some(host) = &self.desk.vault.private_host {
                native::dialog(
                    self.hwnd,
                    &tr!(format!(
                        "Свой сервер синхронизации\nhttps://{host}\n\nСохраните ключ восстановления в менеджере паролей. Для своего сервера резервная копия через Google недоступна."
                    )),
                    MB_ICONINFORMATION,
                );
            }
            return;
        }
        // Signing in may take several minutes. Do not lock the vault while the browser is open.
        if matches!(
            op,
            Command::GoogleLogin | Command::GoogleLogout | Command::GoogleRemove
        ) {
            if self.desk.vault.private_host.is_none()
                && self.desk.vault.role != Role::Member
                && let Err(message) = self.desk.vault.account_action(self.hwnd, op)
            {
                native::dialog(self.hwnd, &message, MB_ICONWARNING);
            }
            return;
        }
        let result = Store::open().and_then(|store| {
            let link = store.read()?;
            let current = link.as_ref().map(Link::identity).transpose()?;
            if self.desk.vault.current != current || !self.desk.vault.matches_link(link.as_ref()) {
                self.desk.vault.refresh(link.as_ref())?;
                return Err(conflict());
            }
            let old = link.as_ref().map(|l| (l.auto, l.secrets));
            let result = self.change_vault(op, &store, link);
            let next = store.read()?;
            if old.is_some() && next.is_none() {
                self.desk.vault.reset();
            }
            self.desk.vault.refresh(next.as_ref())?;
            if old != next.as_ref().map(|l| (l.auto, l.secrets))
                || current != self.desk.vault.current
            {
                self.vault_sync.warning = None;
                self.vault_sync.checked = if current != self.desk.vault.current && next.is_some() {
                    Some(std::time::Instant::now())
                } else {
                    None
                };
                unsafe {
                    use windows::Win32::UI::WindowsAndMessaging::{KillTimer, SetTimer};
                    if next.as_ref().is_some_and(|l| l.auto && l.revision > 0) {
                        SetTimer(Some(self.hwnd), TIMER, 3000, None);
                    } else {
                        let _ = KillTimer(Some(self.hwnd), TIMER);
                    }
                }
            }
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
        let busy = self.cannot_restart();
        if matches!(
            op,
            Upgrade
                | Devices
                | DevicePage(_)
                | DeviceCopy(_)
                | DeviceQr(_)
                | AddDevice
                | RevokeDevice(_)
        ) {
            return self.device_action(op, store, link.ok_or_else(conflict)?);
        }
        let ui = &mut self.desk.vault;
        if ui.role == Role::Member && matches!(op, Delete | CopyKey | GoogleSave) {
            return Err(conflict());
        }
        if ui.role != Role::Legacy && op == ShowCode {
            return Err(conflict());
        }
        if op == Manage {
            ui.manage = !ui.manage;
            return Ok(None);
        }
        if op == ToggleAuto {
            if let Some(mut l) = link {
                l.auto = !l.auto;
                store.save(&l)?;
            } else {
                ui.auto = !ui.auto;
            }
            return Ok(None);
        }
        if op == ToggleSecrets {
            if ui.secrets
                && link.is_some()
                && !approve(
                    hwnd,
                    tr!(
                        "Остановить обмен паролями и ключами?\n\nАвтообмен приостановится. Чтобы убрать данные входа из хранилища, отправьте с ПК список без них или удалите хранилище. Локальные копии сохранятся."
                    ),
                )
            {
                return Ok(None);
            }
            if !ui.secrets && !consent(hwnd) {
                return Ok(None);
            }
            if let Some(mut l) = link {
                l.secrets = !l.secrets;
                if !l.secrets {
                    l.auto = false;
                } else if l.revision > 0 {
                    let key = l.key.clone();
                    let Some((revision, cloud, shared)) =
                        run(hwnd, false, move || sync_api::get(&key))?
                    else {
                        return Ok(None);
                    };
                    let mut preview = self.book.sync_preview(&cloud).map_err(|e| e.to_string())?;
                    if !shared && revision == l.revision && preview.push == Changes::default() {
                        sync_secrets::export_explicit(&mut preview.upload)?;
                        self.book.check_sync(&preview).map_err(|e| e.to_string())?;
                        self.send_profiles(store, l, preview.upload, revision, None)?;
                        return Ok(None);
                    }
                }
                ui.manage = true;
                l.baseline.clear();
                store.save(&l)?;
                return Ok(Some(tr!(
                    "Выберите «Отправить с ПК» или «Скачать на ПК» для сверки копий."
                )));
            } else {
                ui.secrets = !ui.secrets;
            }
            return Ok(None);
        }
        if op == GoogleSave {
            let l = link
                .as_ref()
                .filter(|l| l.revision > 0 && ui.private_host.is_none())
                .ok_or_else(conflict)?;
            ui.back_up_key(hwnd, &l.key)?;
            return Ok(None);
        }
        if matches!(op, Pull | LinkDevice | GoogleRestore) && busy {
            return Err(tr!("Сначала завершите подключения и фоновые операции.").into());
        }
        let fresh = |key| Link {
            key,
            revision: 0,
            auto: ui.auto,
            secrets: ui.secrets,
            baseline: String::new(),
        };
        let (mut link, joining) = match (op, link) {
            (Create | CreatePrivate, None) => {
                let setup = if op == CreatePrivate {
                    let Some(setup) = setup_code(hwnd)? else {
                        return Ok(None);
                    };
                    Some(setup)
                } else {
                    None
                };
                let mut preview = self.book.sync_preview(&[]).map_err(|e| e.to_string())?;
                let host = setup
                    .as_ref()
                    .map(sync_api::Setup::authority)
                    .unwrap_or_else(|| "veyshell.tech".to_owned());
                if !approve(
                    hwnd,
                    &tr!(format!(
                        "Создать зашифрованное хранилище?\nhttps://{host}\n\nСерверов · {local}\nСохраните ключ восстановления в менеджере паролей. Без него восстановить данные будет невозможно."
                    )),
                ) {
                    return Ok(None);
                }
                let link = fresh(sync_api::new_key(setup.as_ref()));
                if link.secrets {
                    sync_secrets::export_explicit(&mut preview.upload)?;
                }
                self.book.check_sync(&preview).map_err(|e| e.to_string())?;
                store.save(&link)?;
                self.send_profiles(store, link, preview.upload, 0, setup)?;
                return Ok(None);
            }
            (GoogleRestore, None) => {
                let Some(key) = ui.restore_key(hwnd)? else {
                    return Ok(None);
                };
                if sync_api::private_host(&key)?.is_some() {
                    return Err(conflict());
                }
                (fresh(key), true)
            }
            (LinkDevice, None) => {
                let Some(key) = native::recovery_key(
                    hwnd,
                    tr!(
                        "Введите код устройства или ключ восстановления. Перед заменой списка вы увидите изменения."
                    ),
                ) else {
                    return Ok(None);
                };
                let key = Zeroizing::new(key.trim().to_owned());
                if let Some(host) = sync_api::private_host(&key)?
                    && !approve(
                        hwnd,
                        &tr!(format!(
                            "Подключиться к своему серверу?\nhttps://{host}\n\nПроверьте адрес. Продолжайте только с ключом, полученным с доверенного устройства."
                        )),
                    )
                {
                    return Ok(None);
                }
                (fresh(key), true)
            }
            (Create | CreatePrivate | LinkDevice | GoogleRestore, Some(_)) | (_, None) => {
                return Err(conflict());
            }
            (_, Some(link)) => (link, false),
        };
        match op {
            ShowCode => {
                if link.revision == 0 {
                    return Err(conflict());
                }
                if approve(
                    hwnd,
                    tr!(
                        "Показать QR-код на 60 секунд?\n\nДаже фотография кода даёт постоянный доступ ко всему хранилищу. Сканируйте только своим устройством."
                    ),
                ) {
                    self.show_code(&link.key)?;
                }
                return Ok(None);
            }
            CopyKey => {
                if ui.role == Role::Owner
                    && !approve(
                        hwnd,
                        tr!(
                            "Скопировать ключ владельца? Он даёт право управлять всеми устройствами и удалять хранилище. Для подключения устройств используйте их отдельные коды."
                        ),
                    )
                {
                    return Ok(None);
                }
                if ui.role == Role::Owner
                    || approve(
                        hwnd,
                        tr!(
                            "Скопировать ключ восстановления?\n\nОн даёт полный доступ к хранилищу. Вставьте его только на доверенном устройстве или в менеджере паролей. Оставьте VeyShell открытым на 60 секунд для очистки буфера."
                        ),
                    )
                {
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
            Pull | Push | LinkDevice | GoogleRestore => {}
            _ => return Err(conflict()),
        }
        let (version, cloud, secrets) = if op == Push && link.revision == 0 {
            (0, vec![], false)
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
        let pull = op != Push;
        if pull && secrets && !link.secrets {
            if !consent(hwnd) {
                return Ok(None);
            }
            link.secrets = true;
        }
        if pull && !secrets {
            link.secrets = false;
        }
        if !pull
            && secrets
            && !link.secrets
            && !approve(
                hwnd,
                tr!(
                    "Заменить копию в хранилище списком без паролей и ключей? Другие устройства сохранят свои локальные данные."
                ),
            )
        {
            return Ok(None);
        }
        let mut preview = self.book.sync_preview(&cloud).map_err(|e| e.to_string())?;
        let delta = if pull { preview.pull } else { preview.push };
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
        if pull {
            self.receive_profiles(
                store,
                link,
                &cloud,
                version,
                &preview,
                Import::Manual { joining },
            )?;
        } else {
            // Failed first PUTs leave a revision-zero key in Credential Manager
            // in case the server accepted the write but its response was lost.
            let setup = if version == 0 && ui.private_host.is_some() {
                let Some(setup) = setup_code(hwnd)? else {
                    return Ok(None);
                };
                Some(setup)
            } else {
                None
            };
            if link.secrets {
                if !consent(hwnd) {
                    return Ok(None);
                }
                sync_secrets::export_explicit(&mut preview.upload)?;
            }
            self.book.check_sync(&preview).map_err(|e| e.to_string())?;
            self.send_profiles(store, link, preview.upload, version, setup)?;
        }
        self.desk.vault.manage = false;
        Ok(None)
    }

    fn receive_profiles(
        &mut self,
        store: &Store,
        mut link: Link,
        rows: &[sync_api::Profile],
        version: u64,
        preview: &crate::profiles::sync::Preview,
        mode: Import,
    ) -> Result<(), String> {
        let joining = matches!(mode, Import::Manual { joining: true });
        let batch = match mode {
            Import::Auto(batch) => batch,
            Import::Manual { .. } if link.secrets => {
                let copy = rows.to_vec();
                let Some(prepared) = run(self.hwnd, false, move || sync_secrets::prepare(&copy))?
                else {
                    return Ok(());
                };
                Some(prepared)
            }
            _ => None,
        };
        if self.cannot_restart() {
            return Err(tr!("Сначала завершите подключения и фоновые операции.").into());
        }
        self.book.check_sync(preview).map_err(|e| e.to_string())?;
        if joining {
            store.save(&link)?;
        }
        let apply = (|| {
            let committed = if link.secrets {
                Some(batch.ok_or_else(conflict)?.commit()?)
            } else {
                None
            };
            if preview.pull != Changes::default()
                && let Err(e) = self.book.apply_sync(preview)
            {
                if let Some(committed) = committed
                    && committed.undo().is_err()
                {
                    return Err(tr!("Список не импортирован. Проверьте записи в диспетчере учётных данных Windows.").into());
                }
                return Err(e.to_string());
            }
            Ok::<_, String>(())
        })();
        if let Err(e) = apply {
            if joining {
                store.forget()?;
            }
            return Err(e);
        }

        let page = self.desk.page;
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
        self.desk.page = if matches!(page, Page::Servers | Page::Settings | Page::Terminal) {
            page
        } else {
            Page::Servers
        };
        self.layout();
        link.revision = version;
        let mut local = self
            .book
            .sync_preview(rows)
            .map_err(|e| e.to_string())?
            .upload;
        if link.secrets {
            sync_secrets::export(&mut local)?;
        }
        link.baseline = auto::digest(&local)?;
        store.save(&link)
    }
    fn send_profiles(
        &self,
        store: &Store,
        mut link: Link,
        upload: Vec<sync_api::Profile>,
        version: u64,
        setup: Option<sync_api::Setup>,
    ) -> Result<(), String> {
        let key = link.key.clone();
        link.baseline = auto::digest(&upload)?;
        link.revision = run(self.hwnd, true, move || {
            sync_api::put(&key, version, &upload, link.secrets, setup.as_ref())
        })?
        .ok_or_else(conflict)?;
        store.save(&link)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stale_window_cannot_reenable_secret_upload_or_swap_device() {
        let mut v = View::default();
        let mut l = Link {
            key: sync_api::devices::owner_code(&sync_api::new_key(None)).unwrap(),
            revision: 2,
            secrets: true,
            auto: true,
            baseline: String::new(),
        };
        v.refresh(Some(&l)).unwrap();
        assert!(v.matches_link(Some(&l)));
        l.secrets = false;
        assert!(!v.matches_link(Some(&l)));
        l.secrets = true;
        l.key = sync_api::devices::member_code(&l.key, [42; 16]).unwrap();
        assert!(v.current == Some(l.identity().unwrap()));
        assert!(!v.matches_link(Some(&l)));
        v.refresh(None).unwrap();
        assert!(!v.secrets);
    }
}
