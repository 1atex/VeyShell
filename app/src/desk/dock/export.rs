use super::*;
use veyra_i18n::tr;
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM},
        Graphics::Gdi::ClientToScreen,
        Storage::FileSystem::GetDriveTypeW,
        System::{
            Com::{
                CLSCTX_LOCAL_SERVER, CoCreateInstance, CoTaskMemFree, IDispatch, IServiceProvider,
            },
            Variant::VARIANT,
            WindowsProgramming::{DRIVE_FIXED, DRIVE_RAMDISK, DRIVE_REMOVABLE},
        },
        UI::{
            Shell::{
                GPFIDL_DEFAULT, IFolderView, IPersistFolder2, IShellBrowser, IShellWindows,
                SHGetPathFromIDListEx, SID_STopLevelBrowser, SWC_DESKTOP, SWFO_NEEDDISPATCH,
                ShellWindows,
            },
            WindowsAndMessaging::{
                GA_PARENT, GetAncestor, GetClassNameW, IDC_HAND, IDC_NO, IsWindowVisible,
                LoadCursorW, SetCursor, WindowFromPoint,
            },
        },
    },
    core::{Interface, PCWSTR},
};

impl Desk {
    pub(in crate::desk) fn export_row(&self, old: Option<Act>, x: f32, y: f32) -> Option<usize> {
        let (Select(1, j) | PickEntry(1, j)) = old? else {
            return None;
        };
        (self.panel.is_none()
            && (self.page == Sftp || (self.page == Terminal && self.docked))
            && (x < 0. || y < 0. || x >= self.width || y >= self.height))
            .then_some(j)
    }
}

fn pane(root: HWND, pos: LPARAM) -> Option<HWND> {
    let mut pt = POINT {
        x: pos.0 as i16 as i32,
        y: (pos.0 >> 16) as i16 as i32,
    };
    unsafe {
        ClientToScreen(root, &mut pt).ok().ok()?;
        let mut h = WindowFromPoint(pt);
        let mut class = [0; 64];
        while !h.is_invalid() {
            let n = GetClassNameW(h, &mut class) as usize;
            if class[..n]
                .iter()
                .copied()
                .eq("SHELLDLL_DefView".encode_utf16())
            {
                return Some(h);
            }
            h = GetAncestor(h, GA_PARENT);
        }
    }
    None
}

// Match the visible view itself, not the top-level window shared by Explorer tabs.
fn folder(dispatch: IDispatch, target: HWND) -> Option<PathBuf> {
    unsafe {
        let provider: IServiceProvider = dispatch.cast().ok()?;
        let browser: IShellBrowser = provider.QueryService(&SID_STopLevelBrowser).ok()?;
        let view = browser.QueryActiveShellView().ok()?;
        if view.GetWindow().ok()? != target || !IsWindowVisible(target).as_bool() {
            return None;
        }
        let folder: IPersistFolder2 = view.cast::<IFolderView>().ok()?.GetFolder().ok()?;
        let mut path = vec![0u16; 32768];
        let id = folder.GetCurFolder().ok()?;
        if id.is_null() {
            return None;
        }
        let ok = SHGetPathFromIDListEx(id, &mut path, GPFIDL_DEFAULT);
        CoTaskMemFree(Some(id.cast()));
        if !ok.as_bool() {
            return None;
        }
        let len = path.iter().position(|&n| n == 0)?;
        let path = PathBuf::from(String::from_utf16(&path[..len]).ok()?);
        local_disk(&path).then_some(path)
    }
}

fn local_disk(path: &Path) -> bool {
    let mut parts = path.components();
    let Some(Component::Prefix(prefix)) = parts.next() else {
        return false;
    };
    let Prefix::Disk(letter) = prefix.kind() else {
        return false;
    };
    let root = [letter as u16, b':' as u16, b'\\' as u16, 0];
    parts.next() == Some(Component::RootDir)
        && parts
            .all(|part| matches!(part, Component::Normal(s) if !s.to_string_lossy().contains(':')))
        && matches!(
            unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) },
            DRIVE_FIXED | DRIVE_REMOVABLE | DRIVE_RAMDISK
        )
}

fn destination(target: HWND) -> Option<PathBuf> {
    unsafe {
        let shell: IShellWindows =
            CoCreateInstance(&ShellWindows, None, CLSCTX_LOCAL_SERVER).ok()?;
        for i in 0..shell.Count().ok()? {
            if let Ok(dispatch) = shell.Item(&VARIANT::from(i))
                && let Some(path) = folder(dispatch, target)
            {
                return Some(path);
            }
        }
        let empty = VARIANT::default();
        let desktop = shell
            .FindWindowSW(&empty, &empty, SWC_DESKTOP, &mut 0, SWFO_NEEDDISPATCH)
            .ok()?;
        folder(desktop, target)
    }
}

impl Browser {
    fn prepare_export(&self, row: usize, local: &Path) -> Result<Vec<Spec>, &'static str> {
        let single = files::Selection::one(1, row);
        let selection = self
            .files
            .pick
            .as_ref()
            .filter(|sel| sel.contains(1, row))
            .unwrap_or(&single);
        self.prepare_transfer(selection, Some(local))
    }
}

impl Workspace {
    pub(in crate::desk) fn export_cursor(hwnd: HWND, pos: LPARAM) {
        let icon = if pane(hwnd, pos).is_some() {
            IDC_HAND
        } else {
            IDC_NO
        };
        unsafe {
            SetCursor(LoadCursorW(None, icon).ok());
        }
    }

    pub(in crate::desk) fn export_file(&mut self, row: usize, pos: LPARAM) {
        let tab = &mut self.tabs[self.current];
        if !tab.is_online() {
            return;
        }
        let endpoint = crate::toolbox::endpoint(tab);
        let (Some(b), Some(s), Some(target)) =
            (&mut tab.browser, &tab.session, pane(self.hwnd, pos))
        else {
            return;
        };
        let specs = match destination(target)
            .ok_or(tr!(
                "Откройте локальную папку в Проводнике и повторите перетаскивание."
            ))
            .and_then(|dir| b.prepare_export(row, &dir))
        {
            Ok(specs) => specs,
            Err(e) => {
                b.error = e.into();
                return;
            }
        };
        let spec = &specs[0];
        let question = if specs.len() == 1 {
            let item = if spec.folder {
                tr!("папку со всем содержимым")
            } else {
                tr!("файл")
            };
            tr!(format!(
                "Скачать {item} в открытую папку Проводника?\n\n{endpoint}\n{}/{}\n\nКуда\n{}\n\nСуществующие файлы сохранятся.",
                spec.remote.trim_end_matches('/'),
                spec.name,
                spec.local.display()
            ))
        } else {
            tr!(format!(
                "Скачать в открытую папку Проводника? Объектов: {}\n{endpoint}\n{}\n\n{}\n\nКуда\n{}\n\nПапки копируются со всем содержимым.",
                specs.len(),
                spec.remote,
                summary(&specs),
                spec.local.display()
            ))
        };
        if crate::toolbox::approve(self.hwnd, &question) {
            b.submit_files(s, Request::Add(specs));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_live_remote_row_released_outside_can_export() {
        let mut d = Desk::new();
        d.page = Sftp;
        let row = Some(Select(1, 3));
        assert_eq!(d.export_row(row, -1., 0.), Some(3));
        assert_eq!(d.export_row(Some(PickEntry(1, 7)), 0., d.height), Some(7));
        assert_eq!(d.export_row(row, 0., 0.), None);
        assert_eq!(d.export_row(Some(Select(0, 3)), -1., 0.), None);
        d.page = Terminal;
        assert_eq!(d.export_row(row, d.width, 0.), None);
        d.docked = true;
        assert_eq!(d.export_row(row, d.width, 0.), Some(3));
        d.panel = Some(Panel::Editor);
        assert_eq!(d.export_row(row, d.width, 0.), None);
    }

    #[test]
    fn explorer_copies_to_the_open_folder_without_merging_or_changing_the_other_pane() {
        let temp = tempfile::tempdir().unwrap();
        let dest = temp.path();
        let mut b = Browser::new();
        b.files.paths[1] = "/tmp/export".into();
        b.files.data[1].insert(
            b.files.paths[1].clone(),
            vec![
                ("данные".into(), String::new()),
                ("data.bin".into(), "1 КБ".into()),
                ("bad:stream".into(), "5 Б".into()),
            ],
        );
        let spec = b.prepare_export(0, dest).unwrap().remove(0);
        assert!(spec.folder && !spec.merge && !spec.upload);
        assert_eq!(spec.local, dest);
        assert_eq!(spec.name, "данные");
        assert_eq!(spec.remote, "/tmp/export");
        assert!(!b.prepare_export(1, dest).unwrap()[0].folder);
        assert!(b.prepare_export(2, dest).is_err());
        assert!(b.prepare_export(3, dest).is_err());
        std::fs::create_dir(dest.join(&spec.name)).unwrap();
        assert!(b.prepare_export(0, dest).is_err());
        b.pending = true;
        assert!(b.prepare_export(1, dest).is_err());
        assert_eq!(b.files.paths[0], "");
    }

    #[test]
    fn explorer_batch_is_all_or_none_and_detects_windows_name_collisions() {
        let dir = tempfile::tempdir().unwrap();
        let mut b = Browser::new();
        b.files.paths[1] = "/source".into();
        b.files.data[1].insert(
            "/source".into(),
            vec![
                ("Папка".into(), String::new()),
                ("file".into(), "1".into()),
                ("FILE".into(), "3".into()),
            ],
        );
        b.files.choose(1, 0, false, false).unwrap();
        b.files.choose(1, 1, true, false).unwrap();
        let selected = b.prepare_export(1, dir.path()).unwrap();
        assert_eq!(selected.len(), 2);
        assert!(selected[0].folder);
        assert!(selected.iter().all(|s| !s.merge && !s.upload));
        assert_eq!(b.prepare_export(2, dir.path()).unwrap().len(), 1);
        b.files.choose(1, 2, true, false).unwrap();
        assert!(b.prepare_export(1, dir.path()).is_err());
        b.files.choose(1, 2, true, false).unwrap();
        std::fs::write(dir.path().join("file"), b"keep").unwrap();
        assert!(b.prepare_export(0, dir.path()).is_err());
    }

    #[test]
    fn rejects_nonlocal_and_ambiguous_destinations() {
        for path in [
            r"\\host\share",
            r"\\?\C:\foo",
            r"foo",
            r"C:foo",
            r"C:\..\foo",
            r"C:\a:b",
        ] {
            assert!(!local_disk(Path::new(path)));
        }
    }
}
