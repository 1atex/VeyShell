use super::*;
use std::collections::VecDeque;
use veyra_i18n::tr;
use windows::Win32::Foundation::HWND;

const CAP: usize = 256 * 1024;
const ROWS: usize = 1000;
const PRIORITIES: [Option<u8>; 4] = [None, Some(3), Some(4), Some(6)];
struct Line {
    id: u64,
    text: Box<str>,
    severity: u8,
    matched: bool,
}

pub(super) struct Log {
    pub query: Option<LogQuery>,
    source: Source,
    name: String,
    generation: u64,
    sequence: u64,
    lines: VecDeque<Line>,
    matches: usize,
    bytes: usize,
    skipped: usize,
    counts: [usize; 3],
    updated: Option<std::time::Instant>,
    level: usize,
    offset: usize,
    pub query_text: String,
    pub error: String,
}

impl Default for Log {
    fn default() -> Self {
        Self {
            query: None,
            source: Source::Journal,
            name: tr!("Журнал системы").into(),
            generation: 0,
            sequence: 0,
            lines: VecDeque::new(),
            matches: 0,
            bytes: 0,
            skipped: 0,
            counts: [0; 3],
            updated: None,
            level: 0,
            offset: 0,
            query_text: String::new(),
            error: String::new(),
        }
    }
}
impl Log {
    pub(super) fn platform(&mut self, freebsd: bool) {
        // An in-flight Journal query is already routed by the SSH worker.
        // Retain its generation and don't implicitly start a new stream.
        if freebsd && self.source == Source::Journal {
            self.source = Source::Messages;
            self.name = "/var/log/messages".into();
            self.level = 0;
        } else if !freebsd && matches!(self.source, Source::Messages | Source::Auth) {
            self.source = Source::Journal;
            self.name = tr!("Журнал системы").into();
            self.level = 0;
        }
    }
    pub fn select(&mut self, source: Source, name: String) {
        self.source = source;
        self.name = name;
        self.level = 0;
        self.query_text.clear();
        self.start(false);
    }
    fn start(&mut self, follow: bool) {
        self.generation += 1;
        self.query = Some(LogQuery {
            id: self.generation,
            source: self.source.clone(),
            follow,
            priority: PRIORITIES[self.level],
        });
        self.error.clear();
        self.offset = 0;
        self.lines.clear();
        self.matches = 0;
        self.counts = [0; 3];
        self.updated = None;
        self.skipped = 0;
        self.bytes = 0;
    }
    pub fn stop(&mut self) {
        self.query = None;
    }
    pub fn current(&self, id: u64) -> bool {
        self.query.as_ref().is_some_and(|q| q.id == id)
    }
    pub fn append(&mut self, rows: Vec<String>, skipped: usize) {
        self.updated = Some(std::time::Instant::now());
        self.skipped = self.skipped.saturating_add(skipped);
        let filter = self.query_text.to_lowercase();
        for row in rows {
            let matched = matches_text(&row, &filter);
            if self.offset != 0 && matched {
                self.offset += 1;
            }
            self.sequence += 1;
            let severity = severity(&row);
            self.counts[severity as usize] += 1;
            self.bytes += row.len();
            self.matches += usize::from(matched);
            self.lines.push_back(Line {
                id: self.sequence,
                text: row.into_boxed_str(),
                severity,
                matched,
            });
            while self.bytes > CAP || self.lines.len() > ROWS {
                if let Some(old) = self.lines.pop_front() {
                    self.counts[old.severity as usize] -= 1;
                    self.bytes -= old.text.len();
                    self.matches -= usize::from(old.matched);
                    self.skipped = self.skipped.saturating_add(1);
                }
            }
        }
        self.offset = self.offset.min(self.matches.saturating_sub(1));
    }
    pub(super) fn summary(&self) -> Option<context::Summary> {
        let age = self.updated?.elapsed().as_secs();
        if self.lines.is_empty() || !self.error.is_empty() {
            return None;
        }
        let source = match self.source {
            Source::Journal => tr!("журнал системы"),
            Source::Messages => "messages",
            Source::Auth => "auth.log",
            Source::Rc(_) => tr!("служба rc.d"),
            Source::Service(_) => tr!("служба systemd"),
            Source::Docker(_) => tr!("контейнер Docker"),
        };
        let level =
            PRIORITIES[self.level].map_or(String::new(), |v| tr!(format!(", приоритет 0–{v}")));
        Some(context::Summary {
            brief: tr!(format!(
                "Строк {}   ·   С ошибкой {}   ·   С предупреждением {}",
                self.lines.len(),
                self.counts[2],
                self.counts[1]
            )),
            message: tr!(format!(
                "Логи · {source}{level}, в буфере {} строк, по ключевым словам · строк с ошибкой {}, с предупреждением {}, вне буфера {}. Число инцидентов неизвестно · {age} с назад",
                self.lines.len(),
                self.counts[2],
                self.counts[1],
                self.skipped
            )),
        })
    }
    pub fn refilter(&mut self) {
        let q = self.query_text.to_lowercase();
        self.offset = 0;
        self.matches = 0;
        for line in &mut self.lines {
            line.matched = matches_text(&line.text, &q);
            self.matches += usize::from(line.matched);
        }
    }
    fn filtered(&self) -> impl DoubleEndedIterator<Item = &Line> {
        self.lines.iter().filter(|line| line.matched)
    }
    pub fn action(&mut self, op: Op, hwnd: HWND, visible: usize) {
        let follow = self.query.as_ref().is_some_and(|q| q.follow);
        match op {
            Op::Refresh => self.start(false),
            Op::Follow => {
                if follow {
                    self.stop()
                } else {
                    self.start(true)
                }
            }
            Op::Level if matches!(self.source, Source::Journal | Source::Service(_)) => {
                self.level = (self.level + 1) % PRIORITIES.len();
                self.start(follow);
            }
            Op::Scroll(step) => {
                let max = self.matches.saturating_sub(visible);
                self.offset = self
                    .offset
                    .min(max)
                    .saturating_add_signed(step.saturating_neg())
                    .min(max)
            }
            Op::Tail => self.offset = 0,
            Op::Line(id) => {
                if let Some(Line { text: line, .. }) = self.filtered().find(|line| line.id == id)
                    && dialog(
                        hwnd,
                        &tr!(format!("{line}\n\nСкопировать строку?")),
                        MB_ICONQUESTION | MB_YESNO | MB_DEFBUTTON2,
                    ) == IDYES
                {
                    let _ = copy(hwnd, line);
                }
            }
            Op::CopyLogs => {
                let mut text = String::new();
                for line in self.filtered() {
                    text.push_str(&line.text);
                    text.push_str("\r\n");
                }
                if !text.is_empty() {
                    let _ = copy(hwnd, &text);
                }
            }
            _ => {}
        }
    }
}
fn severity(line: &str) -> u8 {
    let lower = line.to_ascii_lowercase();
    if ["error", "fatal", "failed", "panic", "critical"]
        .iter()
        .any(|v| lower.contains(v))
    {
        2
    } else {
        u8::from(lower.contains("warn"))
    }
}
fn matches_text(text: &str, lower: &str) -> bool {
    lower.is_empty() || text.to_lowercase().contains(lower)
}
pub(super) fn layout(r: Rect, compact: bool) -> (f32, usize) {
    let h = if compact { 20. } else { 25. };
    (h, ((r.h - 157.) / h).floor().max(1.) as usize)
}
impl Frame<'_> {
    pub(super) fn logs(&self, r: Rect, log: &Log) {
        let (p, c) = (&self.p, self.c);
        let (x, y, w) = (r.x, r.y, r.w);
        let end = x + w;
        let follow = log.query.as_ref().is_some_and(|q| q.follow);
        self.filter(
            rect(x, y, w - 436., 40.),
            &log.query_text,
            tr!("Найти в логах"),
        );
        self.button(
            rect(end - 429., y, 139., 40.),
            Watch(Op::Journal),
            if matches!(log.source, Source::Messages | Source::Auth) {
                "messages"
            } else {
                tr!("Системный")
            },
            "article",
            log.source == Source::Messages,
        );
        if matches!(log.source, Source::Messages | Source::Auth) {
            self.button(
                rect(end - 283., y, 145., 40.),
                Watch(Op::Auth),
                "auth.log",
                "lock",
                log.source == Source::Auth,
            );
        } else if matches!(log.source, Source::Docker(_)) {
            self.button(
                rect(end - 283., y, 145., 40.),
                Go(Docker),
                tr!("Контейнеры"),
                "deployed_code",
                false,
            );
        } else {
            self.button(
                rect(end - 283., y, 145., 40.),
                Watch(Op::Level),
                [
                    tr!("Все уровни"),
                    tr!("Ошибки"),
                    tr!("До warning"),
                    tr!("До info"),
                ][log.level],
                "",
                log.level > 0,
            );
        }
        self.button(
            rect(end - 131., y, 131., 40.),
            Watch(Op::Follow),
            if follow {
                tr!("Остановить")
            } else {
                tr!("Поток")
            },
            if follow { "stop" } else { "play_arrow" },
            !follow,
        );
        let b = rect(x, y + 51., w, r.h - 51.);
        c.fill(b, 22., p.card);
        c.dot(x + 22., b.y + 26., 4., if follow { p.green } else { p.sub });
        c.label(
            rect(x + 36., b.y + 6., w - 232., 40.),
            &log.name,
            Font::Title,
            p.ink,
        );
        self.ib(end - 133., b.y + 8., Watch(Op::CopyLogs), "content_copy");
        self.ib(end - 92., b.y + 8., Watch(Op::Scroll(-8)), "arrow_upward");
        self.ib(
            end - 50.,
            b.y + 8.,
            Watch(Op::Scroll(8)),
            "keyboard_arrow_down",
        );
        let count = log.matches;
        let (h, visible) = layout(r, self.d.compact);
        let limit = count - log.offset.min(count.saturating_sub(visible));
        let first = limit.saturating_sub(visible);
        let bottom = b.y + b.h - 44.;
        let inner = rect(x + 8., b.y + 52., w - 16., bottom - b.y - 56.);
        c.fill(inner, 14., p.base);
        if count == 0 {
            let text = if !log.error.is_empty() {
                log.error.as_str()
            } else if !log.lines.is_empty() {
                tr!("Совпадений нет")
            } else if log.query.is_some() {
                tr!("Ожидание строк…")
            } else {
                tr!("Журнал пуст или недоступен этому пользователю")
            };
            c.center(inner.inset(12.), text, Font::Body, p.sub);
        }
        for (n, entry) in log
            .filtered()
            .rev()
            .skip(count - limit)
            .take(visible)
            .enumerate()
        {
            let i = limit - first - n - 1;
            let line = &entry.text;
            let row = rect(x + 11., inner.y + 3. + h * i as f32, w - 22., h);
            let a = Watch(Op::Line(entry.id));
            if self.d.hover == Some(a) {
                c.fill(row, 8., p.high);
            }
            let color = match entry.severity {
                2 => p.error,
                1 => p.amber,
                _ => p.ink,
            };
            let stamp = if line.as_bytes().get(10) == Some(&b'T')
                && line.as_bytes().get(4) == Some(&b'-')
            {
                line.find(' ')
            } else {
                None
            };
            if let Some(pos) = stamp
                && let Some(time) = line.get(11..19)
            {
                c.label(rect(x + 19., row.y, 82., h), time, Font::SmallMono, p.sub);
                c.label(
                    rect(x + 100., row.y, w - 125., h),
                    &line[pos + 1..],
                    Font::SmallMono,
                    color,
                );
            } else {
                c.label(
                    rect(x + 19., row.y, w - 40., h),
                    line,
                    Font::SmallMono,
                    color,
                );
            }
            self.bind(row, a);
        }
        let status = if follow {
            tr!("Поток · до 10 мин")
        } else if log.query.is_some() {
            tr!("Загрузка")
        } else {
            tr!("Снимок")
        };
        let note = if log.skipped > 0 {
            tr!(format!("   ·   Вне буфера {}", log.skipped))
        } else {
            "   ·   UTC".into()
        };
        self.small(
            rect(x + 19., bottom, w - 175., 40.),
            &tr!(format!(
                "{status}   ·   {}–{limit} из {count}{note}",
                first + usize::from(count > 0)
            )),
        );
        if limit < count {
            self.button(
                rect(end - 124., bottom + 2., 109., 34.),
                Watch(Op::Tail),
                tr!("В конец"),
                "keyboard_arrow_down",
                false,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn filter_tracks_appends_evictions_and_refresh() {
        let mut log = Log::default();
        log.start(true);
        log.append(vec!["ОШИБКА".into(), "info".into(), "ошибка 2".into()], 0);
        log.query_text = "Ошибка".into();
        log.refilter();
        assert_eq!(log.matches, 2);
        log.action(Op::Scroll(-1), HWND::default(), 1);
        log.append(vec!["irrelevant".into(), "ошибка 3".into()], 0);
        assert_eq!(log.offset, 2);
        assert_eq!(log.matches, 3);
        assert_eq!(log.filtered().rev().nth(log.offset).unwrap().id, 1);
        log.append(vec!["info".into(); ROWS - 4], 0);
        assert_eq!(log.matches, 2);
        assert_eq!(log.offset, 1);
        assert_eq!(log.filtered().next().unwrap().id, 3);
        log.start(false);
        assert_eq!(log.matches, 0);
        log.append(vec!["info".into()], 0);
        assert_eq!(log.matches, 0);
        log.query_text.clear();
        log.refilter();
        assert_eq!(log.matches, 1);
    }
    #[test]
    fn aggregate_excludes_messages_and_evicted_rows() {
        let mut log = Log::default();
        log.select(Source::Journal, String::new());
        log.append(vec!["ERROR first".into(), "WARN private".into()], 7);
        log.append(vec!["INFO private".to_owned(); ROWS - 1], 0);
        let s = log.summary().unwrap();
        assert_eq!(log.counts, [999, 1, 0]);
        assert!(!s.message.contains("private") && !s.brief.contains("private"));
        assert!(s.message.contains("вне буфера 8"));
        assert!(s.message.contains("строк с ошибкой 0, с предупреждением 1"));
        log.start(false);
        assert!(log.summary().is_none());
    }
    #[test]
    fn bsd_detection_preserves_in_flight_generation_without_starting_logs() {
        let mut log = Log::default();
        log.platform(true);
        assert!(log.query.is_none());
        assert_eq!(log.source, Source::Messages);
        log.platform(false);
        log.select(Source::Journal, String::new());
        let id = log.query.as_ref().unwrap().id;
        log.platform(true);
        assert!(log.current(id));
        log.select(Source::Auth, "/var/log/auth.log".into());
        assert!(!log.current(id));
        assert!(log.query.as_ref().unwrap().priority.is_none());
    }
    #[test]
    fn bounded_buffer_and_generation() {
        let mut log = Log::default();
        log.start(true);
        assert!(log.current(1));
        for _ in 0..2000 {
            log.append(vec!["x".repeat(1024)], 0);
        }
        assert_eq!(log.bytes, CAP);
        assert_eq!(log.lines.len(), 256);
        assert_eq!(log.skipped, 1744);
        log.select(Source::Journal, String::new());
        assert!(!log.current(1));
        assert_eq!(log.bytes, 0);
    }
}
