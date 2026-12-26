use super::*;
use toolbox::prompt::{STYLES, Style};
use veyra_i18n::tr;

impl Frame<'_> {
    pub(super) fn shell_prompt(&self, x: f32, y: f32, w: f32, bottom: f32) {
        let (c, p, b) = (self.c, &self.p, &self.app.toolbox);
        let q = &b.deck.prompt;
        let width = (w - 24.) / 2.;
        let col = x + width + 24.;
        self.segments(
            rect(x, y, width, 41.),
            &["Zsh", "Bash"],
            q.bash as usize,
            |i| Ops(A::PromptShell(i == 1)),
        );
        self.segments(
            rect(col, y, width, 41.),
            &["Lagoon", "Sage", "Slate"],
            q.style as usize,
            |i| Ops(A::PromptStyle(STYLES[i])),
        );

        let top = y + 56.;
        let h = bottom - top - 84.;
        let panel = rect(x, top, width, h);
        c.fill(panel, 22., 0x171b20);
        let branch = if q.git { " [main]" } else { "" };
        let sign = if q.bash { "$" } else { "%" };
        let dir = if q.bash { "/srv/api" } else { "srv/api" };
        let (color, line) = match q.style {
            Style::Lagoon => (0x87d7d7, format!("anna@web  {dir}{branch}")),
            Style::Sage => (0xafd7af, format!("web  api{branch} {sign}")),
            Style::Slate => (0x87afd7, format!("16:24  anna@web  {dir}{branch} {sign}")),
        };
        let preview = |dy, text: &str, tint| {
            c.label(
                rect(x + 21., top + dy, width - 42., 26.),
                text,
                Font::Mono,
                tint,
            )
        };
        preview(16., &format!("~/.{}rc", q.shell()), 0xa2abb4);
        preview(h * 0.41, &line, color);
        if q.style == Style::Lagoon {
            preview(h * 0.41 + 26., sign, color);
        }
        preview(h - 46., &format!("{} -i", q.shell()), 0xe2e6eb);

        let rows = [
            (
                A::PromptGit,
                q.git,
                tr!("Ветка Git"),
                tr!("Показывать рядом с путём"),
            ),
            (
                A::PromptCompletion,
                q.completion,
                tr!("Дополнение по Tab"),
                tr!("Без учёта регистра"),
            ),
            (
                A::PromptTools,
                q.tools,
                tr!("Короткие команды"),
                "vports, vtop, vmk",
            ),
        ];
        let pitch = (h + 6.) / 3.;
        for (i, (action, on, title, detail)) in rows.into_iter().enumerate() {
            let r = rect(col, top + i as f32 * pitch, width, pitch - 6.);
            c.fill(
                r,
                18.,
                if self.d.hover == Some(Ops(action)) {
                    p.hover
                } else {
                    p.high
                },
            );
            self.bind(r, Ops(action));
            let mid = r.y + r.h / 2.;
            self.text(rect(col + 16., mid - 24., width - 96., 25.), title);
            self.small(rect(col + 16., mid, width - 96., 22.), detail);
            self.toggle(col + width - 65., mid - 14.5, Ops(action), on);
        }

        self.text(
            rect(x + 3., bottom - 72., w - 6., 27.),
            tr!("История без повторов подряд. После ошибки рядом с путём появится код возврата."),
        );
        self.small(
            rect(x + 3., bottom - 43., w - 6., 25.),
            tr!("Только текущая вкладка. Сохраним копию прежнего файла. Оболочка входа не изменится."),
        );
        if b.busy() {
            self.small(rect(x, bottom, w, 43.), tr!("Сеанс занят"));
        } else {
            self.text_button(
                rect(x, bottom, 185., 43.),
                Ops(A::ReviewPrompt(true)),
                tr!("Снять тему"),
                "restart_alt",
            );
            self.button(
                rect(x + w - 202., bottom, 202., 43.),
                Ops(A::ReviewPrompt(false)),
                tr!("Проверить"),
                "arrow_forward",
                true,
            );
        }
    }
}
