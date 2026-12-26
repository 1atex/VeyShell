use super::*;
use crate::{
    native::{choose_script, dialog},
    profiles::Profile,
    toolbox::{self, Action as A, ResultRow},
};
use veyra_i18n::tr;
use veyra_ssh::monitor::{
    Request,
    shell::{Command, Task},
};
use windows::Win32::UI::WindowsAndMessaging::{MB_ICONINFORMATION, MB_ICONWARNING};
use zeroize::Zeroizing;
mod gallery;
mod library;
mod prompt;
mod view;

pub(super) enum UndoNames {
    Applied,
    Skipped,
    Cancelled,
}

impl Workspace {
    pub(crate) fn check_tools(&mut self) {
        self.toolbox.refresh(&self.tabs);
        self.poll_labels();
        self.poll_deck();
        let t = &mut self.tabs[self.current];
        if self.desk.panel.is_some() || !t.has_terminal() || !t.preset_pending {
            return;
        }
        t.preset_pending = false;
        let server = toolbox::endpoint(t);
        if matches!(toolbox::preset(&server), Ok(Some(_))) && !self.toolbox.busy() {
            self.operation(A::Run);
            self.layout();
        }
    }

    pub(super) fn operation(&mut self, a: A) {
        self.toolbox.refresh(&self.tabs);
        if let Err(e) = self.do_operation(a) {
            dialog(self.hwnd, &e, MB_ICONWARNING);
        }
    }

    fn do_operation(&mut self, a: A) -> Result<(), String> {
        let t = &self.tabs[self.current];
        let server = toolbox::endpoint(t);
        let b = &mut self.toolbox;
        if matches!(a, A::Group | A::Organize) {
            let targets = if a == A::Group {
                if self.desk.page == Servers {
                    self.desk
                        .filtered_profiles()
                        .into_iter()
                        .filter_map(|i| self.book.entries.get(i).cloned())
                        .collect()
                } else {
                    self.book.entries.clone()
                }
            } else {
                vec![
                    self.book
                        .entries
                        .get(self.desk.selected)
                        .ok_or(tr!("Сначала выберите сервер."))?
                        .clone(),
                ]
            };
            return self.ask_labels(targets);
        }
        self.desk.panel = Some(Panel::Toolbox);
        match a {
            A::Library
            | A::FromRoles
            | A::Section(_)
            | A::PromptShell(_)
            | A::PromptStyle(_)
            | A::PromptGit
            | A::PromptCompletion
            | A::PromptTools
            | A::ReviewPrompt(_)
            | A::Pack(_)
            | A::Step(..)
            | A::Change(..)
            | A::Restore(..)
            | A::Describe(_)
            | A::Reset
            | A::Remember
            | A::Review => return self.preset_action(a),
            A::Open => {
                b.gallery = false;
                b.preset = if t.has_terminal() {
                    toolbox::preset(&server)?
                } else {
                    None
                };
                if b.picked.is_empty() && t.has_terminal() {
                    b.picked.push(t.epoch)
                }
            }
            A::Pick(epoch) => {
                if let Some(i) = b.picked.iter().position(|e| *e == epoch) {
                    b.picked.remove(i);
                } else if self
                    .tabs
                    .iter()
                    .any(|v| v.has_terminal() && v.epoch == epoch)
                {
                    b.picked.push(epoch)
                }
            }
            A::All => {
                let all: Vec<_> = self
                    .tabs
                    .iter()
                    .filter(|v| v.has_terminal())
                    .map(|v| v.epoch)
                    .collect();
                b.picked = if b.picked.len() == all.len() {
                    vec![]
                } else {
                    all
                };
            }
            A::Compose if !b.busy() && !b.picked.is_empty() => {
                b.editing = b.picked.clone();
                self.desk.edit(Ops(a), vec![String::new()]);
            }
            A::Tmux => {
                if let Some(name) = t.tmux_session() {
                    let line = format!("tmux attach-session -t ={name}");
                    if toolbox::approve(
                        self.hwnd,
                        &tr!(format!(
                            "{}\n\nПри закрытии вкладки tmux продолжит работать. Для завершения оболочки выполните exit в ней.\n\nСкопировать команду для возврата к этой сессии из обычного SSH-терминала?\n\n{line}",
                            toolbox::target(self.current, t)
                        )),
                    ) {
                        crate::native::copy(self.hwnd, &line).map_err(|e| e.to_string())?;
                    }
                }
            }
            A::Results => {
                let mut msg = String::new();
                for r in &b.rows {
                    msg.push_str(&format!("{}\n{}\n", r.target, r.status()));
                    if let Some(out) = &r.output {
                        for part in [&out.stdout, &out.stderr, &out.note] {
                            if !part.is_empty() {
                                msg.extend(part.chars().take(1000));
                                if part.chars().nth(1000).is_some() {
                                    msg.push('…')
                                }
                                msg.push('\n')
                            }
                        }
                    }
                    msg.push('\n');
                }
                dialog(self.hwnd, &msg, MB_ICONINFORMATION);
            }
            A::Output(i) => {
                if let Some(row) = b.rows.get(i) {
                    row.show(self.hwnd)
                }
            }
            A::Attach if t.has_terminal() => {
                if let Some(path) = choose_script(self.hwnd) {
                    let script = toolbox::read_preset(&path)?;
                    let msg = tr!(format!(
                        "{server}\n{}\n\n{}\n\nПривязать этот Bash-файл к серверу? При ручном входе VeyShell предложит выполнить сценарий. Сейчас запускаться он не будет.",
                        path.display(),
                        script.text()
                    ));
                    if toolbox::approve(self.hwnd, &msg) {
                        toolbox::bind_preset(&server, Some(&path))?;
                        b.preset = Some(path);
                    }
                }
            }
            A::Detach if t.has_terminal() => {
                toolbox::bind_preset(&server, None)?;
                b.preset = None;
            }
            A::Run if t.has_terminal() && !b.busy() => {
                b.gallery = false;
                let epoch = t.epoch;
                let path = toolbox::preset(&server)?.ok_or(tr!("Выберите Bash-файл."))?;
                let script = toolbox::read_preset(&path)?;
                let msg = tr!(format!(
                    "{}\n{}\n\n{}\n\nЗапустить этот пресет один раз через bash -se? Права текущего пользователя. Время ожидания 5 минут. Автоматического отката нет.",
                    toolbox::target(self.current, t),
                    path.display(),
                    script.text()
                ));
                b.preset = Some(path);
                if toolbox::approve(self.hwnd, &msg) {
                    if !self.tabs[self.current].has_terminal()
                        || self.tabs[self.current].epoch != epoch
                    {
                        return Err(tr!("Сеанс изменился.").into());
                    }
                    b.rows.clear();
                    self.dispatch_tool(self.current, Task::Bash(script));
                } else {
                    self.desk.panel = None
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn dispatch_tool(&mut self, i: usize, task: Task) {
        let tab = &self.tabs[i];
        let b = &mut self.toolbox;
        b.counter += 1;
        let sent = tab.has_terminal()
            && !tab.shell.running()
            && !tab.recovery.running()
            && tab
                .session
                .as_ref()
                .is_some_and(|s| s.monitor.request(Request::Tool(b.counter, task)));
        b.rows.push(ResultRow {
            id: b.counter,
            epoch: tab.epoch,
            target: toolbox::target(i, tab),
            output: None,
            issue: (!sent).then_some(tr!("Не отправлено · сеанс занят")),
        });
    }

    pub(super) fn submit_op(&mut self) {
        let result = match self.desk.kind {
            Ops(A::Compose) => {
                let line = Zeroizing::new(std::mem::take(&mut self.desk.edit[0]));
                self.desk.panel = Some(Panel::Toolbox);
                self.multiexec(&line)
            }
            Ops(a @ (A::Change(..) | A::Describe(_))) => self.save_step(a),
            Ops(A::RequestNames) => self.submit_labels(),
            _ => return,
        };
        if let Err(e) = result {
            dialog(self.hwnd, &e, MB_ICONWARNING);
        }
    }

    fn multiexec(&mut self, text: &str) -> Result<(), String> {
        let cmd = Command::parse(text)?;
        let ids = std::mem::take(&mut self.toolbox.editing);
        if self.toolbox.busy() || ids.is_empty() {
            return Err(tr!("Проверьте выбранные сеансы.").into());
        }
        let mut targets = Vec::new();
        let mut labels = Vec::new();
        for (i, t) in self.tabs.iter().enumerate() {
            if t.has_terminal() && ids.contains(&t.epoch) {
                let key = toolbox::endpoint(t).to_ascii_lowercase();
                if targets.iter().any(|(_, v, _)| v == &key) {
                    return Err(tr!(
                        "Выбрано несколько вкладок одной учётной записи сервера. Оставьте одну."
                    )
                    .into());
                }
                targets.push((i, key, t.epoch));
                labels.push(toolbox::target(i, t));
            }
        }
        if targets.len() != ids.len() {
            return Err(tr!("Сеанс изменился. Выберите серверы заново.").into());
        }
        let msg = tr!(format!(
            "MultiExec · сеансов {}\n{}\n\n{}\n\nЗапустить одну команду параллельно через SSH exec? Отдельные оболочки без интерактивного ввода. Отмена изменений недоступна.",
            targets.len(),
            labels.join("\n"),
            cmd.as_str()
        ));
        if toolbox::approve(self.hwnd, &msg) {
            if targets.iter().any(|&(i, _, e)| {
                self.tabs
                    .get(i)
                    .is_none_or(|t| !t.has_terminal() || t.epoch != e)
            }) {
                return Err(tr!("Состав сеансов изменился.").into());
            }
            self.toolbox.rows.clear();
            for (i, _, _) in targets {
                self.dispatch_tool(i, Task::Line(cmd.clone()))
            }
        }
        Ok(())
    }

    pub(crate) fn offer_labels(&mut self, rows: Vec<Profile>) {
        if self.desk.auto_group && !rows.is_empty() {
            self.toolbox.offer = rows;
            unsafe {
                let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                    Some(self.hwnd),
                    crate::NETWORK,
                    Default::default(),
                    Default::default(),
                );
            }
        }
    }

    fn ask_labels(&mut self, rows: Vec<Profile>) -> Result<(), String> {
        if self.toolbox.reply.is_some() {
            return Err(tr!("Дождитесь ответа на предыдущий запрос.").into());
        }
        if rows.is_empty() {
            return Err(tr!("Сначала добавьте серверы.").into());
        }
        if rows.len() > crate::organize::MAX {
            return Err(tr!(format!(
                "За раз можно обработать до {} профилей. Сузьте список через поиск или фильтр на экране «Серверы».",
                crate::organize::MAX
            )));
        }
        self.toolbox.batch = Some(crate::organize::Batch::new(rows)?);
        self.desk.edit(
            Ops(A::RequestNames),
            vec![
                crate::assistant::DEFAULT_URL.into(),
                crate::assistant::DEFAULT_MODEL.into(),
                String::with_capacity(4096),
            ],
        );
        Ok(())
    }

    fn submit_labels(&mut self) -> Result<(), String> {
        let key = self.desk.take_ai_key()?;
        let edit = &self.desk.edit;
        let batch = self
            .toolbox
            .batch
            .take()
            .ok_or(tr!("Повторите выбор серверов."))?;
        let url = edit[0].trim();
        let model = edit[1].trim();
        let msg = tr!(format!(
            "Группировка с ИИ\n{url}\nМодель · {model}\n\n{}\n\nОтправить эти данные для подбора имён и групп?",
            batch.preview()
        ));
        if toolbox::approve(self.hwnd, &msg) {
            self.toolbox.reply = Some(batch.start(self.hwnd, url, model, key)?);
        }
        Ok(())
    }

    fn poll_labels(&mut self) {
        use std::sync::mpsc::TryRecvError;
        if let Some(rx) = &self.toolbox.reply {
            let outcome = match rx.try_recv() {
                Ok(v) => v,
                Err(TryRecvError::Disconnected) => Err(tr!("Обработка прервана.").into()),
                Err(TryRecvError::Empty) => return,
            };
            self.toolbox.reply = None;
            if let Err(e) = outcome.and_then(|pairs| self.apply_labels(pairs)) {
                dialog(self.hwnd, &e, MB_ICONWARNING);
            }
        }
        if self.desk.panel.is_none()
            && !self.toolbox.offer.is_empty()
            && self.toolbox.reply.is_none()
        {
            let rows = std::mem::take(&mut self.toolbox.offer);
            if self.on_desk() {
                if let Err(e) = self.ask_labels(rows) {
                    dialog(self.hwnd, &e, MB_ICONWARNING);
                }
                self.layout()
            } else {
                self.toolbox.offer = rows;
            }
        }
    }

    pub(crate) fn remember_names(&mut self, pairs: Vec<(Profile, Profile)>) {
        if pairs
            .iter()
            .all(|(a, b)| a.name == b.name && a.group == b.group)
        {
            return;
        }
        self.toolbox.undo.remember(pairs);
        self.changes.names();
        self.save_undo();
    }

    fn save_undo(&mut self) {
        if let Some(data) = std::env::var_os("LOCALAPPDATA")
            && let Err(error) = self
                .toolbox
                .undo
                .save(&std::path::Path::new(&data).join("Veyra"))
        {
            dialog(
                self.hwnd,
                &tr!(format!(
                    "Названия сохранены, но историю отмены записать не удалось.\n{error}"
                )),
                MB_ICONWARNING,
            );
        }
    }

    pub(super) fn undo_labels(&mut self) -> UndoNames {
        if self.toolbox.undo.is_empty() {
            return UndoNames::Skipped;
        }
        let result = self
            .toolbox
            .undo
            .restore(&self.book.entries)
            .and_then(|mut pairs| {
                refresh_badges(&self.book.entries, &mut pairs);
                let (next, changes) = proposed(&self.book.entries, &pairs)?;
                self.commit_names(next, changes, pairs, true)
            });
        if let Err(e) = result {
            if !toolbox::approve(
                self.hwnd,
                &tr!(format!(
                    "{e}\n\nЗабыть последний шаг отмены? Профили останутся без изменений."
                )),
            ) {
                return UndoNames::Cancelled;
            }
            self.toolbox.undo.done();
            self.save_undo();
            return UndoNames::Skipped;
        }
        UndoNames::Applied
    }

    fn apply_labels(&mut self, mut pairs: Vec<(Profile, Profile)>) -> Result<(), String> {
        if pairs.is_empty() {
            dialog(
                self.hwnd,
                tr!("Нет предложений по изменению имён и групп."),
                MB_ICONINFORMATION,
            );
            return Ok(());
        }
        refresh_badges(&self.book.entries, &mut pairs);
        let (next, changes) = proposed(&self.book.entries, &pairs)?;
        let mut msg = String::from(tr!("Предлагаемые изменения\n"));
        for (old, new) in &pairs {
            msg.push_str(&format!(
                "\n{} / {}  →  {} / {}\n",
                old.group, old.name, new.group, new.name
            ));
        }
        msg.push_str(tr!(
            "\nПрименить изменения? Адреса и данные подключения сохранятся."
        ));
        if !toolbox::approve(self.hwnd, &msg) {
            return Ok(());
        }
        self.commit_names(next, changes, pairs, false)
    }

    pub(super) fn move_names(&mut self, mut pairs: Vec<(Profile, Profile)>) -> Result<(), String> {
        refresh_badges(&self.book.entries, &mut pairs);
        let (next, changes) = proposed(&self.book.entries, &pairs)?;
        self.commit_names(next, changes, pairs, false)
    }

    fn commit_names(
        &mut self,
        next: Vec<Profile>,
        changes: Vec<usize>,
        pairs: Vec<(Profile, Profile)>,
        undo: bool,
    ) -> Result<(), String> {
        let selected = next.get(self.desk.selected).cloned();
        self.book.save(next).map_err(|e| e.to_string())?;
        if matches!(self.desk.panel, Some(Panel::BookMenu(..)))
            || (self.desk.panel == Some(Panel::Editor)
                && matches!(self.desk.kind, Arrange(_) | RenameProfile(_)))
        {
            self.desk.panel = None;
        }
        for (index, (old, new)) in changes.into_iter().zip(&pairs) {
            self.desk.follow_profile(index, new);
            self.update_profile_tabs(old, new);
        }
        if undo {
            self.toolbox.undo.done();
            self.save_undo();
        } else {
            self.remember_names(pairs);
        }
        self.desk.sync_profiles(&self.book);
        self.desk.query.clear();
        self.desk.offset = 0;
        self.desk.folded.clear();
        if let Some(i) = self
            .book
            .entries
            .iter()
            .position(|r| Some(r) == selected.as_ref())
        {
            self.desk.selected = i
        }
        self.save_preferences();
        self.layout();
        Ok(())
    }
}
fn refresh_badges(book: &[Profile], pairs: &mut [(Profile, Profile)]) {
    for (old, new) in pairs {
        if old.badge == new.badge
            && let Some(current) = book
                .iter()
                .find(|r| r.same_endpoint(old) && r.name == old.name && r.group == old.group)
        {
            old.badge = current.badge;
            new.badge = current.badge;
        }
    }
}

fn proposed(
    book: &[Profile],
    pairs: &[(Profile, Profile)],
) -> Result<(Vec<Profile>, Vec<usize>), String> {
    use std::collections::{HashMap, HashSet};
    let identity = |p: &Profile| {
        let lower = |s: &str| s.chars().flat_map(char::to_lowercase).collect::<String>();
        (lower(&arrange::normalized(&p.group)), lower(&p.name))
    };
    let mut names = HashMap::with_capacity(book.len());
    for (i, p) in book.iter().enumerate() {
        names
            .entry(identity(p))
            .and_modify(|slot| *slot = None)
            .or_insert(Some(i));
    }
    let mut used = HashSet::with_capacity(pairs.len());
    let mut assigned = HashSet::with_capacity(pairs.len());
    let mut next = book.to_vec();
    let mut changes = Vec::new();
    for (old, new) in pairs {
        let i = names
            .get(&identity(old))
            .copied()
            .flatten()
            .filter(|&j| book[j] == *old)
            .ok_or(tr!(
                "Список серверов изменился. Имена и папки оставлены без изменений."
            ))?;
        let key = identity(new);
        if !used.insert(i)
            || !new.valid()
            || !old.same_endpoint(new)
            || old.badge != new.badge
            || names.get(&key).is_some_and(|&index| index != Some(i))
            || !assigned.insert(key)
        {
            return Err(tr!("Проверьте совпадения имён в папках. Серверы не изменены.").into());
        }
        changes.push(i);
        next[i] = new.clone();
    }
    Ok((next, changes))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn profile(name: &str) -> Profile {
        Profile {
            name: name.into(),
            group: "Test".into(),
            host: "localhost".into(),
            user: "guest".into(),
            port: 22,
            badge: Default::default(),
        }
    }

    #[test]
    fn undo_keeps_recent_flags_and_checks_the_whole_transaction() {
        let old = profile("Web");
        let mut new = profile("API");
        new.group = "Prod".into();
        let mut t = crate::toolbox::Toolbox::default();
        t.undo.remember(vec![
            (old.clone(), new.clone()),
            (profile("DB"), profile("Data")),
        ]);
        let mut undo = t.undo.restore(&[new.clone(), profile("Data")]).unwrap();
        new.badge.flag = Some(0);
        refresh_badges(&[new.clone()], &mut undo);
        assert!(proposed(&[new.clone()], &undo).is_err());
        let restored = proposed(&[new, profile("Data")], &undo).unwrap().0;
        assert_eq!(restored[0].name, old.name);
        assert_eq!(restored[0].group, old.group);
        assert_eq!(restored[0].badge.flag, Some(0));
        assert_eq!(restored[1].name, "DB");
    }

    #[test]
    fn proposals_are_bound_to_unchanged_profiles_and_reject_collisions() {
        let old = profile("Web");
        let book = [old.clone(), profile("DB")];
        let mut next = profile("API");
        let accepted = proposed(&book, &[(old.clone(), next.clone())]).unwrap();
        assert_eq!(accepted.0[0], next);
        assert_eq!(accepted.1, [0]);
        next.port = 23;
        assert!(proposed(&book, &[(old.clone(), next)]).is_err());
        assert!(proposed(&book, &[(old.clone(), profile("db"))]).is_err());
        assert!(proposed(&book, &[(profile("stale"), profile("New"))]).is_err());
        assert!(
            proposed(
                &book,
                &[(old.clone(), profile("new")), (old, profile("again"))]
            )
            .is_err()
        );
        assert_eq!(book[0].name, "Web");
    }
}
