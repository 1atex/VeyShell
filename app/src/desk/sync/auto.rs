use super::*;
use crate::{auth::sync_secrets, profiles::Book};
use sha2::{Digest, Sha256};
use std::sync::mpsc::{self, Receiver};
use windows::Win32::UI::WindowsAndMessaging::{KillTimer, SetTimer};

pub(crate) const TIMER: usize = 0x5161;
pub(crate) const QR_TIMER: usize = 0x5162;

// Ignore ordering and randomly assigned transport IDs. Only the protected link
// record gets this digest, and only after an acknowledged write or import.
pub(super) fn digest(rows: &[sync_api::Profile]) -> Result<String, String> {
    let mut sorted = rows.iter().collect::<Vec<_>>();
    sorted.sort_by_key(|r| (&r.group, &r.name));
    let mut sha = Sha256::new();
    for r in sorted {
        let bytes = Zeroizing::new(
            serde_json::to_vec(&(&r.group, &r.name, &r.host, r.port, &r.user, &r.credentials))
                .map_err(|_| conflict())?,
        );
        sha.update(bytes.as_slice());
    }
    Ok(hex::encode(sha.finalize()))
}

struct Incoming {
    store: Store,
    link: Link,
    rows: Vec<sync_api::Profile>,
    prepared: Option<sync_secrets::Prepared>,
    version: u64,
}
type Reply = Result<Option<Incoming>, String>;
#[derive(Default)]
pub(crate) struct Runtime {
    job: Option<Receiver<Reply>>,
    pub(in crate::desk) warning: Option<String>,
    pub(super) checked: Option<std::time::Instant>,
}
impl Runtime {
    pub(super) fn busy(&self) -> bool {
        self.job.is_some()
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Plan {
    Push,
    Pull,
    Stop,
    Same,
}
fn plan(local_changed: bool, newer: bool, identical: bool, has_baseline: bool) -> Plan {
    if identical {
        Plan::Same
    } else if !has_baseline {
        Plan::Stop
    } else {
        match (local_changed, newer) {
            (true, false) => Plan::Push,
            (false, true) => Plan::Pull,
            (true, true) => Plan::Stop,
            (false, false) => Plan::Same,
        }
    }
}
fn exchange(book: Book) -> Reply {
    let store = Store::open()?;
    let Some(mut link) = store.read()? else {
        return Ok(None);
    };
    if !link.auto || link.revision == 0 {
        return Ok(None);
    }
    let (version, rows, secrets) = sync_api::get(&link.key)?;
    if version < link.revision || secrets != link.secrets {
        return Err(conflict());
    }
    let mut preview = book.sync_preview(&rows).map_err(|e| e.to_string())?;
    if secrets {
        sync_secrets::export(&mut preview.upload)?;
    }
    let local = digest(&preview.upload)?;
    book.check_sync(&preview).map_err(|e| e.to_string())?;
    let newer = version > link.revision;
    let changed = local != link.baseline;
    if !changed && !newer {
        return Ok(None);
    }
    match plan(
        changed,
        newer,
        local == digest(&rows)?,
        !link.baseline.is_empty(),
    ) {
        Plan::Stop => return Err(conflict()),
        Plan::Pull => {
            let prepared = if secrets {
                Some(sync_secrets::prepare(&rows)?)
            } else {
                None
            };
            return Ok(Some(Incoming {
                prepared,
                store,
                link,
                rows,
                version,
            }));
        }
        Plan::Push => {
            if preview.upload.is_empty() && !rows.is_empty() {
                return Err(conflict());
            }
            link.revision = sync_api::put(&link.key, version, &preview.upload, secrets, None)?;
        }
        Plan::Same => link.revision = version,
    }
    link.baseline = local;
    store.save(&link)?;
    Ok(None)
}
impl Workspace {
    pub(crate) fn start_sync(&mut self) {
        if self.vault_sync.busy() {
            return;
        }
        let link = match Store::snapshot() {
            Ok(opt) => opt,
            Err(e) => {
                self.vault_sync.warning = Some(e);
                unsafe {
                    SetTimer(Some(self.hwnd), TIMER, 30000, None);
                }
                return;
            }
        };
        let enabled = link.as_ref().is_some_and(|l| l.auto && l.revision > 0);
        unsafe {
            if enabled {
                SetTimer(Some(self.hwnd), TIMER, 30000, None);
            } else {
                let _ = KillTimer(Some(self.hwnd), TIMER);
            }
        }
        if !enabled {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let wake = self.wake_network();
        let book = self.book.clone();
        match std::thread::Builder::new()
            .name("vault-poll".into())
            .spawn(move || {
                let result = exchange(book);
                let _ = tx.send(result);
                wake();
            }) {
            Ok(_) => self.vault_sync.job = Some(rx),
            Err(e) => self.vault_sync.warning = Some(e.to_string()),
        }
    }
    pub(crate) fn poll_sync(&mut self) {
        let Some(rx) = &self.vault_sync.job else {
            return;
        };
        let result = match rx.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return,
            Err(_) => Err(tr!("Синхронизация прервана.").into()),
            Ok(v) => v,
        };
        self.vault_sync.job = None;
        let open = self.desk.panel == Some(Panel::Sync);
        let result = result.and_then(|incoming| {
            if let Some(Incoming {
                store,
                link,
                rows,
                version,
                prepared,
            }) = incoming
            {
                if self.cannot_restart()
                    || !open
                        && (self.desk.panel.is_some()
                            || !matches!(
                                self.desk.page,
                                Page::Servers | Page::Terminal | Page::Settings
                            ))
                    || self.desk.vault.code.is_some()
                {
                    return Err(
                        tr!("Новые данные появятся после завершения текущей работы.").into(),
                    );
                }
                let mut preview = self.book.sync_preview(&rows).map_err(|e| e.to_string())?;
                if link.secrets {
                    prepared
                        .as_ref()
                        .ok_or_else(conflict)?
                        .snapshot(&mut preview.upload)?;
                }
                if digest(&preview.upload)? != link.baseline {
                    return Err(conflict());
                }
                self.receive_profiles(
                    &store,
                    link,
                    &rows,
                    version,
                    &preview,
                    Import::Auto(prepared),
                )?;
                if open {
                    self.desk.panel = Some(Panel::Sync);
                }
            }
            Ok(())
        });
        self.vault_sync.warning = result.err();
        if self.vault_sync.warning.is_none() {
            self.vault_sync.checked = Some(std::time::Instant::now());
        }
        if open {
            if let Ok(link) = Store::open().and_then(|s| s.read()) {
                let _ = self.desk.vault.refresh(link.as_ref());
            }
            self.redraw();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn changes_on_both_sides_never_overwrite() {
        assert_eq!(plan(true, true, false, true), Plan::Stop);
        assert_eq!(plan(true, false, false, false), Plan::Stop);
        assert_eq!(plan(true, false, false, true), Plan::Push);
        assert_eq!(plan(false, true, false, true), Plan::Pull);
        assert_eq!(plan(true, true, true, true), Plan::Same);
    }
    #[test]
    fn baseline_tracks_passwords_but_ignores_ids() {
        let mut p = sync_api::Profile {
            id: "one".into(),
            group: "".into(),
            name: "box".into(),
            host: "a.invalid".into(),
            port: 22,
            user: "test".into(),
            credentials: Some(Default::default()),
        };
        let a = digest(std::slice::from_ref(&p)).unwrap();
        p.id = "two".into();
        assert_eq!(a, digest(std::slice::from_ref(&p)).unwrap());
        p.credentials.as_mut().unwrap().password = "fixture".into();
        assert_ne!(a, digest(&[p]).unwrap());
    }
}
