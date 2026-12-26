use super::*;
use crate::{
    import::{self, Report, Source},
    native::{choose_file, copy, dialog},
    profiles::Profile,
    toolbox::approve,
};
use plan::{Access, Item, Kind};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use veyra_i18n::tr;
use windows::Win32::UI::WindowsAndMessaging::{MB_ICONINFORMATION, MB_ICONWARNING};
mod links;
mod plan;
mod view;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Open(usize),
    Pick(usize),
    All,
    Filter,
    Login,
    Hint(usize),
    FindKeys(bool),
    Clear,
    Attention,
    Rename,
    Scroll(isize),
    Details,
    Commit,
    Password,
    Csv,
    Template,
    Key,
    Report,
    Return,
    CopyReport,
    SaveReport,
    Fill,
    Exit,
}
use Action as A;
#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    Review,
    Access,
    Report,
}
pub(crate) struct Wizard {
    origin: &'static str,
    directory: std::path::PathBuf,
    data: Report,
    rows: Vec<Item>,
    stage: Stage,
    rename: bool,
    login: String,
    query: String,
    hint: Option<String>,
    attention: bool,
    visible: Vec<usize>,
    offset: usize,
    check: Option<Receiver<Vec<Access>>>,
}
impl Wizard {
    fn saved(&self) -> bool {
        self.stage != Stage::Review
    }
    fn checked(&self) -> impl Iterator<Item = &Item> {
        self.visible
            .iter()
            .map(|&i| &self.rows[i])
            .filter(|r| r.selected && r.selectable(self.saved()))
    }
    fn reset_filter(&mut self) {
        self.query.clear();
        self.hint = None;
        self.attention = false;
        self.filter();
    }
    fn filter(&mut self) {
        self.offset = 0;
        self.visible.clear();
        let needle = self.query.to_lowercase();
        let saved = self.saved();
        for (i, r) in self.rows.iter().enumerate() {
            if self.stage == Stage::Access && !r.included {
                continue;
            }
            if self.attention
                && if saved {
                    r.included && r.access.ready()
                } else {
                    !matches!(
                        r.kind,
                        Kind::Conflict | Kind::Renamed | Kind::Duplicate | Kind::Limit
                    )
                }
            {
                continue;
            }
            let key = self.data.keys.get(i).and_then(Option::as_deref);
            if self.hint.is_some() && self.hint.as_deref() != key {
                continue;
            }
            let p = &r.profile;
            if !needle.is_empty()
                && ![
                    p.name.as_str(),
                    &p.group,
                    &p.user,
                    &p.host,
                    key.unwrap_or(""),
                ]
                .iter()
                .any(|v| v.to_lowercase().contains(&needle))
            {
                continue;
            }
            self.visible.push(i)
        }
    }
    fn rebuild(&mut self, book: &[Profile]) {
        let mut next = plan::classify(book, &self.data, &self.login, self.rename);
        for (new, old) in next.iter_mut().zip(&self.rows) {
            if new.kind == old.kind || (new.kind.adds() && old.kind.adds()) {
                new.selected = old.selected
            }
        }
        self.rows = next;
        self.filter();
    }
    fn report(&self) -> String {
        if !self.saved() {
            return tr!(format!(
                "VeyShell · {} · предпросмотр\nВыбрано {} · пропущено при разборе {}\n\n{}",
                self.origin,
                self.rows.iter().filter(|r| r.selected).count(),
                self.data.skipped,
                plan::summary(&self.rows, &self.data, false)
            ));
        }
        let included = self.rows.iter().filter(|r| r.included).count();
        let ready = self
            .rows
            .iter()
            .filter(|r| r.included && r.access.ready())
            .count();
        let added = self
            .rows
            .iter()
            .filter(|r| r.included && r.kind.adds())
            .count();
        tr!(format!(
            "VeyShell · {}\nДобавлено {added} · учтено {included} · доступ настроен {ready} · проверить {} · пропущено при разборе {}\nДанные Windows проверены локально. SSH-вход не проверялся.\n\n{}",
            self.origin,
            included - ready,
            self.data.skipped,
            plan::summary(&self.rows, &self.data, self.saved())
        ))
    }
}
impl Workspace {
    pub(super) fn migrate(&mut self, a: Action) {
        let res = self.migration_action(a);
        if let Err(e) = res {
            dialog(self.hwnd, &e, MB_ICONWARNING);
        }
    }
    fn migration_action(&mut self, a: Action) -> Result<(), String> {
        if let A::Open(i) = a {
            self.desk.panel = Some(Panel::Source);
            let (origin, source) = match i {
                0 => ("Termius", Source::Termius),
                1 => ("MobaXterm", Source::Moba),
                _ => ("OpenSSH", Source::OpenSsh),
            };
            let Some(path) = choose_file(self.hwnd, true) else {
                return Ok(());
            };
            let data = import::read_source(&path, source)?;
            let mut wiz = Wizard {
                origin,
                directory: path
                    .parent()
                    .unwrap_or_else(|| std::path::Path::new(""))
                    .to_owned(),
                data,
                rows: Vec::new(),
                stage: Stage::Review,
                rename: false,
                login: String::new(),
                query: String::new(),
                hint: None,
                attention: false,
                visible: vec![],
                offset: 0,
                check: None,
            };
            wiz.rebuild(&self.book.entries);
            self.migration = Some(wiz);
            self.desk.panel = Some(Panel::Migration);
            return Ok(());
        }
        let Some(w) = &mut self.migration else {
            return Ok(());
        };
        self.desk.panel = Some(Panel::Migration);
        let saved = w.saved();
        match a {
            A::Scroll(step) => {
                w.offset = w
                    .offset
                    .saturating_add_signed(step)
                    .min(w.visible.len().saturating_sub(1));
            }
            A::Pick(i) if w.stage != Stage::Report => {
                if let Some(r) = w.rows.get_mut(i)
                    && r.selectable(saved)
                {
                    r.selected = !r.selected
                }
            }
            A::All if w.stage != Stage::Report => {
                let select = w
                    .visible
                    .iter()
                    .any(|&i| w.rows[i].selectable(saved) && !w.rows[i].selected);
                for &i in &w.visible {
                    let r = &mut w.rows[i];
                    if r.selectable(saved) {
                        r.selected = select
                    }
                }
            }
            A::Attention => {
                w.attention = !w.attention;
                w.filter()
            }
            A::Clear => w.reset_filter(),
            A::Hint(i) => {
                if let Some(Some(hint)) = w.data.keys.get(i) {
                    w.hint = Some(hint.clone());
                    w.query.clear();
                    w.attention = false;
                    w.filter()
                }
            }
            A::Login if !saved => self.desk.edit(Migrate(a), vec![w.login.clone()]),
            A::Filter => self.desk.edit(Migrate(a), vec![w.query.clone()]),
            A::Rename if !saved => {
                w.rename = !w.rename;
                w.rebuild(&self.book.entries)
            }
            A::Details => {
                let details = if w.data.issues.is_empty() {
                    tr!("Нет ошибок разбора.").to_owned()
                } else {
                    w.data.issues.join("\n")
                };
                dialog(self.hwnd, &details, MB_ICONINFORMATION);
            }
            A::Commit if !saved => {
                let count = w.rows.iter().filter(|r| r.selected).count();
                if count == 0 {
                    return Err(tr!("Отметьте профили для переноса или настройки доступа. Совпадения в книге по умолчанию не выбраны.").into());
                }
                let added = w
                    .rows
                    .iter()
                    .filter(|r| r.selected && r.kind.adds())
                    .count();
                let hidden = count - w.checked().count();
                let msg = tr!(format!(
                    "{} · выбрано {count}, из них вне фильтра {hidden}.\n\nДобавить профилей — {added}. Уже есть в книге — {}. Пропущено при разборе — {}.\n\nСохранить выбор и перейти к настройке доступа? Дальнейшая отмена не удалит добавленные профили. Подключений к серверам не будет.",
                    w.origin,
                    count - added,
                    w.data.skipped
                ));
                if !approve(self.hwnd, &msg) {
                    return Ok(());
                }
                if added > 0 {
                    let mut next = self.book.entries.clone();
                    next.extend(
                        w.rows
                            .iter()
                            .filter(|r| r.selected && r.kind.adds())
                            .map(|r| r.profile.clone()),
                    );
                    self.book.save(next).map_err(|e| e.to_string())?;
                }
                for r in &mut w.rows {
                    r.included = r.selected;
                    r.selected = false;
                }
                w.stage = Stage::Access;
                w.reset_filter();
                self.desk.go(Servers);
                self.desk.sync_profiles(&self.book);
                self.refresh_migration();
            }
            A::FindKeys(use_folder) if w.stage == Stage::Access && w.check.is_none() => {
                let file = if use_folder {
                    let Some(p) = crate::native::key_sample(self.hwnd) else {
                        return Ok(());
                    };
                    Some(p)
                } else {
                    None
                };
                if w.find_links(self.hwnd, file.as_deref().and_then(std::path::Path::parent))? {
                    self.refresh_migration()
                }
            }
            A::Csv | A::Template | A::Password | A::Key
                if w.stage == Stage::Access && w.check.is_none() =>
            {
                let rows: Vec<_> = w.checked().map(|r| r.profile.clone()).collect();
                if rows.is_empty() {
                    return Err(tr!("Выберите профили без сохранённого доступа. Для записей без логина укажите пользователя в карточке сервера.").into());
                }
                if a == A::Template {
                    return super::bulk::save_template(self.hwnd, &rows);
                }
                self.bulk.set_targets(rows);
                match a {
                    A::Password => self
                        .desk
                        .edit(SharedPassword, vec![String::new(), String::new()]),
                    A::Csv => self.prepare_batch(true),
                    _ => self.prepare_key(),
                }
                if !self.bulk.busy() && self.desk.panel == Some(Panel::Migration) {
                    self.bulk.clear()
                }
            }
            A::Report if saved && w.check.is_none() => {
                w.stage = Stage::Report;
                w.reset_filter();
            }
            A::Return if saved => {
                w.stage = Stage::Access;
                w.reset_filter();
                self.refresh_migration()
            }
            A::Return => {
                self.migration = None;
                self.desk.panel = Some(Panel::Source)
            }
            A::Fill if w.stage == Stage::Access && w.check.is_none() => {
                let targets = w
                    .visible
                    .iter()
                    .map(|&i| &w.rows[i])
                    .filter(|r| r.access == Access::Login)
                    .map(|r| r.profile.clone())
                    .collect::<Vec<_>>();
                if !targets.is_empty() {
                    self.bulk.set_targets(targets);
                    self.desk.edit(FillLogins, vec![String::new()]);
                }
            }
            A::SaveReport => crate::native::save_report(self.hwnd, &w.report())?,
            A::CopyReport => {
                let report = w.report();
                if approve(
                    self.hwnd,
                    tr!(
                        "Скопировать отчёт в буфер обмена? Он содержит имена, группы, логины и адреса серверов. Пароли и пути к ключам исключены."
                    ),
                ) {
                    copy(self.hwnd, &report).map_err(|_| tr!("Не удалось скопировать отчёт."))?;
                }
            }
            A::Exit => self.finish_migration(),
            _ => {}
        }
        Ok(())
    }

    pub(super) fn migrate_submit(&mut self, a: Action) {
        if let Some(w) = &mut self.migration {
            self.desk.panel = Some(Panel::Migration);
            let value = self.desk.edit[0].trim();
            if a == A::Login && !w.saved() {
                if value.chars().any(|c| {
                    c.is_whitespace()
                        || c.is_control()
                        || matches!(c,':'|'@'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
                }) || value.encode_utf16().count() > 128
                {
                    dialog(
                        self.hwnd,
                        tr!(
                            "Проверьте логин SSH. Длина до 128 символов, без пробелов, двоеточия и @."
                        ),
                        MB_ICONWARNING,
                    );
                    self.desk.panel = Some(Panel::Editor);
                    return;
                }
                w.login = value.into();
                w.rebuild(&self.book.entries)
            } else if a == A::Filter {
                w.hint = None;
                w.query = value.into();
                w.filter()
            }
        }
    }
    pub(super) fn finish_migration(&mut self) {
        self.desk.panel = None;
        self.bulk.clear();
        if let Some(w) = self.migration.take()
            && w.saved()
            && self.desk.auto_group
        {
            self.offer_labels(
                w.rows
                    .into_iter()
                    .filter(|r| r.included && r.kind.adds())
                    .map(|r| r.profile)
                    .collect(),
            );
        }
    }
    pub(super) fn migration_login(&mut self, old: &Profile, new: &Profile) {
        if let Some(w) = &mut self.migration
            && let Some(r) = w.rows.iter_mut().find(|r| r.included && &r.profile == old)
        {
            r.profile = new.clone();
        }
    }
    pub(super) fn refresh_migration(&mut self) {
        let wake = self.wake_network();
        let Some(w) = &mut self.migration else { return };
        self.desk.panel = Some(Panel::Migration);
        let targets: Vec<_> = w
            .rows
            .iter()
            .filter(|r| r.included)
            .map(|r| r.profile.clone())
            .collect();
        let (tx, rx) = mpsc::channel();
        let result = std::thread::Builder::new()
            .name("veyra-status".into())
            .spawn(move || {
                let statuses = targets.iter().map(Access::check).collect();
                let _ = tx.send(statuses);
                wake();
            });
        if result.is_err() {
            dialog(
                self.hwnd,
                tr!("Не удалось проверить сохранённые способы входа."),
                MB_ICONWARNING,
            );
        }
        w.check = Some(rx);
        self.poll_migration()
    }
    pub(crate) fn poll_migration(&mut self) {
        let Some(w) = &mut self.migration else { return };
        let Some(rx) = &w.check else { return };
        let mut statuses = match rx.try_recv() {
            Ok(v) => v.into_iter(),
            Err(TryRecvError::Disconnected) => vec![].into_iter(),
            Err(TryRecvError::Empty) => return,
        };
        w.check = None;
        for r in w.rows.iter_mut().filter(|r| r.included) {
            r.access = statuses.next().unwrap_or(Access::Error);
            r.selected = r.access == Access::Missing;
        }
        w.filter();
        self.redraw();
    }
}
