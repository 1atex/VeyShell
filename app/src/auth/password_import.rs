use veyra_i18n::tr;
mod moba_text;

use super::{BatchReport, batch, endpoint, vault};
use crate::profiles::Profile;
use std::{collections::HashMap, fs::File, io::Read, path::Path};
use zeroize::Zeroizing;

const LIMIT: usize = 4 * 1024 * 1024;
fn msg_format() -> &'static str {
    tr!("Проверьте кавычки и количество столбцов в таблице паролей.")
}
fn msg_header() -> &'static str {
    tr!(
        "В MobaXterm откройте Settings → Configuration → MobaXterm passwords management → Passwords → Export to file. Выберите полученный TXT, не INI. Также подходят CSV и TSV с host,port,user,password или ssh://."
    )
}

pub struct PasswordImport {
    report: BatchReport,
    accounts: Vec<(Profile, Zeroizing<String>)>,
    ignored: usize,
    conflicts: usize,
    source: Option<moba_text::Stats>,
}

enum Candidate {
    Missing,
    Found(Zeroizing<String>),
    Conflict,
}

impl PasswordImport {
    pub fn template(profiles: &[Profile]) -> Result<String, String> {
        use std::fmt::Write;
        let selected = BatchReport::default().select(profiles)?;
        if selected.is_empty() {
            return Err(tr!("Сначала заполните логины.").into());
        }
        let mut text = String::from("\u{feff}host,port,user,password\r\n");
        for p in selected {
            if p.host.starts_with('-')
                || p.user
                    .starts_with(['=', '+', '-', '@', '＝', '＋', '－', '＠', '\u{feff}'])
            {
                return Err(tr!(
                    "Исключите из выбора адреса и логины, которые могут стать формулами в таблице."
                )
                .into());
            }
            write!(
                text,
                "{},{},\"{}\",\r\n",
                p.host,
                p.port,
                p.user.replace('"', "\"\"")
            )
            .unwrap();
        }
        Ok(text)
    }

    pub fn read(profiles: &[Profile], book: &[Profile], path: &Path) -> Result<Self, String> {
        let file = File::open(path).map_err(|_| tr!("Не удалось открыть таблицу паролей"))?;
        let size = file
            .metadata()
            .ok()
            .filter(|m| m.is_file() && m.len() <= LIMIT as u64)
            .ok_or(tr!("Выберите файл до 4 МиБ"))?
            .len() as usize;
        let mut bytes = Zeroizing::new(Vec::with_capacity(size + 1));
        file.take((size + 1) as u64)
            .read_to_end(&mut bytes)
            .map_err(|_| tr!("Не удалось прочитать таблицу паролей"))?;
        if bytes.len() != size {
            return Err(tr!("Размер файла изменился, повторите импорт.").into());
        }
        let encoding = tr!("Сохраните таблицу в UTF-8 или UTF-16LE с BOM");
        if let Some(raw) = bytes.strip_prefix(&[0xff, 0xfe]) {
            if raw.len() % 2 != 0 {
                return Err(encoding.into());
            }
            let units = raw
                .chunks_exact(2)
                .map(|p| u16::from_le_bytes([p[0], p[1]]));
            let mut text = Zeroizing::new(String::with_capacity(raw.len() / 2 * 3));
            for ch in char::decode_utf16(units) {
                text.push(ch.map_err(|_| encoding)?);
            }
            return Self::parse_book(profiles, book, &text);
        }
        let text = std::str::from_utf8(&bytes).map_err(|_| encoding)?;
        Self::parse_book(
            profiles,
            book,
            text.strip_prefix('\u{feff}').unwrap_or(text),
        )
    }

    #[cfg(test)]
    fn parse(profiles: &[Profile], text: &str) -> Result<Self, String> {
        Self::parse_book(profiles, profiles, text)
    }

    fn parse_book(profiles: &[Profile], book: &[Profile], mut text: &str) -> Result<Self, String> {
        if text.contains('\0') {
            return Err(msg_format().into());
        }
        let mut report = BatchReport::default();
        let selected = report.select(profiles)?;
        let index: HashMap<_, _> = selected
            .iter()
            .enumerate()
            .map(|(i, p)| (endpoint(&p.user, &p.host, p.port), i))
            .collect();
        let mut matches: Vec<_> = selected.iter().map(|_| Candidate::Missing).collect();
        if moba_text::recognizes(text) {
            let stats = moba_text::load(text, book, &index, &mut matches)?;
            return Self::finish(report, selected, matches, stats.ignored, Some(stats));
        }
        let (separator, width, columns) = Columns::detect(&mut text)?;
        let mut ignored = 0;
        let mut count = 0;
        while !text.is_empty() {
            count += 1;
            if count > 65_536 {
                return Err(tr!("Слишком много строк CSV").into());
            }
            let row = record(&mut text, separator)?;
            if row.len() == 1 && row[0].is_empty() {
                continue;
            }
            if row.len() != width {
                return Err(msg_format().into());
            }
            if columns
                .protocol
                .is_some_and(|i| !row[i].trim().eq_ignore_ascii_case("ssh"))
            {
                ignored += 1;
                continue;
            }
            let user = match columns.user {
                Some(i) => decode(row[i]),
                None => {
                    let Some((name, _)) = row[columns.host]
                        .strip_prefix("ssh://")
                        .and_then(|s| s.split_once('@'))
                    else {
                        ignored += 1;
                        continue;
                    };
                    Zeroizing::new(name.to_owned())
                }
            };
            let Some(i) = columns
                .address(&row, &user)
                .and_then(|(host, port)| index.get(&endpoint(&user, host, port)))
            else {
                ignored += 1;
                continue;
            };
            let password = decode(row[columns.password]);
            matches[*i].add(password, &mut ignored);
        }
        Self::finish(report, selected, matches, ignored, None)
    }

    fn finish(
        report: BatchReport,
        selected: Vec<&Profile>,
        matches: Vec<Candidate>,
        ignored: usize,
        source: Option<moba_text::Stats>,
    ) -> Result<Self, String> {
        let mut accounts = Vec::new();
        let mut conflicts = 0;
        for (profile, candidate) in selected.into_iter().zip(matches) {
            match candidate {
                Candidate::Missing => {}
                Candidate::Conflict => conflicts += 1,
                Candidate::Found(secret) => accounts.push((profile.clone(), secret)),
            }
        }
        if accounts.is_empty() {
            if let Some(stats) = source {
                return Err(tr!(format!(
                    "MobaXterm · нет совпадений. {}\nПропущено строк: {ignored} · Конфликтов: {conflicts}. Проверьте логины, порты и фильтры.",
                    stats.note()
                )));
            }
            return Err(tr!(format!(
                "Нет подходящих паролей для выбранных профилей.\nПропущено строк: {ignored}   ·   Конфликтов или неверных паролей: {conflicts}"
            )));
        }
        Ok(Self {
            report,
            accounts,
            ignored,
            conflicts,
            source,
        })
    }

    pub fn summary(&self) -> String {
        let mut text = tr!(format!(
            "Совпадений по логину, адресу и порту: {}\nЛишних или повторных строк: {}\nКонфликтов или неверных паролей: {}\n",
            self.accounts.len(),
            self.ignored,
            self.conflicts
        ));
        if let Some(stats) = &self.source {
            text = format!("MobaXterm · {}\n{text}", stats.note());
        }
        for (p, _) in self.accounts.iter().take(7) {
            text.push('\n');
            text.push_str(&p.endpoint());
        }
        if self.accounts.len() > 7 {
            text.push_str(&tr!(format!("\n… и ещё {}", self.accounts.len() - 7)));
        }
        text
    }

    pub fn apply(self) -> Result<BatchReport, String> {
        Ok(self.apply_with(batch::store))
    }

    fn apply_with(
        self,
        store: impl FnMut(&Profile, &str) -> Result<batch::Outcome, String>,
    ) -> BatchReport {
        self.report
            .apply(self.accounts.iter().map(|(p, s)| (p, s.as_str())), store)
    }
}

impl Candidate {
    fn add(&mut self, password: Zeroizing<String>, ignored: &mut usize) {
        match self {
            Self::Missing if vault::validate(&password).is_ok() => *self = Self::Found(password),
            Self::Found(old) if *old == password => *ignored += 1,
            _ => *self = Self::Conflict,
        }
    }
}

struct Columns {
    host: usize,
    port: Option<usize>,
    user: Option<usize>,
    protocol: Option<usize>,
    password: usize,
}

impl Columns {
    fn detect(text: &mut &str) -> Result<(char, usize, Self), String> {
        if text.starts_with("ssh://") {
            return Ok((
                '\t',
                2,
                Self {
                    host: 0,
                    port: None,
                    user: None,
                    protocol: None,
                    password: 1,
                },
            ));
        }
        let mut found = None;
        for sep in [',', ';', '\t'] {
            let mut rest = *text;
            if let Ok(header) = record(&mut rest, sep)
                && let Ok(columns) = Self::parse(&header)
            {
                if found.is_some() {
                    return Err(msg_header().into());
                }
                found = Some((rest, sep, header.len(), columns));
            }
        }
        let (rest, sep, width, columns) = found.ok_or(msg_header())?;
        *text = rest;
        Ok((sep, width, columns))
    }

    fn parse(fields: &[&str]) -> Result<Self, String> {
        let find = |name: &str| {
            fields
                .iter()
                .position(|v| v.trim().eq_ignore_ascii_case(name))
        };
        for (i, field) in fields.iter().enumerate() {
            if find(field.trim()) != Some(i) {
                return Err(msg_header().into());
            }
        }
        let unique = |names: &[&str]| -> Result<Option<usize>, String> {
            let mut candidates = names.iter().filter_map(|s| find(s));
            let first = candidates.next();
            if candidates.next().is_some() {
                return Err(msg_header().into());
            }
            Ok(first)
        };
        let direct = unique(&["address", "hostname", "host", "ip", "remote host"])?;
        let protocol = unique(&["protocol", "session type"])?;
        if fields.len() == 2
            && let (Some(host), Some(password)) =
                (unique(&["account", "session", "url"])?, find("password"))
        {
            return Ok(Self {
                host,
                port: None,
                user: None,
                protocol,
                password,
            });
        }
        if let Some(host) = direct {
            if [
                "url",
                "website",
                "login_uri",
                "login_username",
                "login_password",
            ]
            .iter()
            .any(|name| find(name).is_some())
            {
                return Err(msg_header().into());
            }
            return Ok(Self {
                host,
                port: Some(unique(&["port", "ssh port", "sshport"])?.ok_or(msg_header())?),
                user: Some(unique(&["user", "username", "login"])?.ok_or(msg_header())?),
                protocol,
                password: find("password").ok_or(msg_header())?,
            });
        }
        match (
            find("host"),
            find("port"),
            find("user"),
            find("password"),
            find("login_uri"),
            find("login_username"),
            find("login_password"),
            find("url"),
            find("website"),
            find("username"),
        ) {
            (None, None, None, None, Some(host), Some(user), Some(password), None, None, None)
            | (None, None, None, Some(password), None, None, None, Some(host), None, Some(user))
            | (None, None, None, Some(password), None, None, None, None, Some(host), Some(user)) => {
                Ok(Self {
                    host,
                    port: None,
                    user: Some(user),
                    protocol,
                    password,
                })
            }
            _ => Err(msg_header().into()),
        }
    }

    fn address<'a>(&self, row: &[&'a str], user: &str) -> Option<(&'a str, u16)> {
        let value = row[self.host];
        if let Some(i) = self.port {
            return Some((value, port(row[i])?));
        }
        let uri = value.strip_prefix("ssh://")?;
        let authority = uri.strip_suffix('/').unwrap_or(uri);
        let address = match authority.split_once('@') {
            Some((name, host)) if name == user && !name.contains([':', '/', '?', '#']) => host,
            Some(_) => return None,
            None => authority,
        };
        if let Some(ip) = address.strip_prefix('[') {
            let (host, tail) = ip.split_once(']')?;
            host.parse::<std::net::Ipv6Addr>().ok()?;
            return Some((
                host,
                if tail.is_empty() {
                    22
                } else {
                    port(tail.strip_prefix(':')?)?
                },
            ));
        }
        match address.split_once(':') {
            None => Some((address, 22)),
            Some((host, number)) => Some((host, port(number)?)),
        }
    }
}

fn port(s: &str) -> Option<u16> {
    s.bytes()
        .all(|b| b.is_ascii_digit())
        .then(|| s.parse().ok())
        .flatten()
}

// Keep fields borrowed from the zeroized input. Only decode selected values.
fn record<'a>(input: &mut &'a str, separator: char) -> Result<Vec<&'a str>, String> {
    let mut fields = Vec::new();
    loop {
        if fields.len() == 128 {
            return Err(msg_format().into());
        }
        if let Some(quoted) = input.strip_prefix('"') {
            let mut end = 0;
            loop {
                end += quoted[end..].find('"').ok_or(msg_format())?;
                if !quoted[end + 1..].starts_with('"') {
                    break;
                }
                end += 2;
            }
            fields.push(&quoted[..end]);
            *input = &quoted[end + 1..];
        } else {
            let end = input
                .find([separator, '\r', '\n', '"'])
                .unwrap_or(input.len());
            fields.push(&input[..end]);
            *input = &input[end..];
        }
        match input.as_bytes().first() {
            Some(&b) if b == separator as u8 => *input = &input[1..],
            Some(b'\r' | b'\n') => {
                *input = &input[if input.starts_with("\r\n") { 2 } else { 1 }..];
                break;
            }
            None => break,
            _ => return Err(msg_format().into()),
        }
    }
    Ok(fields)
}

fn decode(raw: &str) -> Zeroizing<String> {
    let mut value = Zeroizing::new(String::with_capacity(raw.len()));
    for (i, part) in raw.split("\"\"").enumerate() {
        if i > 0 {
            value.push('"');
        }
        value.push_str(part);
    }
    value
}

#[cfg(test)]
mod tests {
    use super::*;
    use batch::{Outcome, sample};

    #[test]
    fn termius_columns_match_only_explicit_endpoints() {
        let csv = "Label,Address,SSH Port,Username,Password\nweb,one.invalid,22,Test,test123\n";
        let result = PasswordImport::parse(&[sample("one.invalid")], csv).unwrap();
        assert_eq!(result.accounts.len(), 1);
        assert!(Columns::parse(&["address", "host", "port", "username", "password"]).is_err());
    }
    #[test]
    fn preview_freezes_exact_matches_and_preserves_quoted_secrets() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let csv = concat!(
            "\u{feff}\"password\",user,port,host,notes\r\n",
            "\"  тест,\"\"A\"\"\nB  \",Test,22,ONE.invalid,\"two\r\nlines\"\r\n",
            "second,Test,2222,two.invalid,\r\n",
            "second,Test,2222,two.invalid,\r\n",
            "unselected,Test,22,other.invalid,\r\n",
            "username,test,22,one.invalid,\r\n",
            "port,Test,22,two.invalid,\r\n",
        );
        std::fs::write(file.path(), csv).unwrap();
        let profiles = [
            sample("one.invalid"),
            sample("ONE.invalid"),
            Profile {
                port: 2222,
                ..sample("two.invalid")
            },
        ];
        let preview = PasswordImport::read(&profiles, &profiles, file.path()).unwrap();
        std::fs::write(file.path(), "changed").unwrap();
        let summary = preview.summary();
        assert!(summary.contains("Test@one.invalid:22"));
        assert!(summary.contains("Test@two.invalid:2222"));
        assert!(!summary.contains("other.invalid"));
        assert!(!summary.contains("тест") && !summary.contains("second"));
        assert_eq!(preview.ignored, 4);
        let report = preview.apply_with(|p, s| {
            match p.host.as_str() {
                "one.invalid" => assert_eq!(s, "  тест,\"A\"\nB  "),
                "two.invalid" => assert_eq!(s, "second"),
                _ => panic!("unexpected account"),
            }
            Ok(Outcome::Saved)
        });
        assert_eq!((report.saved, report.duplicates), (2, 1));
    }

    #[test]
    fn no_guessing_among_conflicts_or_invalid_passwords() {
        let csv = format!(
            concat!(
                "host,port,user,password\n",
                "bad.invalid,22,Test,first\n",
                "BAD.invalid,22,Test,second\n",
                "bad.invalid,22,Test,first\n",
                "empty.invalid,22,Test,\n",
                "empty.invalid,22,Test,third\n",
                "large.invalid,22,Test,{}\n",
                "ok.invalid,22,Test,ok"
            ),
            "x".repeat(4096)
        );
        let profiles = [
            "bad.invalid",
            "empty.invalid",
            "large.invalid",
            "ok.invalid",
        ]
        .map(sample);
        let preview = PasswordImport::parse(&profiles, &csv).unwrap();
        assert_eq!(preview.conflicts, 3);
        assert_eq!(preview.accounts.len(), 1);
        assert_eq!(preview.accounts[0].0.host, "ok.invalid");
        assert!(PasswordImport::parse(&profiles[..3], &csv).is_err());
    }

    #[test]
    fn file_and_parser_limits_reject_oversized_or_non_utf8_exports() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let profiles = [sample("a.invalid")];
        file.as_file().set_len((LIMIT + 1) as u64).unwrap();
        assert!(PasswordImport::read(&profiles, &profiles, file.path()).is_err());
        std::fs::write(file.path(), b"\xff\xfe").unwrap();
        assert!(PasswordImport::read(&profiles, &profiles, file.path()).is_err());
        let mut csv = String::from("host,port,user,password\na.invalid,22,Test,ok\n");
        csv.push_str(&"\n".repeat(65_536));
        assert!(PasswordImport::parse(&profiles, &csv).is_err());
        assert!(record(&mut ",".repeat(128).as_str(), ',').is_err());
    }

    #[test]
    fn bitwarden_only_explicit_unambiguous_ssh_uris() {
        let csv = concat!(
            "name,login_uri,login_username,login_password,login_totp\n",
            "ok,ssh://Test@a.invalid/,Test,a,\n",
            "v6,ssh://[::1]:2200,Test,v6,\n",
            "web,https://a.invalid,Test,web,\n",
            "user,ssh://other@a.invalid,Test,wrong,\n",
            "multiple,\"ssh://a.invalid,ssh://other.invalid\",Test,wrong,\n",
            "ambiguous,ssh://a.invalid/path,Test,wrong,\n",
            "password,ssh://Test:x@a.invalid,Test,wrong,\n",
            "port,ssh://a.invalid:+22,Test,wrong,\n",
            "raw,a.invalid,Test,wrong,\n",
        );
        let profiles = [
            sample("a.invalid"),
            Profile {
                port: 2200,
                ..sample("::1")
            },
        ];
        let preview = PasswordImport::parse(&profiles, csv).unwrap();
        assert_eq!(preview.accounts.len(), 2);
        assert_eq!(preview.ignored, 7);
        assert_eq!(preview.accounts[0].1.as_str(), "a");
        assert_eq!(preview.accounts[1].1.as_str(), "v6");
    }

    #[test]
    fn keepassxc_and_onepassword_require_unambiguous_ssh_uris() {
        let profiles = [sample("one.invalid")];
        for header in [
            "\"Title\",\"Username\",\"Password\",\"URL\",\"Notes\"",
            "Title,Username,Password,Website,Notes",
        ] {
            let csv = format!(
                "{header}\nssh,Test,\"p,ass\",ssh://Test@ONE.invalid/,note\nweb,Test,other,https://one.invalid/,note\nraw,Test,other,one.invalid,note\nother,Test,other,ssh://wrong@one.invalid,note\n"
            );
            let preview = PasswordImport::parse(&profiles, &csv).unwrap();
            assert_eq!(preview.ignored, 3);
            assert_eq!(preview.accounts.len(), 1);
            assert_eq!(preview.accounts[0].1.as_str(), "p,ass");
        }
        for header in [
            "Username,Password,URL,Website",
            "Username,Password,URL,login_uri,login_username,login_password",
            "Username,Password,Host,Port,User,URL",
        ] {
            assert!(Columns::parse(&header.split(',').collect::<Vec<_>>()).is_err());
        }
    }

    #[test]
    fn malformed_exports_fail_closed_without_echoing_input() {
        for csv in [
            "host,user,password\na.invalid,Test,fixture",
            "host,port,user,password,Password\na.invalid,22,Test,ok,fixture",
            "host,port,user,password\na.invalid,22,Test,ok\nb.invalid,22,Test,\"fixture",
            "host,port,user,password\na.invalid,22,Test,\"ok\"fixture",
            "host,port,user,password\na.invalid,22,Test,ok\"fixture",
            "host,port,user,password\na.invalid,22,Test,ok\0fixture",
            "host,port,user,password\na.invalid,22,Test,ok,fixture",
        ] {
            let err = PasswordImport::parse(&[sample("a.invalid")], csv)
                .err()
                .unwrap();
            assert!(!err.contains("fixture"));
        }
    }

    #[test]
    fn empty_template_roundtrips_three_hundred_selected_profiles() {
        let mut profiles: Vec<_> = (0..300)
            .map(|i| Profile {
                user: format!("Тест,\"{i}\""),
                name: "DoNotExport".into(),
                ..sample(&format!("{i}.invalid"))
            })
            .collect();
        profiles.push(profiles[0].clone());
        profiles.push(Profile {
            user: String::new(),
            ..sample("empty.invalid")
        });
        let template = PasswordImport::template(&profiles).unwrap();
        assert_eq!(template.lines().count(), 301);
        assert!(template.lines().skip(1).all(|s| s.ends_with(',')));
        assert!(
            !template.contains("DoNotExport")
                && !template.contains("Fixtures")
                && !template.contains("empty.invalid")
        );
        let file = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(file.path(), template.replace(",\r\n", ",fixture\r\n")).unwrap();
        let preview = PasswordImport::read(&profiles, &profiles, file.path()).unwrap();
        assert_eq!(preview.accounts.len(), 300);
        assert_eq!(
            (preview.report.duplicates, preview.report.missing_user),
            (1, 1)
        );
        assert!(
            preview
                .accounts
                .iter()
                .all(|(_, pw)| pw.as_str() == "fixture")
        );
    }

    #[test]
    fn no_spreadsheet_formulas_or_blank_logins_in_template() {
        for user in ["", "=1+2", "@sum", "+5", "-test"] {
            let p = Profile {
                user: user.into(),
                ..sample("one.invalid")
            };
            assert!(PasswordImport::template(&[p]).is_err());
        }
    }

    #[test]
    fn windows_exports_match_only_selected_ssh_accounts() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let profiles = [sample("one.invalid")];
        for separator in [",", ";", "\t"] {
            let table = concat!(
                "\u{feff}Session type;Remote Host;Username;Port;Password\r\n",
                "ssh;ONE.invalid;Test;22;\"  тест,=\"\"1\"\"  \"\r\n",
                "RDP;one.invalid;Test;22;wrong\r\n",
                "SSH;one.invalid;Test;2222;wrong\r\n",
                "SSH;unselected.invalid;Test;22;wrong\r\n"
            )
            .replace(';', separator);
            let bytes: Vec<u8> = table.encode_utf16().flat_map(u16::to_le_bytes).collect();
            std::fs::write(file.path(), bytes).unwrap();
            let preview = PasswordImport::read(&profiles, &profiles, file.path()).unwrap();
            assert_eq!(preview.accounts[0].1.as_str(), "  тест,=\"1\"  ");
            assert_eq!(preview.ignored, 3);
        }
    }

    #[test]
    fn text_pairs_require_an_explicit_ssh_login_and_exact_port() {
        let p = Profile {
            port: 2222,
            ..sample("::1")
        };
        for header in ["", "Session\tPassword\n", "Account\tPassword\n"] {
            let input = format!(
                "{header}ssh://Test@[::1]:2222\tfixture=,;\r\nssh://Test@[::1]\twrong\r\nhttps://Test@[::1]:2222\twrong\nssh://[::1]:2222\twrong\n"
            );
            let preview = PasswordImport::parse(std::slice::from_ref(&p), &input).unwrap();
            assert_eq!(preview.ignored, 3);
            assert_eq!(preview.accounts[0].1.as_str(), "fixture=,;");
            assert!(!preview.summary().contains("fixture"));
        }
        for invalid in [
            "[Passwords]\nssh://Test@[::1]:2222=fixture",
            "Test@[::1]:2222\tfixture",
            "ssh://Test@[::1]:2222\tfixture\tambiguous",
        ] {
            assert!(PasswordImport::parse(std::slice::from_ref(&p), invalid).is_err());
        }
    }

    #[test]
    fn three_hundred_distinct_accounts_are_independent() {
        use std::fmt::Write;
        let mut csv = String::from("host,port,user,password\n");
        let profiles: Vec<_> = (0..300)
            .map(|i| {
                writeln!(csv, "{i}.invalid,22,Test,fixture-{i}").unwrap();
                sample(&format!("{i}.invalid"))
            })
            .collect();
        let preview = PasswordImport::parse(&profiles, &csv).unwrap();
        assert!(!preview.summary().contains("fixture-"));
        let report = preview.apply_with(|p, s| {
            assert_eq!(format!("{}.invalid", &s[8..]), p.host);
            Ok(Outcome::Saved)
        });
        assert_eq!(report.saved, 300);
    }
}
