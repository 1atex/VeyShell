use super::*;
use sync_api::devices::{self, Change, Device, Role};

pub(super) const PAGE: usize = 5;
pub(super) struct List {
    pub version: u64,
    pub items: Vec<Device>,
    pub page: usize,
}
impl List {
    fn new(version: u64, items: Vec<Device>, page: usize) -> Self {
        let page = page.min(items.len().saturating_sub(1) / PAGE);
        Self {
            version,
            items,
            page,
        }
    }
}
fn migrate(hwnd: HWND, store: &Store, link: &mut Link) -> Result<bool, String> {
    if devices::role(&link.key) != Role::Legacy || link.revision == 0 {
        return Err(conflict());
    }
    if !approve(
        hwnd,
        tr!(
            "Включить отдельный доступ для устройств?\n\nЭтот ПК станет владельцем. Общий ключ, прежние QR-коды и старые копии ключа в Google перестанут работать. Другие устройства нужно подключить заново. Локальные данные останутся на них.\n\nСейчас новый ключ владельца будет скопирован на 60 секунд. Сохраните его в менеджере паролей. Никому его не передавайте."
        ),
    ) {
        return Ok(false);
    }
    // The local WinCred record is changed only after the CAS. Make the user keep
    // an independent recovery route in case the reply or the local write is lost.
    let next = devices::owner_code(&link.key)?;
    native::copy_sync_key(hwnd, &next).map_err(|_| tr!("Не удалось скопировать ключ."))?;
    let Some(answer) = native::recovery_key(
        hwnd,
        tr!(
            "Ключ владельца скопирован. Сохраните его отдельно, затем вставьте сюда из менеджера паролей для подтверждения перехода. Если связь оборвётся, проверьте доступ с новым ключом."
        ),
    ) else {
        return Ok(false);
    };
    if answer.trim() != next.as_str() {
        return Err(tr!("Ключ не совпадает. Хранилище осталось без изменений.").into());
    }
    let old = link.key.clone();
    let new = next.clone();
    let expected = link.revision;
    let version =
        run(hwnd, true, move || devices::migrate(&old, &new, expected))?.ok_or_else(conflict)?;
    link.revision = version;
    link.key = next;
    store.save(link).map_err(|_|tr!("Доступ изменён. Не удалось сохранить ключ на ПК. Отключите старую привязку и войдите по сохранённому ключу владельца."))?;
    Ok(true)
}

impl Workspace {
    pub(super) fn device_action(
        &mut self,
        op: Command,
        store: &Store,
        mut link: Link,
    ) -> Result<Option<&'static str>, String> {
        use Command::*;
        let hwnd = self.hwnd;
        let v = &mut self.desk.vault;
        let expected = link.revision;
        if expected == 0 {
            return Err(conflict());
        }
        if op == Upgrade {
            if migrate(hwnd, store, &mut link)? {
                v.refresh(Some(&link))?;
                v.manage = false;
                v.devices = Some(List::new(link.revision, vec![], 0));
                return Ok(Some(tr!(
                    "Отдельный доступ включён. Для каждого устройства создайте свой код. Если использовали Google, удалите старую копию ключа и сохраните новую."
                )));
            }
            return Ok(None);
        }
        if devices::role(&link.key) != Role::Owner {
            return Err(conflict());
        }
        if op == Devices {
            let key = link.key.clone();
            if let Some((version, items)) = run(hwnd, false, move || devices::list(&key, expected))?
            {
                v.manage = false;
                v.devices = Some(List::new(version, items, 0));
            }
            return Ok(None);
        }
        let list = v
            .devices
            .as_mut()
            .filter(|l| l.version >= expected)
            .ok_or_else(conflict)?;
        let reviewed = list.version;
        if reviewed != expected && !matches!(op, RevokeDevice(_) | DevicePage(_)) {
            return Err(conflict());
        }
        let item = |index: usize| list.items.get(index).ok_or_else(conflict);
        let change = match op {
            DevicePage(page) => {
                if page <= list.items.len().saturating_sub(1) / PAGE {
                    list.page = page;
                }
                return Ok(None);
            }
            AddDevice => {
                if list.items.len() >= devices::MAX - 1 {
                    return Err(conflict());
                }
                let Some(name) = native::device_name(
                    hwnd,
                    tr!(
                        "Назовите устройство, например «Мой iPhone». Код даст доступ к чтению и изменению всей книги, включая синхронизируемые пароли и ключи. Для каждого устройства используйте отдельное имя."
                    ),
                ) else {
                    return Ok(None);
                };
                Change::Add(name.trim().to_owned())
            }
            RevokeDevice(i) => {
                let d = item(i)?;
                let label = &d.label;
                if !approve(
                    hwnd,
                    &tr!(format!(
                        "Отозвать доступ у «{label}»?\n\nВсе копии его кода перестанут действовать. Ключ шифрования книги сменится. Уже скачанные данные сохранятся на устройстве. Если оно потеряно, смените пароли и ключи SSH."
                    )),
                ) {
                    return Ok(None);
                }
                Change::Revoke(d.tag)
            }
            DeviceQr(i) | DeviceCopy(i) => {
                let d = item(i)?;
                let label = &d.label;
                if !approve(
                    hwnd,
                    &tr!(format!(
                        "Показать или скопировать код для «{label}»?\n\nОн даёт доступ ко всей книге до отзыва. Не передавайте код другому устройству. Оставьте приложение открытым на 60 секунд для очистки буфера."
                    )),
                ) {
                    return Ok(None);
                }
                let device = devices::member_code(&link.key, d.tag)?;
                if matches!(op, DeviceQr(_)) {
                    self.show_code(&device)?;
                } else {
                    native::copy_sync_key(hwnd, &device)
                        .map_err(|_| tr!("Не удалось скопировать ключ."))?;
                    return Ok(Some(tr!(
                        "Код устройства скопирован. Вставьте его на нужном устройстве в разделе синхронизации."
                    )));
                }
                return Ok(None);
            }
            _ => return Err(conflict()),
        };
        let key = link.key.clone();
        let (version, items) = run(hwnd, true, move || devices::change(&key, reviewed, change))?
            .ok_or_else(conflict)?;
        // The ACL change re-encrypts the reviewed remote book, never the
        // locally edited one. A newer remote book still needs a real merge.
        if acknowledge(&mut link, reviewed, version)? {
            store.save(&link)?;
        } else {
            self.vault_sync.warning = Some(conflict());
        }
        let page = if op == AddDevice {
            usize::MAX
        } else {
            list.page
        };
        *list = List::new(version, items, page);
        if op == AddDevice {
            let tag = list.items.last().ok_or_else(conflict)?.tag;
            let device = devices::member_code(&link.key, tag)?;
            self.show_code(&device)?;
            Ok(None)
        } else {
            Ok(Some(tr!("Доступ отозван. Ключ шифрования книги обновлён.")))
        }
    }
}

fn acknowledge(link: &mut Link, reviewed: u64, version: u64) -> Result<bool, String> {
    if reviewed < link.revision || reviewed.checked_add(1) != Some(version) {
        return Err(conflict());
    }
    if reviewed > link.revision {
        return Ok(false);
    }
    link.revision = version;
    Ok(true)
}

#[cfg(test)]
#[test]
fn revocation_never_acknowledges_unmerged_profiles() {
    let mut l = Link {
        key: sync_api::new_key(None),
        revision: 8,
        secrets: true,
        auto: true,
        baseline: "original".into(),
    };
    assert!(acknowledge(&mut l, 7, 8).is_err());
    assert!(acknowledge(&mut l, 9, 12).is_err());
    assert!(!acknowledge(&mut l, 10, 11).unwrap());
    assert_eq!(l.revision, 8);
    assert_eq!(l.baseline, "original");
    assert!(acknowledge(&mut l, 8, 9).unwrap());
    assert_eq!(l.revision, 9);
    assert_eq!(l.baseline, "original");
}
