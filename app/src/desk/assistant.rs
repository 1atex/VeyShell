use veyra_i18n::tr;
mod console;
mod reader;
pub(super) use reader::wrap;
mod shell;
mod start;
pub(crate) use shell::Shell;
mod recovery;
mod report;
mod share;
mod site;
pub(crate) use recovery::Recovery;

use super::*;
use crate::assistant::{Assistant, Request};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Commands,
    EditCommand,
    RunCommand,
    SwitchCommand(i32),
    ForgetCommands,
    Diagnose,
    Plan,
    Consult,
    Select(usize),
    Details(usize),
    Execute,
    Stop,
    Mcp,
    CopySummary,
    Publish,
    Revoke,
    Question,
    Collect,
    Configure,
    Preset(usize),
    Toggle(usize),
    Preview,
    Send,
    Answer,
    Back,
    Scroll(i32),
}

static TASKS: veyra_i18n::Pair<[(&str, &str, &str); 3]> = veyra_i18n::pair!([
    (
        "neurology",
        "Общая диагностика",
        "Что в этом снимке требует внимания? С чего начать проверку?",
    ),
    (
        "speed",
        "Нагрузка",
        "Какие ресурсы могут ограничивать скорость работы сервера? Как это проверить?",
    ),
    (
        "layers",
        "Сбои приложений",
        "Что могло вызвать сбой приложения? Какие признаки искать в службах, контейнерах и логах?",
    ),
]);

static SOURCES: veyra_i18n::Pair<[(Page, &str, &str); 5]> = veyra_i18n::pair!([
    (Overview, "Метрики", "Откройте обзор сервера"),
    (Docker, "Docker", "Откройте список контейнеров"),
    (Services, "Службы", "Откройте список служб"),
    (Logs, "Логи", "Откройте журнал для подсчёта"),
    (Projects, "Проекты", "Проверьте технологии по SFTP"),
]);

impl Workspace {
    pub(super) fn agent_action(&mut self, action: Action) {
        if self.desk.page != Agent {
            return;
        }
        if self.command_action(action) || self.recovery_action(action) {
            return;
        }
        let t = &self.tabs[self.current];
        let tasks = if t.is_online() {
            &TASKS
        } else {
            &start::EXAMPLES
        };
        let a = &t.assistant;
        if action == Action::Collect {
            if t.has_terminal() && !t.monitor.collecting && a.pending.is_none() && !a.result {
                self.tabs[self.current].monitor.collect();
            }
            return;
        }
        if t.monitor.collecting && action == Action::Preview {
            return;
        }
        if let Action::Toggle(i) = action {
            let Some(&(page, ..)) = SOURCES.get(i) else {
                return;
            };
            if a.pending.is_some() || (t.files_only && page != Projects) {
                return;
            }
            if a.result || self.agent_context()[i].is_none() {
                self.desk_action(Go(page));
            } else {
                self.tabs[self.current].assistant.include[i] = !a.include[i];
            }
            return;
        }
        let home = t.home();
        let d = &mut self.desk;
        let t = &mut self.tabs[self.current];
        let a = &mut t.assistant;
        match action {
            Action::Back => {
                if a.pending.is_none() && !a.result {
                    d.go(home);
                }
                if a.pending.is_some() && t.recovery.consulting {
                    t.recovery.open = true;
                }
                t.recovery.consulting = false;
                a.clear_preview();
                a.result = false;
                a.page = 0;
            }
            Action::Scroll(n) => a.scroll(d.body(), n),
            Action::Send if t.recovery.expired_preview() => {
                a.clear_preview();
                t.recovery.open = true;
                t.recovery.consulting = false;
                d.info(tr!(
                    "Снимок устарел. Повторите диагностику перед отправкой."
                ));
            }
            Action::Send if !a.busy() => {
                if let Some(request) = a.pending.take() {
                    a.clear_preview();
                    if let Err(e) = a.submit(self.hwnd, request) {
                        d.info(&e);
                    } else {
                        t.recovery.submitted();
                        t.shell.clear();
                    }
                }
            }
            _ if a.pending.is_some() || a.result => {}
            Action::Answer => {
                a.result = true;
                a.page = 0;
            }
            Action::Preset(i) if i < tasks.len() => a.question = tasks[i].2.into(),
            Action::Question => d.edit(Ask(action), vec![a.question.clone()]),
            Action::Preview | Action::Commands if !a.busy() && !t.monitor.collecting => {
                t.recovery.consulting = false;
                if a.question.trim().is_empty() {
                    d.edit(Ask(Action::Question), vec![String::new()]);
                } else {
                    d.edit(
                        Ask(if action == Action::Commands {
                            Action::Commands
                        } else {
                            Action::Configure
                        }),
                        vec![a.url.clone(), a.model.clone(), String::with_capacity(16384)],
                    );
                }
            }
            _ => {}
        }
    }

    pub(super) fn save_agent(&mut self) {
        let t = &self.tabs[self.current];
        if self.desk.page != Agent
            || (!t.is_online()
                && !matches!(self.desk.kind, Ask(Action::Question | Action::Configure)))
        {
            self.desk.clear_api_key();
            return;
        }
        if self.desk.kind == Ask(Action::Question) {
            self.tabs[self.current].assistant.question = self.desk.edit[0].trim().to_owned();
            return;
        }
        if self.desk.kind == Ask(Action::EditCommand) {
            self.save_command_edit();
            return;
        }
        let commands = self.desk.kind == Ask(Action::Commands);
        if !commands && self.desk.kind != Ask(Action::Configure) {
            return;
        }
        let key = match self.desk.take_ai_key() {
            Ok(key) => key,
            Err(e) => return self.desk.info(&e),
        };
        let online = t.is_online();
        let sources = self.agent_context();
        let t = &mut self.tabs[self.current];
        let a = &mut t.assistant;
        if a.busy()
            || a.pending.is_some()
            || t.shell.running()
            || (commands && (t.files_only || t.recovery.running()))
        {
            return;
        }
        let mut context = sources
            .iter()
            .zip(a.include)
            .filter_map(|(value, enabled)| {
                value
                    .as_ref()
                    .filter(|_| enabled)
                    .map(|s| s.message.as_str())
            })
            .collect::<Vec<_>>()
            .join("\n");
        let d = &mut self.desk;
        let url = d.edit[0].trim();
        let model = d.edit[1].trim();
        let mut labels = Vec::new();
        if online && !commands && t.recovery.consulting {
            if t.recovery.expired_preview() {
                t.recovery.consulting = false;
                d.info(tr!("Снимок устарел. Повторите диагностику."));
                return;
            }
            let (facts, options) = t.recovery.model_input();
            context.push('\n');
            context.push_str(&facts);
            labels = options;
        }
        match Request::new(url, model, &a.question, &context, key).and_then(|r| {
            if commands {
                r.with_commands()
            } else {
                r.with_candidates(labels)
            }
        }) {
            Ok(request) => {
                a.url = url.into();
                a.model = model.into();
                // Approval consumes this exact snapshot, even if a monitor update arrives.
                a.preview = request.preview();
                a.pending = Some(request);
                t.recovery.open = false;
                a.page = 0;
            }
            Err(error) => d.info(&error),
        }
    }
}

fn area(b: Rect) -> Rect {
    let b = b.inset(12.);
    let w = b.w.min(1096.);
    rect(b.x + (b.w - w) / 2., b.y, w, b.h)
}

impl Frame<'_> {
    pub fn agent(&self, b: Rect) {
        let (c, p) = (self.c, &self.p);
        let t = &self.app.tabs[self.app.current];
        let a = &t.assistant;
        let r = area(b);
        if a.result && !t.shell.empty() {
            self.command_console(r);
            return;
        }
        if t.recovery.sharing {
            self.agent_share(r);
            return;
        }
        if t.recovery.open {
            self.agent_report(r);
            return;
        }
        let (x, y, w) = (r.x, r.y, r.w);
        let badge = rect(x, y + 1., 52., 52.);
        c.shape(badge, 0, 3, 1., p.sel);
        c.symbol("neurology", badge, 30., p.fg);
        let last = !a.answer.is_empty() || !a.error.is_empty() || a.busy();
        let wide_controls = t.has_terminal() && last && !a.result && a.pending.is_none();
        let title_width = w - if wide_controls { 441. } else { 270. };
        let title = if a.pending.is_some() {
            tr!("Проверка запроса")
        } else if a.result {
            tr!("Ответ ассистента")
        } else {
            tr!("Ассистент")
        };
        c.label(
            rect(x + 65., y - 4., title_width, 38.),
            title,
            Font::Brand,
            p.ink,
        );
        self.small(
            rect(x + 66., y + 33., title_width, 21.),
            if t.is_online() {
                &t.view.account
            } else {
                tr!("Без подключения SSH")
            },
        );
        if a.pending.is_some() || a.result {
            self.agent_reader(r, a, t.files_only);
            return;
        }
        if !t.is_online() {
            self.assistant_start(r, a, last);
            return;
        }
        if t.has_terminal() {
            let bx = x + w - if last { 367. } else { 176. };
            let status = if t.monitor.collecting {
                tr!("Собираю…")
            } else {
                tr!("Снять сводку")
            };
            self.button(
                rect(bx, y + 6., 176., 41.),
                Ask(Action::Collect),
                status,
                "sync",
                false,
            );
        }
        if last {
            self.button(
                rect(x + w - 182., y + 6., 182., 41.),
                Ask(Action::Answer),
                if a.busy() {
                    tr!("Жду ответа")
                } else if !t.shell.empty() {
                    tr!("К командам")
                } else {
                    tr!("Прошлый запрос")
                },
                "history",
                false,
            );
        }
        let top = y + 68.;
        let h = r.h - 137.;
        let left = (w * 0.43).floor();
        self.agent_tasks(rect(x, top, left, h), a);
        let count = self.agent_sources(
            rect(x + left + 10., top, w - left - 10., h),
            a,
            t.files_only,
        );
        let bottom = y + r.h - 57.;
        let start = x + (w - 663.).max(0.);
        self.button(
            rect(start, bottom, 96., 48.),
            Ask(Action::Mcp),
            "MCP",
            "link",
            false,
        );
        if t.has_terminal() {
            let has_plan = t.recovery.phase != recovery::Phase::Idle;
            let controls = (w - 319.).min(344.);
            let diag = (controls * 0.55).floor();
            self.button(
                rect(start + 112. + diag, bottom, controls - diag, 48.),
                Ask(Action::Commands),
                tr!("Команды"),
                "terminal",
                false,
            );
            self.button(
                rect(start + 104., bottom, diag, 48.),
                Ask(if has_plan {
                    Action::Plan
                } else {
                    Action::Diagnose
                }),
                if has_plan {
                    tr!("К плану")
                } else {
                    tr!("Диагностика")
                },
                "neurology",
                false,
            );
        }
        if start > x + 280. {
            c.symbol("lock", rect(x, bottom, 32., 48.), 21., p.green);
            let status = if count == 0 {
                tr!("Только ваш вопрос")
            } else {
                tr!("Ваш вопрос и выбранные данные")
            };
            c.label(
                rect(x + 39., bottom + 1., start - x - 50., 23.),
                status,
                Font::Heavy,
                p.ink,
            );
            self.small(
                rect(x + 39., bottom + 24., start - x - 50., 22.),
                tr!("Перед отправкой вы увидите весь запрос."),
            );
        }
        let (action, label, icon) = if t.monitor.collecting {
            (Action::Collect, tr!("Идёт сбор…"), "sync")
        } else if a.busy() {
            (Action::Answer, tr!("Статус запроса"), "sync")
        } else if a.question.is_empty() {
            (Action::Question, tr!("Задать вопрос"), "edit")
        } else {
            (Action::Preview, tr!("Настроить API"), "tune")
        };
        self.button(
            rect(x + w - 195., bottom, 195., 48.),
            Ask(action),
            label,
            icon,
            true,
        );
    }

    fn agent_tasks(&self, r: Rect, a: &Assistant) {
        let (c, p) = (self.c, &self.p);
        c.fill(r, 25., p.warm);
        let (x, y, w) = (r.x + 12., r.y, r.w - 24.);
        self.title(rect(x + 6., y + 11., w - 12., 33.), tr!("Задача"));
        let step = (r.h * 0.135).clamp(46., 64.);
        for (i, &(icon, label, question)) in TASKS.iter().enumerate() {
            let act = Ask(Action::Preset(i));
            let row = rect(x, y + 55. + i as f32 * step, w, step - 5.);
            let selected = a.question == question;
            let hover = self.d.hover == Some(act);
            let (bg, fg) = if selected {
                (p.fg, p.on)
            } else if hover {
                (p.hover, p.ink)
            } else {
                (p.card, p.ink)
            };
            c.fill(row, if selected { row.h / 2. } else { 14. }, bg);
            c.symbol(icon, rect(x + 8., row.y, 30., row.h), 21., fg);
            c.label(rect(x + 45., row.y, w - 80., row.h), label, Font::Heavy, fg);
            if selected {
                c.symbol("check", rect(x + w - 34., row.y, 25., row.h), 19., fg);
            }
            self.bind(row, act);
        }
        let top = y + 63. + 3. * step;
        let tip = if r.h > 412. && !self.app.tabs[self.app.current].files_only {
            64.
        } else {
            0.
        };
        let field = rect(x, top, w, y + r.h - top - 12. - tip);
        if tip > 0. {
            let bottom = y + r.h;
            self.small(
                rect(x + 12., bottom - 68., w - 24., 24.),
                if w < 360. {
                    tr!("Диагностика по SSH")
                } else {
                    tr!("Диагностика по SSH · метрики, контейнеры, службы.")
                },
            );
            self.small(
                rect(x + 12., bottom - 44., w - 24., 24.),
                tr!("До 150 строк и 5 healthcheck · локально."),
            );
        }
        let edit = Ask(Action::Question);
        c.fill(
            field,
            19.,
            if self.d.hover == Some(edit) {
                p.hover
            } else {
                p.card
            },
        );
        c.label(
            rect(x + 14., top + 8., w - 62., 27.),
            tr!("Ваш вопрос"),
            Font::Heavy,
            p.fg,
        );
        c.symbol("edit", rect(x + w - 39., top + 8., 30., 27.), 18., p.fg);
        let prompt = if a.question.is_empty() {
            tr!("Опишите проблему…")
        } else {
            &a.question
        };
        let lines = ((field.h - 46.) / 20.).floor().max(1.) as usize;
        let mut text = reader::wrap(prompt, ((w - 30.) / 8.6) as usize).peekable();
        for i in 0..lines {
            let Some(line) = text.next() else { break };
            let line_rect = rect(x + 14., top + 38. + 20. * i as f32, w - 28., 20.);
            if i + 1 == lines && text.peek().is_some() {
                self.small(line_rect, tr!("… Открыть вопрос"));
            } else {
                self.text(line_rect, line);
            }
        }
        self.bind(field, edit);
    }

    fn agent_sources(&self, r: Rect, a: &Assistant, files_only: bool) -> usize {
        let (c, p) = (self.c, &self.p);
        c.fill(r, 25., p.card);
        let (x, y, w) = (r.x + 12., r.y, r.w - 24.);
        self.title(rect(x + 6., y + 11., w - 88., 33.), tr!("Данные сервера"));
        let sources = self.app.agent_context();
        let mut count = 0;
        let step = (r.h - 64.) / 5.;
        for (i, &(page, title, hint)) in SOURCES.iter().enumerate() {
            let row = rect(x, y + 55. + i as f32 * step, w, step - 4.);
            let mid = row.y + row.h * 0.5;
            let enabled = !files_only || page == Projects;
            let ready = sources[i].is_some() && enabled;
            let on = ready && a.include[i];
            count += usize::from(on);
            let act = Ask(Action::Toggle(i));
            let bg = if on {
                p.sage
            } else if self.d.hover == Some(act) {
                p.hover
            } else {
                p.high
            };
            c.fill(row, 15., bg);
            let fg = if on {
                p.green
            } else if enabled {
                p.ink
            } else {
                p.sub
            };
            let icon = SECTIONS
                .iter()
                .find(|row| row.0 == page)
                .map_or("folder_open", |row| row.1);
            c.symbol(icon, rect(x + 7., row.y, 31., row.h), 21., fg);
            let width = w - if ready { 143. } else { 88. };
            c.label(rect(x + 45., mid - 21., width, 22.), title, Font::Heavy, fg);
            let note = if !enabled {
                tr!("Нужен сеанс с терминалом")
            } else if let Some(summary) = &sources[i] {
                if width < 285. && page == Logs {
                    tr!("Только счётчики")
                } else if width < 295. && page == Projects {
                    tr!("Только технологии")
                } else {
                    &summary.brief
                }
            } else if self.app.tabs[self.app.current].monitor.source_failed(page) {
                tr!("Нет данных · открыть раздел")
            } else {
                hint
            };
            self.small(rect(x + 45., mid, width, 21.), note);
            if enabled {
                self.bind(row, act);
                if ready {
                    self.toggle(x + w - 95., mid - 14.5, act, on);
                }
                self.ib(x + w - 40., mid - 18., Go(page), "chevron_right");
            }
        }
        c.center(
            rect(x + w - 66., y + 13., 66., 30.),
            &format!("{count} / {}", if files_only { 1 } else { SOURCES.len() }),
            Font::Heavy,
            p.fg,
        );
        count
    }
}
