use super::{Channel, ChannelMsg, Duration, Instant, Ssh, client, open, services, stop};
use std::fmt;
use tokio::time::timeout_at;
use veyra_i18n::tr;
use zeroize::Zeroizing;

const KEEP: usize = 32 * 1024;
const READ_LIMIT: usize = 2 * 1024 * 1024;
fn msg_interrupted() -> &'static str {
    tr!("Канал SSH прерван. Проверьте результат на сервере.")
}
fn msg_timeout() -> &'static str {
    tr!("Время ожидания истекло. Команда могла продолжить работу на сервере.")
}
fn msg_too_much() -> &'static str {
    tr!("Вывод превысил 2 МиБ. Чтение прервано. Проверьте состояние на сервере.")
}

/// Validation preserves the exact text. Approval belongs to the originating tab.
#[derive(Clone, PartialEq, Eq)]
pub struct Command(Zeroizing<String>);

impl fmt::Debug for Command {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Command([redacted])")
    }
}

impl Command {
    pub fn parse(text: &str) -> Result<Self, String> {
        if text.len() > 512
            || !text
                .chars()
                .all(|c| matches!(c,' '..='~'|'А'..='я'|'ё'|'Ё'))
        {
            return Err(tr!("Нужна строка до 512 байт. Допустимы печатные символы ASCII и буквы русского алфавита.").into());
        }
        if text.bytes().all(|b| b == b' ') {
            return Err(tr!("Пустая команда.").into());
        }
        Ok(Self(Zeroizing::new(text.to_owned())))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

pub struct Output {
    pub code: Option<u32>,
    pub stdout: String,
    pub stderr: String,
    pub note: String,
    pub truncated: bool,
}

impl Output {
    pub fn success(&self) -> bool {
        self.code == Some(0)
    }
}

#[derive(Default)]
struct Capture {
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    read: usize,
}

impl Capture {
    fn append(&mut self, stderr: bool, bytes: &[u8]) -> Result<(), &'static str> {
        let keep = bytes.len().min(KEEP.saturating_sub(self.read));
        let stream = if stderr {
            &mut self.stderr
        } else {
            &mut self.stdout
        };
        stream.extend_from_slice(&bytes[..keep]);
        self.read = self.read.saturating_add(bytes.len());
        if self.read > READ_LIMIT {
            return Err(msg_too_much());
        }
        Ok(())
    }

    fn finish(self, result: Result<u32, &'static str>) -> Output {
        let mut truncated = self.read > KEEP;
        let stdout = display(&self.stdout, KEEP, &mut truncated);
        let stderr = display(&self.stderr, KEEP - stdout.len(), &mut truncated);
        Output {
            code: result.ok(),
            stdout,
            stderr,
            note: result.err().unwrap_or_default().into(),
            truncated,
        }
    }
}

fn display(bytes: &[u8], limit: usize, truncated: &mut bool) -> String {
    // Decode after collecting packets so a split UTF-8 character stays intact.
    let mut text = String::new();
    for (i, line) in String::from_utf8_lossy(bytes).split('\n').enumerate() {
        if i > 0 {
            text.push('\n');
        }
        text.push_str(&services::clean(line, line.len()));
    }
    // Strip additional invisible format characters and variation selectors.
    text.retain(|ch| {
        (ch == '\n' || ch == ' ' || !ch.is_whitespace()) && !matches!(ch,
            '\u{ad}' | '\u{34f}' | '\u{600}'..='\u{605}' | '\u{6dd}' | '\u{70f}'
            | '\u{890}'..='\u{891}' | '\u{8e2}' | '\u{115f}'..='\u{1160}' | '\u{17b4}'..='\u{17b5}'
            | '\u{180b}'..='\u{180f}' | '\u{2060}'..='\u{2065}' | '\u{2800}' | '\u{3164}'
            | '\u{fe00}'..='\u{fe0f}' | '\u{ffa0}' | '\u{fff0}'..='\u{fffb}' | '\u{110bd}'
            | '\u{110cd}' | '\u{13430}'..='\u{1343f}' | '\u{1bca0}'..='\u{1bca3}'
            | '\u{1d173}'..='\u{1d17a}' | '\u{e0000}'..='\u{e0fff}'
        )
    });
    // Lossy conversion can expand invalid bytes to three-byte replacements.
    if text.len() > limit {
        text.truncate(text.floor_char_boundary(limit));
        *truncated = true;
    }
    text.shrink_to_fit();
    text
}

async fn receive(
    ch: &mut Channel<client::Msg>,
    capture: &mut Capture,
) -> Result<u32, &'static str> {
    ch.eof().await.map_err(|_| msg_interrupted())?;
    let mut code = None;
    while let Some(msg) = ch.wait().await {
        match msg {
            ChannelMsg::Data { data } => capture.append(false, &data)?,
            ChannelMsg::ExtendedData { data, .. } => capture.append(true, &data)?,
            ChannelMsg::ExitStatus { exit_status } if code.is_none() => code = Some(exit_status),
            ChannelMsg::Failure | ChannelMsg::OpenFailure(_) => {
                return Err(tr!("Сервер отклонил запрос SSH."));
            }
            ChannelMsg::ExitStatus { .. } | ChannelMsg::ExitSignal { .. } => {
                return Err(msg_interrupted());
            }
            ChannelMsg::Close => {
                return code.ok_or(tr!("Сервер закрыл канал без кода завершения."));
            }
            _ => {}
        }
    }
    Err(msg_interrupted())
}

pub enum Task {
    Line(Command),
    Bash(Script),
}

pub struct Script(Zeroizing<String>);
impl Script {
    pub fn parse(raw: &str) -> Result<Self, String> {
        let raw = raw.strip_prefix('\u{feff}').unwrap_or(raw);
        if raw.len() > 32768 || raw.trim().is_empty() {
            return Err(tr!("Нужен непустой Bash-файл до 32 КиБ.").into());
        }
        let text = Zeroizing::new(raw.replace("\r\n", "\n"));
        if text.chars().any(|c| (c.is_control() && !matches!(c,'\n'|'\t')) || matches!(c,'\u{061c}'|'\u{200b}'..='\u{200f}'|'\u{2028}'..='\u{202e}'|'\u{2060}'..='\u{206f}'|'\u{feff}')) {
            return Err(tr!("В сценарии есть скрытые управляющие символы.").into());
        }
        Ok(Self(text))
    }
    pub fn text(&self) -> &str {
        &self.0
    }
}

pub(super) async fn run(ssh: &Ssh, command: Command) -> Output {
    execute(ssh, Task::Line(command)).await
}

pub(super) async fn execute(ssh: &Ssh, task: Task) -> Output {
    let (cmd, seconds) = match &task {
        Task::Line(cmd) => (cmd.as_str(), 45),
        Task::Bash(_) => ("exec bash -se", 300),
    };
    let deadline = Instant::now() + Duration::from_secs(seconds);
    let mut capture = Capture::default();
    let Ok(mut ch) = open(ssh, cmd).await else {
        return capture.finish(Err(tr!(
            "Не удалось открыть канал SSH. Проверьте состояние на сервере."
        )));
    };
    let result = timeout_at(deadline, async {
        if let Task::Bash(script) = &task {
            ch.data(script.text().as_bytes())
                .await
                .map_err(|_| msg_interrupted())?;
        }
        receive(&mut ch, &mut capture).await
    })
    .await
    .unwrap_or(Err(msg_timeout()));
    if result.is_err() {
        stop(&ch).await;
    }
    capture.finish(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn script_has_one_normalized_preview_and_wire_text() {
        assert_eq!(
            Script::parse("\u{feff}echo ok\r\n").unwrap().text(),
            "echo ok\n"
        );
        for s in [" ", "x\0y", "x\rfoo", "x\u{202e}", &"a".repeat(32769)] {
            assert!(Script::parse(s).is_err());
        }
    }

    #[test]
    fn validation_preserves_exact_bytes_and_redacts_debug() {
        let text = "  printf '%s' 'A  B' | wc -c  ";
        let cmd = Command::parse(text).unwrap();
        assert_eq!(cmd.as_str(), text);
        assert_ne!(cmd, Command::parse(text.trim()).unwrap());
        assert_eq!(format!("{cmd:?}"), "Command([redacted])");
        assert!(Command::parse(&"x".repeat(512)).is_ok());
        let russian = "ls -d -- 'Мой проект'";
        assert_eq!(Command::parse(russian).unwrap().as_str(), russian);
        assert!(Command::parse(&"я".repeat(257)).is_err());
        for bad in [
            "",
            "  ",
            "a\nb",
            "a\r",
            "\tb",
            "a\x7f",
            "\x1b",
            "a\0",
            "x\u{ad}y",
            "a\u{202e}",
            &"a".repeat(513),
        ] {
            assert!(Command::parse(bad).is_err());
        }
    }

    #[test]
    fn output_is_separate_and_clean_across_packets() {
        let mut capture = Capture::default();
        let data = "тест\n\x1b[31mred\x1b[0m\u{2060}\u{202e}\u{ad}\u{a0}\u{e0020}\0".as_bytes();
        capture.append(false, &data[..3]).unwrap();
        capture.append(true, b"err\x1b]52;hidden\x07").unwrap();
        capture.append(false, &data[3..]).unwrap();
        let out = capture.finish(Ok(7));
        assert_eq!(out.stdout, "тест\nred");
        assert_eq!(out.stderr, "err");
        assert_eq!(out.code, Some(7));
        assert!(!out.success() && !out.truncated && out.note.is_empty());
    }

    #[test]
    fn shared_limits_distinguish_clipping_from_interruption() {
        let mut capture = Capture::default();
        capture.append(true, b"err").unwrap();
        capture.append(false, &[b'a'; KEEP]).unwrap();
        let out = capture.finish(Ok(0));
        assert_eq!(out.stdout.len() + out.stderr.len(), KEEP);
        assert!(out.success() && out.truncated);

        let mut capture = Capture::default();
        for _ in 0..READ_LIMIT / KEEP {
            capture.append(false, &[b'x'; KEEP]).unwrap();
        }
        assert_eq!(capture.append(true, b"x"), Err(msg_too_much()));
        let out = capture.finish(Err(msg_too_much()));
        assert!(out.code.is_none() && out.truncated && !out.success());
        assert_eq!(out.note, msg_too_much());
    }

    #[test]
    fn invalid_utf8_cannot_expand_past_the_display_budget() {
        let mut capture = Capture::default();
        capture.append(false, b"ok").unwrap();
        capture.append(true, &[0xff; KEEP - 2]).unwrap();
        let out = capture.finish(Err(msg_timeout()));
        assert!(out.stdout.len() + out.stderr.len() <= KEEP);
        assert!(out.code.is_none() && out.truncated && !out.success());
        assert_eq!(out.note, msg_timeout());
    }
}
