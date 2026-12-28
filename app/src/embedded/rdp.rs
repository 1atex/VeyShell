//! One child window per tab. The Windows Remote Desktop control owns the
//! protocol, keyboard, mouse, certificate UI and credential prompt. All calls
//! (including Drop) run on the parent window's OLE STA.
use std::{ffi::c_void, ptr, sync::OnceLock};
use windows::{
    Win32::{
        Foundation::{HWND, RECT, VARIANT_BOOL, VARIANT_FALSE, VARIANT_TRUE},
        System::{
            Com::{
                DISPATCH_FLAGS, DISPATCH_METHOD, DISPATCH_PROPERTYGET, DISPATCH_PROPERTYPUT,
                DISPPARAMS, IDispatch,
            },
            LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
            Ole::DISPID_PROPERTYPUT,
            Variant::VARIANT,
        },
        UI::{
            Input::KeyboardAndMouse::{EnableWindow, GetFocus, SetFocus},
            WindowsAndMessaging::*,
        },
    },
    core::{BOOL, GUID, HRESULT, HSTRING, IUnknown, IUnknown_Vtbl, Interface, PCWSTR, s, w},
};

fn text(ru: &'static str, en: &'static str) -> &'static str {
    if veyra_i18n::english() { en } else { ru }
}

type GetControl = unsafe extern "system" fn(HWND, *mut *mut c_void) -> HRESULT;

fn atl() -> Result<GetControl, String> {
    static ATL: OnceLock<Option<GetControl>> = OnceLock::new();
    // Keep the system module loaded for the lifetime of the registered class.
    ATL.get_or_init(|| unsafe {
        let dll = LoadLibraryExW(w!("atl.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
        let init: unsafe extern "system" fn() -> BOOL =
            std::mem::transmute(GetProcAddress(dll, s!("AtlAxWinInit"))?);
        let get: GetControl = std::mem::transmute(GetProcAddress(dll, s!("AtlAxGetControl"))?);
        init().as_bool().then_some(get)
    })
    .ok_or_else(|| {
        text(
            "Системный компонент ATL недоступен",
            "Windows ATL is unavailable",
        )
        .into()
    })
}

struct Host {
    parent: HWND,
    hwnd: HWND,
}

impl Drop for Host {
    fn drop(&mut self) {
        unsafe {
            if IsChild(self.parent, self.hwnd).as_bool() {
                let _ = DestroyWindow(self.hwnd);
            }
        }
    }
}

struct Control(IDispatch);

impl Control {
    fn invoke(
        &self,
        name: &str,
        flags: DISPATCH_FLAGS,
        mut arg: Option<VARIANT>,
    ) -> Result<VARIANT, String> {
        let name_w = HSTRING::from(name);
        let mut id = 0;
        let mut named = DISPID_PROPERTYPUT;
        let mut params = DISPPARAMS::default();
        if let Some(value) = arg.as_mut() {
            params.rgvarg = value;
            params.cArgs = 1;
            params.rgdispidNamedArgs = &mut named;
            params.cNamedArgs = 1;
        }
        let mut result = VARIANT::default();
        unsafe {
            self.0
                .GetIDsOfNames(&GUID::zeroed(), &PCWSTR(name_w.as_ptr()), 1, 0x409, &mut id)
                .and_then(|_| {
                    self.0.Invoke(
                        id,
                        &GUID::zeroed(),
                        0x409,
                        flags,
                        &params,
                        Some(&mut result),
                        None,
                        None,
                    )
                })
        }
        .map_err(|e| format!("RDP · {name} · {e}"))?;
        Ok(result)
    }

    fn set(&self, name: &str, value: impl Into<VARIANT>) -> Result<(), String> {
        self.invoke(name, DISPATCH_PROPERTYPUT, Some(value.into()))
            .map(drop)
    }

    fn get(&self, name: &str) -> Result<VARIANT, String> {
        self.invoke(name, DISPATCH_PROPERTYGET, None)
    }

    fn configure(&self, host: &str, port: u16, bounds: RECT) -> Result<(), String> {
        self.set("Server", host)?;
        self.set(
            "DesktopWidth",
            bounds.right.saturating_sub(bounds.left).clamp(640, 8192),
        )?;
        self.set(
            "DesktopHeight",
            bounds.bottom.saturating_sub(bounds.top).clamp(480, 8192),
        )?;
        self.set("ColorDepth", 32)?;
        let settings =
            Self(IDispatch::try_from(&self.get("AdvancedSettings9")?).map_err(|e| e.to_string())?);
        settings.set("RDPPort", i32::from(port))?;
        settings.set("SmartSizing", true)?;
        // A tab may have gone into the background during negotiation.
        settings.set("GrabFocusOnConnect", false)?;
        settings.set("ContainerHandledFullScreen", true)?;
        // 2 = authenticate the server and show the Windows certificate
        // warning on failure. Never accept an untrusted certificate silently.
        settings.set("AuthenticationLevel", 2u32)?;
        settings.set("EnableCredSspSupport", true)?;
        for name in [
            "RedirectClipboard",
            "RedirectDrives",
            "RedirectPrinters",
            "RedirectPorts",
            "RedirectSmartCards",
            "RedirectDevices",
            "RedirectPOSDevices",
            "AudioCaptureRedirectionMode",
        ] {
            settings.set(name, false)?;
        }
        let native: Native = self.0.cast().map_err(|e| e.to_string())?;
        unsafe { native.configure() }.map_err(|e| format!("RDP · Windows Security · {e}"))
    }
}

// IMsRdpClientNonScriptable5 from the Windows MsTscAx type library. The
// credential dialog settings are deliberately unavailable via IDispatch.
#[derive(Clone)]
#[repr(transparent)]
struct Native(IUnknown);

unsafe impl Interface for Native {
    type Vtable = NativeVtbl;
    const IID: GUID = GUID::from_u128(0x4f6996d5_d7b1_412c_b0ff_063718566907);
}

type PutBool = unsafe extern "system" fn(*mut c_void, VARIANT_BOOL) -> HRESULT;

#[repr(C)]
struct NativeVtbl {
    base: IUnknown_Vtbl,
    unused_3_to_18: [usize; 16],
    prompt_for_credentials: PutBool,
    unused_20_to_24: [usize; 5],
    redirect_dynamic_drives: PutBool,
    unused_26: usize,
    redirect_dynamic_devices: PutBool,
    unused_28_to_44: [usize; 17],
    allow_credential_saving: PutBool,
    unused_46: usize,
    prompt_for_creds_on_client: PutBool,
    unused_48_to_62: [usize; 15],
    allow_prompting_for_credentials: PutBool,
}

impl Native {
    unsafe fn configure(&self) -> windows::core::Result<()> {
        let v = self.vtable();
        let p = self.as_raw();
        unsafe {
            (v.redirect_dynamic_drives)(p, VARIANT_FALSE).ok()?;
            (v.redirect_dynamic_devices)(p, VARIANT_FALSE).ok()?;
            (v.allow_credential_saving)(p, VARIANT_FALSE).ok()?;
            (v.allow_prompting_for_credentials)(p, VARIANT_TRUE).ok()?;
            (v.prompt_for_credentials)(p, VARIANT_TRUE).ok()?;
            (v.prompt_for_creds_on_client)(p, VARIANT_TRUE).ok()
        }
    }
}

pub struct Rdp {
    client: Control,
    window: Host,
    bounds: Option<RECT>,
}

impl Rdp {
    pub fn connect(parent: HWND, host: &str, port: u16, bounds: RECT) -> Result<Self, String> {
        let session = Self::prepare(parent, host, port, bounds)?;
        session.client.invoke("Connect", DISPATCH_METHOD, None)?;
        Ok(session)
    }

    fn prepare(parent: HWND, host: &str, port: u16, bounds: RECT) -> Result<Self, String> {
        let Some(host) = crate::external::hostname(host).filter(|_| port != 0) else {
            return Err(text(
                "Проверьте адрес и порт RDP",
                "Check the RDP address and port",
            )
            .into());
        };
        let get = atl()?;
        // Only this constant CLSID (MsRdpClient10NotSafeForScripting) may be
        // supplied to AtlAxWin. The user-supplied host is a BSTR property.
        let hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("AtlAxWin"),
                w!("{A0C63C30-F08D-4AB4-907C-34905D770C7D}"),
                WS_CHILD | WS_VISIBLE | WS_CLIPCHILDREN | WS_CLIPSIBLINGS | WS_TABSTOP,
                bounds.left,
                bounds.top,
                bounds.right.saturating_sub(bounds.left).max(1),
                bounds.bottom.saturating_sub(bounds.top).max(1),
                Some(parent),
                None,
                None,
                None,
            )
        }
        .map_err(|e| {
            format!(
                "{} · {e}",
                text(
                    "Компонент RDP Windows недоступен",
                    "Windows RDP control is unavailable"
                )
            )
        })?;
        let window = Host { parent, hwnd };
        let mut ptr = ptr::null_mut();
        unsafe { get(hwnd, &mut ptr).ok() }.map_err(|e| format!("RDP · {e}"))?;
        if ptr.is_null() {
            return Err(text("Не удалось открыть RDP", "Could not open RDP").into());
        }
        // AtlAxGetControl returns an owned reference to IUnknown.
        let control = unsafe { IUnknown::from_raw(ptr) };
        let client = Control(control.cast().map_err(|e| e.to_string())?);
        client.configure(host, port, bounds)?;
        Ok(Self {
            client,
            window,
            bounds: Some(bounds),
        })
    }

    pub fn place(&mut self, bounds: Option<RECT>) {
        let bounds = bounds.filter(|b| b.right > b.left && b.bottom > b.top);
        if bounds == self.bounds {
            return;
        }
        self.bounds = bounds;
        unsafe {
            if let Some(b) = bounds {
                let _ = EnableWindow(self.window.hwnd, true);
                let _ = SetWindowPos(
                    self.window.hwnd,
                    None,
                    b.left,
                    b.top,
                    b.right - b.left,
                    b.bottom - b.top,
                    SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
            } else {
                // SW_HIDE alone leaves keyboard focus on the nested RDP window.
                // Don't send keystrokes intended for another tab to this server.
                if self.owns(GetFocus()) {
                    let _ = SetFocus(Some(self.window.parent));
                }
                let _ = EnableWindow(self.window.hwnd, false);
                let _ = ShowWindow(self.window.hwnd, SW_HIDE);
            }
        }
    }

    pub fn owns(&self, hwnd: HWND) -> bool {
        hwnd == self.window.hwnd || unsafe { IsChild(self.window.hwnd, hwnd).as_bool() }
    }

    pub fn focus(&self) {
        if self.bounds.is_some() {
            unsafe {
                let _ = SetFocus(Some(self.window.hwnd));
            }
        }
    }

    fn connection_state(&self) -> Option<i16> {
        self.client
            .get("Connected")
            .ok()
            .and_then(|v| i16::try_from(&v).ok())
    }

    pub fn finished(&self) -> bool {
        self.connection_state() == Some(0)
    }

    pub fn status(&self) -> &'static str {
        match self.connection_state() {
            Some(1) => text("Подключено", "Connected"),
            Some(2) => text("Подключение…", "Connecting…"),
            Some(0) => text("Отключено", "Disconnected"),
            _ => text("Нет статуса", "Status unavailable"),
        }
    }
}

impl Drop for Rdp {
    fn drop(&mut self) {
        if !unsafe { IsChild(self.window.parent, self.window.hwnd).as_bool() } {
            return;
        }
        self.place(None);
        // Disconnect while the in-place host and OLE apartment are still alive.
        let _ = self.client.invoke("Disconnect", DISPATCH_METHOD, None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Ole::{OleInitialize, OleUninitialize};

    #[test]
    fn rejects_credentials_and_control_characters_before_activating_com() {
        for (host, port) in [
            ("", 3389),
            ("user@host", 3389),
            ("rdp://host", 3389),
            ("host\0.other", 3389),
            ("host\r\n", 3389),
            ("localhost", 0),
        ] {
            assert!(Rdp::connect(HWND::default(), host, port, RECT::default()).is_err());
        }
    }

    #[test]
    #[ignore = "Requires Windows Remote Desktop ActiveX and a desktop session"]
    fn rdp_control_loopback() {
        use std::{
            net::TcpListener,
            time::{Duration, Instant},
        };
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        unsafe {
            OleInitialize(None).unwrap();
            let parent = CreateWindowExW(
                Default::default(),
                w!("Static"),
                None,
                WS_CLIPCHILDREN,
                0,
                0,
                800,
                600,
                None,
                None,
                None,
                None,
            )
            .unwrap();
            let mut bounds = RECT {
                left: 10,
                top: 15,
                right: 760,
                bottom: 555,
            };
            let mut session = Rdp::prepare(parent, "127.0.0.1", port, bounds).unwrap();
            let hwnd = session.window.hwnd;
            let settings = Control(
                IDispatch::try_from(&session.client.get("AdvancedSettings9").unwrap()).unwrap(),
            );
            assert_eq!(
                i32::try_from(&settings.get("RDPPort").unwrap()).unwrap(),
                i32::from(port)
            );
            assert_eq!(
                u32::try_from(&settings.get("AuthenticationLevel").unwrap()).unwrap(),
                2
            );
            assert!(bool::try_from(&settings.get("EnableCredSspSupport").unwrap()).unwrap());
            for name in [
                "RedirectClipboard",
                "RedirectDrives",
                "RedirectDevices",
                "GrabFocusOnConnect",
            ] {
                assert!(!bool::try_from(&settings.get(name).unwrap()).unwrap());
            }
            drop(settings);
            session.focus();
            assert!(session.owns(GetFocus()));
            session.place(None);
            assert!(!session.owns(GetFocus()));
            assert_eq!(GetWindowLongW(hwnd, GWL_STYLE) as u32 & WS_VISIBLE.0, 0);
            bounds.right = 680;
            session.place(Some(bounds));
            let mut rect = RECT::default();
            GetClientRect(hwnd, &mut rect).unwrap();
            assert_eq!(rect.right, 670);
            session
                .client
                .invoke("Connect", DISPATCH_METHOD, None)
                .unwrap();
            let mut accepted = false;
            let start = Instant::now();
            let mut msg = MSG::default();
            while start.elapsed() < Duration::from_secs(5) {
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                // Close the socket immediately, with no server challenge or credentials.
                accepted |= listener.accept().is_ok();
                if accepted && session.finished() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            assert!(accepted);
            assert_eq!(session.status(), text("Отключено", "Disconnected"));
            drop(session);
            assert!(!IsWindow(Some(hwnd)).as_bool());
            DestroyWindow(parent).unwrap();
            OleUninitialize();
        }
    }
}
