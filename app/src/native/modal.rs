use super::*;
use crate::desk::{Palette, mix};
use veyra_i18n::tr;
use veyra_ui::{Canvas, Font, rect};
use windows::Win32::{
    System::LibraryLoader::GetModuleHandleW,
    UI::{Controls::WM_MOUSELEAVE, HiDpi::*},
};

mod view;
use view::View;
pub(crate) use view::wrap as wrap_text;

const CLASS: windows::core::PCWSTR = w!("Veyra.Modal");
const FINISH: u32 = WM_APP + 31;
const REFLOW: u32 = WM_APP + 32;

pub(super) fn show(owner: HWND, text: &str, style: MESSAGEBOX_STYLE) -> MESSAGEBOX_RESULT {
    show_inner(owner, text, style, Mode::Plain).0
}

pub(crate) fn vnc_password(owner: HWND, text: &str) -> Option<Zeroizing<String>> {
    show_inner(owner, text, MB_YESNO | MB_ICONQUESTION, Mode::Vnc).1
}

pub fn challenge(owner: HWND, text: &str) -> Option<Zeroizing<String>> {
    show_inner(owner, text, MB_YESNO | MB_ICONQUESTION, Mode::Secret).1
}

pub(crate) fn recovery_key(owner: HWND, text: &str) -> Option<Zeroizing<String>> {
    show_inner(owner, text, MB_YESNO | MB_ICONQUESTION, Mode::Recovery).1
}

pub(crate) fn setup_code(owner: HWND, text: &str) -> Option<Zeroizing<String>> {
    show_inner(owner, text, MB_YESNO | MB_ICONQUESTION, Mode::Setup).1
}

pub(crate) fn account_passphrase(owner: HWND, text: &str) -> Option<Zeroizing<String>> {
    show_inner(owner, text, MB_YESNO | MB_ICONQUESTION, Mode::Passphrase).1
}

pub(crate) fn device_name(owner: HWND, text: &str) -> Option<Zeroizing<String>> {
    show_inner(owner, text, MB_YESNO | MB_ICONQUESTION, Mode::DeviceName).1
}

enum Mode<'a> {
    DeviceName,
    Passphrase,
    Plain,
    Secret,
    Vnc,
    Recovery,
    Setup,
    Update,
    Progress(&'a mut dyn FnMut() -> bool),
}

pub(crate) fn offer_update(owner: HWND, text: &str) -> bool {
    show_inner(owner, text, MB_YESNO | MB_ICONQUESTION, Mode::Update).0 == IDYES
}

pub(crate) fn progress(owner: HWND, text: &str, mut complete: impl FnMut() -> bool) -> bool {
    show_inner(
        owner,
        text,
        MB_ICONINFORMATION,
        Mode::Progress(&mut complete),
    )
    .0 == IDYES
}

fn show_inner(
    owner: HWND,
    text: &str,
    style: MESSAGEBOX_STYLE,
    mode: Mode<'_>,
) -> (MESSAGEBOX_RESULT, Option<Zeroizing<String>>) {
    let default = if style & MB_TYPEMASK == MB_YESNO {
        IDNO
    } else {
        IDOK
    };
    if text.contains('\0') {
        return (default, None);
    }
    unsafe {
        let Ok(hwnd) = create(owner) else {
            return (default, None);
        };
        let previous = GetFocus();
        let enabled = IsWindowEnabled(owner).as_bool();
        let mut input = if matches!(
            mode,
            Mode::Secret
                | Mode::Vnc
                | Mode::Recovery
                | Mode::Passphrase
                | Mode::Setup
                | Mode::DeviceName
        ) {
            let Ok(child) = CreateWindowExW(
                Default::default(),
                w!("EDIT"),
                w!(""),
                WS_CHILD
                    | WS_TABSTOP
                    | WS_VISIBLE
                    | WINDOW_STYLE(
                        (ES_AUTOHSCROLL
                            | if matches!(mode, Mode::DeviceName) {
                                0
                            } else {
                                ES_PASSWORD
                            }) as u32,
                    ),
                0,
                0,
                1,
                1,
                Some(hwnd),
                Some(HMENU(1001 as *mut _)),
                None,
                None,
            ) else {
                let _ = DestroyWindow(hwnd);
                return (default, None);
            };
            SendMessageW(child, EM_SETLIMITTEXT, Some(WPARAM(1024)), None);
            Some(AnswerField {
                hwnd: child,
                font: HFONT::default(),
            })
        } else {
            None
        };
        let result =
            run(hwnd, owner, text, style, default, input.as_mut(), mode).unwrap_or(default);
        let mut answer = None;
        if let Some(field) = &input {
            let child = field.hwnd;
            if result == IDYES {
                let mut buf = Zeroizing::new([0u16; 1025]);
                let len = GetWindowTextW(child, &mut *buf);
                if let Ok(value) = String::from_utf16(&buf[..len as usize]) {
                    answer = Some(Zeroizing::new(value));
                }
            }
            let _ = SetWindowTextW(child, w!(""));
            SendMessageW(child, EM_EMPTYUNDOBUFFER, None, None);
        }
        if enabled && IsWindow(Some(owner)).as_bool() {
            let _ = EnableWindow(owner, true);
            let _ = SetActiveWindow(owner);
            if previous == owner || IsChild(owner, previous).as_bool() {
                focus(previous);
            }
        }
        let _ = DestroyWindow(hwnd);
        (result, answer)
    }
}

struct AnswerField {
    hwnd: HWND,
    font: HFONT,
}

impl Drop for AnswerField {
    fn drop(&mut self) {
        if !self.font.is_invalid() {
            unsafe {
                let _ = DeleteObject(self.font.into());
            }
        }
    }
}

fn create(owner: HWND) -> Result<HWND> {
    unsafe {
        let instance = HINSTANCE(GetModuleHandleW(None)?.0);
        let mut class = WNDCLASSW::default();
        if GetClassInfoW(Some(instance), CLASS, &mut class).is_err() {
            class = WNDCLASSW {
                style: CS_DROPSHADOW,
                lpszClassName: CLASS,
                hInstance: instance,
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                lpfnWndProc: Some(procedure),
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 {
                return Err(windows::core::Error::from_thread());
            }
        }
        CreateWindowExW(
            Default::default(),
            CLASS,
            w!("VeyShell"),
            WS_POPUP,
            0,
            0,
            1,
            1,
            Some(owner),
            None,
            Some(instance),
            None,
        )
    }
}

struct Button {
    hwnd: HWND,
    id: MESSAGEBOX_RESULT,
    label: &'static str,
}

impl Button {
    fn new(parent: HWND, id: MESSAGEBOX_RESULT, label: &'static str) -> Result<Self> {
        // The parent paints across transparent child windows in one Direct2D pass.
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TRANSPARENT,
                w!("BUTTON"),
                &HSTRING::from(label),
                WS_CHILD
                    | WS_VISIBLE
                    | WS_TABSTOP
                    | WINDOW_STYLE((BS_OWNERDRAW | BS_NOTIFY) as u32),
                0,
                0,
                1,
                1,
                Some(parent),
                Some(HMENU(id.0 as *mut _)),
                None,
                None,
            )?
        };
        Ok(Self { hwnd, id, label })
    }
}

fn run(
    hwnd: HWND,
    owner: HWND,
    text: &str,
    style: MESSAGEBOX_STYLE,
    default: MESSAGEBOX_RESULT,
    mut field: Option<&mut AnswerField>,
    mut mode: Mode<'_>,
) -> Result<MESSAGEBOX_RESULT> {
    unsafe {
        let input = field.as_ref().map(|f| f.hwnd);
        // Expose the unchanged Unicode string independently of visual line breaks.
        CreateWindowExW(
            Default::default(),
            w!("STATIC"),
            &HSTRING::from(text),
            WS_CHILD,
            0,
            0,
            1,
            1,
            Some(hwnd),
            Some(HMENU(1000 as *mut _)),
            None,
            None,
        )?;
        let mut buttons = vec![Button::new(
            hwnd,
            default,
            if matches!(mode, Mode::Update) {
                tr!("Позже")
            } else if input.is_some() || matches!(mode, Mode::Progress(_)) {
                tr!("Отмена")
            } else if default == IDNO {
                if veyra_i18n::english() {
                    "No"
                } else {
                    tr!("Нет")
                }
            } else {
                tr!("ОК")
            },
        )?];
        if default == IDNO {
            buttons.push(Button::new(
                hwnd,
                IDYES,
                if matches!(mode, Mode::Update) {
                    if veyra_i18n::english() {
                        "Update"
                    } else {
                        tr!("Обновить")
                    }
                } else if matches!(
                    mode,
                    Mode::Vnc | Mode::Passphrase | Mode::Setup | Mode::DeviceName
                ) {
                    tr!("Продолжить")
                } else if matches!(mode, Mode::Recovery) {
                    tr!("Сверить")
                } else if input.is_some() {
                    tr!("Ответить")
                } else {
                    tr!("Да")
                },
            )?);
        }
        buttons.push(Button::new(hwnd, IDCANCEL, tr!("Закрыть"))?);
        let palette = Palette::current();
        let mut canvas = Canvas::new(hwnd)?;
        let mut view = View::layout(hwnd, owner, text, &buttons, field.as_deref_mut())?;
        if !owner.is_invalid() {
            let _ = EnableWindow(owner, false);
        }
        let _ = ShowWindow(hwnd, SW_SHOW);
        focus(input.unwrap_or(buttons[0].hwnd));
        if matches!(mode, Mode::Progress(_)) && SetTimer(Some(hwnd), 1, 100, None) == 0 {
            return Ok(default);
        }
        let mut wheel = 0;
        let mut m = MSG::default();

        // Leave workspace wakeups, exit requests and pending input in the outer queue.
        loop {
            match GetMessageW(&mut m, Some(hwnd), 0, 0).0 {
                -1 => return Ok(default),
                0 => {
                    PostQuitMessage(m.wParam.0 as i32);
                    return Ok(default);
                }
                _ => {}
            }
            match m.message {
                WM_TIMER if m.hwnd == hwnd && m.wParam.0 == 1 => {
                    if let Mode::Progress(done) = &mut mode
                        && done()
                    {
                        return Ok(IDYES);
                    }
                    continue;
                }
                FINISH => {
                    return Ok(if default == IDNO && m.wParam.0 == IDYES.0 as usize {
                        IDYES
                    } else {
                        default
                    });
                }
                REFLOW => {
                    view = View::layout(hwnd, owner, text, &buttons, field.as_deref_mut())?;
                }
                WM_PAINT if m.hwnd == hwnd => {
                    let mut ps = PAINTSTRUCT::default();
                    BeginPaint(hwnd, &mut ps);
                    let painted = view.paint(&mut canvas, style, &palette, &buttons, &mode);
                    let _ = EndPaint(hwnd, &ps);
                    painted?;
                    continue;
                }
                WM_SYSKEYDOWN if m.wParam.0 == VK_F4.0 as usize => return Ok(default),
                WM_KEYDOWN => match VIRTUAL_KEY(m.wParam.0 as u16) {
                    VK_ESCAPE => return Ok(default),
                    VK_RETURN => {
                        if m.lParam.0 & (1 << 30) == 0 {
                            let focused = GetFocus();
                            return Ok(
                                if default == IDNO
                                    && (focused == buttons[1].hwnd || Some(focused) == input)
                                {
                                    IDYES
                                } else {
                                    default
                                },
                            );
                        }
                    }
                    VK_TAB => {
                        if let Some(field) = input {
                            let list = [field, buttons[1].hwnd, buttons[0].hwnd, buttons[2].hwnd];
                            let i = list
                                .iter()
                                .position(|&w| w == GetFocus())
                                .unwrap_or_default();
                            let step = if pressed(VK_SHIFT) { list.len() - 1 } else { 1 };
                            focus(list[(i + step) % list.len()]);
                            continue;
                        }
                        let current = buttons
                            .iter()
                            .position(|b| b.hwnd == GetFocus())
                            .unwrap_or(0);
                        let step = if pressed(VK_SHIFT) {
                            buttons.len() - 1
                        } else {
                            1
                        };
                        focus(buttons[(current + step) % buttons.len()].hwnd);
                    }
                    VK_HOME | VK_END if Some(GetFocus()) == input => {
                        DispatchMessageW(&m);
                        continue;
                    }
                    VK_UP => view.scroll(-1),
                    VK_DOWN => view.scroll(1),
                    VK_PRIOR => view.scroll(-view.rows),
                    VK_NEXT => view.scroll(view.rows),
                    VK_HOME => view.scroll(i32::MIN),
                    VK_END => view.scroll(i32::MAX),
                    _ => {
                        let _ = TranslateMessage(&m);
                        DispatchMessageW(&m);
                        continue;
                    }
                },
                WM_MOUSEWHEEL => {
                    wheel += (m.wParam.0 >> 16) as i16 as i32;
                    view.scroll(-3 * (wheel / 120));
                    wheel %= 120;
                }
                WM_LBUTTONDOWN if m.hwnd == hwnd => {
                    if view.seek(m.lParam, false) {
                        SetCapture(hwnd);
                    }
                }
                WM_LBUTTONUP if GetCapture() == hwnd => {
                    let _ = ReleaseCapture();
                }
                WM_LBUTTONDOWN | WM_LBUTTONUP => {
                    DispatchMessageW(&m);
                }
                WM_MOUSEMOVE if GetCapture() == hwnd => {
                    view.seek(m.lParam, true);
                }
                WM_MOUSEMOVE if view.hover != m.hwnd => {
                    view.hover = m.hwnd;
                    let _ = TrackMouseEvent(&mut TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: m.hwnd,
                        ..Default::default()
                    });
                    DispatchMessageW(&m);
                }
                WM_MOUSELEAVE if view.hover == m.hwnd => {
                    view.hover = HWND::default();
                    DispatchMessageW(&m);
                }
                _ => {
                    let _ = TranslateMessage(&m);
                    DispatchMessageW(&m);
                    continue;
                }
            }
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
    }
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        let post = |message, value| {
            let _ = PostMessageW(Some(hwnd), message, WPARAM(value), LPARAM(0));
        };
        match msg {
            WM_CLOSE => post(FINISH, 0),
            WM_COMMAND if wp.0 >> 16 == BN_CLICKED as usize => post(FINISH, wp.0),
            WM_SETFOCUS => {
                if let Ok(button) = GetDlgItem(Some(hwnd), 1001)
                    .or_else(|_| GetDlgItem(Some(hwnd), IDNO.0))
                    .or_else(|_| GetDlgItem(Some(hwnd), IDOK.0))
                {
                    focus(button);
                }
            }
            WM_COMMAND => {
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            WM_DPICHANGED => post(REFLOW, 0),
            WM_CTLCOLOREDIT => return crate::field_brush(wp),
            WM_CTLCOLORBTN => return LRESULT(GetStockObject(NULL_BRUSH).0 as isize),
            WM_DRAWITEM | WM_ERASEBKGND => return LRESULT(1),
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        }
        LRESULT(0)
    }
}
