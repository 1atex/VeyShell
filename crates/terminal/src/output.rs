use super::{Column, Point, Replies, Term};
use alacritty_terminal::vte::{Params, Parser, Perform};
use std::collections::VecDeque;

const LIMIT: usize = 512 * 1024;
const COMMANDS: usize = 100;
const RETAIN_SCRATCH: usize = 8192;

#[cfg(test)]
mod tests;

#[derive(Debug, PartialEq)]
pub enum OutputError {
    Unavailable,
    Empty,
    TooLarge,
}

#[derive(Default)]
pub(super) struct History {
    parser: Parser,
    capture: Capture,
}

#[derive(Default, PartialEq)]
enum Phase {
    #[default]
    Idle,
    Echo,
    Running,
    Marked,
}

#[derive(Default)]
struct Capture {
    phase: Phase,
    alternate: bool,
    legacy_switch: bool,
    hidden: bool,
    bracketed: bool,
    zle: bool,
    prompt: Option<String>,
    line: String,
    carriage: bool,
    current: String,
    overflow: bool,
    saved: VecDeque<Option<Box<str>>>,
    bytes: usize,
}

impl History {
    pub fn feed(&mut self, mut data: &[u8], mut render: impl FnMut(&[u8])) {
        // ncurses MC uses DEC 47, while Alacritty only switches grids on 1049.
        // Stop at the parsed CSI boundary so a following erase stays on the
        // correct grid, even if the SSH packet started mid-sequence.
        while !data.is_empty() {
            let n = self
                .parser
                .advance_until_terminated(&mut self.capture, data);
            render(&data[..n]);
            if std::mem::take(&mut self.capture.legacy_switch) {
                render(if self.capture.alternate {
                    b"\x1b[?1049h"
                } else {
                    b"\x1b[?1049l"
                });
            }
            data = &data[n..];
        }
    }

    pub fn input(&mut self, enter: bool, term: &Term<Replies>) {
        let c = &mut self.capture;
        if let Some(prefix) = c.prompt_offset() {
            c.line.truncate(prefix);
            c.finish(true);
        }
        if c.phase == Phase::Idle {
            if !c.bracketed && c.prompt.is_none() {
                let point = term.grid().cursor.point;
                let start = Point::new(point.line, Column(0));
                let end = Point::new(point.line, Column(point.column.0.saturating_sub(1)));
                c.prompt = Some(term.bounds_to_string(start, end));
            }
            if enter {
                c.phase = Phase::Echo;
            }
        } else if enter && c.phase == Phase::Running && !c.bracketed {
            // An unrecognized prompt or nested program must not merge two inputs.
            c.discard();
            c.phase = Phase::Echo;
        }
    }

    pub fn count(&self) -> usize {
        let c = &self.capture;
        (c.saved.len() + usize::from(c.prompt_offset().is_some())).min(COMMANDS)
    }

    pub fn last(&self, n: usize) -> Result<String, OutputError> {
        let c = &self.capture;
        if n == 0 || n > self.count() {
            return Err(OutputError::Unavailable);
        }
        let pending = c.prompt_offset();
        let start = c.saved.len() + usize::from(pending.is_some()) - n;
        let mut text = String::new();
        for part in c
            .saved
            .iter()
            .skip(start)
            .map(Option::as_deref)
            .chain(pending.map(|_| (!c.overflow).then_some(c.current.as_str())))
        {
            let part = part.ok_or(OutputError::TooLarge)?;
            if part.is_empty() {
                continue;
            }
            if !text.is_empty() && !text.ends_with('\n') {
                text.push('\n');
            }
            text.push_str(part);
        }
        if let Some(prefix) = pending
            && prefix > 0
        {
            if c.current.len() + prefix > LIMIT {
                return Err(OutputError::TooLarge);
            }
            if c.current.is_empty() && !text.is_empty() && !text.ends_with('\n') {
                text.push('\n');
            }
            text.push_str(&c.line[..prefix]);
        }
        if text.is_empty() {
            return Err(OutputError::Empty);
        }
        Ok(text.replace('\n', "\r\n"))
    }
}

impl Capture {
    fn prompt_offset(&self) -> Option<usize> {
        if self.phase != Phase::Running || self.bracketed {
            return None;
        }
        if let Some(p) = self.prompt.as_deref().filter(|p| !p.trim().is_empty())
            && let Some(prefix) = self.line.trim_end().strip_suffix(p.trim_end())
        {
            return Some(prefix.len());
        }
        self.line
            .trim_end()
            .ends_with(['$', '#', '>', '%', '❯', '➜', 'λ', '›'])
            .then_some(0)
    }

    fn reset_line(&mut self) {
        self.line.clear();
        self.carriage = false;
    }

    fn flush_line(&mut self, newline: bool) {
        if self.current.len() + self.line.len() + usize::from(newline) > LIMIT {
            self.mark_overflow();
        }
        if !self.overflow {
            if self.current.is_empty() && self.line.len() > RETAIN_SCRATCH {
                std::mem::swap(&mut self.current, &mut self.line);
            } else {
                self.current.push_str(&self.line);
            }
            if newline {
                self.current.push('\n');
            }
        }
        self.reset_line();
    }

    fn mark_overflow(&mut self) {
        // Keep parsing the prompt, but this command can only return TooLarge.
        // A plain PTY may sit idle at the prompt until the next keystroke.
        if !self.overflow {
            self.current = String::new();
            self.overflow = true;
        }
    }

    fn finish(&mut self, include_tail: bool) {
        if !matches!(self.phase, Phase::Running | Phase::Marked) {
            return;
        }
        if include_tail {
            self.flush_line(false);
        }
        let part = (!self.overflow).then(|| std::mem::take(&mut self.current).into_boxed_str());
        self.bytes += part.as_ref().map_or(0, |s| s.len());
        self.saved.push_back(part);
        while self.saved.len() > COMMANDS || self.bytes > LIMIT {
            if let Some(Some(s)) = self.saved.pop_front() {
                self.bytes -= s.len();
            }
        }
        self.discard();
    }

    fn discard(&mut self) {
        self.reset_line();
        self.prompt = None;
        self.current.clear();
        // Don't retain large scratch buffers after a long or abandoned command.
        for scratch in [&mut self.line, &mut self.current] {
            if scratch.capacity() > RETAIN_SCRATCH {
                *scratch = String::new();
            }
        }
        self.overflow = false;
        self.phase = Phase::Idle;
    }

    fn recording(&self) -> bool {
        !self.alternate && matches!(self.phase, Phase::Running | Phase::Marked)
    }
}

impl Perform for Capture {
    fn terminated(&self) -> bool {
        self.legacy_switch
    }

    fn print(&mut self, ch: char) {
        if !self.recording() || self.hidden || ch.is_control() {
            return;
        }
        if self.carriage {
            self.reset_line();
        }
        if self.line.len() + ch.len_utf8() <= LIMIT {
            self.line.push(ch);
        } else {
            self.mark_overflow();
        }
    }

    fn execute(&mut self, byte: u8) {
        if self.alternate {
            return;
        }
        if byte == b'\n' && self.phase == Phase::Echo {
            self.phase = Phase::Running;
        } else if self.recording() {
            match byte {
                b'\n' => self.flush_line(true),
                b'\r' => {
                    self.carriage = true;
                    // Zsh prints a padded end-of-line marker before redrawing its prompt.
                    if self.zle && self.phase == Phase::Running && self.line.ends_with("   ") {
                        let end = self.line.trim_end();
                        if end.ends_with(['%', '#']) {
                            self.line.truncate(end.len() - 1);
                            self.finish(true);
                        }
                    }
                }
                8 => {
                    self.line.pop();
                }
                b'\t' if self.line.len() < LIMIT => self.line.push('\t'),
                _ => {}
            }
        }
    }

    fn osc_dispatch(&mut self, params: &[&[u8]], _: bool) {
        if self.alternate || !matches!(params.first().copied(), Some(b"133" | b"633")) {
            return;
        }
        match params.get(1).copied() {
            Some(b"C") => {
                self.discard();
                self.phase = Phase::Marked;
            }
            Some(b"D" | b"A") => {
                self.finish(true);
                self.phase = Phase::Idle;
            }
            _ => {}
        }
    }

    fn csi_dispatch(&mut self, params: &Params, inter: &[u8], ignore: bool, action: char) {
        if ignore {
            return;
        }
        if inter == b"?" && matches!(action, 'h' | 'l') {
            for p in params {
                match p {
                    [47 | 1047 | 1049] => {
                        self.alternate = action == 'h';
                        self.legacy_switch |= p[0] != 1049;
                    }
                    [2004] if !self.alternate => {
                        self.bracketed = true;
                        if action == 'l' {
                            self.zle = self.phase == Phase::Echo;
                        } else if self.phase == Phase::Running {
                            self.finish(!self.zle);
                        }
                    }
                    _ => {}
                }
            }
        } else if action == 'm' {
            let mut colors = params.iter();
            while let Some(p) = colors.next() {
                match p {
                    [0 | 28] => self.hidden = false,
                    [8] => self.hidden = true,
                    [38 | 48 | 58] => match colors.next() {
                        Some([2]) => {
                            colors.nth(2);
                        }
                        Some([5]) => {
                            colors.next();
                        }
                        _ => {}
                    },
                    _ => {}
                }
            }
        } else if action == 'K' && (self.carriage || params.iter().next() == Some(&[2][..])) {
            self.reset_line();
        }
    }
}
