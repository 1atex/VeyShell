use std::net::{Ipv4Addr, Ipv6Addr};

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

    pub fn port(self) -> u16 {
        match self {
            Self::Rdp => 3389,
            Self::Vnc => 5900,
            Self::Telnet => 23,
            Self::Raw => 80,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LaunchError {
    InvalidHost,
    InvalidPort,
}

pub fn hostname(host: &str) -> Option<&str> {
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

#[cfg(test)]
mod tests {
    use super::*;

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
            assert!(!valid_host(value), "{value}");
        }
        assert!(!valid_host(&"x".repeat(64)));
        assert!(!valid_host(&vec!["x".repeat(63); 4].join(".")));
    }
}
