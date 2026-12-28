#![windows_subsystem = "windows"]
mod access;
mod art;
mod assistant;
mod auth;
mod backup;
mod browser;
mod desk;
mod embedded;
mod external;
mod import;
mod input;
mod layout;
mod manager;
mod motion;
mod native;
mod organize;
mod profiles;
mod projects;
mod roles;
mod scene;
mod server_agent;
mod snippets;
mod sync_api;
mod tabs;
mod toolbox;
use desk::transcript;
mod update;
mod viewer;
mod workspace;

use windows::{
    Win32::{
        Foundation::*,
        Graphics::{Dwm::*, Gdi::*},
        System::{
            LibraryLoader::GetModuleHandleW,
            Ole::{OleInitialize, OleUninitialize},
        },
        UI::{HiDpi::*, WindowsAndMessaging::*},
    },
    core::{Result, w},
};
use workspace::Workspace;

const HIDE_CODE: u32 = WM_APP + 33;
const NETWORK: u32 = WM_APP + 1;
const LAYOUT: u32 = WM_APP + 2;
const REDRAW: u32 = WM_APP + 3;
const EXIT_REQUEST: u32 = WM_APP + 4;
const SETTINGS_CHANGED: u32 = WM_APP + 5;

fn main() {
    veyra_i18n::init();
    if std::env::args_os()
        .nth(1)
        .is_some_and(|s| s == "--mcp-server" || s == "--mcp-call")
    {
        if server_agent::start().is_err() {
            std::process::exit(2);
        }
        return;
    }
    update::finish_restart();
    if let Err(e) = run() {
        native::dialog(HWND::default(), &e.to_string(), MB_ICONERROR);
    }
}

fn run() -> Result<()> {
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)?;
        OleInitialize(None)?;
        let instance = HINSTANCE(GetModuleHandleW(None)?.0);
        let class = WNDCLASSW {
            lpszClassName: w!("Veyra.Workspace"),
            hInstance: instance,
            hIcon: LoadIconW(
                Some(instance),
                windows::core::PCWSTR(std::ptr::without_provenance(1)),
            )?,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpfnWndProc: Some(window_proc),
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return Err(windows::core::Error::from_thread());
        }
        let dpi = GetDpiForSystem() as i32;
        let sw = GetSystemMetrics(SM_CXSCREEN);
        let sh = GetSystemMetrics(SM_CYSCREEN);
        let w = (1160 * dpi / 96).min(sw - 40);
        let h = (754 * dpi / 96).min(sh - 65);
        let hwnd = CreateWindowExW(
            Default::default(),
            class.lpszClassName,
            w!("VeyShell"),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            (sw - w) / 2,
            (sh - h) / 2 - 12,
            w,
            h,
            None,
            None,
            Some(instance),
            None,
        )?;
        let mut app = Workspace::new(hwnd)?;
        windows::Win32::UI::Shell::DragAcceptFiles(hwnd, true);
        let _ = ShowWindow(hwnd, SW_SHOW);
        app.restore_focus();
        app.prepare_first_launch();
        app.start_update_check();
        app.start_sync();
        let mut m = MSG::default();
        while app.next_message(&mut m) {
            if m.hwnd != hwnd && (m.message >= WM_APP || app.rdp_child(&m)) {
                let _ = TranslateMessage(&m);
                DispatchMessageW(&m);
                continue;
            }
            app.check_code();
            app.expire_closed();
            app.expire_deletions(false);
            match m.message {
                embedded::READY => app.poll_embedded(),
                NETWORK => {
                    app.network();
                    app.poll_batch();
                    app.poll_migration();
                    app.poll_archive();
                    app.poll_fleet();
                    app.poll_country();
                    app.check_tools();
                    app.poll_update();
                    app.poll_sync();
                }
                HIDE_CODE => {
                    app.release_vnc_input();
                    app.hide_code();
                }
                WM_TIMER if m.hwnd == hwnd && m.wParam.0 == embedded::STATUS_TIMER => {
                    app.poll_rdp()
                }
                WM_TIMER if m.hwnd == hwnd && m.wParam.0 == desk::sync::TIMER => app.start_sync(),
                WM_TIMER if m.hwnd == hwnd && m.wParam.0 == desk::sync::QR_TIMER => app.hide_code(),
                EXIT_REQUEST => {
                    if !app.bulk.busy()
                        && app.tabs.iter().all(|t| app.confirm_recovery_exit(t))
                        && (!app.tabs.iter().any(tabs::Tab::transferring)
                            || app.confirm_interrupt())
                    {
                        app.expire_deletions(true);
                        app.clear_banner();
                        app.tabs.clear();
                        DestroyWindow(hwnd)?;
                        break;
                    }
                }
                SETTINGS_CHANGED => {
                    app.motion = None;
                    app.redraw();
                }
                WM_TIMER if m.hwnd == hwnd && m.wParam.0 == desk::journal::ALERT_TIMER => {
                    app.clear_banner()
                }
                // WM_TIMER can arrive just before the Instant deadline. Recheck only the remainder.
                WM_TIMER if m.hwnd == hwnd && m.wParam.0 == tabs::CLOSE_TIMER => app.arm_closed(),
                WM_TIMER if m.hwnd == hwnd && m.wParam.0 == transcript::TIMER => {
                    app.clear_copy_notice()
                }
                WM_TIMER if m.hwnd == hwnd && m.wParam.0 == desk::changes::TIMER => {
                    app.arm_removal()
                }
                LAYOUT => app.layout(),
                REDRAW => app.redraw(),
                WM_DROPFILES if m.hwnd == hwnd => app.receive_drop(m.wParam),
                WM_PAINT if m.hwnd == hwnd => {
                    let mut ps = PAINTSTRUCT::default();
                    BeginPaint(hwnd, &mut ps);
                    app.sync_embedded();
                    app.begin_frame();
                    let result = app.paint();
                    let _ = EndPaint(hwnd, &ps);
                    result?;
                }
                _ if app.input(&m) => {}
                _ => {
                    let _ = TranslateMessage(&m);
                    DispatchMessageW(&m);
                }
            }
        }
        drop(app);
        veyra_ssh::finish_x11();
        OleUninitialize();
        Ok(())
    }
}
fn update_caption(hwnd: HWND, light: bool, rgb: u32) {
    let dark = i32::from(!light);
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&dark as *const i32).cast(),
            4,
        );
        let caption = native_color(rgb);
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_CAPTION_COLOR,
            (&caption as *const COLORREF).cast(),
            4,
        );
    }
}

fn native_color(rgb: u32) -> COLORREF {
    COLORREF(rgb.swap_bytes() >> 8)
}

fn field_brush(wp: WPARAM) -> LRESULT {
    let dc = HDC(wp.0 as *mut _);
    let p = desk::Palette::current();
    unsafe {
        SetTextColor(dc, native_color(p.ink));
        SetBkColor(dc, native_color(p.high));
        SetDCBrushColor(dc, native_color(p.high));
        LRESULT(GetStockObject(DC_BRUSH).0 as isize)
    }
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        let post = |id| {
            let _ = PostMessageW(Some(hwnd), id, WPARAM(0), LPARAM(0));
        };
        match msg {
            WM_CLOSE => {
                post(EXIT_REQUEST);
                return LRESULT(0);
            }
            WM_DESTROY => PostQuitMessage(0),
            WM_DROPFILES => {
                use windows::Win32::UI::{
                    Input::KeyboardAndMouse::IsWindowEnabled,
                    Shell::{DragFinish, HDROP},
                };
                // Hand synchronous shell drops to the main loop, never to a nested modal loop.
                if !InSendMessage().as_bool()
                    || !IsWindowEnabled(hwnd).as_bool()
                    || PostMessageW(Some(hwnd), WM_DROPFILES, wp, LPARAM(0)).is_err()
                {
                    DragFinish(HDROP(wp.0 as _));
                }
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_SIZE => post(LAYOUT),
            WM_SETTINGCHANGE => post(SETTINGS_CHANGED),
            WM_EXITSIZEMOVE | WM_EXITMENULOOP => {
                post(LAYOUT);
                post(NETWORK);
            }
            WM_ENABLE if wp.0 != 0 => post(NETWORK),

            WM_ACTIVATEAPP if wp.0 == 0 => post(HIDE_CODE),
            WM_SETFOCUS | WM_KILLFOCUS | WM_CAPTURECHANGED | WM_COMMAND => post(REDRAW),
            WM_DPICHANGED => {
                let r = *(lp.0 as *const RECT);
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
                post(LAYOUT);
            }
            WM_GETMINMAXINFO => {
                let dpi = GetDpiForWindow(hwnd) as i32;
                let info = &mut *(lp.0 as *mut MINMAXINFO);
                info.ptMinTrackSize = POINT {
                    x: 880 * dpi / 96,
                    y: 660 * dpi / 96,
                };
            }
            WM_CTLCOLOREDIT | WM_CTLCOLORSTATIC => return field_brush(wp),
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        }
        LRESULT(0)
    }
}
