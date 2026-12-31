use crate::runner::local_path;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    io::{BufRead, Read},
    path::{Path, PathBuf},
};
use veyra_i18n::tr;
use veyra_ssh::{Login, Method};
use zeroize::Zeroizing;

const MAX_BYTES: usize = 64 * 1024 * 1024;
type Files = Vec<(String, Vec<u8>)>;

pub(crate) struct Site {
    source: PathBuf,
    parent: String,
    login: Login,
    reviewed: Option<String>,
}

fn ordinary(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return false;
        }
    }
    !meta.is_symlink() && (meta.is_file() || meta.is_dir())
}

fn safe_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && !s.starts_with('.')
        && !s.ends_with('.')
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
}

fn read_site(source: &Path) -> Result<Files> {
    for path in source.ancestors() {
        tr!(ensure!(
            ordinary(&fs::symlink_metadata(path)?),
            "В пути есть ссылка"
        ));
    }
    let mut files = vec![];
    let mut todo = vec![(source.to_owned(), String::new())];
    let mut remaining = MAX_BYTES;
    let mut entries = 0;
    while let Some((folder, prefix)) = todo.pop() {
        for entry in fs::read_dir(folder)? {
            entries += 1;
            tr!(ensure!(entries <= 1024, "Не более 1024 файлов и папок"));
            let path = entry?.path();
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .context(tr!("Неверное имя"))?;
            tr!(ensure!(
                safe_name(name),
                "Недопустимое имя или скрытый файл в каталоге"
            ));
            let relative = format!("{prefix}{name}");
            let meta = fs::symlink_metadata(&path)?;
            tr!(ensure!(
                ordinary(&meta) && relative.len() <= 512 && relative.split('/').count() <= 16,
                "Ссылки, устройства и длинные пути запрещены"
            ));
            if meta.is_dir() {
                todo.push((path, format!("{relative}/")));
                continue;
            }
            tr!(ensure!(
                matches!(
                    path.extension().and_then(|s| s.to_str()),
                    Some(
                        "html"
                            | "css"
                            | "js"
                            | "mjs"
                            | "txt"
                            | "xml"
                            | "svg"
                            | "png"
                            | "jpg"
                            | "jpeg"
                            | "webp"
                            | "ico"
                            | "avif"
                            | "woff"
                            | "woff2"
                            | "ttf"
                            | "otf"
                            | "webmanifest"
                            | "json"
                    )
                ),
                "Разрешены только статические файлы сайта"
            ));
            tr!(ensure!(
                meta.len() <= remaining as u64,
                "Сайт больше 64 МиБ"
            ));
            let mut data = Vec::new();
            fs::File::open(&path)?
                .take(remaining as u64 + 1)
                .read_to_end(&mut data)?;
            remaining = remaining
                .checked_sub(data.len())
                .context(tr!("Сайт больше 64 МиБ"))?;
            files.push((relative, data));
        }
    }
    files.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    tr!(ensure!(
        files
            .iter()
            .any(|(s, b)| s == "index.html" && !b.is_empty()),
        "Нужен непустой index.html"
    ));
    Ok(files)
}

pub(crate) fn schemas() -> Value {
    json!([
        {"name":"veyra_site_preview","description":tr!("Проверить файлы настроенного сайта. Покажите пользователю адрес, каталог и список перед публикацией."),
        "inputSchema":{"type":"object","properties":{},"additionalProperties":false},
        "annotations":{"readOnlyHint":true,"openWorldHint":false}},
        {"name":"veyra_site_publish","description":tr!("Только с разрешения пользователя. Загрузить проверенный набор по SFTP в новый каталог. Не переключает веб-сервер."),
        "inputSchema":{"type":"object","properties":{"digest":{"type":"string","pattern":"^[a-f0-9]{64}$"}},"required":["digest"],"additionalProperties":false},
        "annotations":{"readOnlyHint":false,"destructiveHint":false,"idempotentHint":false,"openWorldHint":true}}
    ])
}

impl Site {
    pub fn from_args(args: &[String]) -> Result<Self> {
        let [source, user, host, port, parent, options @ ..] = args else {
            tr!(anyhow::bail!("Неверные параметры сайта"))
        };
        let source = PathBuf::from(source);
        tr!(ensure!(
            local_path(&source)
                && source.is_dir()
                && !source
                    .components()
                    .any(|c| c == std::path::Component::ParentDir),
            "Укажите локальную папку"
        ));
        tr!(ensure!(
            parent.starts_with('/')
                && parent.len() < 450
                && parent.split('/').count() <= 16
                && parent[1..].split('/').all(safe_name),
            "Нужен абсолютный путь к существующей папке"
        ));
        let mut login = Login {
            method: Method::Agent,
            proxy: None,
            jump: None,
            host: host.clone(),
            port: port.parse()?,
            user: user.clone(),
            secret: Zeroizing::default(),
            key: None,
            pins: PathBuf::from(env::var_os("LOCALAPPDATA").context(tr!("Нет профиля Windows"))?)
                .join("Veyra/known_hosts"),
            files_only: true,
        };
        match options {
            [] => (),
            [flag, key] if flag == "--key" && local_path(Path::new(key)) => {
                login.key = Some(PathBuf::from(key));
                login.method = Method::Form;
            }
            [flag] if flag == "--password-stdin" => {
                let mut line = Zeroizing::new(String::new());
                std::io::stdin().lock().take(4097).read_line(&mut line)?;
                tr!(ensure!(
                    line.ends_with('\n') && line.len() <= 4096,
                    "Нужна строка пароля до запуска MCP"
                ));
                while line.ends_with(['\r', '\n']) {
                    line.pop();
                }
                login.secret = line;
                login.method = Method::Form;
            }
            _ => tr!(anyhow::bail!("Неизвестный способ входа")),
        }
        login.validate()?;
        Ok(Self {
            source,
            parent: parent.clone(),
            login,
            reviewed: None,
        })
    }
    fn run(&mut self, approved: Option<&str>) -> Result<Value> {
        let reviewed = self.reviewed.take();
        let files = read_site(&self.source)?;
        let dest = format!(
            "{}@{}:{}{}",
            self.login.user, self.login.host, self.login.port, self.parent
        );
        let mut hash = Sha256::new();
        hash.update(dest.as_bytes());
        let mut size = 0;
        for (name, data) in &files {
            for slice in [name.as_bytes(), data.as_slice()] {
                hash.update((slice.len() as u64).to_le_bytes());
                hash.update(slice);
            }
            size += data.len();
        }
        let digest = hex::encode(hash.finalize());
        let release = format!("site-{}", &digest[..24]);
        let target = format!("{dest}/{release}");
        if let Some(approval) = approved {
            tr!(ensure!(
                reviewed.as_deref() == Some(approval) && approval == digest,
                "Сначала проверьте актуальную версию сайта"
            ));
            let l = &mut self.login;
            let login = Login {
                method: l.method,
                proxy: None,
                jump: None,
                host: l.host.clone(),
                port: l.port,
                user: l.user.clone(),
                secret: std::mem::take(&mut l.secret),
                key: l.key.clone(),
                pins: l.pins.clone(),
                files_only: true,
            };
            veyra_ssh::publish_site(login, &format!("{}/{release}", self.parent), &files)?;
            return Ok(
                json!({"target":target,"verified":true,"files":files.len(),"bytes":size,"digest":digest}),
            );
        }
        self.reviewed = Some(digest.clone());
        let list = files
            .iter()
            .map(|(name, data)| json!({"name":name,"bytes":data.len()}))
            .collect::<Vec<_>>();
        Ok(json!({"target":target,"files":list,"bytes":size,"digest":digest}))
    }
    pub fn call(&mut self, params: &Value) -> Option<Value> {
        let empty = json!({});
        let args = params.get("arguments").unwrap_or(&empty).as_object()?;
        let approval = match params["name"].as_str()? {
            "veyra_site_preview" if args.is_empty() => None,
            "veyra_site_publish" if args.len() == 1 => Some(args.get("digest")?.as_str()?),
            _ => return None,
        };
        Some(match self.run(approval) {
            Ok(v) => {
                json!({"isError":false,"content":[{"type":"text","text":v.to_string()}],"structuredContent":v})
            }
            Err(err) => {
                json!({"isError":true,"content":[{"type":"text","text":tr!(format!("Публикация остановлена. {err}"))}]})
            }
        })
    }
}

#[cfg(windows)]
fn confirm_task(report: &Value) -> bool {
    use windows::{
        Win32::UI::WindowsAndMessaging::{
            IDYES, MB_DEFBUTTON2, MB_ICONWARNING, MB_YESNO, MessageBoxW,
        },
        core::{HSTRING, w},
    };
    let text = tr!(format!(
        "Загрузить сайт по SFTP?\n\n{}\nФайлов: {} · Байт: {}\nSHA-256: {}\n\nСверьте с предпросмотром агента. Сайт не переключится автоматически.",
        report["target"].as_str().unwrap_or_default(),
        report["files"].as_array().map_or(0, Vec::len),
        report["bytes"],
        report["digest"].as_str().unwrap_or_default()
    ));
    unsafe {
        MessageBoxW(
            None,
            &HSTRING::from(text),
            tr!(w!("VeyShell · Подтвердите загрузку")),
            MB_YESNO | MB_DEFBUTTON2 | MB_ICONWARNING,
        ) == IDYES
    }
}

#[cfg(not(windows))]
fn confirm_task(_: &Value) -> bool {
    false
}

pub(crate) fn task(args: &[String]) -> Result<Value> {
    let (id, approved) = match args {
        [id] => (id, None),
        [id, flag, digest] if flag == "--publish" => (id, Some(digest.as_str())),
        _ => tr!(anyhow::bail!("Ожидается --task ID [--publish SHA256]")),
    };
    let mut site = Site::from_args(&crate::load(id)?)?;
    let preview = site.run(None)?;
    let Some(digest) = approved else {
        return Ok(preview);
    };
    tr!(ensure!(
        preview["digest"].as_str() == Some(digest),
        "Сборка изменилась. Повторите предпросмотр."
    ));
    tr!(ensure!(
        confirm_task(&preview),
        "Пользователь не подтвердил загрузку."
    ));
    crate::load(id)?;
    site.run(Some(digest))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn upload_requires_an_unchanged_reviewed_tree() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let mut site = Site::from_args(&[
            root.to_str().unwrap().into(),
            "guest".into(),
            "localhost".into(),
            "22".into(),
            "/var/www/releases".into(),
        ])?;
        assert!(site.run(None).is_err());
        fs::write(root.join("index.html"), "one")?;
        assert!(site.run(Some("bad")).is_err());
        let report = site.run(None)?;
        fs::write(root.join("index.html"), "two")?;
        assert!(site.run(report["digest"].as_str()).is_err());
        assert!(site.reviewed.is_none());
        assert!(
            site.call(
                &json!({"name":"veyra_site_publish","arguments":{"digest":"bad","target":"other"}})
            )
            .is_none()
        );
        fs::write(root.join(".env"), "test")?;
        assert!(read_site(root).is_err());
        assert!(!safe_name("..") && !safe_name("a/b") && !safe_name("a\\b"));
        Ok(())
    }
}
