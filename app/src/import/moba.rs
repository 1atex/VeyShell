use super::{Profile, Report, host, msg_invalid, msg_protocol, msg_route, port};
use crate::profiles::GROUP_LIMIT;
use veyra_i18n::tr;

const ROOT: &str = "MobaXterm";
fn msg_malformed() -> &'static str {
    tr!("не удалось прочитать параметры сеанса MobaXterm")
}

fn bookmarks(line: &str) -> bool {
    let Some(name) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) else {
        return false;
    };
    let Some(prefix) = name.get(..9) else {
        return false;
    };
    let suffix = &name[9..];
    let number = suffix.strip_prefix('_').unwrap_or(suffix);
    prefix.eq_ignore_ascii_case("Bookmarks")
        && (suffix.is_empty() || (!number.is_empty() && number.bytes().all(|c| c.is_ascii_digit())))
}

pub(super) fn parse(input: &str) -> Result<Report, String> {
    let mut report = Report::default();
    let mut group = ROOT;
    let mut inside = false;
    let mut found = false;
    // A standalone .moba file is exactly one bookmark, without an INI section.
    let mut lines = input.lines().map(str::trim).filter(|s| !s.is_empty());
    let single = lines
        .next()
        .is_some_and(|s| s.contains('=') && s.contains('#'))
        && lines.next().is_none();
    for (index, line) in input.lines().map(str::trim).enumerate() {
        if line.starts_with('[') && !line.contains('=') {
            inside = bookmarks(line);
            found |= inside;
            group = ROOT;
            continue;
        }
        if !(inside || single) || line.is_empty() || line.starts_with(';') {
            continue;
        }
        let row = index + 1;
        let Some((name, data)) = line.split_once('=') else {
            report.skip(row, msg_malformed());
            continue;
        };
        let (name, data) = (name.trim(), data.trim());
        if name.eq_ignore_ascii_case("SubRep") {
            group = if data.is_empty() { ROOT } else { data };
        } else if !name.eq_ignore_ascii_case("ImgNum")
            && let Err(reason) = session(&mut report, row, name, data, group)
        {
            report.skip(row, reason);
        }
    }
    if !found && !single {
        return Err(
            tr!("Не найдены разделы [Bookmarks] MobaXterm или отдельный сеанс .moba").into(),
        );
    }
    let links = report.keys.iter().flatten().count();
    let mut passwords = 0;
    let mut vault = false;
    for line in input.lines().map(str::trim) {
        if line.starts_with('[') && line.ends_with(']') {
            vault = line.eq_ignore_ascii_case("[Passwords]");
        } else if vault && !line.starts_with(';') && line.contains('=') {
            passwords += 1
        }
    }
    report.issues.insert(0,tr!(format!("SSH-профили · {}\nСсылки на ключи · {links}\nЗаписи в разделе паролей · {passwords}\n\nНа этапе «Доступ» выберите «Найти ключи» или «Из папки». Файлы ключей должны быть доступны на этом ПК. Пароли MobaXterm не импортируются из INI. Для них используйте CSV или общий пароль.",report.items.len())));
    Ok(report)
}

fn session(
    report: &mut Report,
    row: usize,
    name: &str,
    data: &str,
    group: &str,
) -> Result<(), &'static str> {
    let mut sections = data.split('#');
    let prefix = sections.next().unwrap().trim();
    let icon = sections.next().ok_or(msg_malformed())?;
    if !matches!(prefix, "" | "; logout") || icon.parse::<i32>().is_err() {
        return Err(msg_malformed());
    }
    let mut values = sections.next().ok_or(msg_malformed())?.split('%');
    let fields: [&str; 27] = std::array::from_fn(|_| values.next().unwrap_or("").trim());
    if fields[0] != "0" {
        return Err(msg_protocol());
    }
    if [8, 9, 10, 15, 20, 22, 26]
        .iter()
        .any(|&i: &usize| !fields[i].is_empty())
        || !matches!(fields[19], "" | "0")
    {
        return Err(msg_route());
    }
    if group.len() > GROUP_LIMIT * 3 {
        return Err(msg_invalid());
    }
    let user = if fields[3].eq_ignore_ascii_case("<default>") {
        ""
    } else {
        fields[3]
    };
    report.add(
        row,
        Profile {
            badge: Default::default(),
            name: name.into(),
            group: group.into(),
            host: host(fields[1]).into(),
            port: port(fields[2]),
            user: user.into(),
        },
        Some(fields[14]),
    );
    Ok(())
}
