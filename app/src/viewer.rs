use std::{
    collections::BTreeMap,
    fs,
    path::{Component, Path, PathBuf, Prefix},
    process::Command,
};
use veyra_i18n::tr;

type Rules = BTreeMap<String, PathBuf>;

fn settings() -> Result<PathBuf, String> {
    let dir = std::env::var_os("LOCALAPPDATA").ok_or(tr!("Недоступен каталог настроек"))?;
    Ok(PathBuf::from(dir).join("Veyra").join("viewers.json"))
}

fn read(path: &Path) -> Result<Rules, String> {
    match fs::File::open(path) {
        Ok(file) if file.metadata().is_ok_and(|m| m.len() <= 65536) => {
            serde_json::from_reader(file).map_err(|_| tr!("Проверьте файл viewers.json").into())
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Rules::new()),
        _ => Err(tr!("Не удалось прочитать viewers.json").into()),
    }
}

fn extensions(input: &str) -> Result<Vec<String>, String> {
    let mut keys = vec![];
    for s in input.split([',', ' ']).filter(|s| !s.is_empty()) {
        let s = s.strip_prefix('.').unwrap_or(s);
        if s.is_empty()
            || s.len() > 32
            || !s
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_+".contains(&b))
        {
            return Err(tr!("Укажите расширения через запятую, например log, txt, json").into());
        }
        keys.push(s.to_ascii_lowercase());
    }
    if keys.is_empty() {
        return Err(tr!("Укажите хотя бы одно расширение").into());
    }
    Ok(keys)
}

fn check(exe: &Path) -> Result<(), String> {
    let name = exe
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let local = matches!(exe.components().next(),Some(Component::Prefix(p)) if matches!(p.kind(),Prefix::Disk(_)));
    if !local
        || !exe.is_absolute()
        || !name.ends_with(".exe")
        || matches!(
            name.as_str(),
            "cmd.exe"
                | "powershell.exe"
                | "pwsh.exe"
                | "wscript.exe"
                | "cscript.exe"
                | "mshta.exe"
                | "rundll32.exe"
                | "regsvr32.exe"
                | "explorer.exe"
                | "wsl.exe"
                | "bash.exe"
                | "sh.exe"
        )
        || !exe.is_file()
    {
        return Err(
            tr!("Выберите локальный .exe доверенного просмотрщика, например rscode.exe").into(),
        );
    }
    Ok(())
}

pub fn describe() -> Result<String, String> {
    let mut msg = String::from(tr!(
        "Без правила используется Блокнот Windows.\nОткрывается временная копия без отправки изменений на сервер.\n"
    ));
    for (ext, exe) in read(&settings()?)? {
        msg.push_str(&format!("\n.{ext}   →   {}", exe.display()));
    }
    Ok(msg)
}

pub fn assign(input: &str, exe: Option<&Path>) -> Result<(), String> {
    let keys = extensions(input)?;
    if let Some(exe) = exe {
        check(exe)?
    }
    let path = settings()?;
    let dir = path.parent().unwrap();
    let mut rules = read(&path)?;
    for key in keys {
        match exe {
            Some(exe) => {
                rules.insert(key, exe.to_owned());
            }
            None => {
                rules.remove(&key);
            }
        }
    }
    let bytes = serde_json::to_vec_pretty(&rules).map_err(|e| e.to_string())?;
    if rules.len() > 64 || bytes.len() > 65536 {
        return Err(tr!("Слишком много правил просмотра").into());
    }
    let save = || -> std::io::Result<()> {
        use std::io::Write;
        fs::create_dir_all(dir)?;
        let mut file = tempfile::NamedTempFile::new_in(dir)?;
        file.write_all(&bytes)?;
        file.persist(&path)?;
        Ok(())
    };
    save().map_err(|e| e.to_string())
}

pub(crate) fn open(path: &Path) -> Result<(), String> {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let exe = match read(&settings()?)?.remove(&ext) {
        Some(exe) => exe,
        None => PathBuf::from(std::env::var_os("SystemRoot").ok_or(tr!("Не найден Блокнот"))?)
            .join("System32/notepad.exe"),
    };
    check(&exe)?;
    if !path.is_absolute() || !path.is_file() {
        return Err(tr!("Копия недоступна").into());
    }
    Command::new(&exe)
        .current_dir(exe.parent().unwrap())
        .arg(path)
        .spawn()
        .map(|_| ())
        .map_err(|e| tr!(format!("Ошибка просмотра · {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rules_are_extensions_not_commands() {
        assert_eq!(
            extensions(" .LOG, json, Yml").unwrap(),
            ["log", "json", "yml"]
        );
        for invalid in [".", "", "*.rs", "../x", "cmd & copy", "a.b"] {
            assert!(extensions(invalid).is_err());
        }
        for invalid in [
            r"\\server\app.exe",
            "view.exe",
            r"C:\Windows\System32\cmd.exe",
            r"C:\x.cmd",
        ] {
            assert!(check(Path::new(invalid)).is_err())
        }
    }
}
