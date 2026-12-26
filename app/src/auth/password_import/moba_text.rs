use super::{Candidate, HashMap, Profile, Zeroizing, endpoint, port};
use veyra_i18n::tr;

#[derive(Default)]
pub(super) struct Stats {
    pub ignored: usize,
    inferred: usize,
    ambiguous: usize,
    tagged: bool,
}

impl Stats {
    pub fn note(&self) -> String {
        let kind = if self.tagged {
            tr!("только SSH")
        } else {
            tr!("файл без меток протокола")
        };
        tr!(format!(
            "{kind}. Порт по книге: {} · Неоднозначных: {}",
            self.inferred, self.ambiguous
        ))
    }
}

struct Row<'a> {
    user: &'a str,
    host: &'a str,
    port: Option<u16>,
    tagged: bool,
    secret: &'a str,
}

fn split_label(label: &str) -> Option<(&str, Option<&str>)> {
    if let Some((left, right)) = label.strip_suffix(')').and_then(|s| s.split_once('(')) {
        return if left.contains('@') {
            Some((left.trim_end(), Some(right)))
        } else {
            Some((right, Some(left.trim_end())))
        };
    }
    let (login, _) = label.rsplit_once('@')?;
    if let Some((tag, _)) = login.split_once(':') {
        return Some((&label[tag.len() + 1..], Some(tag)));
    }
    Some((label, None))
}

fn parse(line: &str) -> Option<Row<'_>> {
    let (label, secret) = line.split_once(" = ")?;
    let (account, tag) = split_label(label.trim())?;
    if account.contains(['(', ')', '=', ',', ';', '/', '\\', '"'])
        || account.contains(char::is_whitespace)
    {
        return None;
    }
    let (user, address) = account.rsplit_once('@')?;
    if user.is_empty() || user.contains(':') || address.is_empty() {
        return None;
    }
    let mut number = None;
    if let Some(label) = tag {
        if !label.get(..3)?.eq_ignore_ascii_case("ssh") {
            return None;
        }
        let suffix = label[3..].trim_start();
        if !suffix.is_empty() {
            number = Some(port(suffix)?);
        }
    }
    let (host, tail) = if let Some(ip) = address.strip_prefix('[') {
        let (host, tail) = ip.split_once(']')?;
        host.parse::<std::net::Ipv6Addr>().ok()?;
        (host, tail)
    } else if address.parse::<std::net::Ipv6Addr>().is_ok() {
        (address, "")
    } else {
        address.split_at(address.find(':').unwrap_or(address.len()))
    };
    if !tail.is_empty() {
        let explicit = port(tail.strip_prefix(':')?)?;
        if number.is_some_and(|n| n != explicit) {
            return None;
        }
        number = Some(explicit);
    }
    if host.is_empty() || number == Some(0) {
        return None;
    }
    Some(Row {
        user,
        host,
        port: number,
        tagged: tag.is_some(),
        secret,
    })
}

pub(super) fn recognizes(text: &str) -> bool {
    text.lines()
        .find(|line| !line.trim().is_empty())
        .and_then(|line| line.split_once(" = "))
        .is_some_and(|(label, _)| {
            label.contains('@') && !label.contains([',', ';', '\t', '"', '='])
        })
}

pub(super) fn load(
    text: &str,
    book: &[Profile],
    index: &HashMap<String, usize>,
    matches: &mut [Candidate],
) -> Result<Stats, String> {
    let mut stats = Stats::default();
    for (i, line) in text.lines().enumerate() {
        if i >= 65_536 {
            return Err(tr!("Слишком много строк TXT").into());
        }
        if line.trim().is_empty() {
            continue;
        }
        let Some((label, _)) = line.split_once(" = ") else {
            return Err(tr!(format!(
                "Строка {} не похожа на экспорт MobaXterm. Проверьте разделители и переносы строк.",
                i + 1
            )));
        };
        if label.contains(['(', ')'])
            || label
                .split_once('@')
                .is_some_and(|(login, _)| login.contains(':'))
        {
            stats.tagged = true;
        }
    }
    // A folder filter must never turn two possible ports into one.
    let mut ports = HashMap::new();
    for p in book {
        ports
            .entry(endpoint(&p.user, &p.host, 0))
            .and_modify(|n| {
                if *n != p.port {
                    *n = 0
                }
            })
            .or_insert(p.port);
    }
    for line in text.lines().filter(|s| !s.trim().is_empty()) {
        let Some(row) = parse(line) else {
            stats.ignored += 1;
            continue;
        };
        if stats.tagged && !row.tagged {
            stats.ignored += 1;
            continue;
        }
        let number = match row.port {
            Some(n) => n,
            None => match ports.get(&endpoint(row.user, row.host, 0)) {
                Some(0) => {
                    stats.ambiguous += 1;
                    stats.ignored += 1;
                    continue;
                }
                None => {
                    stats.ignored += 1;
                    continue;
                }
                Some(&n) => n,
            },
        };
        let Some(&i) = index.get(&endpoint(row.user, row.host, number)) else {
            stats.ignored += 1;
            continue;
        };
        if row.port.is_none() {
            stats.inferred += 1;
        }
        matches[i].add(Zeroizing::new(row.secret.to_owned()), &mut stats.ignored);
    }
    Ok(stats)
}

#[cfg(test)]
mod tests {
    use super::super::{
        PasswordImport,
        batch::{Outcome, sample},
    };
    #[test]
    fn txt_bulk_preserves_secret_and_prefers_ssh_entries() {
        use std::fmt::Write;
        let mut txt = String::new();
        let mut profiles = Vec::new();
        for n in 0..300u16 {
            let mut profile = sample(&format!("db{n}.invalid"));
            profile.port = 30200 + n;
            writeln!(txt, "Test@{} = obsolete\r", profile.host).unwrap();
            writeln!(
                txt,
                "SSH{}(Test@{}) =  value = {n} \r",
                profile.port, profile.host
            )
            .unwrap();
            profiles.push(profile);
        }
        let preview = PasswordImport::parse(&profiles, &txt).unwrap();
        assert_eq!(preview.ignored, 300);
        assert!(!preview.summary().contains("value"));
        let report = preview.apply_with(|p, s| {
            assert_eq!(s, format!(" value = {} ", p.port - 30200));
            Ok(Outcome::Saved)
        });
        assert_eq!(report.saved, 300);
    }

    #[test]
    fn explicit_ports_separate_accounts_even_with_same_host() {
        let a = sample("a.invalid");
        let mut b = a.clone();
        b.port = 2222;
        let rows = "Test@a.invalid(ssh22) = first\nssh2222:Test@a.invalid = second\nTest@a.invalid (ftp21) = ignore\nssh22(test@a.invalid) = ignore\nssh22(Test@a.invalid:2222) = ignore";
        let preview = PasswordImport::parse(&[a, b], rows).unwrap();
        assert_eq!(preview.ignored, 3);
        assert_eq!(preview.accounts.len(), 2);
        assert_eq!(&*preview.accounts[0].1, "first");
        assert_eq!(&*preview.accounts[1].1, "second");
    }

    #[test]
    fn no_port_requires_unique_account_in_whole_book() {
        let a = sample("a.invalid");
        let mut b = a.clone();
        b.port = 2222;
        let profiles = [a, b];
        let txt = "Test@a.invalid = example";
        assert!(PasswordImport::parse_book(&profiles[1..], &profiles, txt).is_err());
        let preview = PasswordImport::parse(&profiles[1..], txt).unwrap();
        assert_eq!(preview.accounts[0].0.port, 2222);
        assert!(preview.summary().contains("без меток"));
    }

    #[test]
    fn malformed_conflicting_and_non_ssh_rows_are_never_applied() {
        for txt in [
            "[Passwords]\nssh22:Test@a.invalid=example",
            "Test@a.invalid = example\ncontinuation",
            "ssh22(Test@a.invalid) = example\nTest@a.invalid (SSH22) = differing",
            "rdp3389(Test@a.invalid) = example\nTest@a.invalid = example",
            "SSH22(Test@a.invalid) = ",
        ] {
            let err = PasswordImport::parse(&[sample("a.invalid")], txt)
                .err()
                .unwrap();
            assert!(!err.contains("example"));
        }
    }
}
