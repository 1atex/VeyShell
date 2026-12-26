use veyra_i18n::tr;
mod direct;
pub use direct::DirectAction;
mod editor;
mod menu;
use super::files::Job;
use super::*;
use crate::native::dialog;
use veyra_ssh::{
    Session,
    sftp::{Change, Control, Info, Record, Request, Spec, Transfer as CopyTask, Update},
};
use windows::Win32::UI::WindowsAndMessaging::{IDYES, MB_DEFBUTTON2, MB_ICONWARNING, MB_YESNO};

pub struct Ticket {
    id: u64,
    record: std::sync::Arc<Record>,
    pub recovered: bool,
    pub retry: bool,
    skipped: usize,
    control: Option<Control>,
    failed: bool,
    cancelled: bool,
    pub label: String,
}
impl Job {
    pub fn finished(&self) -> bool {
        self.progress == 100 || self.ticket.as_ref().is_some_and(|t| t.failed)
    }
}
#[derive(Clone)]
struct RemoteSelection {
    from: String,
    names: Vec<String>,
    cut: bool,
}

pub struct Browser {
    pub(super) computer: bool,
    pub(crate) remote_focus: bool,
    clipboard: Option<RemoteSelection>,
    pub(super) direct: Option<Box<direct::State>>,
    pub files: Files,
    pub(super) docked: bool,
    pub(super) follow: follow::Follow,
    pub loading: [bool; 2],
    offset: [usize; 2],
    visible: [std::cell::Cell<usize>; 2],
    refresh_after_list: [bool; 2],
    pub items: [Vec<Info>; 2],
    pub error: String,
    previews: std::collections::VecDeque<veyra_ssh::sftp::Snapshot>,
    pub(super) opening: bool,
    pub(super) editing: bool,
    draft: Option<std::sync::Arc<veyra_ssh::sftp::Draft>>,
    next: u64,
    pub(super) pending: bool,
    active: Option<u64>,
}
fn percent(bytes: u64, total: u64) -> usize {
    (u128::from(bytes) * 100 / u128::from(total.max(1))).min(99) as usize
}
fn size(n: u64) -> String {
    match n {
        0..1024 => tr!(format!("{n} Б")),
        1024..1048576 => tr!(format!("{:.1} КиБ", n as f64 / 1024.)),
        1048576..1073741824 => tr!(format!("{:.1} МиБ", n as f64 / 1048576.)),
        _ => tr!(format!("{:.2} ГиБ", n as f64 / 1073741824.)),
    }
}
fn child(side: usize, path: &str, name: &str) -> String {
    if side == 0 {
        std::path::Path::new(path)
            .join(name)
            .to_string_lossy()
            .into_owned()
    } else {
        format!("{}/{}", path.trim_end_matches('/'), name)
    }
}
impl Browser {
    pub(super) fn new() -> Self {
        Self {
            direct: None,
            docked: false,
            computer: false,
            remote_focus: false,
            clipboard: None,
            follow: Default::default(),
            files: Files {
                paths: Default::default(),
                data: std::array::from_fn(|_| [(String::new(), vec![])].into()),
                pick: None,
                queue: vec![],
                reverse: false,
                first_job: 0,
            },
            loading: [false; 2],
            offset: [0; 2],
            visible: Default::default(),
            refresh_after_list: [false; 2],
            items: Default::default(),
            error: String::new(),
            previews: Default::default(),
            opening: false,
            editing: false,
            draft: None,
            next: 0,
            pending: false,
            active: None,
        }
    }
    fn browse(&mut self, s: &Session, i: usize, path: String, change: Change) {
        if self.loading[i] {
            return;
        }
        if i == 1 && self.docked && path != self.files.paths[i] {
            self.follow.manual(s);
        }
        if s.files(Request::Browse {
            remote: i == 1,
            path,
            change,
        }) {
            self.loading[i] = true;
        } else {
            self.error = tr!("Очередь SFTP заполнена").into();
        }
    }
    fn selection(&self, cut: bool) -> Option<RemoteSelection> {
        let f = &self.files;
        let selection = f
            .pick
            .as_ref()
            .filter(|p| p.side == 1 && !self.loading[1])?;
        let from = f.paths[1].clone();
        let names = selection
            .rows
            .iter()
            .map(|&j| f.data[1][&from].get(j).map(|row| row.0.clone()))
            .collect::<Option<Vec<_>>>()?;
        Some(RemoteSelection { from, names, cut })
    }
    pub(super) fn can_paste(&self) -> bool {
        self.clipboard.is_some()
    }

    fn refresh(&mut self, s: &Session, i: usize) {
        self.browse(s, i, self.files.paths[i].clone(), Change::List)
    }
    pub(super) fn first_row(&self, i: usize, limit: usize) -> usize {
        self.visible[i].set(limit);
        self.offset[i].min(self.items[i].len().saturating_sub(limit))
    }
    pub fn scroll(&mut self, right: bool, step: isize) {
        let i = (right ^ self.files.reverse) as usize;
        let last = self.items[i]
            .len()
            .saturating_sub(self.visible[i].get().max(1));
        self.offset[i] = self.offset[i]
            .min(last)
            .saturating_add_signed(step.saturating_mul(2))
            .min(last);
    }
    fn schedule(&mut self, s: &Session) {
        if self.active.is_some() {
            return;
        }
        for job in &mut self.files.queue {
            if job.paused || job.finished() {
                continue;
            }
            let Some(t) = &mut job.ticket else { continue };
            if t.cancelled {
                continue;
            }
            let (ctrl, copy) = CopyTask::new(t.id, t.record.clone());
            if s.files(Request::Copy(copy)) {
                t.control = Some(ctrl);
                t.label = if t.record.spec.folder {
                    tr!("Проверка папки…")
                } else {
                    tr!("Подготовка…")
                }
                .into();
                self.active = Some(t.id);
                break;
            }
            t.retry = true;
            job.paused = true;
            t.label = tr!("Ошибка").into();
            self.error = tr!("Канал SFTP занят").into();
        }
    }
    pub(super) fn prepare_transfer(
        &self,
        selection: &files::Selection,
        explorer: Option<&std::path::Path>,
    ) -> Result<Vec<Spec>, &'static str> {
        let f = &self.files;
        let i = selection.side;
        let to = 1 - i;
        if self.pending
            || self.loading[i]
            || f.paths[i].is_empty()
            || (explorer.is_none() && (self.loading[to] || f.paths[to].is_empty()))
        {
            return Err(tr!("Дождитесь загрузки каталога и очереди."));
        }
        if selection.rows.is_empty() || f.queue.len() + selection.rows.len() > 32 {
            return Err(tr!(
                "Недостаточно места в очереди. Уберите завершённые передачи."
            ));
        }
        let local = explorer.unwrap_or_else(|| std::path::Path::new(&f.paths[0]));
        let remote = &f.paths[1];
        let upload = i == 0;
        let dest = if upload {
            remote.as_str()
        } else {
            local.to_str().ok_or(tr!("Недопустимый путь Windows."))?
        };
        let same = |a: &str, b: &str| a == b || (!upload && a.to_uppercase() == b.to_uppercase());
        let mut specs: Vec<Spec> = Vec::with_capacity(selection.rows.len());
        for &j in &selection.rows {
            let (name, size) = f.data[i][&f.paths[i]]
                .get(j)
                .ok_or(tr!("Обновите список файлов."))?;
            let mut spec = Spec {
                merge: false,
                local: local.into(),
                remote: remote.clone(),
                name: name.clone(),
                upload,
                folder: size.is_empty(),
            };
            spec.validate()
                .map_err(|_| tr!("Проверьте имя и путь файла."))?;
            if specs.iter().any(|a| same(&a.name, name))
                || f.queue.iter().any(|a| {
                    !a.finished() && a.to == to && same(&a.name, name) && same(&a.dest, dest)
                })
            {
                return Err(tr!(
                    "Имя повторяется в очереди или выбранной группе. Передача не начата."
                ));
            }
            if explorer.is_none()
                && let Some((_, existing)) =
                    f.data[to][&f.paths[to]].iter().find(|(n, _)| n == name)
            {
                if !spec.folder || !existing.is_empty() {
                    return Err(tr!("Такой файл уже есть в папке. Передача не начата."));
                }
                spec.merge = true;
            }
            if !upload && !spec.merge && std::fs::symlink_metadata(local.join(name)).is_ok() {
                return Err(tr!("Такое имя уже есть в папке. Скачивание отменено."));
            }
            specs.push(spec);
        }
        Ok(specs)
    }

    pub(super) fn submit_files(&mut self, s: &Session, request: Request) {
        if s.files(request) {
            self.pending = true;
            self.files.pick = None;
        } else {
            self.error = tr!("Канал SFTP занят. Повторите передачу.").into();
        }
    }

    fn enqueue(
        &mut self,
        s: &Session,
        hwnd: windows::Win32::Foundation::HWND,
        key: Option<&std::path::Path>,
    ) {
        let Some(pick) = &self.files.pick else { return };
        let specs = match self.prepare_transfer(pick, None) {
            Ok(v) => v,
            Err(e) => {
                self.error = e.into();
                return;
            }
        };
        let merge = specs.iter().filter(|s| s.merge).count();
        let sensitive = specs.iter().any(|spec| {
            let path = spec.local.join(&spec.name);
            spec.upload
                && (super::dock::sensitive(&path) || key.is_some_and(|k| k.starts_with(path)))
        });
        if merge > 0 || sensitive {
            let dest = &self.files.paths[1 - pick.side];
            let mut question = tr!(format!(
                "Передать в {dest}?\n\n{}",
                super::dock::summary(&specs)
            ));
            if sensitive {
                question.push_str(tr!("\n\nВыбор может содержать закрытые ключи или секреты."));
            }
            if merge > 0 {
                question.push_str(&tr!(format!("\n\nОбъединить папки ({merge})? Существующие файлы и права папок останутся без изменений.")));
            }
            if !crate::toolbox::approve(hwnd, &question) {
                return;
            }
        }
        self.submit_files(s, Request::Add(specs));
    }
    fn add(&mut self, record: std::sync::Arc<Record>, recovered: bool) {
        self.next += 1;
        let spec = &record.spec;
        let name = spec.name.clone();
        let progress = record
            .progress
            .map_or(0, |(bytes, total)| percent(bytes, total));
        let size = record
            .progress
            .map(|(bytes, total)| format!("{} / {}", size(bytes), size(total)))
            .unwrap_or_else(|| {
                if spec.folder {
                    tr!("Папка").into()
                } else {
                    tr!("Файл").into()
                }
            });
        let dest = if spec.upload {
            spec.remote.clone()
        } else {
            spec.local.to_string_lossy().into_owned()
        };
        let to = spec.upload as usize;
        let ticket = Ticket {
            id: self.next,
            record,
            recovered,
            retry: false,
            skipped: 0,
            control: None,
            failed: false,
            cancelled: false,
            label: tr!("В очереди").into(),
        };
        self.files.queue.push(Job {
            name,
            size,
            dest,
            to,
            progress,
            paused: recovered,
            ticket: Some(ticket),
        });
    }
    fn update(&mut self, s: &Session, update: Update) {
        match update {
            Update::Jobs(result, recovered) => {
                self.pending = false;
                match result {
                    Ok(records) => {
                        for record in records {
                            self.add(record, recovered)
                        }
                        if !recovered {
                            self.files.first_job = self.files.queue.len().saturating_sub(2);
                        }
                        self.schedule(s);
                    }
                    Err(e) => self.error = e,
                }
            }
            Update::Peer(..)
            | Update::Edit(_)
            | Update::Target(_)
            | Update::Project(..)
            | Update::Follow(..)
            | Update::Preview(_) => {}
            Update::Planning(id, count, dirs, bytes, skipped) => {
                if let Some(job) = self
                    .files
                    .queue
                    .iter_mut()
                    .find(|job| job.ticket.as_ref().is_some_and(|t| t.id == id))
                {
                    job.size = if dirs > 0 {
                        tr!(format!("{count} файл. · {}", size(bytes)))
                    } else {
                        size(bytes)
                    };
                    if let Some(t) = &mut job.ticket
                        && !t.cancelled
                    {
                        t.skipped = skipped;
                        t.label = tr!("Копирование…").into();
                    }
                }
            }
            Update::Listed(remote, result) => {
                let i = remote as usize;
                self.loading[i] = false;
                let refresh = std::mem::take(&mut self.refresh_after_list[i]);
                match result {
                    Ok(dir) => {
                        let f = &mut self.files;
                        if f.paths[i] != dir.path {
                            self.offset[i] = 0;
                        } else if refresh {
                            self.refresh(s, i);
                            return;
                        }
                        if f.pick.as_ref().is_some_and(|sel| sel.side == i) {
                            f.pick = None;
                        }
                        f.paths[i] = dir.path.clone();
                        f.data[i].clear();
                        let hidden: Vec<_> = f
                            .queue
                            .iter()
                            .filter(|j| !j.finished() && j.to == i && j.dest == dir.path)
                            .filter_map(|j| j.ticket.as_ref().map(|t| t.record.stage()))
                            .collect();
                        self.items[i] = Vec::with_capacity(dir.entries.len());
                        f.data[i].insert(
                            dir.path,
                            dir.entries
                                .into_iter()
                                .filter(|(n, _)| !hidden.contains(n))
                                .map(|(n, v)| {
                                    self.items[i].push(v);
                                    (
                                        n,
                                        if v.link {
                                            tr!("Ссылка").into()
                                        } else {
                                            v.size.map(size).unwrap_or_default()
                                        },
                                    )
                                })
                                .collect(),
                        );
                    }
                    Err(e) => {
                        self.error = tr!(format!(
                            "{} · {e}",
                            if remote { "SFTP" } else { "Компьютер" }
                        ))
                    }
                }
            }
            Update::Progress {
                id,
                bytes,
                total,
                rate,
                files,
            } => {
                if let Some(job) = self
                    .files
                    .queue
                    .iter_mut()
                    .find(|job| job.ticket.as_ref().is_some_and(|t| t.id == id))
                {
                    job.progress = percent(bytes, total);
                    if let Some(t) = &mut job.ticket
                        && !t.cancelled
                    {
                        t.label = if t.record.spec.folder {
                            tr!(format!("{files} готово · {}/с", size(rate)))
                        } else {
                            tr!(format!("{} · {}/с", size(bytes), size(rate)))
                        };
                    }
                }
            }
            Update::Finished(id, result) => self.finish(s, id, result, false),
            Update::Discarded(id, result) => self.finish(s, id, result, true),
        }
    }
    fn finish(&mut self, s: &Session, id: u64, result: Result<(), String>, discarded: bool) {
        if self.active == Some(id) {
            self.active = None;
        }
        if let Some(job) = self
            .files
            .queue
            .iter_mut()
            .find(|j| j.ticket.as_ref().is_some_and(|t| t.id == id))
        {
            let t = job.ticket.as_mut().unwrap();
            t.control = None;
            let to = job.to;
            job.paused = false;
            match result {
                Ok(()) => {
                    if discarded {
                        t.failed = true;
                        t.label = tr!("Отменено").into();
                    } else {
                        job.progress = 100;
                        t.label = if t.skipped > 0 {
                            tr!(format!("Готово · Пропущено {}", t.skipped))
                        } else {
                            tr!("Готово").into()
                        };
                    }
                    if job.dest == self.files.paths[to] {
                        if self.loading[to] {
                            self.refresh_after_list[to] = true;
                        } else {
                            self.refresh(s, to);
                        }
                    }
                }
                Err(e) => {
                    t.cancelled = false;
                    t.retry = true;
                    t.label = tr!("В очереди").into();
                    job.paused = true;
                    self.error = format!("{} · {e}", job.name);
                }
            }
        }
        self.schedule(s);
    }
}
impl Workspace {
    pub fn open_files(&mut self) {
        self.open_files_at(None)
    }
    pub(super) fn open_files_at(&mut self, path: Option<String>) {
        let tab = &mut self.tabs[self.current];
        if tab.is_online()
            && let Some(s) = &tab.session
        {
            let browser = tab.browser.get_or_insert_with(|| {
                let mut b = Browser::new();
                b.pending = s.files(Request::Restore);
                if !b.pending {
                    b.error = tr!("Не удалось загрузить очередь").into();
                }
                b
            });
            browser.refresh(s, 0);
            if let Some(dir) = path {
                browser.browse(s, 1, dir, Change::List);
            } else {
                browser.refresh(s, 1);
            }
        }
    }
    pub fn file_update(&mut self, i: usize, update: Update) {
        if let Update::Peer(id, notice) = update {
            self.peer_update(id, notice);
            return;
        }
        if let Update::Project(id, result) = update {
            self.projects.scanned(id, result);
            return;
        }
        let target =
            matches!(update, Update::Edit(_)).then(|| crate::toolbox::target(i, &self.tabs[i]));
        let tab = &mut self.tabs[i];
        if let (Some(b), Some(s)) = (&mut tab.browser, &tab.session) {
            let visible = i == self.current
                && (self.desk.page == Sftp || self.desk.docked)
                && self.desk.panel.is_none();
            if let Update::Edit(result) = update {
                b.edit_result(
                    result,
                    s,
                    visible,
                    self.hwnd,
                    target.as_deref().unwrap_or_default(),
                );
                return;
            }
            if let Update::Preview(result) = update {
                b.open_preview(result, visible);
                return;
            }
            if let Update::Target(target) = update {
                if visible {
                    self.desk.info(&target);
                }
                return;
            }
            let update = if let Update::Follow(id, dir) = update {
                let Some(next) = b.follow_result(&self.desk, id, dir) else {
                    b.follow_pending(&self.desk, s);
                    return;
                };
                next
            } else {
                update
            };
            if let Update::Listed(remote, Ok(_)) = &update
                && self.current == i
                && matches!(self.desk.panel, Some(Panel::FileMenu(side, ..)) if side == *remote as usize)
            {
                self.desk.panel = None;
            }
            let listing = matches!(update, Update::Listed(..));
            b.update(s, update);
            b.follow_pending(&self.desk, s);
            if listing
                && self.current == i
                && (self.desk.page == Sftp || self.desk.docked)
                && self.desk.panel.is_none()
            {
                self.desk.hits.borrow_mut().clear();
                self.desk.down = None;
                self.desk.drop_hover = None;
            }
        }
    }
    pub(super) fn file_action(&mut self, a: Act) {
        if self.desk.page == Sftp
            && (matches!(a, Between(_))
                || self.tabs[self.current]
                    .browser
                    .as_ref()
                    .is_some_and(|b| b.direct.is_some()))
        {
            self.between_action(a);
            return;
        }
        let d = &mut self.desk;
        let target = matches!(a, EditRemote | ReviewRemote | CloseDraft | ReopenDraft)
            .then(|| crate::toolbox::target(self.current, &self.tabs[self.current]));
        let tab = &mut self.tabs[self.current];
        let (Some(b), Some(s)) = (&mut tab.browser, &tab.session) else {
            return;
        };
        if !(d.page == Sftp || (d.page == Terminal && d.docked)) {
            return;
        }
        let f = &mut b.files;
        match a {
            ToggleComputer => {
                b.computer = !b.computer;
                if !b.computer && f.pick.as_ref().is_some_and(|p| p.side == 0) {
                    f.pick = None;
                }
                if b.computer {
                    b.refresh(s, 0);
                }
            }
            RemoteCopy(cut) => {
                if let Some(selected) = b.selection(cut) {
                    b.clipboard = Some(selected);
                    b.remote_focus = true;
                    b.error.clear();
                }
            }
            RemotePaste | RemoteDrop(..) => {
                if b.loading[1] || f.paths[1].is_empty() {
                    return;
                }
                let (selection, folder) = if let RemoteDrop(row, to, copy) = a {
                    let Some((name, size)) = f.data[1][&f.paths[1]].get(to) else {
                        return;
                    };
                    if !size.is_empty() || b.items[1][to].link {
                        return;
                    }
                    let folder = Some(name.clone());
                    f.select_drag(1, row);
                    (b.selection(!copy), folder)
                } else {
                    (b.clipboard.clone(), None)
                };
                let Some(RemoteSelection { from, names, cut }) = selection else {
                    return;
                };
                let dir = b.files.paths[1].clone();
                let destination = folder
                    .as_ref()
                    .map_or_else(|| dir.clone(), |leaf| child(1, &dir, leaf));
                let op = if cut {
                    tr!("Переместить")
                } else {
                    tr!("Копировать")
                };
                let list = names.join("\n");
                let msg = tr!(format!(
                    "{op} на сервере?\n\n{from}\n→ {destination}\n\n{list}\n\nСуществующие файлы сохранятся."
                ));
                if crate::toolbox::approve(self.hwnd, &msg) {
                    b.browse(
                        s,
                        1,
                        dir,
                        Change::Relocate {
                            from,
                            folder,
                            names,
                            cut,
                        },
                    );
                    if cut && a == RemotePaste && b.loading[1] {
                        b.clipboard = None;
                    }
                }
            }
            FileError => d.info(&std::mem::take(&mut b.error)),
            Refresh(i) => b.refresh(s, i),
            Home(i) => b.browse(s, i, String::new(), Change::List),
            Up(i) => {
                let path = &f.paths[i];
                let parent = if i == 0 {
                    std::path::Path::new(path)
                        .parent()
                        .map(|p| p.to_string_lossy().into_owned())
                        .unwrap_or_else(|| path.clone())
                } else {
                    format!(
                        "/{}",
                        path.trim_matches('/').rsplit_once('/').map_or("", |p| p.0)
                    )
                };
                b.browse(s, i, parent, Change::List);
            }
            Swap => f.reverse = !f.reverse,
            Select(i, j) | PickEntry(i, j) => {
                let Some((name, size)) = f.data[i][&f.paths[i]].get(j) else {
                    return;
                };
                if size.is_empty() && a == Select(i, j) {
                    let path = child(i, &f.paths[i], name);
                    b.browse(s, i, path, Change::List);
                } else if let Err(e) = f.choose(i, j, a == PickEntry(i, j), false) {
                    b.error = e.into();
                }
            }
            ClearPick => f.pick = None,
            Transfer => b.enqueue(s, self.hwnd, tab.key.as_deref()),
            Queue(i) => f.first_job = i.min(f.queue.len().saturating_sub(2)),
            ClearDone => {
                f.queue.retain(|j| !j.finished());
                f.first_job = 0;
            }
            Pause(i) | Cancel(i) => {
                let Some(job) = f.queue.get_mut(i) else {
                    return;
                };
                if job.finished() {
                    return;
                }
                let t = job.ticket.as_mut().unwrap();
                if t.cancelled {
                    return;
                }
                if a == Cancel(i) {
                    if let Some(ctrl) = &t.control {
                        ctrl.cancel();
                    } else if !s.files(Request::Discard(t.id, t.record.clone())) {
                        b.error = tr!("Не удалось отменить задание").into();
                        return;
                    }
                    job.paused = false;
                    t.retry = false;
                    t.recovered = false;
                    t.cancelled = true;
                    t.label = tr!("Отмена…").into();
                } else {
                    t.recovered = false;
                    t.retry = false;
                    job.paused = !job.paused;
                    if let Some(ctrl) = &t.control {
                        ctrl.pause(job.paused);
                    }
                }
                b.schedule(s);
            }
            MakeLink => {
                if !b.loading[1] && !f.paths[1].is_empty() {
                    let target = f
                        .single()
                        .filter(|(i, _)| *i == 1)
                        .map(|(_, j)| f.data[1][&f.paths[1]][j].0.clone())
                        .unwrap_or_default();
                    d.edit(a, vec![String::new(), target]);
                }
            }
            ReadFile => b.request_preview(s),
            EditRemote | ReviewRemote | ReopenDraft | CloseDraft => {
                b.edit_action(a, s, self.hwnd, target.as_deref().unwrap_or_default())
            }
            MakeDir(i) | NewFile(i) | PathEdit(i) => {
                if !b.loading[i] {
                    d.edit(
                        a,
                        vec![if a == PathEdit(i) {
                            f.paths[i].clone()
                        } else {
                            String::new()
                        }],
                    );
                }
            }
            Permissions => {
                let Some((i, j)) = f.single() else { return };
                let item = b.items[i][j];
                if item.link {
                    if !s.files(Request::Link(
                        i == 1,
                        f.paths[i].clone(),
                        f.data[i][&f.paths[i]][j].0.clone(),
                    )) {
                        b.error = tr!("Очередь SFTP заполнена").into();
                    }
                } else if i == 1
                    && let Some(bits) = item.mode
                {
                    d.edit(a, vec![format!("{bits:04o}")]);
                }
            }
            Rename | Remove => {
                if let Some((i, j)) = f.single() {
                    let (name, size) = &f.data[i][&f.paths[i]][j];
                    if a == Rename {
                        d.edit(a, vec![name.clone()]);
                    } else {
                        let path = child(i, &f.paths[i], name);
                        let msg = tr!(format!(
                            "Удалить {}?\n{}\n\nДействие нельзя отменить.",
                            if i == 0 {
                                "на компьютере"
                            } else {
                                "на сервере"
                            },
                            path
                        ));
                        if dialog(self.hwnd, &msg, MB_YESNO | MB_DEFBUTTON2 | MB_ICONWARNING)
                            == IDYES
                        {
                            let change = Change::Remove(name.clone(), size.is_empty());
                            let path = f.paths[i].clone();
                            b.browse(s, i, path, change);
                        }
                    }
                }
            }
            SaveEdit => {
                let name = d.edit[0].clone();
                if name.trim().is_empty() {
                    d.panel = Some(Panel::Editor);
                    return;
                }
                let (i, change) = match d.kind {
                    PathEdit(i) => {
                        b.browse(s, i, name, Change::List);
                        return;
                    }
                    MakeDir(i) => (i, Change::Create(name)),
                    NewFile(i) => (i, Change::NewFile(name)),
                    MakeLink => {
                        if d.edit[1].trim().is_empty() {
                            d.edit_idx = 1;
                            d.panel = Some(Panel::Editor);
                            return;
                        }
                        (1, Change::Link(name, d.edit[1].clone()))
                    }
                    Permissions => {
                        let Some((1, j)) = f.single() else { return };
                        let mode = u32::from_str_radix(name.trim(), 8).ok().filter(|v| {
                            *v <= if b.items[1][j].size.is_none() {
                                0o1777
                            } else {
                                0o777
                            }
                        });
                        let Some(mode) = mode else {
                            d.info(tr!("Введите права от 000 до 777. Для папки доступен также sticky bit, например 1777."));
                            return;
                        };
                        (
                            1,
                            Change::Permissions(f.data[1][&f.paths[1]][j].0.clone(), mode),
                        )
                    }
                    Rename => {
                        let Some((i, j)) = f.single() else { return };
                        (i, Change::Rename(f.data[i][&f.paths[i]][j].0.clone(), name))
                    }
                    _ => return,
                };
                let path = f.paths[i].clone();
                b.browse(s, i, path, change);
            }
            _ => {}
        }
    }
}
impl Frame<'_> {
    pub(super) fn live_header(&self, r: Rect) {
        let tab = &self.app.tabs[self.app.current];
        let v = &tab.view;
        let tile = rect(r.x, r.y, 57., 57.);
        self.c.shape(tile, 3, 3, 1., self.p.fg);
        self.session_mark(tile, "dns", 28.);
        self.c.label(
            rect(r.x + 72., r.y, r.w - 270., 32.),
            &v.account,
            Font::Heading,
            self.p.ink,
        );
        self.small(rect(r.x + 72., r.y + 33., r.w - 270., 23.), &v.endpoint);
        self.button(
            rect(r.x + r.w - 181., r.y + 8., 130., 42.),
            if tab.files_only {
                Disconnect
            } else {
                Go(Terminal)
            },
            if tab.files_only {
                tr!("Отключиться")
            } else {
                tr!("Терминал")
            },
            if tab.files_only {
                "power_settings_new"
            } else {
                "terminal"
            },
            true,
        );
        self.ib(r.x + r.w - 41., r.y + 11., Show(Panel::More), "more_horiz");
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scroll_reverses_immediately_after_reaching_end_or_resizing() {
        let mut b = Browser::new();
        b.items[0] = vec![
            Info {
                size: Some(0),
                link: false,
                mode: None
            };
            40
        ];
        assert_eq!(b.first_row(0, 7), 0);
        b.scroll(false, isize::MAX);
        assert_eq!(b.first_row(0, 7), 33);
        b.scroll(false, -1);
        assert_eq!(b.first_row(0, 7), 31);
        assert_eq!(b.first_row(0, 15), 25);
        b.files.reverse = true;
        b.scroll(true, -1);
        assert_eq!(b.first_row(0, 15), 23);
        b.items[0].clear();
        assert_eq!(b.first_row(0, 7), 0);
    }

    #[test]
    fn batch_holds_source_paths_and_rejects_conflict_before_dispatch() {
        let mut b = Browser::new();
        let f = &mut b.files;
        f.paths = [r"C:\source".into(), "/dest".into()];
        f.data[0].insert(
            f.paths[0].clone(),
            vec![("docs".into(), "".into()), ("file".into(), "1".into())],
        );
        f.data[1].insert(f.paths[1].clone(), vec![("docs".into(), "".into())]);
        f.choose(0, 0, false, false).unwrap();
        f.choose(0, 1, true, false).unwrap();
        let specs = b
            .prepare_transfer(b.files.pick.as_ref().unwrap(), None)
            .unwrap();
        assert_eq!(specs.len(), 2);
        assert!(specs[0].folder && specs[0].merge && specs[0].upload);
        assert!(!specs[1].folder && !specs[1].merge && specs[1].upload);
        b.files.data[1]
            .get_mut("/dest")
            .unwrap()
            .push(("file".into(), "2".into()));
        assert!(
            b.prepare_transfer(b.files.pick.as_ref().unwrap(), None)
                .is_err()
        );
        b.files.paths[1] = "/new".into();
        assert!(specs.iter().all(|s| s.remote == "/dest"));
    }

    #[test]
    fn progress_reserves_completion_for_publication() {
        assert_eq!(percent(0, 0), 0);
        assert_eq!(percent(u64::MAX / 2 + 1, u64::MAX), 50);
        assert_eq!(percent(u64::MAX, u64::MAX), 99);
    }
}
