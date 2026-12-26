use super::shell::Item;
use super::*;
use veyra_i18n::tr;
use veyra_ssh::monitor::shell::Output;

fn code_lines(mut text: &str, cols: usize) -> impl Iterator<Item = &str> {
    std::iter::from_fn(move || {
        if text.is_empty() {
            return None;
        }
        let width = text.char_indices().nth(cols).map_or(text.len(), |(i, _)| i);
        let (part, rest) = text.split_at(width);
        text = rest;
        Some(part)
    })
}

struct Layout {
    code: Rect,
    panel: Rect,
    cols: usize,
    rows: usize,
    width: usize,
}
impl Layout {
    fn new(r: Rect, item: &Item) -> Self {
        let cols = ((r.w - 52.) / 10.).floor().max(1.) as usize;
        let lines = item
            .proposal
            .command
            .as_str()
            .chars()
            .count()
            .div_ceil(cols);
        let code = rect(r.x, r.y + 69., r.w, 62. + 23. * lines as f32);
        let top = code.y + code.h + 10.;
        let panel = rect(r.x, top, r.w, (r.y + r.h - 100. - top).max(100.));
        Self {
            code,
            panel,
            cols,
            rows: ((panel.h - 67.) / 23.).floor().max(1.) as usize,
            width: ((panel.w - 78.) / 9.3).floor().max(1.) as usize,
        }
    }
}
#[derive(Clone, Copy)]
enum Kind {
    Heading,
    Info,
    Standard,
    Error,
}

fn content<'a>(
    item: &'a Item,
    summary: &'a str,
    cols: usize,
) -> impl Iterator<Item = (Kind, &'a str)> {
    use Kind::*;
    let (purpose, risk) = if item.edited {
        (
            tr!("Текст изменён вручную."),
            tr!("Оценка модели относилась к исходной команде. Проверьте последствия изменений."),
        )
    } else {
        (item.proposal.purpose.as_str(), item.proposal.risk.as_str())
    };
    let mut fields = Vec::with_capacity(8);
    if let Some(out) = &item.result {
        if !out.note.is_empty() {
            fields.push((Error, out.note.as_str()));
        }
        if out.truncated {
            fields.push((Error, tr!("Показано только начало вывода · лимит 32 КиБ")));
        }
        if !out.stdout.is_empty() {
            fields.extend([(Heading, "stdout"), (Standard, out.stdout.as_str())]);
        }
        if !out.stderr.is_empty() {
            fields.extend([(Heading, "stderr"), (Error, out.stderr.as_str())]);
        }
        if fields.is_empty() {
            fields.push((Info, tr!("Процесс завершился без вывода.")));
        }
    } else {
        fields.extend([
            (Heading, tr!("Цель")),
            (Info, purpose),
            (Info, ""),
            (Heading, tr!("Что может измениться")),
            (Info, risk),
        ]);
        if !item.edited && !summary.is_empty() {
            fields.extend([
                (Info, ""),
                (Heading, tr!("Комментарий модели")),
                (Info, summary),
            ]);
        }
    }
    fields
        .into_iter()
        .flat_map(move |(kind, line)| reader::wrap(line, cols).map(move |part| (kind, part)))
}

impl Shell {
    pub(super) fn scroll(&mut self, r: Rect, n: i32, summary: &str) {
        let item = &self.items[self.current];
        let l = Layout::new(r, item);
        let last = content(item, summary, l.width)
            .count()
            .saturating_sub(l.rows);
        self.offset = self
            .offset
            .min(last)
            .saturating_add_signed(n as isize)
            .min(last);
    }
}

impl Frame<'_> {
    pub(super) fn command_console(&self, r: Rect) {
        let tab = &self.app.tabs[self.app.current];
        let s = &tab.shell;
        let item = &s.items[s.current];
        let l = Layout::new(r, item);
        let (c, p) = (self.c, &self.p);
        let (x, y, w, end, bottom) = (r.x, r.y, r.w, r.x + r.w, r.y + r.h - 57.);
        let badge = rect(x, y + 1., 52., 52.);
        c.shape(badge, 0, 3, 1., p.sel);
        c.symbol("terminal", badge, 28., p.fg);
        c.label(
            rect(x + 65., y - 4., w - 260., 38.),
            tr!("Команды SSH"),
            Font::Brand,
            p.ink,
        );
        self.small(
            rect(x + 66., y + 33., w - 260., 21.),
            &super::super::projects::server(tab),
        );
        let nav = |i, n, icon| self.ib(i, y + 8., Ask(Action::SwitchCommand(n)), icon);
        if s.current > 0 && !s.running() {
            nav(end - 171., -1, "chevron_left");
        }
        if s.current + 1 < s.items.len() && !s.running() {
            nav(end - 38., 1, "chevron_right");
        }
        c.fill(rect(end - 130., y + 7., 86., 39.), 19., p.high);
        c.center(
            rect(end - 130., y + 7., 86., 39.),
            &format!("{} / {}", s.current + 1, s.items.len()),
            Font::Heavy,
            p.ink,
        );
        let code = l.code;
        c.fill(code, 22., p.warm);
        let command = item.proposal.command.as_str();
        let caption = if item.edited {
            tr!("Изменено вручную")
        } else {
            tr!("Предложение ИИ")
        };
        c.label(
            rect(x + 20., code.y + 10., w - 188., 24.),
            &tr!(format!(
                "{caption}{}",
                if command.is_ascii() {
                    ""
                } else {
                    "   ·   есть кириллица"
                }
            )),
            Font::Heavy,
            p.fg,
        );
        self.small(
            rect(end - 161., code.y + 10., 145., 24.),
            &tr!(format!("SSH exec   ·   {} Б", command.len())),
        );
        for (i, piece) in code_lines(command, l.cols).enumerate() {
            c.label(
                rect(x + 21., code.y + 41. + i as f32 * 23., w - 42., 24.),
                piece,
                Font::Mono,
                p.ink,
            );
        }
        let card = l.panel;
        c.fill(card, 23., p.card);
        let good = item.result.as_ref().is_some_and(Output::success);
        let title = if s.running() {
            tr!("Выполняется на сервере…").into()
        } else if let Some(out) = &item.result {
            match out.code {
                Some(0) => tr!("Выполнено   ·   код 0").into(),
                Some(code) => tr!(format!("Ошибка   ·   код {code}")),
                None => tr!("Результат не подтверждён").into(),
            }
        } else if s.fresh() {
            tr!("Проверка перед запуском").into()
        } else {
            tr!("Срок подтверждения истёк").into()
        };
        let ink = if good { p.green } else { p.fg };
        c.symbol(
            if good {
                "check"
            } else if item.result.is_some() {
                "error"
            } else {
                "lock"
            },
            rect(x + 15., card.y + 10., 30., 32.),
            20.,
            ink,
        );
        c.label(
            rect(x + 51., card.y + 10., w - 205., 32.),
            &title,
            Font::Title,
            ink,
        );
        let summary = tab.assistant.answer.as_str();
        let count = content(item, summary, l.width).count();
        let offset = s.offset.min(count.saturating_sub(l.rows));
        for (i, (kind, part)) in content(item, summary, l.width)
            .skip(offset)
            .take(l.rows)
            .enumerate()
        {
            let (font, color) = match kind {
                Kind::Heading => (Font::Heavy, p.fg),
                Kind::Standard => (Font::Mono, p.ink),
                Kind::Error => (Font::Mono, p.fg),
                Kind::Info => (Font::Body, p.ink),
            };
            c.label(
                rect(x + 23., card.y + 51. + i as f32 * 23., w - 62., 23.),
                part,
                font,
                color,
            );
        }
        if count > l.rows {
            let jump = l.rows.saturating_sub(1).max(1) as i32;
            self.ib(
                end - 90.,
                card.y + 8.,
                Ask(Action::Scroll(-jump)),
                "arrow_upward",
            );
            self.ib(
                end - 47.,
                card.y + 8.,
                Ask(Action::Scroll(jump)),
                "keyboard_arrow_down",
            );
            let h = card.h - 78.;
            let thumb = (h * l.rows as f32 / count as f32).max(10.);
            c.fill(rect(end - 17., card.y + 54., 4., h), 2., p.high);
            c.fill(
                rect(
                    end - 17.,
                    card.y + 54. + (h - thumb) * offset as f32 / (count - l.rows) as f32,
                    4.,
                    thumb,
                ),
                2.,
                p.fg,
            );
        }
        let tip = if s.running() {
            tr!("Ожидание до 45 секунд. Закрытие SSH не гарантирует остановку команды.")
        } else if item.result.is_some() {
            tr!("Вывод хранится только во вкладке. В API и MCP он не передаётся.")
        } else if !s.fresh() {
            tr!("Вернитесь к вопросу и запросите новый список команд.")
        } else {
            tr!("Список действует 5 мин. Каждая строка требует отдельного подтверждения.")
        };
        self.small(rect(x + 8., bottom - 40., w - 12., 31.), tip);
        if s.running() {
            return;
        }
        self.button(
            rect(x, bottom, 125., 48.),
            Ask(Action::Back),
            tr!("Назад"),
            "chevron_left",
            false,
        );
        self.ib(x + 140., bottom + 6., Ask(Action::ForgetCommands), "delete");
        if item.result.is_none() && s.fresh() {
            self.button(
                rect(end - 400., bottom, 175., 48.),
                Ask(Action::EditCommand),
                tr!("Изменить"),
                "edit",
                false,
            );
            self.button(
                rect(end - 211., bottom, 211., 48.),
                Ask(Action::RunCommand),
                tr!("Выполнить"),
                "play_arrow",
                true,
            );
        } else if s.current + 1 < s.items.len() {
            self.button(
                rect(end - 200., bottom, 200., 48.),
                Ask(Action::SwitchCommand(1)),
                tr!("Далее"),
                "arrow_forward",
                true,
            );
        } else {
            self.button(
                rect(end - 200., bottom, 200., 48.),
                Ask(Action::Back),
                tr!("К вопросу"),
                "check",
                true,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preview_preserves_every_character_and_space() {
        let text = "  printf '%s' 'данные   в папке' | wc -c   ";
        for cols in 1..=text.len() {
            assert!(code_lines(text, cols).all(|s| s.chars().count() <= cols));
            assert_eq!(code_lines(text, cols).collect::<String>(), text);
        }
    }
}
