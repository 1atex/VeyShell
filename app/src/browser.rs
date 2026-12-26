use std::{env, path::PathBuf};
use tempfile::TempDir;
use veyra_i18n::tr;
use windows::{
    Win32::{
        Foundation::{CloseHandle, HANDLE, WAIT_TIMEOUT},
        System::{JobObjects::*, Threading::*},
        UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
    },
    core::{HSTRING, PCWSTR, PWSTR, w},
};

pub fn open_local(port: u16) -> Result<(), String> {
    let url = HSTRING::from(format!("http://127.0.0.1:{port}/"));
    let result = unsafe { ShellExecuteW(None, w!("open"), &url, None, None, SW_SHOWNORMAL) };
    if result.0 as usize <= 32 {
        return Err(tr!("Не удалось открыть локальную панель в браузере").into());
    }
    Ok(())
}

pub fn valid_url(url: &str) -> bool {
    if url.is_empty() {
        return true;
    }
    let Some(rest) = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
    else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    valid_authority(authority)
        && !url.contains(['"', '\\'])
        && !url.chars().any(|c| c.is_control() || c.is_whitespace())
        && url.len() <= 2048
}

fn valid_authority(authority: &str) -> bool {
    let valid_port = |port: &str| {
        port.bytes().all(|b| b.is_ascii_digit()) && port.parse::<u16>().is_ok_and(|n| n > 0)
    };
    if let Some(ip) = authority.strip_prefix('[') {
        let Some((ip, suffix)) = ip.split_once(']') else {
            return false;
        };
        return ip.parse::<std::net::Ipv6Addr>().is_ok()
            && (suffix.is_empty() || suffix.strip_prefix(':').is_some_and(valid_port));
    }
    let host = match authority.split_once(':') {
        Some((host, port)) if valid_port(port) => host,
        Some(_) => return false,
        None => authority,
    };
    !host.trim_end_matches('.').is_empty() && !host.contains(['@', '[', ']', '<', '>', '|', '^'])
}

fn browser_path() -> Option<PathBuf> {
    [
        "Google/Chrome/Application/chrome.exe",
        "Microsoft/Edge/Application/msedge.exe",
    ]
    .iter()
    .flat_map(|file| {
        ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"]
            .into_iter()
            .filter_map(env::var_os)
            .map(move |p| PathBuf::from(p).join(file))
    })
    .find(|path| path.is_absolute() && path.is_file())
}

struct Handle(HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

pub struct Window {
    job: Handle,
    process: Handle,
    _profile: TempDir,
}
impl Window {
    pub fn running(&self) -> bool {
        unsafe { WaitForSingleObject(self.process.0, 0) == WAIT_TIMEOUT }
    }
    pub fn start(port: u16, url: &str) -> Result<Self, String> {
        if !valid_url(url) || port == 0 {
            return Err(tr!("Проверьте порт и начальный адрес").into());
        }
        let exe = browser_path().ok_or(tr!("Для отдельного профиля нужен Chrome или Edge"))?;
        let temp = tempfile::Builder::new()
            .prefix("Veyra-browser-")
            .tempdir()
            .map_err(|e| tr!(format!("Не удалось создать временный профиль. {e}")))?;
        let start = if url.is_empty() { "about:blank" } else { url };
        let cmd = format!(
            "\"{}\" \"--user-data-dir={}\" --no-first-run --no-default-browser-check \
            --disable-background-networking --disable-background-mode --disable-extensions \
            --disable-sync --disable-quic --force-webrtc-ip-handling-policy=disable_non_proxied_udp \
            --proxy-server=socks5://127.0.0.1:{port} \"--proxy-bypass-list=<-loopback>\" \
            \"--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1\" --new-window \"{start}\"",
            exe.display(),
            temp.path().display()
        );
        let mut line = cmd.encode_utf16().chain([0]).collect::<Vec<_>>();
        let exe = HSTRING::from(exe.as_os_str());
        Self::spawn(exe, &mut line, temp).map_err(|e| tr!(format!("Ошибка запуска браузера. {e}")))
    }
    fn spawn(exe: HSTRING, line: &mut [u16], profile: TempDir) -> windows::core::Result<Self> {
        // Attach the private profile to the job before the browser can create children.
        unsafe {
            let job = Handle(CreateJobObjectW(None, PCWSTR::null())?);
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            SetInformationJobObject(
                job.0,
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                size_of_val(&limits) as u32,
            )?;
            let startup = STARTUPINFOW {
                cb: size_of::<STARTUPINFOW>() as u32,
                ..Default::default()
            };
            let mut info = PROCESS_INFORMATION::default();
            CreateProcessW(
                &exe,
                Some(PWSTR(line.as_mut_ptr())),
                None,
                None,
                false,
                CREATE_SUSPENDED,
                None,
                None,
                &startup,
                &mut info,
            )?;
            let thread = Handle(info.hThread);
            let process = Handle(info.hProcess);
            if let Err(e) = AssignProcessToJobObject(job.0, process.0) {
                let _ = TerminateProcess(process.0, 1);
                return Err(e);
            }
            if ResumeThread(thread.0) == u32::MAX {
                return Err(windows::core::Error::from_thread());
            }
            Ok(Self {
                job,
                process,
                _profile: profile,
            })
        }
    }
}
impl Drop for Window {
    fn drop(&mut self) {
        unsafe {
            let _ = TerminateJobObject(self.job.0, 0);
            WaitForSingleObject(self.process.0, 300);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_web_urls_as_optional_start_page() {
        for s in [
            "",
            "http://localhost:3000",
            "http://[::1]:8080/",
            "https://[2001:db8::1]/",
            "https://example.test/путь?q=hello%20world",
        ] {
            assert!(valid_url(s));
        }
        for s in [
            "file:///a",
            "https://",
            "http://a/\" --x",
            "http://a\\",
            "https://x:y@site",
            "http://:8080/",
            "http://localhost:0/",
            "http://localhost:+80/",
            "http://localhost:65536/",
            "http://localhost:port/",
            "http://[::1",
            "http://[::1]other/",
            "--flag",
        ] {
            assert!(!valid_url(s));
        }
    }
}
