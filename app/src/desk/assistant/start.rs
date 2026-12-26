use super::*;
use veyra_i18n::tr;

pub(super) static EXAMPLES: veyra_i18n::Pair<[(&str, &str, &str); 3]> = veyra_i18n::pair!([
    (
        "terminal",
        "SSH не пускает",
        "SSH отвечает Permission denied (publickey). Как по шагам найти причину?",
    ),
    (
        "layers",
        "Docker",
        "Контейнер постоянно перезапускается. Как различить сбой приложения, нехватку памяти и ошибку конфигурации?",
    ),
    (
        "speed",
        "Медленный SFTP",
        "Как определить, что ограничивает скачивание по SFTP: сеть, диск или процессор?",
    ),
]);

impl Frame<'_> {
    pub(super) fn assistant_start(&self, r: Rect, a: &Assistant, last: bool) {
        let (c, p) = (self.c, &self.p);
        let (x, y, w) = (r.x, r.y + 69., r.w);
        let right = x + w;
        self.text_button(
            rect(right - 224., r.y + 6., 90., 40.),
            Ask(Action::Mcp),
            "MCP",
            "link",
        );
        self.button(
            rect(right - 130., r.y + 6., 130., 40.),
            AiSettings,
            tr!("Ключ ИИ"),
            "lock",
            false,
        );
        if !self.d.saved.is_empty() && w >= 632. {
            self.text_button(
                rect(right - 375., r.y + 6., 146., 40.),
                Digest(fleet::Command::Open),
                tr!("Сводка"),
                "equalizer",
            );
        }
        let h = (r.h - 258.).clamp(236., 320.);
        c.fill(rect(x, y, w, h), 28., p.card);
        self.title(
            rect(x + 21., y + 11., w - 223., 34.),
            tr!("Разобрать проблему"),
        );
        if last {
            self.text_button(
                rect(right - 193., y + 8., 178., 40.),
                Ask(Action::Answer),
                if a.busy() {
                    tr!("Жду ответа")
                } else {
                    tr!("К ответу")
                },
                "history",
            );
        }
        let step = (w - 34.) / 3.;
        for (i, &(icon, title, _)) in EXAMPLES.iter().enumerate() {
            self.button(
                rect(x + 17. + step * i as f32, y + 54., step - 6., 36.),
                Ask(Action::Preset(i)),
                title,
                icon,
                false,
            );
        }
        let field = rect(x + 16., y + 103., w - 32., h - 171.);
        let edit = Ask(Action::Question);
        c.fill(
            field,
            16.,
            if self.d.hover == Some(edit) {
                p.hover
            } else {
                p.base
            },
        );
        c.symbol(
            "edit",
            rect(field.x + 9., field.y + 13., 30., 26.),
            19.,
            p.fg,
        );
        let blank = a.question.is_empty();
        let question = if blank {
            tr!("Введите вопрос или выберите пример выше…")
        } else {
            &a.question
        };
        let lines = ((field.h - 18.) / 22.).floor() as usize;
        let mut words = reader::wrap(question, ((field.w - 64.) / 8.9) as usize).peekable();
        for i in 0..lines {
            let Some(line) = words.next() else { break };
            let more = i + 1 == lines && words.peek().is_some();
            c.label(
                rect(
                    field.x + 46.,
                    field.y + 13. + i as f32 * 22.,
                    field.w - 62.,
                    25.,
                ),
                if more {
                    tr!("… Показать целиком")
                } else {
                    line
                },
                Font::Body,
                if blank { p.sub } else { p.ink },
            );
        }
        self.bind(field, edit);
        let footer = y + h - 57.;
        self.small(
            rect(x + 21., footer, w - 236., 42.),
            if w > 675. {
                tr!("Данные сервера не отправятся. Не вставляйте секреты.")
            } else {
                tr!("Не вставляйте пароли и ключи.")
            },
        );
        let (action, label, icon) = if a.busy() {
            (Action::Answer, tr!("Статус запроса"), "sync")
        } else if blank {
            (Action::Question, tr!("Задать вопрос"), "edit")
        } else {
            (Action::Preview, tr!("К просмотру"), "arrow_forward")
        };
        self.button(
            rect(right - 201., footer, 185., 42.),
            Ask(action),
            label,
            icon,
            true,
        );
        let y = y + h + 12.;
        let height = (r.y + r.h - y).clamp(144., 188.);
        c.fill(rect(x, y, w, height), 26., p.warm);
        c.symbol("dns", rect(x + 15., y + 11., 32., 32.), 22., p.fg);
        self.title(
            rect(x + 54., y + 10., w - 70., 34.),
            tr!("Диагностика по SSH"),
        );
        self.text(
            rect(x + 21., y + 48., w - 40., 24.),
            tr!("Локально проверю нагрузку, службы и Docker."),
        );
        self.small(
            rect(x + 21., y + 72., w - 40., 23.),
            tr!("Покажу план и запрошу подтверждение перед запуском команд."),
        );
        let by = y + height - 54.;
        let selected = self.app.book.entries.get(self.d.selected);
        if let Some(profile) = selected {
            c.label(
                rect(x + 21., by, w - 366., 40.),
                &profile.name,
                Font::Heavy,
                p.fg,
            );
        }
        self.text_button(
            rect(right - 338., by, 150., 40.),
            Go(Servers),
            tr!("Мои серверы"),
            "dns",
        );
        self.button(
            rect(right - 184., by, 168., 40.),
            selected.map_or(Login, |_| Load(self.d.selected)),
            tr!("Подключиться"),
            "terminal",
            false,
        );
    }
}
