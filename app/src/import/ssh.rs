use super::{MAX, Profile, Report, host, msg_invalid, msg_route, port};
use std::collections::HashMap;
use veyra_i18n::tr;

fn msg_complex() -> &'static str {
    tr!("Слишком сложная конфигурация SSH. Выберите отдельные блоки Host.")
}
fn msg_conditional() -> &'static str {
    tr!(
        "Не удалось безопасно определить маршруты SSH. Раскройте Include и условные правила прокси перед импортом."
    )
}

#[derive(Default)]
struct Entry<'a> {
    line: usize,
    alias: &'a str,
    address: Option<&'a str>,
    user: Option<&'a str>,
    port: Option<u16>,
    key: Option<&'a str>,
    blocked: bool,
}

fn directive(line: &str) -> (&str, &str) {
    let line = line.trim();
    let (key, tail) = line.split_once([' ', '\t', '=']).unwrap_or((line, ""));
    let tail = tail.trim_start().trim_start_matches('=').trim_start();
    if let Some(quote @ ('"' | '\'')) = tail.chars().next()
        && let Some((value, rest)) = tail[1..].split_once(quote)
        && (rest.trim().is_empty() || rest.trim_start().starts_with('#'))
    {
        if key.eq_ignore_ascii_case("host") {
            return (key, &tail[..value.len() + 2]);
        }
        return (key, value);
    }
    (key, tail.split('#').next().unwrap().trim())
}

fn aliases(value: &str) -> impl Iterator<Item = &str> {
    let single = ['"', '\'']
        .into_iter()
        .find_map(|q| value.strip_prefix(q)?.strip_suffix(q));
    let rest = if single.is_some() { "" } else { value };
    single.into_iter().chain(rest.split_ascii_whitespace())
}

fn pattern_matches(pattern: &str, alias: &str) -> bool {
    let (mut p, mut a) = (0, 0);
    let mut star = None;
    let (pattern, alias) = (pattern.as_bytes(), alias.as_bytes());
    while a < alias.len() {
        match pattern.get(p) {
            Some(b'*') => {
                p += 1;
                star = Some((p, a));
            }
            Some(c) if *c == b'?' || c.eq_ignore_ascii_case(&alias[a]) => {
                p += 1;
                a += 1;
            }
            _ => match star {
                Some((retry, pos)) => {
                    a = pos + 1;
                    p = retry;
                    star = Some((p, a));
                }
                None => return false,
            },
        }
    }
    pattern[p..].iter().all(|c| *c == b'*')
}

pub(super) fn parse(input: &str, group: &str) -> Result<Report, String> {
    let mut report = Report::default();
    let mut entries = Vec::<Entry>::new();
    let mut index = HashMap::new();
    let mut found = false;
    // Learn all literal aliases before applying defaults, even those at the end.
    for (n, line) in input.lines().enumerate() {
        let (key, value) = directive(line);
        if key.eq_ignore_ascii_case("include") {
            return Err(msg_conditional().into());
        }
        if !key.eq_ignore_ascii_case("host") {
            continue;
        }
        found = true;
        let mut literal = false;
        for alias in aliases(value) {
            if alias.contains(['"', '\'', '\\']) || alias.is_empty() {
                return Err(tr!(format!("Строка {} — проверьте кавычки Host", n + 1)));
            }
            if alias.contains(['*', '?', '!']) {
                continue;
            }
            literal = true;
            if alias.len() > 240 {
                report.skip(n + 1, msg_invalid());
                continue;
            }
            if let std::collections::hash_map::Entry::Vacant(slot) =
                index.entry(alias.to_ascii_lowercase())
            {
                if entries.len() == MAX {
                    report.skip(n + 1, tr!("достигнут лимит в 4096 профилей"));
                    continue;
                }
                slot.insert(entries.len());
                entries.push(Entry {
                    line: n + 1,
                    alias,
                    ..Default::default()
                });
            }
        }
        if !literal && value != "*" {
            report.skip(n + 1, tr!("шаблон Host без конкретного адреса"));
        }
    }
    if !found {
        return Err(tr!("Не найдены блоки Host в конфигурации SSH").into());
    }
    let mut active: Vec<usize> = (0..entries.len()).collect();
    let mut conditional = false;
    let mut budget = 32_000_000usize;
    for line in input.lines() {
        let (key, value) = directive(line);
        if key.len() > 32 {
            continue;
        }
        let key = key.to_ascii_lowercase();
        match key.as_str() {
            "host" => {
                conditional = false;
                active.clear();
                if value.contains(['?', '*', '!']) {
                    for (i, entry) in entries.iter().enumerate() {
                        budget = budget
                            .checked_sub(value.len().saturating_mul(entry.alias.len()))
                            .ok_or(msg_complex())?;
                        let mut matched = false;
                        for p in aliases(value) {
                            if let Some(exclude) = p.strip_prefix('!') {
                                if pattern_matches(exclude, entry.alias) {
                                    matched = false;
                                    break;
                                }
                            } else if pattern_matches(p, entry.alias) {
                                matched = true;
                            }
                        }
                        if matched {
                            active.push(i);
                        }
                    }
                } else {
                    for alias in aliases(value) {
                        if let Some(i) = index.get(&alias.to_ascii_lowercase()) {
                            if active.len() == MAX {
                                return Err(msg_complex().into());
                            }
                            active.push(*i);
                        }
                    }
                }
                continue;
            }
            "match" => {
                active.clear();
                conditional = true;
                continue;
            }
            "proxyjump" | "proxycommand" if conditional && !value.eq_ignore_ascii_case("none") => {
                return Err(msg_conditional().into());
            }
            "hostname" | "port" | "user" | "identityfile" | "proxyjump" | "proxycommand" => {}
            _ => continue,
        }
        budget = budget.checked_sub(active.len()).ok_or(msg_complex())?;
        let number = if key == "port" { port(value) } else { 0 };
        for &i in &active {
            let item = &mut entries[i];
            match key.as_str() {
                "hostname" => {
                    item.address.get_or_insert(value);
                }
                "user" => {
                    item.user.get_or_insert(value);
                }
                "port" => {
                    item.port.get_or_insert(number);
                }
                "identityfile" => {
                    item.key.get_or_insert(value);
                }
                _ => item.blocked |= !value.eq_ignore_ascii_case("none"),
            }
        }
    }
    for item in entries {
        let address = item.address.unwrap_or(item.alias);
        let user = item.user.unwrap_or("");
        if item.blocked {
            report.skip(item.line, msg_route());
        } else if address.len() > 255 || user.len() > 384 {
            report.skip(item.line, msg_invalid());
        } else {
            report.add(
                item.line,
                Profile {
                    badge: Default::default(),
                    group: group.into(),
                    name: item.alias.into(),
                    host: host(address).into(),
                    user: user.into(),
                    port: item.port.unwrap_or(22),
                },
                item.key,
            );
        }
    }
    Ok(report)
}
