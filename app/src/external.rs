use std::{
    ffi::OsString,
    net::{Ipv4Addr, Ipv6Addr},
    os::windows::ffi::OsStringExt,
    path::PathBuf,
    process::{Command, Stdio},
};
use windows::{
    Win32::{
        System::Com::CoTaskMemFree,
        UI::Shell::{
            FOLDERID_ProgramFiles, FOLDERID_ProgramFilesX86, FOLDERID_System, KF_FLAG_DEFAULT,
            SHGetKnownFolderPath,
        },
    },
    core::GUID,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Protocol {
    Rdp,
    Vnc,
    Telnet,
    Raw,
}

impl Protocol {
    pub fn label(self) -> &'static str {
        match self {
            Self::Rdp => "RDP",
            Self::Vnc => "VNC",
            Self::Telnet => "Telnet",
            Self::Raw => "Raw TCP",
        }
    }

    pub fn client(self) -> &'static str {
        match self {
            Self::Rdp => "mstsc",
            Self::Vnc => "TigerVNC",
            Self::Telnet | Self::Raw => "PuTTY",
        }
    }

    pub fn port(self) -> u16 {
        match self {
            Self::Rdp => 3389,
            Self::Vnc => 5900,
            Self::Telnet => 23,
            Self::Raw => 80,
        }
    }

    fn executable(self) -> Option<PathBuf> {
        let relative = match self {
            Self::Rdp => {
                let path = known_folder(FOLDERID_System)?.join("mstsc.exe");
                return path.is_file().then_some(path);
            }
            Self::Vnc => r"TigerVNC\vncviewer.exe",
            Self::Telnet | Self::Raw => r"PuTTY\putty.exe",
        };
        [FOLDERID_ProgramFiles, FOLDERID_ProgramFilesX86]
            .into_iter()
            .filter_map(known_folder)
            .map(|dir| dir.join(relative))
            .find(|path| path.is_file())
    }
}

// Never resolve executables via PATH, the working directory or a profile field.
fn known_folder(id: GUID) -> Option<PathBuf> {
    let path = unsafe {
        let value = SHGetKnownFolderPath(&id, KF_FLAG_DEFAULT, None).ok()?;
        let path = OsString::from_wide(value.as_wide());
        CoTaskMemFree(Some(value.0.cast()));
        PathBuf::from(path)
    };
    path.is_absolute().then_some(path)
}

pub fn available(protocol: Protocol) -> bool {
    protocol.executable().is_some()
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LaunchError {
    InvalidHost,
    InvalidPort,
    NotInstalled,
    StartFailed,
}

fn hostname(host: &str) -> Option<&str> {
    if host.is_empty() || host.len() > 253 {
        return None;
    }
    if let Some(ip) = host.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        return ip.parse::<Ipv6Addr>().is_ok().then_some(ip);
    }
    if host.contains(':') {
        return host.parse::<Ipv6Addr>().is_ok().then_some(host);
    }
    // Reject legacy numeric IPv4 shorthand and invalid IPs instead of treating them as DNS.
    if host.split('.').all(|label| {
        label.bytes().all(|c| c.is_ascii_digit())
            || label
                .strip_prefix("0x")
                .or_else(|| label.strip_prefix("0X"))
                .is_some_and(|s| s.bytes().all(|c| c.is_ascii_hexdigit()))
    }) {
        return host.parse::<Ipv4Addr>().is_ok().then_some(host);
    }
    host.split('.')
        .all(|label| {
            (1..=63).contains(&label.len())
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-')
        })
        .then_some(host)
}

pub fn valid_host(host: &str) -> bool {
    hostname(host).is_some()
}

fn arguments(protocol: Protocol, host: &str, port: u16) -> Result<Vec<String>, LaunchError> {
    let host = hostname(host).ok_or(LaunchError::InvalidHost)?;
    if port == 0 {
        return Err(LaunchError::InvalidPort);
    }
    let authority = || {
        if host.contains(':') {
            format!("[{host}]")
        } else {
            host.to_owned()
        }
    };
    Ok(match protocol {
        Protocol::Rdp => vec![
            format!("/v:{}:{port}", authority()),
            "/prompt".into(),
            "/public".into(),
        ],
        Protocol::Vnc => vec![
            "-Shared".into(),
            "-SendClipboard=0".into(),
            "-AcceptClipboard=0".into(),
            format!("{}::{port}", authority()),
        ],
        Protocol::Telnet | Protocol::Raw => {
            let mode = if protocol == Protocol::Telnet {
                "-telnet"
            } else {
                "-raw"
            };
            vec![mode.into(), "-P".into(), port.to_string(), host.into()]
        }
    })
}

pub fn launch(protocol: Protocol, host: &str, port: u16) -> Result<(), LaunchError> {
    let args = arguments(protocol, host, port)?;
    let exe = protocol.executable().ok_or(LaunchError::NotInstalled)?;
    let mut command = Command::new(&exe);
    command
        .current_dir(exe.parent().ok_or(LaunchError::NotInstalled)?)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .env_clear();
    // In particular, TigerVNC accepts credentials from VNC_USERNAME and VNC_PASSWORD.
    for key in [
        "SystemRoot",
        "windir",
        "TEMP",
        "TMP",
        "USERPROFILE",
        "APPDATA",
        "LOCALAPPDATA",
        "ProgramData",
    ] {
        if let Some(value) = std::env::var_os(key) {
            command.env(key, value);
        }
    }
    command
        .spawn()
        .map(|_| ())
        .map_err(|_| LaunchError::StartFailed)
}

#[cfg(test)]
mod tests {
    use super::{LaunchError::*, Protocol::*, *};

    #[test]
    fn accepts_only_plain_network_hosts() {
        for value in [
            "localhost",
            "db-01.example",
            "10.0.0.1",
            "::1",
            "[2001:db8::1]",
        ] {
            assert!(valid_host(value), "{value}");
        }
        for value in [
            "",
            "-load",
            "/admin",
            "@session",
            "a;cmd",
            "a --flag",
            "a\nb",
            "a\0b",
            "a\"b",
            "a&b",
            "a@b",
            "a#b",
            "a/b",
            r"a\b",
            "a=1",
            "a-",
            "a..b",
            "a.-b",
            "a.b-",
            "a:99",
            "telnet://a",
            "[::1]:99",
            "[host]",
            "::1%2",
            "1.2.3.400",
            "0x7f000001",
            "127.1",
            "127.0.0.01",
            "xyz::123",
        ] {
            assert_eq!(arguments(Telnet, value, 23), Err(InvalidHost), "{value}");
        }
        assert!(!valid_host(&"x".repeat(64)));
        assert!(!valid_host(&vec!["x".repeat(63); 4].join(".")));
        assert_eq!(arguments(Rdp, "localhost", 0), Err(InvalidPort));
    }

    #[test]
    fn targets_are_unambiguous_with_explicit_ports() {
        assert_eq!(
            arguments(Rdp, "2001:db8::1", 3389).unwrap(),
            ["/v:[2001:db8::1]:3389", "/prompt", "/public"]
        );
        assert_eq!(
            arguments(Vnc, "[::1]", 5901).unwrap(),
            [
                "-Shared",
                "-SendClipboard=0",
                "-AcceptClipboard=0",
                "[::1]::5901"
            ]
        );
        assert_eq!(
            arguments(Telnet, "router.lan", 2323).unwrap(),
            ["-telnet", "-P", "2323", "router.lan"]
        );
        assert_eq!(
            arguments(Raw, "[::1]", 65535).unwrap(),
            ["-raw", "-P", "65535", "::1"]
        );
    }
}
