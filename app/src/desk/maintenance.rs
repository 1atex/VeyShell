use super::*;
use crate::{native, toolbox::approve};
use veyra_i18n::tr;
use windows::Win32::UI::WindowsAndMessaging::{
    MB_ICONINFORMATION, MB_ICONWARNING, PostMessageW, WM_CLOSE,
};

// Claim an empty profile once, even if the user skips the invitation.
// Existing installations, read errors and concurrent instances fail closed.
fn first_launch(dir: &std::path::Path) -> bool {
    use std::fs;
    fs::create_dir_all(dir).is_ok()
        && fs::read_dir(dir).is_ok_and(|mut entries| entries.next().is_none())
        && fs::File::create_new(dir.join("welcome-seen")).is_ok()
}

fn external_installer_allowed() -> bool {
    use std::sync::LazyLock;
    use windows::Win32::Foundation::APPMODEL_ERROR_NO_PACKAGE;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentPackageFullName(length: *mut u32, name: *mut u16) -> i32;
    }

    static ALLOWED: LazyLock<bool> = LazyLock::new(|| {
        let mut length = 0;
        let result = unsafe { GetCurrentPackageFullName(&mut length, std::ptr::null_mut()) };
        result as u32 == APPMODEL_ERROR_NO_PACKAGE.0
    });
    *ALLOWED
}

pub(super) fn startup_enabled() -> bool {
    external_installer_allowed()
        && std::env::var_os("LOCALAPPDATA").is_some_and(|p| {
            !std::path::Path::new(&p)
                .join("Veyra/no-startup-updates")
                .exists()
        })
}
fn wait_for<T: Send + 'static>(
    hwnd: windows::Win32::Foundation::HWND,
    text: &str,
    job: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<Option<T>, String> {
    let worker = std::thread::Builder::new()
        .name("release".into())
        .spawn(job)
        .map_err(|e| e.to_string())?;
    if !native::progress(hwnd, text, || worker.is_finished()) {
        return Ok(None);
    }
    worker
        .join()
        .map_err(|_| tr!("Проверка обновления прервана."))?
        .map(Some)
}
impl Workspace {
    pub(crate) fn prepare_first_launch(&mut self) {
        self.desk.first_launch = external_installer_allowed()
            && std::env::var_os("LOCALAPPDATA")
                .filter(|root| !root.is_empty())
                .is_some_and(|root| first_launch(&std::path::PathBuf::from(root).join("Veyra")))
            && self.desk.panel == Some(Panel::Welcome);
        if self.desk.first_launch {
            self.redraw();
        }
    }

    pub(super) fn cannot_restart(&self) -> bool {
        self.tabs
            .iter()
            .any(|t| t.view.busy() || t.session.is_some())
            || !self.closed.is_empty()
            || self.changes.deleting()
            || self.toolbox.reply.is_some()
            || self.toolbox.busy()
            || self.bulk.busy()
            || self.desk.fleet.busy()
            || self.migration.is_some()
            || self
                .tabs
                .iter()
                .any(|t| t.assistant.busy() || t.transferring())
    }
    pub(crate) fn start_update_check(&mut self) {
        if !self.desk.startup_updates || !external_installer_allowed() {
            return;
        }
        let (send, recv) = std::sync::mpsc::channel();
        let wake = self.wake_network();
        if std::thread::Builder::new()
            .name("release-check".into())
            .spawn(move || {
                if send.send(crate::update::check()).is_ok() {
                    wake()
                }
            })
            .is_ok()
        {
            self.update_check = Some(recv)
        }
    }
    pub(crate) fn poll_update(&mut self) {
        let Some(rx) = &self.update_check else { return };
        let reply = rx.try_recv();
        if matches!(reply, Err(std::sync::mpsc::TryRecvError::Empty)) {
            return;
        }
        self.update_check = None;
        if let Ok(Ok(Some(offer))) = reply
            && let Err(e) = self.offer_release(offer)
        {
            native::dialog(self.hwnd, &e, MB_ICONWARNING);
        }
    }
    fn offer_release(&self, offer: crate::update::Offer) -> Result<Option<String>, String> {
        let version = &offer.version;
        if self.cannot_restart() {
            return Err(tr!(format!(
                "Доступна VeyShell {version}. Завершите подключения и фоновые операции, затем откройте «Настройки → Книга → Проверить обновление»."
            )));
        }
        if native::offer_update(
            self.hwnd,
            &tr!(format!(
                "Доступна VeyShell {version}\n\nТекущая версия · {}\n\nVeyShell скачает обновление, проверит подпись и перезапустится. Книга серверов и настройки сохранятся.",
                env!("CARGO_PKG_VERSION")
            )),
        ) {
            let Some(ready) = wait_for(
                self.hwnd,
                tr!(
                    "Скачиваем обновление и проверяем подпись. После установки VeyShell перезапустится."
                ),
                move || offer.prepare(),
            )?
            else {
                return Ok(None);
            };
            if self.cannot_restart() {
                return Err(tr!("Сначала завершите подключения и фоновые операции.").into());
            }
            ready.apply()?;
            unsafe {
                PostMessageW(
                    Some(self.hwnd),
                    crate::EXIT_REQUEST,
                    Default::default(),
                    Default::default(),
                )
                .map_err(|e| e.to_string())?;
            }
        }
        Ok(None)
    }

    pub(super) fn maintain(&mut self, action: Act) {
        match self.maintenance(action) {
            Ok(None) => {}
            Ok(Some(text)) => {
                native::dialog(self.hwnd, &text, MB_ICONINFORMATION);
            }
            Err(e) => {
                native::dialog(self.hwnd, &e, MB_ICONWARNING);
            }
        }
    }

    fn maintenance(&mut self, action: Act) -> Result<Option<String>, String> {
        self.desk.panel = Some(Panel::Maintenance);
        if matches!(action, CheckRelease | LocalRelease | StartupRelease)
            && !external_installer_allowed()
        {
            return Ok(Some(tr!("Откройте библиотеку Microsoft Store и проверьте наличие обновлений. Установщик EXE предназначен для отдельной версии VeyShell.").into()));
        }
        let root = std::path::PathBuf::from(
            std::env::var_os("LOCALAPPDATA").ok_or(tr!("Недоступен каталог Veyra"))?,
        )
        .join("Veyra");
        if action == BackupBook {
            if let Some(path) = native::backup_target(self.hwnd) {
                crate::backup::export(&root, &path).map_err(|e| {
                    tr!(format!(
                        "Не удалось записать копию. Выберите новое имя.\n{e}"
                    ))
                })?;
                return Ok(Some(tr!("Книга сохранена. Храните файл в защищённом месте. В нём есть имена, адреса и логины, пароли и файлы ключей исключены.").into()));
            }
            return Ok(None);
        }
        if action == StartupRelease && external_installer_allowed() {
            let marker = root.join("no-startup-updates");
            if self.desk.startup_updates {
                std::fs::write(marker, b"").map_err(|e| e.to_string())?;
                self.update_check = None;
            } else {
                std::fs::remove_file(marker)
                    .or_else(|e| {
                        if e.kind() == std::io::ErrorKind::NotFound {
                            Ok(())
                        } else {
                            Err(e)
                        }
                    })
                    .map_err(|e| e.to_string())?;
            }
            self.desk.startup_updates = !self.desk.startup_updates;
            return Ok(None);
        }
        if action == CheckRelease {
            self.update_check = None;
            let Some(result) = wait_for(
                self.hwnd,
                tr!("Проверяем наличие обновлений на veyshell.tech…"),
                crate::update::check,
            )?
            else {
                return Ok(None);
            };
            let Some(offer) = result else {
                return Ok(Some(tr!(format!(
                    "Установлена последняя версия VeyShell · {}",
                    env!("CARGO_PKG_VERSION")
                ))));
            };
            return self.offer_release(offer);
        }
        if self.cannot_restart() {
            return Err(tr!("Сначала завершите подключения и фоновые операции.").into());
        }
        if action == RestoreBook {
            let Some(path) = native::choose_backup(self.hwnd) else {
                return Ok(None);
            };
            let ready = crate::backup::Prepared::open(&root, &path).map_err(|e| e.to_string())?;
            if !approve(
                self.hwnd,
                &tr!(format!(
                    "Заменить текущую книгу и её настройки?\n\nСейчас профилей · {}\nВ копии · {}\n\nИспользуйте только собственные копии. Прежние данные сохранятся отдельно. Записи Windows, ключи и отпечатки серверов останутся на этом ПК. Закройте другие окна VeyShell перед восстановлением.",
                    self.book.entries.len(),
                    ready.count
                )),
            ) {
                return Ok(None);
            }
            let old = ready
                .replace(&root, &self.book)
                .map_err(|e| e.to_string())?;
            self.book = crate::profiles::Book::open(root.join("profiles.tsv"))
                .map_err(|e| e.to_string())?;
            self.toolbox.undo = crate::toolbox::history::History::load(&root);
            for t in &mut self.tabs {
                t.selected = None;
            }
            self.fields.clear_secret();
            self.changes = Default::default();
            self.desk = Desk::new();
            self.desk.sync_profiles(&self.book);
            self.desk.load_preferences(&root);
            self.reload_background();
            self.load_typography();
            self.layout();
            return Ok(Some(old.map_or_else(
                || tr!("Книга восстановлена.").into(),
                |d| {
                    tr!(format!(
                        "Книга восстановлена. Прежние данные в\n{}",
                        d.display()
                    ))
                },
            )));
        }
        if action == LocalRelease
            && let Some(path) = native::choose_update(self.hwnd)
        {
            let (release, _lock) = crate::update::inspect(&path)?;
            if approve(
                self.hwnd,
                &tr!(format!(
                    "Подпись Veyra проверена.\nВерсия {release} · Windows x64\n{}\n\nЗакрыть клиент и запустить установщик?",
                    path.display()
                )),
            ) {
                std::process::Command::new(&path)
                    .spawn()
                    .map_err(|e| e.to_string())?;
                unsafe {
                    PostMessageW(
                        Some(self.hwnd),
                        WM_CLOSE,
                        Default::default(),
                        Default::default(),
                    )
                    .map_err(|e| e.to_string())?;
                }
            }
        }
        Ok(None)
    }
}
impl Frame<'_> {
    pub(super) fn manage_panel(&self, welcome: bool) {
        let (p, c, d) = (&self.p, self.c, self.d);
        let extra = !welcome && external_installer_allowed();
        let offer = welcome && d.first_launch && d.height >= 472.;
        let height = if offer {
            456.
        } else if welcome {
            401.
        } else if extra {
            494.
        } else {
            342.
        };
        let area = rect(
            (d.width - 526.) / 2.,
            (d.height - height) / 2.,
            526.,
            height,
        );
        let (x, y) = (area.x, area.y);
        c.transform(
            area,
            0.96 + 0.04
                * self.fade(Show(if welcome {
                    Panel::Welcome
                } else {
                    Panel::Maintenance
                })),
            0.,
        );
        self.dialog_surface(area);
        self.bind(area, Surface);
        self.dialog_header(
            rect(x + 22., y + 10., 482., 46.),
            if welcome {
                tr!("Добро пожаловать в VeyShell")
            } else {
                tr!("Книга и обновления")
            },
            if welcome { "terminal" } else { "category" },
        );
        self.button(
            rect(x + 18., y + 52., 490., 33.),
            Cloud(sync::Command::Open),
            tr!("Синхронизация серверов"),
            "sync",
            false,
        );
        let top = if welcome {
            self.text(rect(x + 25., y + 88., 136., 40.), tr!("Язык"));
            self.language_picker(rect(x + 167., y + 88., 334., 40.));
            y + 150.
        } else {
            y + 91.
        };
        let rows = if welcome {
            [
                (
                    Login,
                    "terminal",
                    tr!("Подключиться по SSH"),
                    tr!("Введите адрес сервера и имя пользователя"),
                ),
                (
                    Import,
                    "download",
                    tr!("Импортировать серверы"),
                    tr!("MobaXterm, Termius или OpenSSH"),
                ),
                (
                    RestoreBook,
                    "folder",
                    tr!("Восстановить книгу"),
                    tr!("Из резервной копии VeyShell"),
                ),
            ]
        } else {
            [
                (
                    BackupBook,
                    "download",
                    tr!("Сохранить книгу"),
                    tr!("Папки, серверы, порядок, избранное, роли и история правок"),
                ),
                (
                    RestoreBook,
                    "folder",
                    tr!("Восстановить книгу"),
                    tr!("Проверить копию и заменить текущую книгу"),
                ),
                if external_installer_allowed() {
                    (
                        CheckRelease,
                        "sync",
                        tr!("Проверить обновление"),
                        tr!("Скачать и установить с veyshell.tech"),
                    )
                } else {
                    (
                        CheckRelease,
                        "sync",
                        tr!("Обновления Microsoft Store"),
                        tr!("Как обновить приложение через магазин"),
                    )
                },
            ]
        };
        let options = [
            (
                StartupRelease,
                "sync",
                tr!("Проверять при запуске"),
                if d.startup_updates {
                    tr!("Включено · Установка после подтверждения")
                } else {
                    tr!("Выключено · Только по запросу")
                },
            ),
            (
                LocalRelease,
                "folder",
                tr!("Обновить из файла"),
                tr!("Выбрать установщик .exe с подписью .sig"),
            ),
        ];
        for (i, (a, icon, title, detail)) in rows
            .into_iter()
            .chain(options.into_iter().take(if extra { 2 } else { 0 }))
            .enumerate()
        {
            let row = rect(x + 18., top + i as f32 * 76., 490., 71.);
            let active = d.hover == Some(a) || d.down == Some(a);
            let primary = welcome && i == 0;
            let ink = if primary { p.on } else { p.ink };
            let sub = if primary { p.on } else { p.sub };
            c.stacked(
                row,
                if i == 0 { 22. } else { 6. },
                if i == if extra { 4 } else { 2 } {
                    22.
                } else {
                    6.
                },
                if primary {
                    if active { mix(p.fg, p.on, 0.1) } else { p.fg }
                } else if active {
                    p.sel
                } else {
                    p.high
                },
            );
            let badge = rect(row.x + 12., row.y + 15., 40., 40.);
            if primary {
                c.shape(badge, 2, 3, if active { 1. } else { 0. }, p.on);
            } else {
                c.fill(badge, if active { 20. } else { 14. }, p.card);
            }
            c.symbol(icon, badge, 23., p.fg);
            c.symbol(
                "chevron_right",
                rect(row.x + 447., row.y, 33., row.h),
                20.,
                sub,
            );
            c.label(
                rect(row.x + 61., row.y + 7., 380., 28.),
                title,
                Font::Label,
                ink,
            );
            c.label(
                rect(row.x + 61., row.y + 34., 380., 25.),
                detail,
                Font::Caption,
                sub,
            );
            self.bind(row, a)
        }
        if offer {
            let row = rect(x + 18., y + 389., 490., 52.);
            let mark = rect(row.x + 12., row.y + 16., 20., 20.);
            let bg = if d.hover == Some(ToggleLaunchCount) {
                p.sel
            } else {
                p.card
            };
            c.fill(row, 16., bg);
            c.fill(mark, 5., p.fg);
            if d.count_launch {
                c.symbol("check", mark, 18., p.on);
            } else {
                c.fill(mark.inset(2.), 3., bg);
            }
            c.label(
                rect(row.x + 44., row.y + 3., 435., 24.),
                tr!("Анонимно учесть первый запуск"),
                Font::Label,
                p.ink,
            );
            c.label(
                rect(row.x + 44., row.y + 25., 435., 22.),
                tr!("При продолжении отправим на veyshell.tech только версию"),
                Font::Caption,
                p.sub,
            );
            self.bind(row, ToggleLaunchCount);
        }
        c.reset_transform();
    }
}

#[cfg(test)]
mod first_launch_tests {
    use super::first_launch;
    #[test]
    fn new_profile_only_even_if_skipped() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("fresh");
        assert!(first_launch(&dir));
        assert!(!first_launch(&dir));
        let existing = root.path().join("existing");
        std::fs::create_dir(&existing).unwrap();
        std::fs::write(existing.join("profiles.tsv"), b"").unwrap();
        assert!(!first_launch(&existing));
        assert!(!first_launch(&existing.join("profiles.tsv")));
    }

    #[test]
    fn one_invitation_for_concurrent_windows() {
        let dir = tempfile::tempdir().unwrap();
        std::thread::scope(|s| {
            let jobs: Vec<_> = (0..8)
                .map(|_| s.spawn(|| first_launch(dir.path())))
                .collect();
            assert_eq!(
                jobs.into_iter()
                    .filter_map(|j| j.join().ok())
                    .filter(|v| *v)
                    .count(),
                1
            );
        });
    }
}
