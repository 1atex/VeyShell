use std::path::PathBuf;
use veyra_i18n::tr;
use veyra_ui::Rect;
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::{DataExchange::*, Memory::*},
        UI::{
            Controls::{Dialogs::*, EM_EMPTYUNDOBUFFER, EM_SETLIMITTEXT},
            Input::KeyboardAndMouse::*,
            WindowsAndMessaging::*,
        },
    },
    core::{HSTRING, PWSTR, Result, w},
};
use zeroize::Zeroizing;

mod modal;
pub use modal::challenge;
pub(crate) use modal::{account_passphrase, offer_update, progress, recovery_key, wrap_text};

pub struct Fields {
    pub ids: [HWND; 6],
    font: HFONT,
    dpi: u32,
}
impl Fields {
    pub fn new(parent: HWND) -> Result<Self> {
        unsafe {
            let mut ids = [HWND::default(); 6];
            for (i, id) in ids.iter_mut().enumerate() {
                let extra = match i {
                    1 => ES_NUMBER,
                    3 => ES_PASSWORD,
                    _ => 0,
                };
                *id = CreateWindowExW(
                    Default::default(),
                    w!("EDIT"),
                    w!(""),
                    WS_CHILD | WS_TABSTOP | WINDOW_STYLE((ES_AUTOHSCROLL | extra) as u32),
                    0,
                    0,
                    1,
                    1,
                    Some(parent),
                    Some(HMENU((100 + i) as *mut _)),
                    None,
                    None,
                )?;
                SendMessageW(
                    *id,
                    EM_SETLIMITTEXT,
                    Some(WPARAM(
                        [253, 5, 128, 1024, 80, crate::profiles::GROUP_LIMIT, 128][i],
                    )),
                    None,
                );
            }
            SetWindowTextW(ids[1], w!("22"))?;
            Ok(Self {
                ids,
                font: HFONT::default(),
                dpi: 0,
            })
        }
    }
    pub fn layout(&mut self, boxes: [Rect; 6], dpi: u32, hidden: bool) {
        unsafe {
            let scale = dpi as f32 / 96.;
            let px = |v: f32| (v * scale).round() as i32;
            if self.dpi != dpi {
                let font = CreateFontW(
                    -px(14.),
                    0,
                    0,
                    0,
                    400,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET,
                    OUT_DEFAULT_PRECIS,
                    CLIP_DEFAULT_PRECIS,
                    CLEARTYPE_QUALITY,
                    0,
                    w!("Segoe UI"),
                );
                for id in self.ids {
                    SendMessageW(id, WM_SETFONT, Some(WPARAM(font.0 as usize)), None);
                }
                if !self.font.is_invalid() {
                    let _ = DeleteObject(self.font.into());
                }
                self.font = font;
                self.dpi = dpi;
            }
            for (id, r) in self.ids.iter().zip(boxes) {
                if hidden || r.w <= 0. {
                    let _ = ShowWindow(*id, SW_HIDE);
                    continue;
                }
                let _ = SetWindowPos(
                    *id,
                    None,
                    px(r.x + 14.),
                    px(r.y + 12.),
                    px(r.w - 28.),
                    px(20.),
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
                let _ = ShowWindow(*id, SW_SHOWNA);
            }
        }
    }
    pub fn enable(&self, yes: bool) {
        unsafe {
            for id in self.ids {
                let _ = EnableWindow(id, yes);
            }
        }
    }
    pub fn text(&self, i: usize) -> String {
        unsafe {
            let mut buf = Zeroizing::new(vec![0u16; 1025]);
            let len = GetWindowTextW(self.ids[i], &mut buf);
            String::from_utf16_lossy(&buf[..len as usize])
        }
    }
    pub fn set(&self, i: usize, value: &str) {
        unsafe {
            let _ = SetWindowTextW(self.ids[i], &HSTRING::from(value));
            SendMessageW(self.ids[i], EM_EMPTYUNDOBUFFER, None, None);
        }
    }
    pub fn clear_secret(&self) {
        unsafe {
            let _ = SetWindowTextW(self.ids[3], w!(""));
            SendMessageW(self.ids[3], EM_EMPTYUNDOBUFFER, None, None);
        }
    }
    pub fn editing(&self) -> Option<usize> {
        self.ids.iter().position(|id| *id == unsafe { GetFocus() })
    }
}
impl Drop for Fields {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteObject(self.font.into());
        }
    }
}

pub fn focus(hwnd: HWND) {
    unsafe {
        let _ = SetFocus(Some(hwnd));
    }
}
pub fn open_privacy() -> bool {
    use windows::Win32::UI::Shell::ShellExecuteW;
    let result = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            w!("https://veyshell.tech/privacy/"),
            None,
            None,
            SW_SHOWNORMAL,
        )
    };
    result.0 as usize > 32
}
pub fn pressed(key: VIRTUAL_KEY) -> bool {
    unsafe { GetKeyState(key.0 as i32) < 0 }
}
pub fn dialog(hwnd: HWND, msg: &str, style: MESSAGEBOX_STYLE) -> MESSAGEBOX_RESULT {
    modal::show(hwnd, msg, style)
}
pub fn save_report(hwnd: HWND, text: &str) -> std::result::Result<(), String> {
    save_text(
        hwnd,
        text,
        "Veyra-migration.txt",
        w!("txt"),
        tr!(w!("Отчёт миграции · содержит логины и адреса серверов")),
    )
}

pub fn save_password_template(hwnd: HWND, text: &str) -> std::result::Result<(), String> {
    save_text(
        hwnd,
        text,
        "Veyra-access.csv",
        w!("csv"),
        tr!(w!("Шаблон без паролей · содержит логины и адреса серверов")),
    )
}

fn save_text(
    hwnd: HWND,
    text: &str,
    filename: &str,
    ext: windows::core::PCWSTR,
    title: windows::core::PCWSTR,
) -> std::result::Result<(), String> {
    use std::io::Write;
    let mut path = vec![0u16; 32768];
    for (out, ch) in path.iter_mut().zip(filename.encode_utf16()) {
        *out = ch;
    }
    let mut picker = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: hwnd,
        lpstrFile: PWSTR(path.as_mut_ptr()),
        nMaxFile: path.len() as u32,
        lpstrTitle: title,
        lpstrDefExt: ext,
        Flags: OFN_NOCHANGEDIR | OFN_PATHMUSTEXIST | OFN_EXPLORER,
        ..Default::default()
    };
    if unsafe { GetSaveFileNameW(&mut picker) }.as_bool() {
        let name =
            unsafe { picker.lpstrFile.to_string() }.map_err(|_| tr!("Недопустимый путь."))?;
        let mut file = std::fs::File::create_new(name).map_err(|_| {
            tr!("Выберите новое имя в доступной папке. Существующие файлы не заменяются.")
        })?;
        file.write_all(text.as_bytes())
            .map_err(|_| tr!("Не удалось сохранить файл полностью."))?;
    }
    Ok(())
}
pub fn choose_file(hwnd: HWND, import: bool) -> Option<PathBuf> {
    pick_file(
        hwnd,
        if import {
            tr!(w!(
                "Миграция · OpenSSH Config, CSV, .mxtsessions, .moba или MobaXterm.ini"
            ))
        } else {
            tr!(w!("Выберите закрытый ключ SSH"))
        },
    )
}
pub fn choose_site_index(hwnd: HWND) -> Option<PathBuf> {
    pick_file(hwnd, tr!(w!("Выберите index.html в папке готового сайта")))
}
pub fn choose_passwords(hwnd: HWND) -> Option<PathBuf> {
    pick_file(
        hwnd,
        tr!(w!(
            "MobaXterm → Passwords → Export to file · выберите TXT, CSV или TSV"
        )),
    )
}
pub fn choose_script(hwnd: HWND) -> Option<PathBuf> {
    pick_file(hwnd, tr!(w!("Пресет сервера · выберите Bash-файл в UTF-8")))
}
pub fn choose_viewer(hwnd: HWND) -> Option<PathBuf> {
    pick_file(hwnd, tr!(w!("Выберите доверенный просмотрщик · .exe")))
}
pub fn key_sample(hwnd: HWND) -> Option<PathBuf> {
    pick_file(
        hwnd,
        tr!(w!("Выберите один ключ из папки для поиска по именам")),
    )
}
pub fn choose_backup(hwnd: HWND) -> Option<PathBuf> {
    pick_file(hwnd, tr!(w!("Книга серверов VeyShell · выберите .veyra")))
}
pub fn choose_update(hwnd: HWND) -> Option<PathBuf> {
    pick_file(
        hwnd,
        tr!(w!(
            "Установщик Veyra .exe · подпись .sig должна лежать рядом"
        )),
    )
}
pub fn backup_target(hwnd: HWND) -> Option<PathBuf> {
    let mut path = vec![0u16; 32768];
    for (out, ch) in path.iter_mut().zip("Veyra-book.veyra".encode_utf16()) {
        *out = ch;
    }
    let mut picker = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: hwnd,
        lpstrFile: PWSTR(path.as_mut_ptr()),
        nMaxFile: path.len() as u32,
        lpstrTitle: tr!(w!("Резервная копия · содержит адреса и логины")),
        lpstrDefExt: w!("veyra"),
        Flags: OFN_NOCHANGEDIR | OFN_PATHMUSTEXIST | OFN_EXPLORER,
        ..Default::default()
    };
    unsafe {
        GetSaveFileNameW(&mut picker)
            .as_bool()
            .then(|| PathBuf::from(picker.lpstrFile.to_string().unwrap_or_default()))
    }
}
fn pick_file(hwnd: HWND, title: windows::core::PCWSTR) -> Option<PathBuf> {
    unsafe {
        let mut path = vec![0u16; 32768];
        let mut picker = OPENFILENAMEW {
            lStructSize: size_of::<OPENFILENAMEW>() as u32,
            hwndOwner: hwnd,
            lpstrFile: PWSTR(path.as_mut_ptr()),
            nMaxFile: path.len() as u32,
            lpstrTitle: title,
            Flags: OFN_FILEMUSTEXIST | OFN_NOCHANGEDIR | OFN_PATHMUSTEXIST | OFN_EXPLORER,
            ..Default::default()
        };
        GetOpenFileNameW(&mut picker)
            .as_bool()
            .then(|| PathBuf::from(picker.lpstrFile.to_string().unwrap_or_default()))
    }
}

const UNICODE_TEXT: u32 = 13;
struct Clipboard;
impl Clipboard {
    fn open(owner: HWND) -> Option<Self> {
        unsafe { OpenClipboard(Some(owner)).ok()? };
        Some(Self)
    }
}
impl Drop for Clipboard {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseClipboard();
        }
    }
}
pub fn paste(owner: HWND) -> Option<String> {
    unsafe {
        let _guard = Clipboard::open(owner)?;
        let handle = HGLOBAL(GetClipboardData(UNICODE_TEXT).ok()?.0);
        let len = GlobalSize(handle) / 2;
        if len > 65536 {
            return None;
        }
        let ptr = GlobalLock(handle).cast::<u16>();
        if ptr.is_null() {
            return None;
        }
        let data = std::slice::from_raw_parts(ptr, len);
        let s = String::from_utf16_lossy(data.split(|v| *v == 0).next().unwrap_or_default());
        let _ = GlobalUnlock(handle);
        Some(s)
    }
}
pub fn copy(owner: HWND, text: &str) -> Result<()> {
    unsafe {
        let _guard = Clipboard::open(owner).ok_or_else(windows::core::Error::from_thread)?;
        let data: Vec<_> = text.encode_utf16().chain([0]).collect();
        let mem = GlobalAlloc(GMEM_MOVEABLE, data.len() * 2)?;
        let ptr = GlobalLock(mem).cast::<u16>();
        if ptr.is_null() {
            let e = windows::core::Error::from_thread();
            let _ = GlobalFree(Some(mem));
            return Err(e);
        }
        std::ptr::copy_nonoverlapping(data.as_ptr(), ptr, data.len());
        let _ = GlobalUnlock(mem);
        let result =
            EmptyClipboard().and_then(|_| SetClipboardData(UNICODE_TEXT, Some(HANDLE(mem.0))));
        if result.is_err() {
            let _ = GlobalFree(Some(mem));
        }
        result.map(|_| ())
    }
}

/// Publish only after Windows accepts the history/cloud exclusion format.
/// The expiry worker retains a sequence number, never the recovery key.
pub fn copy_sync_key(owner: HWND, key: &str) -> Result<()> {
    let Some(code) = key.strip_prefix("vs1.") else {
        return Err(E_INVALIDARG.into());
    };
    if code.len() != 43
        || !code
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
    {
        return Err(E_INVALIDARG.into());
    }
    let mut text = Zeroizing::new([0u16; 48]);
    for (out, ch) in text.iter_mut().zip(key.encode_utf16()) {
        *out = ch;
    }

    unsafe {
        let exclude = RegisterClipboardFormatW(w!("ExcludeClipboardContentFromMonitorProcessing"));
        if exclude == 0 {
            return Err(windows::core::Error::from_thread());
        }
        let _guard = Clipboard::open(owner).ok_or_else(windows::core::Error::from_thread)?;
        EmptyClipboard()?;
        // Any data in this registered format excludes the entire clipboard item.
        // Never fall back to ordinary text if publication or verification fails.
        set_sync_format(exclude, &[1, 0])?;
        IsClipboardFormatAvailable(exclude)?;
        set_sync_format(UNICODE_TEXT, &text[..])?;
        let serial = GetClipboardSequenceNumber();
        if serial == 0
            || std::thread::Builder::new()
                .name("clipboard-expiry".into())
                .spawn(move || expire_sync_key(serial, exclude))
                .is_err()
        {
            EmptyClipboard()?;
            return Err(E_FAIL.into());
        }
        Ok(())
    }
}

fn set_sync_format(format: u32, data: &[u16]) -> Result<()> {
    use zeroize::Zeroize;
    unsafe {
        let mem = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, size_of_val(data))?;
        let ptr = GlobalLock(mem).cast::<u16>();
        if ptr.is_null() {
            let err = windows::core::Error::from_thread();
            let _ = GlobalFree(Some(mem));
            return Err(err);
        }
        std::ptr::copy_nonoverlapping(data.as_ptr(), ptr, data.len());
        let _ = GlobalUnlock(mem);
        // On success the system owns this allocation. Only wipe/free on failure.
        if let Err(err) = SetClipboardData(format, Some(HANDLE(mem.0))) {
            let ptr = GlobalLock(mem).cast::<u16>();
            if !ptr.is_null() {
                std::slice::from_raw_parts_mut(ptr, data.len()).zeroize();
                let _ = GlobalUnlock(mem);
            }
            let _ = GlobalFree(Some(mem));
            return Err(err);
        }
        Ok(())
    }
}

fn expire_sync_key(serial: u32, exclude: u32) {
    use std::{thread::sleep, time::Duration};
    sleep(Duration::from_secs(60));
    // Retry short periods of contention. Both checks and deletion run under
    // one clipboard lock so a subsequent copy cannot be erased by this timer.
    for _ in 0..120 {
        unsafe {
            if OpenClipboard(None).is_ok() {
                let _guard = Clipboard;
                if GetClipboardSequenceNumber() != serial
                    || IsClipboardFormatAvailable(exclude).is_err()
                {
                    return;
                }
                if EmptyClipboard().is_ok() {
                    return;
                }
            }
        }
        sleep(Duration::from_millis(250));
    }
}
