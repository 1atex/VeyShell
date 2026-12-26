use super::*;
use toolbox::{catalog::PACKS, deck::Deck, recommend};
use veyra_i18n::tr;
use zeroize::Zeroize;

impl Workspace {
    fn valid_deck(&self) -> bool {
        let tab = &self.tabs[self.current];
        tab.has_terminal() && tab.epoch != 0 && self.toolbox.deck.epoch == tab.epoch
    }
    pub(super) fn preset_action(&mut self, a: A) -> Result<(), String> {
        let t = &self.tabs[self.current];
        let server = toolbox::endpoint(t);
        if a == A::Library && t.has_terminal() {
            self.toolbox.gallery = true;
            if !self.valid_deck() {
                let epoch = self.tabs[self.current].epoch;
                self.toolbox.deck = Deck::empty(epoch);
                self.toolbox.deck = Deck::load(&server, epoch)?;
            }
            return Ok(());
        }
        if !self.valid_deck() {
            self.toolbox.gallery = false;
            return Err(tr!("Сеанс изменился. Откройте пресеты заново.").into());
        }
        let busy = self.toolbox.busy();
        let d = &mut self.toolbox.deck;
        if d.waiting.is_some() {
            return Ok(());
        }
        match a {
            A::FromRoles => {
                if let Some(source) = &t.monitor.history {
                    show_matches(d, &source.roles.packs)
                }
            }
            A::Section(i) => d.section = i,
            A::PromptShell(bash) => d.prompt.bash = bash,
            A::PromptStyle(style) => d.prompt.style = style,
            A::PromptGit => d.prompt.git = !d.prompt.git,
            A::PromptCompletion => d.prompt.completion = !d.prompt.completion,
            A::PromptTools => d.prompt.tools = !d.prompt.tools,
            A::Pack(p) => d.select(p, d.count(p) != PACKS[p].steps.len()),
            A::Step(p, s) => {
                let line = d.line(p, s).to_owned();
                d.set(p, s, !d.enabled(p, s), &line);
            }
            A::Change(p, s) => self.desk.edit(Ops(a), vec![d.line(p, s).to_owned()]),
            A::Restore(p, s) => d.set(p, s, d.enabled(p, s), PACKS[p].steps[s].1),
            A::Describe(_) => self.desk.edit(Ops(a), vec![String::new()]),
            A::Reset => {
                *d = Deck::empty(t.epoch);
                d.hint = tr!(
                    "Выбор снят, команды восстановлены. Для записи на диск нажмите «Сохранить»."
                )
                .into();
            }
            A::Remember => {
                if toolbox::approve(
                    self.hwnd,
                    &tr!(format!(
                        "{server}\n\nСохранить выбор и изменённые команды в профиле Windows? Предыдущий набор будет заменён. Не сохраняйте команды с секретами. Автозапуска нет."
                    )),
                ) {
                    d.save(&server)?;
                    d.hint = tr!("Набор сохранён для этого сервера.").into();
                }
            }
            A::Review | A::ReviewPrompt(_) if !busy => {
                let epoch = t.epoch;
                let target = toolbox::target(self.current, t);
                let (script, msg) = if let A::ReviewPrompt(remove) = a {
                    let script = d.prompt.script(remove)?;
                    let shell = d.prompt.shell();
                    let action = if remove {
                        tr!("Снять оформление VeyShell")
                    } else {
                        tr!("Установить оформление VeyShell")
                    };
                    let msg = tr!(format!(
                        "{target}\n\n{action} для {shell}? Скрипт изменит ~/.{shell}rc с правами текущего пользователя. Существующий файл сохранится в резервной копии. Другие пресеты не запустятся.\n\n{}\nПроверка после запуска — {shell} -i",
                        script.text()
                    ));
                    (script, msg)
                } else {
                    let script = d.script()?;
                    let msg = tr!(format!(
                        "{target} · команд {}\n\n{}\nЗапустить набор один раз? Каждая команда работает отдельно с правами текущего пользователя. При ошибке следующие шаги продолжатся. Таймаут 5 минут, автоматического отката нет.",
                        d.total(),
                        script.text()
                    ));
                    (script, msg)
                };
                if toolbox::approve(self.hwnd, &msg) {
                    if !self.valid_deck()
                        || self.tabs[self.current].epoch != epoch
                        || self.toolbox.busy()
                    {
                        return Err(
                            tr!("Сеанс изменился или занят. Проверьте набор заново.").into()
                        );
                    }
                    self.toolbox.gallery = false;
                    self.toolbox.rows.clear();
                    self.dispatch_tool(self.current, Task::Bash(script));
                }
            }
            _ => {}
        }
        Ok(())
    }

    pub(super) fn save_step(&mut self, a: A) -> Result<(), String> {
        self.desk.panel = Some(Panel::Toolbox);
        if matches!(a, A::Describe(_)) {
            self.desk.kind = Ops(A::Describe(false));
        }
        let mut line = Zeroizing::new(std::mem::take(&mut self.desk.edit[0]));
        if !self.valid_deck() {
            self.toolbox.gallery = false;
            return Err(tr!("Сеанс изменился.").into());
        }
        let d = &mut self.toolbox.deck;
        let result = (|| -> Result<(), String> {
            match a {
                A::Change(p, s) => {
                    Command::parse(&line)?;
                    d.set(p, s, true, &line);
                }
                A::Describe(ai) => {
                    if line.trim().is_empty()
                        || line.chars().count() > 512
                        || line.chars().any(char::is_control)
                    {
                        return Err(tr!("Введите описание в одну строку до 512 знаков.").into());
                    }
                    if ai {
                        let query = recommend::Query::new(line.trim())?;
                        if !toolbox::approve(self.hwnd, &query.preview()) {
                            self.desk.panel = Some(Panel::Editor);
                            self.desk.edit[0] = std::mem::take(&mut *line);
                            return Ok(());
                        }
                        d.waiting = Some(query.start(self.hwnd)?);
                        d.hint = tr!("Подбираю наборы…").into();
                    } else {
                        show_matches(d, &recommend::local(&line));
                    }
                }
                _ => {}
            }
            Ok(())
        })();
        if result.is_err() {
            self.desk.edit[0] = std::mem::take(&mut *line);
            self.desk.panel = Some(Panel::Editor);
        }
        line.zeroize();
        result
    }
    pub(super) fn poll_deck(&mut self) {
        use std::sync::mpsc::TryRecvError;
        let d = &mut self.toolbox.deck;
        if d.epoch != 0
            && !self
                .tabs
                .iter()
                .any(|t| t.has_terminal() && t.epoch == d.epoch)
        {
            *d = Deck::default();
            self.toolbox.gallery = false;
            return;
        }
        if let Some(rx) = &d.waiting {
            let result = match rx.try_recv() {
                Ok(v) => v,
                Err(TryRecvError::Disconnected) => Err(tr!("Подбор прерван.").into()),
                Err(TryRecvError::Empty) => return,
            };
            d.waiting = None;
            match result {
                Ok(ids) => show_matches(d, &ids),
                Err(message) => d.hint = message,
            }
            self.redraw();
        }
    }
}

fn show_matches(d: &mut Deck, ids: &[usize]) {
    d.hint = if ids.is_empty() {
        tr!("Нет совпадений. Уточните задачу или выберите наборы вручную.").into()
    } else {
        tr!(format!("Подбор · {}", d.recommend(ids)))
    };
}
