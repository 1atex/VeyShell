use super::{Profile, Report, host, msg_protocol, msg_route, port};
use veyra_i18n::tr;

fn msg_header() -> &'static str {
    tr!("В CSV нужен один столбец Address, Host, Hostname или IP. Проверьте заголовки.")
}
fn msg_format() -> &'static str {
    tr!("Проверьте кавычки и количество столбцов CSV")
}

pub(super) fn delimiter(input: &str) -> Option<char> {
    let line = input
        .lines()
        .map(str::trim)
        .find(|s| !s.is_empty() && !s.starts_with('#'))?;
    if let Some((keyword, tail)) = line.split_once([' ', '\t', '='])
        && keyword.eq_ignore_ascii_case("host")
        && !tail.contains(['\t', ',', ';'])
        && !matches!(
            tail.trim().to_ascii_lowercase().as_str(),
            "user" | "username" | "login" | "port" | "label" | "name" | "group" | "password"
        )
    {
        return None;
    }
    let mut quoted = false;
    for c in line.chars() {
        match c {
            '"' => quoted = !quoted,
            ',' | ';' | '\t' if !quoted => return Some(c),
            _ => {}
        }
    }
    None
}

// Keep even multiline fields borrowed. Decode doubled quotes only in profile columns.
fn record<'a>(input: &mut &'a str, sep: char) -> Result<Vec<&'a str>, &'static str> {
    let mut fields = Vec::new();
    loop {
        if fields.len() == 128 {
            return Err(msg_format());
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
            let end = input.find([sep, '\r', '\n', '"']).unwrap_or(input.len());
            fields.push(&input[..end]);
            *input = &input[end..];
        }
        match input.as_bytes().first() {
            Some(&b) if b == sep as u8 => *input = &input[1..],
            Some(b'\r' | b'\n') => {
                *input = &input[if input.starts_with("\r\n") { 2 } else { 1 }..];
                break;
            }
            None => break,
            _ => return Err(msg_format()),
        }
    }
    Ok(fields)
}

pub(super) fn parse(mut input: &str, sep: char) -> Result<Report, String> {
    let mut line = 1;
    while let Some(first) = input.lines().next() {
        if !first.trim().is_empty() && !first.trim_start().starts_with('#') {
            break;
        }
        input = input.split_once('\n').map_or("", |(_, tail)| tail);
        line += 1;
    }
    let columns = record(&mut input, sep)?;
    if columns
        .iter()
        .any(|s| s.len() > 128 || s.contains(['\n', '\r']))
    {
        return Err(msg_header().into());
    }
    let headers: Vec<_> = columns
        .iter()
        .map(|s| {
            s.trim()
                .replace([' ', '_', '-', '.'], "")
                .to_ascii_lowercase()
        })
        .collect();
    let find = |names: &[&str]| {
        let mut matches = headers
            .iter()
            .enumerate()
            .filter(|(_, s)| names.contains(&s.as_str()));
        let index = matches.next().map(|(i, _)| i);
        if matches.next().is_some() {
            Err(msg_header())
        } else {
            Ok(index)
        }
    };
    let address = find(&[
        "address",
        "host",
        "hostname",
        "ip",
        "ipaddress",
        "hostaddress",
        "server",
    ])?
    .ok_or(msg_header())?;
    let name = find(&["label", "name", "alias", "hostlabel", "displayname"])?;
    let group = find(&[
        "group",
        "groups",
        "grouppath",
        "folder",
        "folderpath",
        "groupname",
        "path",
    ])?;
    let user = find(&[
        "username",
        "user",
        "login",
        "sshusername",
        "sshuser",
        "sshcredentialsusername",
    ])?;
    let number = find(&["port", "sshport"])?;
    let kind = find(&["type", "protocol", "connectiontype"])?;
    let key = find(&[
        "identityfile",
        "keypath",
        "keyfile",
        "privatekeypath",
        "privatekeyfile",
    ])?;
    let routes: Vec<_> = headers
        .iter()
        .enumerate()
        .filter(|(_, s)| {
            [
                "jump", "gateway", "proxy", "chain", "bastion", "tunnel", "route",
            ]
            .iter()
            .any(|part| s.contains(part))
        })
        .map(|(i, _)| i)
        .collect();
    let mut report = Report::default();
    while !input.is_empty() {
        let start = line + 1;
        if start > 65_536 {
            return Err(tr!("Слишком много строк CSV").into());
        }
        let row = record(&mut input, sep).map_err(|why| tr!(format!("Строка {start} — {why}")))?;
        line += 1 + row.iter().map(|s| s.matches('\n').count()).sum::<usize>();
        if row.len() == 1 && row[0].trim().is_empty() {
            continue;
        }
        if row.len() != columns.len() {
            report.skip(start, tr!("число столбцов не совпадает с заголовком"));
            continue;
        }
        let get = |idx: Option<usize>| idx.map_or("", |i| row[i].trim());
        if routes
            .iter()
            .any(|&i| !row[i].trim().is_empty() && !row[i].trim().eq_ignore_ascii_case("none"))
        {
            report.skip(start, msg_route());
            continue;
        }
        if !matches!(get(kind).to_ascii_lowercase().as_str(), "" | "ssh" | "ssh2") {
            report.skip(start, msg_protocol());
            continue;
        }
        let host = host(row[address].trim());
        report.add(
            start,
            Profile {
                badge: Default::default(),
                name: match get(name) {
                    "" => host.into(),
                    s => s.replace("\"\"", "\""),
                },
                group: match get(group) {
                    "" => "Termius".into(),
                    s => s.replace("\"\"", "\""),
                },
                host: host.into(),
                user: get(user).replace("\"\"", "\""),
                port: match get(number) {
                    "" => 22,
                    n => port(n),
                },
            },
            key.map(|i| row[i].trim()),
        );
    }
    Ok(report)
}
