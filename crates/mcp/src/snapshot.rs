use serde::{Deserialize, Serialize};
use std::{
    fs::OpenOptions,
    io::{ErrorKind, Read},
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};
use veyra_i18n::tr;

const MAX_FILE: u64 = 64 * 1024;
const LIFETIME: u64 = 15 * 60;
fn msg_missing() -> &'static str {
    tr!("Нет снимка. В Veyra откройте Ассистент → MCP → Опубликовать.")
}
fn msg_invalid() -> &'static str {
    tr!("Снимок недоступен или повреждён. Опубликуйте его заново в Veyra.")
}
fn msg_expired() -> &'static str {
    tr!("Снимок старше 15 минут. Опубликуйте новый снимок в Veyra.")
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    version: u8,
    created_at: u64,
    // Missing sections must be explicitly null in the published file.
    #[serde(deserialize_with = "Option::deserialize")]
    metrics: Option<String>,
    #[serde(deserialize_with = "Option::deserialize")]
    docker: Option<String>,
    #[serde(deserialize_with = "Option::deserialize")]
    services: Option<String>,
    #[serde(deserialize_with = "Option::deserialize")]
    logs: Option<String>,
    #[serde(deserialize_with = "Option::deserialize")]
    project: Option<String>,
    findings: Vec<String>,
    actions: Vec<String>,
    verification: Vec<String>,
}

fn valid_text(text: &str) -> bool {
    text.len() <= 2048
        && !text.trim().is_empty()
        && !text.chars().any(|c| {
            c.is_control()
                || matches!(c, '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
                    | '\u{2060}'..='\u{206f}' | '\u{feff}')
        })
}

impl Snapshot {
    pub fn read(path: &Path) -> Result<Self, &'static str> {
        let mut options = OpenOptions::new();
        options.read(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            options.custom_flags(0x0020_0000); // FILE_FLAG_OPEN_REPARSE_POINT
        }
        let file = options.open(path).map_err(|e| match e.kind() {
            ErrorKind::NotFound => msg_missing(),
            _ => msg_invalid(),
        })?;
        let info = file.metadata().map_err(|_| msg_invalid())?;
        if !info.is_file() || info.len() > MAX_FILE {
            return Err(msg_invalid());
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| msg_invalid())?;
        Self::decode(file, now.as_secs())
    }

    fn decode(input: impl Read, now: u64) -> Result<Self, &'static str> {
        let mut bytes = Vec::new();
        input
            .take(MAX_FILE + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| msg_invalid())?;
        if bytes.len() as u64 > MAX_FILE {
            return Err(msg_invalid());
        }
        let data: Self = serde_json::from_slice(&bytes).map_err(|_| msg_invalid())?;
        let sections = [
            &data.metrics,
            &data.docker,
            &data.services,
            &data.logs,
            &data.project,
        ];
        let lists = [&data.findings, &data.actions, &data.verification];
        if data.version != 1
            || sections.into_iter().flatten().any(|s| !valid_text(s))
            || lists
                .into_iter()
                .any(|l| l.len() > 32 || l.iter().any(|s| !valid_text(s)))
        {
            return Err(msg_invalid());
        }
        if now.checked_sub(data.created_at).ok_or(msg_invalid())? >= LIFETIME {
            return Err(msg_expired());
        }
        Ok(data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample() -> serde_json::Value {
        json!({
            "version":1,"created_at":100,"metrics":"CPU 25%","docker":null,
            "services":null,"logs":null,"project":null,"findings":["CPU"],
            "actions":[],"verification":[]
        })
    }

    #[test]
    fn expires_at_fifteen_minutes_and_rejects_future_data() {
        let text = sample().to_string();
        let read = |now| Snapshot::decode(text.as_bytes(), now);
        assert_eq!(read(99).err(), Some(msg_invalid()));
        assert!(read(100).is_ok());
        assert!(read(999).is_ok());
        assert_eq!(read(1000).err(), Some(msg_expired()));
    }

    #[test]
    fn rejects_extra_missing_malformed_or_oversized_data() {
        for (field, value) in [
            ("host", json!("private")),
            ("version", json!(2)),
            ("logs", json!("a\nb")),
            ("metrics", json!("a\u{202e}b")),
            ("actions", json!(vec!["x"; 33])),
            ("verification", json!([42])),
            ("project", json!("x".repeat(2049))),
        ] {
            let mut s = sample();
            s[field] = value;
            assert_eq!(
                Snapshot::decode(s.to_string().as_bytes(), 100).err(),
                Some(msg_invalid())
            );
        }
        let mut s = sample();
        s.as_object_mut().unwrap().remove("project");
        assert!(Snapshot::decode(s.to_string().as_bytes(), 100).is_err());
        let padded = sample().to_string() + &" ".repeat(MAX_FILE as usize);
        assert!(Snapshot::decode(padded.as_bytes(), 100).is_err());
    }
}
