use serde::{Deserialize, de::IgnoredAny};
use serde_json::json;
use std::{ffi::c_void, ptr::null_mut, time::Instant};
use veyra_i18n::tr;
use windows::{
    Win32::Networking::WinHttp::*,
    core::{HSTRING, w},
};
use zeroize::Zeroizing;

pub struct Endpoint {
    host: String,
    path: String,
    port: u16,
    secure: bool,
}
impl Endpoint {
    pub(crate) fn openai(&self) -> bool {
        self.host
            .trim_end_matches('.')
            .eq_ignore_ascii_case("api.openai.com")
    }

    fn normalize_key(&self, key: Zeroizing<String>) -> Zeroizing<String> {
        if self.openai() && key.trim().starts_with("sk-") {
            Zeroizing::new(key.trim().replace(r"\_", "_"))
        } else {
            key
        }
    }

    pub(crate) fn credentials(
        &self,
        model: &str,
        key: Zeroizing<String>,
    ) -> Result<Zeroizing<String>, &'static str> {
        let key = self.normalize_key(key);
        if model.is_empty()
            || model.len() > 120
            || !model
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"/._:-@".contains(&c))
        {
            return Err(tr!(
                "Проверьте имя модели. Допустимо до 120 латинских букв, цифр и знаков /._:-@."
            ));
        }
        if self.openai() && key.is_empty() {
            return Err(tr!("Для OpenAI укажите ключ API."));
        }
        if key.len() > 4096 || !key.bytes().all(|c| c.is_ascii_graphic()) {
            return Err(tr!(
                "Проверьте ключ API и уберите пробелы или переносы строк."
            ));
        }
        Ok(key)
    }

    pub fn parse(url: &str) -> Option<Self> {
        let (scheme, address) = url.split_once("://")?;
        let (authority, path) = address.split_once('/')?;
        let (host, port) = match authority.split_once(':') {
            Some((host, port)) if port.len() <= 5 && port.bytes().all(|c| c.is_ascii_digit()) => {
                (host, port.parse::<u16>().ok()?)
            }
            Some(_) => return None,
            None => (authority, if scheme == "https" { 443 } else { 80 }),
        };
        let secure = match scheme {
            "https" => true,
            "http" if host == "127.0.0.1" => false,
            _ => return None,
        };
        if host.is_empty()
            || host.len() > 253
            || port == 0
            || path.is_empty()
            || path.len() > 256
            || !host
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b".-".contains(&c))
            || !path
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"_./-".contains(&c))
        {
            return None;
        }
        Some(Self {
            host: host.to_owned(),
            port,
            path: format!("/{path}"),
            secure,
        })
    }
}

struct Handle(*mut c_void);
impl Handle {
    fn new(raw: *mut c_void) -> Result<Self, String> {
        if raw.is_null() {
            Err(tr!("Не удалось открыть соединение с API").into())
        } else {
            Ok(Self(raw))
        }
    }
}
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}

pub fn msg_prompt() -> &'static str {
    tr!(
        "По технологиям предположи роль проекта. Ответь по-русски в двух кратких предложениях. Укажи основание и неопределённость. Не предлагай команды."
    )
}
pub fn analyze(
    system: &'static str,
    endpoint: Endpoint,
    model: String,
    key: Zeroizing<String>,
    hints: String,
) -> Result<String, String> {
    let mut body = json!({"model":model,"messages":[
        {"role":"system","content":system},
        {"role":"user","content":hints}
    ]});
    if endpoint.openai() {
        body["store"] = json!(false);
        body["max_completion_tokens"] = json!(4096);
    }
    complete(endpoint, key, body.to_string())?.display_text(false)
}

fn status_error(status: u32) -> String {
    let hint = match status {
        300..=399 => tr!("Переадресация запрещена. Укажите конечный URL."),
        400 | 422 => tr!("Проверьте модель и поддержку Chat Completions."),
        401 => tr!("Проверьте, что ключ API скопирован полностью, без кавычек и префикса Bearer."),
        403 => tr!("Проверьте ключ и доступ к модели."),
        404 | 405 => tr!("Проверьте адрес Chat Completions и имя модели."),
        408 | 504 => tr!("Время ожидания истекло. Повторите позже."),
        429 => tr!("Проверьте квоту или повторите позже."),
        500..=599 => tr!("Сервис недоступен. Повторите позже."),
        _ => tr!("Проверьте настройки API."),
    };
    tr!(format!("API вернул HTTP {status}. {hint}"))
}

pub(crate) fn complete(
    endpoint: Endpoint,
    key: Zeroizing<String>,
    payload: String,
) -> Result<Reply, String> {
    let mut headers = Zeroizing::new(Vec::with_capacity(80 + key.len()));
    headers.extend("Content-Type: application/json\r\n".encode_utf16());
    if !key.is_empty() {
        headers.extend("Authorization: Bearer ".encode_utf16());
        headers.extend(key.encode_utf16());
        headers.extend("\r\n".encode_utf16());
    }
    drop(key);
    let fail =
        |_: windows::core::Error| tr!("Нет ответа API. Проверьте адрес и соединение.").to_string();
    let mut bytes = vec![];
    unsafe {
        let session = Handle::new(WinHttpOpen(
            w!("VeyShell"),
            WINHTTP_ACCESS_TYPE_NO_PROXY,
            None,
            None,
            0,
        ))?;
        WinHttpSetTimeouts(session.0, 5000, 7000, 10000, 60000).map_err(fail)?;
        let conn = Handle::new(WinHttpConnect(
            session.0,
            &HSTRING::from(endpoint.host),
            endpoint.port,
            0,
        ))?;
        let flags = if endpoint.secure {
            WINHTTP_FLAG_SECURE
        } else {
            Default::default()
        };
        let req = Handle::new(WinHttpOpenRequest(
            conn.0,
            w!("POST"),
            &HSTRING::from(endpoint.path),
            None,
            None,
            std::ptr::null(),
            flags,
        ))?;
        let disabled =
            WINHTTP_DISABLE_REDIRECTS | WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_AUTHENTICATION;
        WinHttpSetOption(
            Some(req.0),
            WINHTTP_OPTION_DISABLE_FEATURE,
            Some(&disabled.to_ne_bytes()),
        )
        .map_err(fail)?;
        let size = payload.len() as u32;
        WinHttpSendRequest(
            req.0,
            Some(&headers),
            Some(payload.as_ptr().cast()),
            size,
            size,
            0,
        )
        .map_err(fail)?;
        drop(headers);
        WinHttpReceiveResponse(req.0, null_mut()).map_err(fail)?;
        let mut status = 0u32;
        WinHttpQueryHeaders(
            req.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            None,
            Some((&raw mut status).cast()),
            &mut 4u32,
            null_mut(),
        )
        .map_err(fail)?;
        if status != 200 {
            return Err(status_error(status));
        }
        let started = Instant::now();
        loop {
            let mut buf = [0u8; 8192];
            let mut n = 0u32;
            WinHttpReadData(req.0, buf.as_mut_ptr().cast(), buf.len() as u32, &mut n)
                .map_err(fail)?;
            if n == 0 {
                break;
            }
            if bytes.len() + n as usize > 128 * 1024 || started.elapsed().as_secs() > 30 {
                return Err(tr!("Превышен лимит ответа").into());
            }
            bytes.extend_from_slice(&buf[..n as usize]);
        }
    }
    Reply::decode(&bytes)
}

pub(crate) fn hidden(ch: char) -> bool {
    ch.is_control()
        || matches!(ch, '\u{061c}'|'\u{200b}'..='\u{200f}'|'\u{2028}'..='\u{202e}'|'\u{2060}'..='\u{206f}'|'\u{feff}')
}

pub(crate) struct Reply {
    pub content: String,
    pub is_final: bool,
    truncated: bool,
}

impl Reply {
    pub(crate) fn decode(bytes: &[u8]) -> Result<Self, String> {
        #[derive(Deserialize)]
        struct Envelope {
            choices: Vec<Choice>,
        }
        #[derive(Deserialize)]
        struct Choice {
            message: Message,
            #[serde(default = "stop")]
            finish_reason: String,
        }
        fn stop() -> String {
            "stop".into()
        }
        #[derive(Deserialize)]
        struct Message {
            role: Option<String>,
            content: Option<String>,
            refusal: Option<IgnoredAny>,
            tool_calls: Option<Vec<IgnoredAny>>,
            function_call: Option<IgnoredAny>,
        }
        let reply: Envelope =
            serde_json::from_slice(bytes).map_err(|_| tr!("Ожидается ответ Chat Completions"))?;
        let single = reply.choices.len() == 1;
        let choice = reply
            .choices
            .into_iter()
            .next()
            .ok_or(tr!("В ответе API нет сообщения."))?;
        let msg = choice.message;
        if choice.finish_reason == "content_filter" || msg.refusal.is_some() {
            return Err(tr!("Модель отклонила запрос. Переформулируйте вопрос.").into());
        }
        Ok(Self {
            content: msg.content.ok_or(tr!("Ожидается ответ Chat Completions"))?,
            is_final: single
                && choice.finish_reason == "stop"
                && matches!(msg.role.as_deref(), None | Some("assistant"))
                && msg.tool_calls.is_none_or(|calls| calls.is_empty())
                && msg.function_call.is_none(),
            truncated: choice.finish_reason == "length",
        })
    }

    // Whitespace folding and removing hidden characters are for display only.
    // Structured replies must be validated against the original content.
    pub(crate) fn display_text(&self, paragraphs: bool) -> Result<String, String> {
        let limit = if paragraphs { 3000 } else { 800 };
        let mut clean = String::new();
        let mut used = 0;
        let mut separator = "";
        let mut truncated = self.truncated;
        for ch in self.content.chars() {
            if ch.is_whitespace() {
                if paragraphs && ch == '\n' {
                    separator = if separator.starts_with('\n') {
                        "\n\n"
                    } else {
                        "\n"
                    };
                } else if separator.is_empty() {
                    separator = " ";
                }
            } else if !hidden(ch) {
                if clean.is_empty() {
                    separator = "";
                }
                used += separator.len() + 1;
                if used > limit {
                    truncated = true;
                    break;
                }
                clean.push_str(separator);
                clean.push(ch);
                separator = "";
            }
        }
        if clean.is_empty() {
            return Err(tr!("Пустой ответ API").into());
        }
        if paragraphs && truncated {
            if clean.chars().count() == limit {
                clean.pop();
            }
            clean.push('…');
        }
        Ok(clean)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_credentials_policy_for_projects_and_diagnostics() {
        let public = Endpoint::parse("https://api.openai.com/v1/chat/completions").unwrap();
        let local = Endpoint::parse("http://127.0.0.1:8000/v1/chat/completions").unwrap();
        assert!(public.credentials("model", Zeroizing::default()).is_err());
        assert!(
            local
                .credentials("model@local", Zeroizing::default())
                .is_ok()
        );
        assert!(
            local
                .credentials("model", Zeroizing::new("x".repeat(4097)))
                .is_err()
        );
        assert!(
            local
                .credentials("model", Zeroizing::new("invalid\r\n".into()))
                .is_err()
        );
    }

    #[test]
    fn markdown_escapes_only_in_openai_keys() {
        let key = Zeroizing::new(" sk-proj-\\_test_2\n".to_owned());
        let provider = Endpoint::parse("https://example.test/v1/chat/completions").unwrap();
        assert_eq!(provider.normalize_key(key.clone()), key);
        let openai = Endpoint::parse("https://api.openai.com/v1/chat/completions").unwrap();
        assert_eq!(&*openai.normalize_key(key), "sk-proj-_test_2");
    }

    #[test]
    fn preserve_paragraphs_and_bound_output() {
        let decode_reply =
            |bytes: &[u8], paragraphs| Reply::decode(bytes)?.display_text(paragraphs);
        let reply = |s: &str| json!({"choices":[{"message":{"content":s}}]}).to_string();
        let text = reply("  Раз\tдва\r\n\n\n   Три\u{202e}\0\nЧетыре   ");
        assert_eq!(
            decode_reply(text.as_bytes(), true).unwrap(),
            "Раз два\n\nТри\nЧетыре"
        );
        assert_eq!(
            decode_reply(text.as_bytes(), false).unwrap(),
            "Раз два Три Четыре"
        );
        let long = reply(&"я".repeat(4000));
        let answer = decode_reply(long.as_bytes(), true).unwrap();
        assert!(answer.ends_with('…'));
        assert_eq!(answer.chars().count(), 3000);
        assert_eq!(
            decode_reply(long.as_bytes(), false).unwrap(),
            "я".repeat(800)
        );
        assert!(decode_reply(reply(" \n\u{2067}").as_bytes(), true).is_err());
        assert!(
            !decode_reply(br#"{"error":"token"}"#, true)
                .unwrap_err()
                .contains("token")
        );
    }
    #[test]
    fn restrict_transport() {
        for url in [
            "http://example.test/v1",
            "http://127.0.0.1@site/v1",
            "https://api.test/path?key=a",
            "http://127.0.0.1:0/v1",
            "http://127.0.0.1:+80/v1",
            "https://api.test:000443/v1",
            "https://x/\r\n",
        ] {
            assert!(Endpoint::parse(url).is_none());
        }
        assert!(Endpoint::parse("https://example.test/v1/chat/completions").is_some());
    }

    #[test]
    fn redirect_is_reported_without_following_or_echoing() {
        use std::{
            io::{Read, Write},
            net::TcpListener,
        };
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = server.local_addr().unwrap();
        let endpoint = Endpoint::parse(&format!("http://{addr}/v1/chat/completions")).unwrap();
        let worker = std::thread::spawn(move || {
            let (mut peer, _) = server.accept().unwrap();
            drop(server);
            peer.set_read_timeout(Some(std::time::Duration::from_secs(3)))
                .unwrap();
            let mut request = Vec::new();
            while !request.ends_with(b"\r\n\r\n{}") {
                let mut buf = [0; 1024];
                let n = peer.read(&mut buf).unwrap();
                assert!(n > 0 && request.len() < 8192);
                request.extend_from_slice(&buf[..n]);
            }
            assert!(
                !String::from_utf8_lossy(&request)
                    .to_lowercase()
                    .contains("authorization:")
            );
            write!(peer, "HTTP/1.1 307 Temporary Redirect\r\nLocation: http://{addr}/token\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
        });
        let error = complete(endpoint, Zeroizing::default(), "{}".into())
            .err()
            .unwrap();
        worker.join().unwrap();
        assert!(error.contains("307") && !error.contains("token"));
    }

    #[test]
    fn local_compatible_api() {
        use std::{
            io::{Read, Write},
            net::TcpListener,
        };
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = Endpoint::parse(&format!(
            "http://{}/v1/chat/completions",
            server.local_addr().unwrap()
        ))
        .unwrap();
        let worker = std::thread::spawn(move || {
            let (mut peer, _) = server.accept().unwrap();
            peer.set_read_timeout(Some(std::time::Duration::from_secs(3)))
                .unwrap();
            let mut buf = [0; 8192];
            let mut n = 0;
            loop {
                let read = peer.read(&mut buf[n..]).unwrap();
                assert!(read > 0);
                n += read;
                let data = String::from_utf8_lossy(&buf[..n]);
                let Some((headers, payload)) = data.split_once("\r\n\r\n") else {
                    continue;
                };
                let len = headers
                    .lines()
                    .find_map(|s| s.strip_prefix("Content-Length: "))
                    .unwrap()
                    .parse::<usize>()
                    .unwrap();
                if payload.len() < len {
                    continue;
                }
                assert!(headers.contains("Authorization: Bearer placeholder"));
                let json: serde_json::Value = serde_json::from_str(payload).unwrap();
                assert_eq!(json["messages"][1]["content"], "Go");
                assert_eq!(json["model"], "local");
                break;
            }
            let reply = json!({"choices":[{"message":{"content":"Go API"}}]}).to_string();
            write!(
                peer,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
                reply.len()
            )
            .unwrap();
        });
        assert_eq!(
            analyze(
                msg_prompt(),
                endpoint,
                "local".into(),
                Zeroizing::new("placeholder".into()),
                "Go".into()
            )
            .unwrap(),
            "Go API"
        );
        worker.join().unwrap();
    }
}
