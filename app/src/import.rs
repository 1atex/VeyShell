use crate::profiles::{MAX, Profile};
use veyra_i18n::tr;

mod csv;
mod input;
mod moba;
mod ssh;
#[cfg(test)]
mod tests;

pub use input::read_source;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Moba,
    Termius,
    OpenSsh,
}

const LIMIT: usize = 4 * 1024 * 1024;
fn msg_route() -> &'static str {
    tr!("требуется шлюз или прокси")
}
fn msg_protocol() -> &'static str {
    tr!("поддерживаются только сеансы SSH")
}
fn msg_invalid() -> &'static str {
    tr!("проверьте имя, адрес, логин и длину пути группы")
}

#[derive(Default, Debug)]
pub struct Report {
    pub items: Vec<Profile>,
    pub skipped: usize,
    /// Path hints only, one per profile. No file is opened here.
    pub keys: Vec<Option<String>>,
    pub issues: Vec<String>,
}

impl Report {
    fn skip(&mut self, line: usize, reason: &'static str) {
        self.skipped += 1;
        if self.issues.len() < MAX {
            self.issues.push(tr!(format!("Строка {line} — {reason}")));
        }
    }

    fn add(&mut self, line: usize, p: Profile, key: Option<&str>) {
        if p.port == 0 {
            self.skip(line, tr!("порт должен быть в диапазоне 1–65535"));
        } else if !p.valid()
            || p.user.contains(':')
            || p.host.starts_with('-')
            || (p.host.contains(':') && p.host.parse::<std::net::Ipv6Addr>().is_err())
        {
            self.skip(line, msg_invalid());
        } else if self.items.len() >= MAX {
            self.skip(line, tr!("достигнут лимит в 4096 профилей"));
        } else {
            self.items.push(p);
            self.keys
                .push(key.filter(|k| key_path(k)).map(str::to_owned));
        }
    }
}

fn key_path(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 1024
        && !path.eq_ignore_ascii_case("none")
        && !path.starts_with(['\\', '-'])
        && !path.starts_with("//")
        && !path.starts_with("ssh-")
        && !path.starts_with("ecdsa-")
        && !path.starts_with("PuTTY-User-Key-File-")
        && !path.contains("://")
        && !path.contains("-----")
        && !path.contains(['|', '>', '<', '"', '$', '%', '?', '*', '='])
        && !path
            .chars()
            .any(|c| c.is_control() || matches!(c, '\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
}

fn port(s: &str) -> u16 {
    if s.bytes().all(|b| b.is_ascii_digit()) {
        s.parse().unwrap_or(0)
    } else {
        0
    }
}

fn host(s: &str) -> &str {
    s.strip_prefix('[')
        .and_then(|v| v.strip_suffix(']'))
        .filter(|v| v.parse::<std::net::Ipv6Addr>().is_ok())
        .unwrap_or(s)
}

pub fn parse_source(input: &str, source: Source) -> Result<Report, String> {
    // A single-byte ANSI or UTF-16 file may expand when decoded.
    if input.len() > LIMIT * 3 || input.contains('\0') || input.lines().count() > 65_536 {
        return Err(tr!("Проверьте размер, число строк и кодировку файла").into());
    }
    let input = input.trim_start_matches('\u{feff}');
    match source {
        Source::Moba => moba::parse(input),
        Source::Termius => match csv::delimiter(input) {
            Some(delimiter) => csv::parse(input, delimiter),
            None => ssh::parse(input, "Termius"),
        },
        Source::OpenSsh => ssh::parse(input, "OpenSSH"),
    }
}

#[cfg(test)]
pub fn parse(input: &str) -> Report {
    let source = if input.contains("[Bookmarks") {
        Source::Moba
    } else {
        Source::OpenSsh
    };
    parse_source(input, source).unwrap()
}
