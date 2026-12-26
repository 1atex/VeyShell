use super::*;
use russh_sftp::protocol::OpenFlags;
use std::collections::BTreeSet;
use veyra_i18n::tr;

const MAX_FILE: u64 = 128 * 1024;
#[derive(Default, Debug)]
pub struct Report {
    pub hints: BTreeSet<&'static str>,
    pub sources: Vec<(String, String)>,
    pub skipped: usize,
}

fn manifest(name: &str) -> Option<&'static str> {
    Some(match name {
        "compose.yaml" | "compose.yml" | "docker-compose.yml" | "docker-compose.yaml" => "Compose",
        "Dockerfile" => "Docker",
        "package.json" => "Node.js",
        "Cargo.toml" => "Rust",
        "go.mod" => "Go",
        "pyproject.toml" | "requirements.txt" => "Python",
        "pom.xml" | "build.gradle" => "Java",
        "composer.json" => "PHP",
        "Gemfile" => "Ruby",
        "nginx.conf" => "Nginx",
        "Caddyfile" => "Caddy",
        "pubspec.yaml" => "Dart",
        _ if name.ends_with(".service") => "systemd",
        _ => return None,
    })
}

fn image_hint(raw: &str) -> Option<&'static str> {
    let image = raw.split_whitespace().next()?.trim_matches(['\'', '"']);
    Some(match image.rsplit('/').next()?.split([':', '@']).next()? {
        "postgres" => "PostgreSQL",
        "redis" => "Redis",
        "mariadb" => "MariaDB",
        "mysql" => "MySQL",
        "mongo" => "MongoDB",
        "nginx" => "Nginx",
        "caddy" => "Caddy",
        "traefik" => "Traefik",
        "rabbitmq" => "RabbitMQ",
        "grafana" => "Grafana",
        "prometheus" => "Prometheus",
        "node" => "Node.js",
        "python" => "Python",
        _ => return None,
    })
}

fn parse_compose(text: &str, hints: &mut BTreeSet<&'static str>) -> String {
    let mut in_services = false;
    let mut indent = None;
    let mut names = Vec::new();
    for line in text.lines() {
        let v = line.trim_start();
        if v.is_empty() || v.starts_with('#') {
            continue;
        }
        let spaces = line.len() - v.len();
        if spaces == 0 {
            in_services = v.split('#').next().unwrap_or("").trim_end() == "services:";
            continue;
        }
        if !in_services {
            continue;
        }
        let level = *indent.get_or_insert(spaces);
        if spaces == level
            && let Some((name, _)) = v.split_once(':')
        {
            let name = name.trim().trim_matches(['\'', '"']);
            if !name.is_empty()
                && name.len() <= 64
                && name
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
                && names.len() < 12
            {
                names.push(name);
            }
        } else if spaces > level
            && let Some(img) = v.strip_prefix("image:").and_then(image_hint)
        {
            hints.insert(img);
        }
    }
    names.join(" · ")
}

async fn read_compose(s: &Remote, path: String, size: u64) -> Result<String> {
    tr!(ensure!(size <= MAX_FILE, "Большой манифест"));
    let meta = s.lstat(path.clone()).await?.attrs;
    tr!(ensure!(
        meta.is_regular() && meta.size == Some(size),
        "Манифест изменился"
    ));
    let h = s
        .open(path, OpenFlags::READ, FileAttributes::empty())
        .await?
        .handle;
    let result = async {
        let mut bytes = Vec::with_capacity(size as usize);
        for _ in 0..64 {
            let left = size as usize - bytes.len();
            if left == 0 {
                return Ok(String::from_utf8(bytes)?);
            }
            let n = s.read.min(left);
            let block = s.read(&h, bytes.len() as u64, n as u32).await?.data;
            tr!(ensure!(
                !block.is_empty() && block.len() <= n,
                "Ошибочный ответ SFTP"
            ));
            bytes.extend_from_slice(&block);
        }
        tr!(bail!("Слишком много коротких ответов SFTP"))
    }
    .await;
    s.close(h).await?;
    result
}

pub(super) async fn scan(s: &Remote, dir: &str) -> Result<Report> {
    check_remote(dir)?;
    let dir = dir.trim_end_matches('/');
    let root = if dir.is_empty() { "/" } else { dir };
    let resolved = s
        .realpath(root)
        .await?
        .files
        .into_iter()
        .next()
        .context(tr!("Нет пути SFTP"))?;
    tr!(ensure!(
        resolved.filename == root,
        "Укажите прямой путь без ссылок · {}",
        resolved.filename
    ));
    let mut entries = remote_entries(s, root, false).await?;
    entries.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    let mut report = Report::default();
    for (name, attr) in entries {
        let Some(kind) = manifest(&name) else {
            continue;
        };
        if !attr.is_regular() || report.sources.len() >= 48 {
            report.skipped += 1;
            continue;
        }
        report.hints.insert(kind);
        let mut detail = kind.to_owned();
        if kind == "Compose" {
            match read_compose(s, remote_child(root, &name)?, attr.size.unwrap_or(u64::MAX)).await {
                Ok(text) => {
                    let names = parse_compose(&text, &mut report.hints);
                    if !names.is_empty() {
                        detail = names;
                    }
                }
                Err(_) => {
                    detail = tr!("Compose · только имя").to_owned();
                    report.skipped += 1;
                }
            }
        }
        report.sources.push((name, detail));
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_fixed_evidence_leaves_compose_parser() {
        let mut hints = BTreeSet::new();
        let data = "services:\n  web:\n    image: 'registry.example/team/nginx:latest'\n    environment:\n      TOKEN: confidential\n  db:\n    image: postgres:14\n  worker:\n    image: custom/secret:123\nsecrets:\n  password:\n    file: private";
        assert_eq!(parse_compose(data, &mut hints), "web · db · worker");
        assert_eq!(hints, BTreeSet::from(["Nginx", "PostgreSQL"]));
        assert!(manifest(".env").is_none());
        assert!(manifest("compose.yaml.bak").is_none());
    }
}
