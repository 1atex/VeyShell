use super::{
    recovery::{Job, Phase::*},
    *,
};
use crate::native::dialog;
use veyra_i18n::tr;
use windows::Win32::UI::WindowsAndMessaging::{
    IDYES, MB_DEFBUTTON2, MB_ICONINFORMATION, MB_ICONWARNING, MB_YESNO,
};

fn page_size(r: Rect) -> usize {
    (((r.h - 256.) / 96.).floor() as usize).clamp(1, 6)
}

impl Workspace {
    pub(super) fn recovery_action(&mut self, action: Action) -> bool {
        use Action::*;
        let t = &mut self.tabs[self.current];
        let online = t.is_online();
        let shell = t.has_terminal();
        let rec = &mut t.recovery;
        let a = &mut t.assistant;
        let m = &mut t.monitor;
        if rec.sharing {
            match action {
                Back => rec.sharing = false,
                Toggle(_) if online => {
                    rec.share_status.clear();
                    return false;
                }
                Publish | Revoke | CopySummary => self.agent_publish(action),
                _ => {}
            }
            return true;
        }
        if !online {
            if action == Mcp && !a.result && a.pending.is_none() {
                rec.sharing = true;
                rec.share_status.clear();
            }
            return !matches!(
                action,
                Question | Preview | Preset(_) | Send | Answer | Back | Scroll(_)
            );
        }
        if !rec.open {
            match action {
                Mcp if !a.result && a.pending.is_none() => {
                    rec.sharing = true;
                    rec.share_status.clear();
                    return true;
                }
                Plan if rec.phase != Idle && a.pending.is_none() => {
                    rec.open = true;
                    a.result = false;
                    return true;
                }
                Diagnose if shell && a.pending.is_none() && !a.result => {}
                _ => return false,
            }
        }
        match action {
            Back if !rec.running() => {
                if rec.scanning() {
                    m.collecting = false;
                    rec.leave();
                }
                rec.open = false;
                rec.consulting = false;
            }
            Diagnose if shell && !rec.running() && !rec.scanning() => {
                if a.busy() || m.pending || m.collecting {
                    self.desk.info(tr!("Дождитесь окончания текущего запроса."));
                } else {
                    rec.start();
                    m.collect();
                }
            }
            Answer if rec.linked && !rec.running() => {
                rec.open = false;
                a.result = true;
                a.page = 0;
            }
            Stop if rec.running() => rec.stop = true,
            Select(i) if rec.editable() => {
                if let Some(j) = rec.jobs.get_mut(i)
                    && j.step.is_some()
                {
                    j.selected = !j.selected;
                }
            }
            Details(i) => {
                if let Some(j) = rec.jobs.get(i) {
                    let target = match j.probe.source() {
                        veyra_ssh::monitor::services::Source::Docker(id) => format!("\n{id}"),
                        _ => String::new(),
                    };
                    let mut message = format!(
                        "{} · {}{}\n\n{}\n\n{}",
                        j.id(),
                        j.title(),
                        target,
                        j.evidence,
                        j.hint
                    );
                    if let Some(s) = &j.step {
                        message += &tr!(format!(
                            "\n\n{}\nРиск · {}\nПроверка · {}\nОткат · {}\n\n{}",
                            s.command(),
                            s.risk(),
                            s.expected(),
                            s.rollback(),
                            j.outcome.as_ref().map_or("", |o| o.detail.as_str())
                        ));
                    }
                    dialog(self.hwnd, &message, MB_ICONINFORMATION);
                }
            }
            Scroll(n) => {
                let size = page_size(area(self.desk.body()));
                rec.page = rec
                    .page
                    .saturating_add_signed(n as isize)
                    .min(rec.jobs.len().saturating_sub(1) / size);
            }
            Consult if (rec.editable() || rec.reviewable()) && !a.busy() && !m.collecting => {
                if a.question.trim().is_empty() {
                    a.question = TASKS[0].2.into();
                }
                rec.consulting = true;
                self.desk.edit(
                    Ask(Configure),
                    vec![a.url.clone(), a.model.clone(), String::with_capacity(16384)],
                );
            }
            Execute if !a.busy() && !m.pending && !m.collecting => {
                let endpoint = tr!(format!(
                    "Сеанс {} · {} · {}",
                    self.current + 1,
                    t.view.account,
                    t.view.endpoint
                ));
                if let Some(message) = rec.approval(&endpoint) {
                    if dialog(
                        self.hwnd,
                        &message,
                        MB_YESNO | MB_DEFBUTTON2 | MB_ICONWARNING,
                    ) == IDYES
                    {
                        if rec.approval(&endpoint).as_ref() == Some(&message) {
                            rec.approve(t.session.as_ref());
                        } else {
                            self.desk.info(tr!("План устарел. Повторите диагностику."));
                        }
                    }
                } else {
                    self.desk
                        .info(tr!("Обновите диагностику и выберите действия."));
                }
            }
            _ => {}
        }
        true
    }
}

impl Frame<'_> {
    pub(super) fn agent_report(&self, r: Rect) {
        let t = &self.app.tabs[self.app.current];
        let rec = &t.recovery;
        let (c, p) = (self.c, &self.p);
        let (x, y, w, end, bottom) = (r.x, r.y, r.w, r.x + r.w, r.y + r.h - 57.);
        let ok = rec.phase == Done;
        let badge = rect(x, y + 1., 52., 52.);
        c.shape(badge, 0, 3, 1., if ok { p.sage } else { p.sel });
        c.symbol(
            if ok { "check" } else { "neurology" },
            badge,
            29.,
            if ok { p.green } else { p.fg },
        );
        let title = match rec.phase {
            Scanning | Inspecting(_) => tr!("Диагностика"),
            Running(_) => tr!("Проверяю выполнение"),
            Done => tr!("Результат проверки"),
            Failed | Stopped => tr!("План остановлен"),
            _ => tr!("Результаты диагностики"),
        };
        c.label(
            rect(x + 65., y - 4., w - 260., 38.),
            title,
            Font::Brand,
            p.ink,
        );
        self.small(rect(x + 66., y + 33., w - 265., 21.), &t.view.account);
        if !rec.running() && !rec.scanning() {
            self.button(
                rect(end - 174., y + 6., 174., 41.),
                Ask(Action::Diagnose),
                tr!("Повторить"),
                "sync",
                false,
            );
        }
        let count = rec.jobs.iter().filter(|j| j.chosen()).count();
        let available = rec.jobs.iter().filter(|j| j.step.is_some()).count();
        let checked = rec
            .jobs
            .iter()
            .filter(|j| j.outcome.as_ref().is_some_and(|o| o.verified))
            .count();
        let size = page_size(r);
        let pages = rec.jobs.len().div_ceil(size).max(1);
        let page = rec.page.min(pages - 1);
        let status = match rec.phase {
            Scanning => tr!("Получаю метрики, список контейнеров и служб…").into(),
            Inspecting(i) => tr!(format!(
                "Проверяю состояние и журналы · {} из {}",
                i + 1,
                rec.jobs.len()
            )),
            Running(i) if rec.stop => {
                tr!(format!("Остановлюсь после проверки {}", rec.jobs[i].id()))
            }
            Running(i) => tr!(format!(
                "{} · проверяю состояние до и после действия",
                rec.jobs[i].id()
            )),
            Failed if !rec.reviewable() => {
                tr!("Запрос не отправлен · повторите диагностику").into()
            }
            Failed => tr!(format!(
                "Подтверждено {checked} из {count} · дальнейшие команды отменены"
            )),
            Stopped => tr!("Остановлено · повторите диагностику перед новым запуском").into(),
            Done => tr!(format!(
                "Подтверждено {checked} из {count} · две последовательные проверки каждого шага"
            )),
            _ if !rec.fresh() => tr!("Снимок устарел · повторите диагностику").into(),
            _ if t.assistant.busy() => tr!("Жду ответа от модели…").into(),
            _ if rec.jobs.is_empty() => tr!("Подходящих действий нет").into(),
            _ if available == 0 => {
                tr!("Только чтение · откройте результат для подробностей").into()
            }
            _ if rec.linked && !t.assistant.error.is_empty() => {
                tr!("Запрос к ИИ не удался · выберите шаги вручную").into()
            }
            _ if rec.linked => tr!(format!(
                "ИИ предложил {} · выбрано {count} из {}",
                rec.jobs.iter().filter(|j| j.recommended).count(),
                available
            )),
            _ => tr!(format!("Доступно действий {available} · выбрано {count}")),
        };
        let bar = rect(x, y + 68., w, 83.);
        c.fill(bar, 24., if ok { p.sage } else { p.warm });
        let color = if ok { p.green } else { p.fg };
        let width = w - if pages > 1 { 172. } else { 42. };
        c.label(
            rect(x + 20., bar.y + 10., width, 32.),
            &status,
            Font::Title,
            color,
        );
        let facts = if ok {
            tr!("Проверен статус процессов. Доступность приложения проверьте отдельно.").into()
        } else if rec.warnings.is_empty() {
            if t.monitor.freebsd {
                tr!("Метрики  ·  Jails  ·  rc.d")
            } else {
                tr!("Метрики  ·  Docker  ·  systemd")
            }
            .into()
        } else {
            rec.warnings.join("   /   ")
        };
        self.small(rect(x + 21., bar.y + 43., width, 27.), &facts);
        if pages > 1 {
            self.ib(
                end - 146.,
                bar.y + 24.,
                Ask(Action::Scroll(-1)),
                "chevron_left",
            );
            c.center(
                rect(end - 110., bar.y + 24., 58., 36.),
                &format!("{} / {pages}", page + 1),
                Font::Heavy,
                p.ink,
            );
            self.ib(
                end - 52.,
                bar.y + 24.,
                Ask(Action::Scroll(1)),
                "chevron_right",
            );
        }
        let top = y + 163.;
        let space = bottom - top - 48.;
        let step = (space / size.min(rec.jobs.len()).max(1) as f32).clamp(75., 145.);
        if rec.jobs.is_empty() && !rec.scanning() {
            let mid = top + space * 0.45;
            c.center(
                rect(x, mid - 20., w, 32.),
                tr!("Нет подходящих целей для запуска"),
                Font::Title,
                p.ink,
            );
            c.center(
                rect(x, mid + 14., w, 24.),
                tr!("Изучите сводку и журналы или запросите разбор у модели."),
                Font::Body,
                p.sub,
            );
        }
        for (i, j) in rec.jobs.iter().enumerate().skip(page * size).take(size) {
            self.agent_job(
                rect(x, top + (i % size) as f32 * step, w, step - 7.),
                i,
                j,
                rec,
            );
        }
        let used = rec.jobs.len().saturating_sub(page * size).min(size) as f32 * step;
        let summary = top + used + 13.;
        if used > 0. && bottom - summary > 181. && w > 780. {
            let item = (w + 8.) / 3.;
            let after = rec.after.as_ref();
            self.title(
                rect(x + 8., summary, w - 16., 28.),
                if after.is_some() {
                    tr!("До и после выполнения")
                } else {
                    tr!("При диагностике")
                },
            );
            let labels = if t.monitor.freebsd {
                [tr!("Нагрузка"), "Jails", "rc.d"]
            } else {
                [tr!("Нагрузка"), "Docker", "systemd"]
            };
            for (i, label) in labels.iter().enumerate() {
                let box_r = rect(
                    x + item * i as f32,
                    summary + 36.,
                    item - 8.,
                    if after.is_some() { 98. } else { 76. },
                );
                c.fill(box_r, 18., p.card);
                let line = |delta| rect(box_r.x + 16., box_r.y + delta, box_r.w - 32., 22.);
                c.label(line(11.), label, Font::Heavy, p.fg);
                if let Some(after) = after {
                    self.small(line(35.), &tr!(format!("До   {}", rec.before[i])));
                    self.text(line(60.), &tr!(format!("После   {}", after[i])));
                } else {
                    self.text(line(38.), &rec.before[i]);
                }
            }
        }
        let hint = match rec.phase {
            Running(_) => tr!("При выходе из раздела последующие шаги отменятся."),
            Draft if !rec.jobs.is_empty() => {
                tr!(
                    "Для ИИ добавятся признаки сбоев, сигналы из журналов и варианты действий. План действует 2 минуты."
                )
            }
            Done | Failed => {
                tr!(
                    "Подробности проверки доступны в каждом шаге. Для нового запуска повторите диагностику."
                )
            }
            _ => tr!("До подтверждения выполняются только проверки по SSH."),
        };
        self.small(rect(x + 10., bottom - 41., w - 20., 30.), hint);
        if rec.running() {
            self.button(
                rect(end - 265., bottom, 265., 48.),
                Ask(Action::Stop),
                tr!("Остановить после шага"),
                "stop",
                false,
            );
        } else {
            self.button(
                rect(x, bottom, 125., 48.),
                Ask(Action::Back),
                tr!("Назад"),
                "chevron_left",
                false,
            );
            if rec.linked && w > 780. {
                self.button(
                    rect(x + 134., bottom, 166., 48.),
                    Ask(Action::Answer),
                    tr!("Ответ ИИ"),
                    "history",
                    false,
                );
            }
            if rec.reviewable() && !t.assistant.busy() && !t.monitor.collecting {
                self.button(
                    rect(end - 259., bottom, 259., 48.),
                    Ask(Action::Consult),
                    tr!("Разобрать итог с ИИ"),
                    "neurology",
                    true,
                );
            }
            if rec.phase == Draft && !t.assistant.busy() {
                if rec.fresh() {
                    self.button(
                        rect(end - 450., bottom, 208., 48.),
                        Ask(Action::Consult),
                        tr!("Спросить ИИ"),
                        "neurology",
                        false,
                    );
                    if count > 0 {
                        self.button(
                            rect(end - 212., bottom, 212., 48.),
                            Ask(Action::Execute),
                            tr!("Выполнить"),
                            "play_arrow",
                            true,
                        );
                    } else if available > 0 {
                        c.center(
                            rect(end - 212., bottom, 212., 48.),
                            tr!("Выберите шаги"),
                            Font::Heavy,
                            p.sub,
                        );
                    }
                } else {
                    self.small(
                        rect(end - 350., bottom, 350., 48.),
                        tr!("Срок подтверждения истёк"),
                    );
                }
            }
        }
    }

    fn agent_job(&self, row: Rect, i: usize, j: &Job, rec: &Recovery) {
        let (c, p) = (self.c, &self.p);
        let (x, w, mid) = (row.x, row.w, row.y + row.h / 2.);
        let end = x + w;
        let detailed = row.h >= 106.;
        let done = j.outcome.as_ref().is_some_and(|o| o.verified);
        let active = rec.phase == Running(i);
        let act = Ask(Action::Details(i));
        c.fill(
            row,
            20.,
            if self.d.hover == Some(act) {
                p.hover
            } else {
                p.card
            },
        );
        let badge = rect(x + 15., mid - 23., 46., 46.);
        c.fill(
            badge,
            if j.selected { 23. } else { 13. },
            if done { p.sage } else { p.sel },
        );
        c.center(
            badge,
            j.id(),
            Font::Heavy,
            if done { p.green } else { p.fg },
        );
        let editable = rec.editable() && j.step.is_some();
        let right = if editable { 118. } else { 201. };
        let line = |delta, h| rect(x + 78., mid + delta, w - right - 80., h);
        c.label(
            line(if detailed { -44. } else { -27. }, 27.),
            &j.title(),
            Font::Heavy,
            p.ink,
        );
        let detail = if let Some(o) = &j.outcome {
            o.detail.clone()
        } else if j.evidence.is_empty() {
            if rec.scanning() {
                tr!("Читаю журнал…")
            } else {
                tr!("Проверка не завершена")
            }
            .into()
        } else {
            j.evidence.clone()
        };
        self.text(line(if detailed { -13. } else { 0. }, 25.), &detail);
        if detailed {
            self.small(
                line(17., 24.),
                match &j.step {
                    Some(step) if done => step.rollback(),
                    Some(step) if rec.phase == Draft => step.risk(),
                    Some(step) => step.expected(),
                    None => j.hint,
                },
            );
        }
        self.bind(rect(x, row.y, w - right, row.h), act);
        if editable {
            if j.recommended {
                c.center(
                    rect(end - 114., mid - 35., 56., 19.),
                    tr!("ИИ"),
                    Font::Caption,
                    p.fg,
                );
            }
            self.toggle(end - 110., mid - 14.5, Ask(Action::Select(i)), j.selected);
        } else {
            let state = if j.evidence.is_empty() {
                tr!("Нет данных")
            } else if active {
                tr!("Проверяю…")
            } else if j.selected && j.outcome.is_none() && !rec.running() {
                tr!("Не выполнено")
            } else {
                j.status()
            };
            c.center(
                rect(end - 202., mid - 20., 151., 40.),
                state,
                Font::Heavy,
                if done { p.green } else { p.fg },
            );
        }
        self.ib(end - 48., mid - 18., act, "chevron_right");
    }
}
