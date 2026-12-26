use super::*;
use veyra_i18n::tr;

// Keep borrowed slices so scrolling has no per-line storage. The canvas clips
// text without wrapping; reserve extra monospace cells for fallback glyphs.
pub(in crate::desk) fn wrap(text: &str, columns: usize) -> impl Iterator<Item = &str> {
    text.split('\n').flat_map(move |line| {
        let mut rest = Some(line);
        std::iter::from_fn(move || {
            let line = rest.take()?;
            let (mut width, mut space) = (0, 0);
            for (i, ch) in line.char_indices() {
                width += match ch {
                    '\t' => 8,
                    '\0'..='\u{04ff}' => 1,
                    _ => 3,
                };
                if width > columns && i != 0 {
                    let end = if space == 0 { i } else { space };
                    rest = Some(&line[end..]);
                    return Some(&line[..end]);
                }
                if ch.is_whitespace() {
                    space = i + ch.len_utf8();
                }
            }
            Some(line)
        })
    })
}

struct Reader {
    card: Rect,
    columns: usize,
    rows: usize,
    height: f32,
}

impl Reader {
    fn new(r: Rect, preview: bool) -> Self {
        let card = rect(r.x, r.y + 69., r.w, r.h - if preview { 139. } else { 162. });
        let (height, cell) = if preview { (21., 7.3) } else { (25., 9.2) };
        Self {
            card,
            columns: ((card.w - 60.) / cell) as usize,
            rows: ((card.h - 32.) / height).floor().max(1.) as usize,
            height,
        }
    }
}

impl Assistant {
    fn document(&self) -> &str {
        if self.pending.is_some() {
            &self.preview
        } else if self.busy() {
            tr!("Запрос отправлен. Можно перейти к другим разделам и вернуться за ответом.")
        } else if !self.error.is_empty() {
            &self.error
        } else {
            &self.answer
        }
    }

    pub(super) fn scroll(&mut self, b: Rect, n: i32) {
        if self.result || self.pending.is_some() {
            let view = Reader::new(area(b), self.pending.is_some());
            let end = wrap(self.document(), view.columns)
                .count()
                .saturating_sub(view.rows);
            self.page = self
                .page
                .min(end)
                .saturating_add_signed(n as isize)
                .min(end);
        }
    }
}

impl Frame<'_> {
    pub(super) fn agent_reader(&self, r: Rect, a: &Assistant, files_only: bool) {
        let preview = a.pending.is_some();
        let view = Reader::new(r, preview);
        let (c, p, card) = (self.c, &self.p, view.card);
        let end = r.x + r.w;
        let bottom = r.y + r.h;
        c.fill(card, 23., p.card);
        let text = a.document();
        let count = wrap(text, view.columns).count();
        let max = count.saturating_sub(view.rows);
        let start = a.page.min(max);
        let mut y = card.y + 16.;
        let font = if preview { Font::SmallMono } else { Font::Mono };
        for line in wrap(text, view.columns).skip(start).take(view.rows) {
            let color = if preview
                && [tr!("Системное сообщение"), tr!("Сообщение пользователя")].contains(&line)
            {
                p.fg
            } else {
                p.ink
            };
            c.label(
                rect(card.x + 23., y, card.w - 53., view.height),
                line,
                font,
                color,
            );
            y += view.height;
        }
        if max != 0 {
            let track = rect(end - 14., card.y + 20., 5., card.h - 40.);
            let h = (track.h * view.rows as f32 / count as f32).max(16.);
            let offset = (track.h - h) * start as f32 / max as f32;
            c.fill(track, 3., p.high);
            c.fill(rect(track.x, track.y + offset, track.w, h), 3., p.fg);
            let step = view.rows.saturating_sub(1).max(1) as i32;
            let top = r.y + 8.;
            self.small(
                rect(end - 199., top, 111., 36.),
                &tr!(format!("{}–{} из {count}", start + 1, start + view.rows)),
            );
            let up = rect(end - 81., top, 36., 36.);
            c.rotate(up, 180.);
            self.ib(
                up.x,
                up.y,
                Ask(Action::Scroll(-step)),
                "keyboard_arrow_down",
            );
            c.reset_transform();
            self.ib(
                end - 37.,
                top,
                Ask(Action::Scroll(step)),
                "keyboard_arrow_down",
            );
        }

        if preview {
            let y = bottom - 57.;
            self.button(
                rect(r.x, y, 117., 46.),
                Ask(Action::Back),
                tr!("Отмена"),
                "",
                false,
            );
            self.small(
                rect(r.x + 133., y, r.w - 330., 46.),
                tr!("Проверьте адрес и исключите секреты."),
            );
            self.button(
                rect(end - 180., y, 180., 46.),
                Ask(Action::Send),
                tr!("Отправить"),
                "arrow_forward",
                true,
            );
        } else {
            let label = if a.busy() {
                tr!("Жду ответа от API")
            } else if !a.error.is_empty() {
                tr!("Запрос не выполнен")
            } else if !self.app.tabs[self.app.current].is_online() {
                tr!("Модель ответила без данных сервера")
            } else {
                tr!("Сверьте выводы модели с данными сервера")
            };
            let linked = self.app.tabs[self.app.current].recovery.linked;
            if linked {
                self.button(
                    rect(end - 345., bottom - 87., 185., 36.),
                    Ask(Action::Plan),
                    tr!("К плану"),
                    "arrow_forward",
                    true,
                );
            }
            self.text(
                rect(
                    r.x + 4.,
                    bottom - 86.,
                    r.w - if linked { 362. } else { 164. },
                    36.,
                ),
                label,
            );
            self.button(
                rect(end - 148., bottom - 87., 148., 36.),
                Ask(Action::Back),
                tr!("К вопросу"),
                "edit",
                false,
            );
            if !self.app.tabs[self.app.current].is_online() {
                return;
            }
            let links = if files_only {
                &SOURCES[4..]
            } else {
                &SOURCES[..]
            };
            let w = ((r.w + 6.) / links.len() as f32).min(210.);
            for (i, &(page, title, _)) in links.iter().enumerate() {
                self.button(
                    rect(r.x + w * i as f32, bottom - 42., w - 6., 39.),
                    Go(page),
                    if page == Overview {
                        tr!("Обзор")
                    } else {
                        title
                    },
                    "north_east",
                    false,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrap_preserves_words_and_all_characters() {
        let text = "Шаг 1\n\nПамять сервера\n127.0.0.1:8080/v1/chat/completions 😃";
        assert_eq!(
            wrap("Память сервера", 8).collect::<Vec<_>>(),
            ["Память ", "сервера"]
        );
        assert_eq!(wrap(text, 8).nth(1), Some(""));
        for cols in 0..100 {
            assert_eq!(wrap(text, cols).collect::<String>(), text.replace('\n', ""));
        }
    }

    #[test]
    fn scrolling_survives_resize_and_clamps_at_both_ends() {
        let mut a = Assistant::default();
        a.answer.push_str(&"длинный ответ ".repeat(200));
        a.result = true;
        let small = rect(0., 0., 660., 540.);
        let large = rect(0., 0., 1220., 720.);
        a.scroll(small, i32::MAX);
        let end = a.page;
        assert!(end > 0);
        a.scroll(large, -1);
        assert!(a.page < end);
        a.scroll(large, i32::MIN);
        assert_eq!(a.page, 0);
    }
}
