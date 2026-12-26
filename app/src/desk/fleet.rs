use veyra_i18n::tr;
mod dashboard;
mod data;
mod insights;
mod model;
mod refresh;
mod view;

use std::sync::{Arc, atomic::Ordering};

use super::*;
use crate::{native::dialog, profiles::Profile};
use data::{Row, Status};
use std::{
    collections::{BTreeSet, hash_map::DefaultHasher},
    hash::{Hash, Hasher},
    sync::mpsc::{self, Receiver, TryRecvError},
};
use windows::Win32::{
    Foundation::{HWND, LPARAM, WPARAM},
    UI::WindowsAndMessaging::{MB_ICONINFORMATION, MB_ICONWARNING, PostMessageW},
};

const PERIODS: [u32; 3] = [1, 24, 168];
const PAGE: usize = 7;
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Open,
    Toggle(usize),
    Group(usize),
    All(bool),
    Scroll(i32),
    Type(char),
    Clear,
    Collect,
    Archive,
    Stop,
    Back,
    Review,
    Answer,
    CopyAnswer,
    Detail(usize),
    Filter(usize),
}
enum ResultSet {
    Local(Vec<Row>, u64),
    Stopped,
    Ai(Result<String, String>),
}

pub(super) struct State {
    pub(super) period: usize,
    key: u64,
    selected: BTreeSet<usize>,
    query: String,
    taken: u64,
    filter: Option<usize>,
    offset: usize,
    pending: Option<Receiver<ResultSet>>,
    progress: Option<Arc<refresh::Progress>>,
    shown: usize,
    report: Vec<Row>,
    answer: Option<Box<insights::Insights>>,
    error: String,
}
impl Default for State {
    fn default() -> Self {
        Self::new(0, 0)
    }
}
impl State {
    fn new(key: u64, taken: u64) -> Self {
        Self {
            period: 1,
            key,
            selected: BTreeSet::new(),
            query: String::new(),
            taken,
            filter: None,
            offset: 0,
            pending: None,
            progress: None,
            shown: 0,
            report: Vec::new(),
            answer: None,
            error: String::new(),
        }
    }
}

impl Drop for State {
    fn drop(&mut self) {
        self.stop();
    }
}
impl State {
    pub(super) fn busy(&self) -> bool {
        self.pending.is_some()
    }
    pub(super) fn stop(&self) {
        if let Some(p) = &self.progress {
            p.stop.store(true, Ordering::Relaxed);
        }
    }
}

fn book_key(entries: &[Profile]) -> u64 {
    let mut hash = DefaultHasher::new();
    for p in entries {
        (&p.name, &p.group, &p.user, &p.host, p.port).hash(&mut hash);
    }
    hash.finish()
}

fn priority(status: Status) -> usize {
    match status {
        Status::Attention => 0,
        Status::Recovered => 1,
        Status::Stale => 2,
        Status::Unknown => 3,
        Status::Healthy => 4,
    }
}
impl State {
    fn stale(&self, now: u64) -> bool {
        now.checked_sub(self.taken)
            .is_none_or(|age| age >= 15 * 60 * 1000)
    }
    fn range(&self) -> std::ops::Range<usize> {
        if let Some(key) = self.filter {
            self.report.partition_point(|r| priority(r.status) < key)
                ..self.report.partition_point(|r| priority(r.status) <= key)
        } else {
            0..self.report.len()
        }
    }

    fn start(&mut self, hwnd: HWND, job: impl FnOnce() -> ResultSet + Send + 'static) {
        let window = hwnd.0 as usize;
        let (tx, rx) = mpsc::channel();
        self.error.clear();
        let launch = std::thread::Builder::new()
            .name("fleet".into())
            .spawn(move || {
                let value = job();
                if tx.send(value).is_ok() {
                    unsafe {
                        let _ = PostMessageW(
                            Some(HWND(window as *mut _)),
                            crate::NETWORK,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    }
                }
            });
        if launch.is_ok() {
            self.pending = Some(rx)
        } else {
            self.error = tr!("Не удалось запустить задачу.").into()
        }
    }
    fn group(&mut self, dir: &folders::Directory, id: usize) {
        let Some(path) = dir.folder(id) else { return };
        let indices = dir
            .hosts()
            .filter(|&i| folders::under(dir.group(i), path))
            .collect::<Vec<_>>();
        let clear = indices.iter().all(|i| self.selected.contains(i));
        for i in indices {
            if clear {
                self.selected.remove(&i);
            } else {
                self.selected.insert(i);
            }
        }
    }
    fn visible(&self, d: &Desk) -> Vec<folders::Row> {
        let query = self.query.trim().to_lowercase();
        d.directory
            .rows()
            .iter()
            .copied()
            .filter(|r| {
                query.is_empty()
                    || match *r {
                        folders::Row::Host { index, .. } => {
                            d.saved[index].matches_lowercase(&query)
                        }
                        folders::Row::Folder { id, .. } => {
                            d.directory.path(id).to_lowercase().contains(&query)
                        }
                    }
            })
            .collect()
    }
    fn scroll(&mut self, step: i32, len: usize) {
        self.offset = self
            .offset
            .saturating_add_signed(step as isize)
            .min(len.saturating_sub(PAGE));
    }
}

impl Workspace {
    pub(crate) fn poll_fleet(&mut self) {
        let s = &mut self.desk.fleet;
        let Some(job) = s.pending.as_ref() else {
            return;
        };
        match job.try_recv() {
            Err(TryRecvError::Empty) => {
                if let Some(p) = &s.progress
                    && self.desk.panel == Some(Panel::Fleet)
                    && s.shown != p.done.load(Ordering::Relaxed)
                {
                    s.shown = p.done.load(Ordering::Relaxed);
                    self.redraw();
                }
                return;
            }
            Err(TryRecvError::Disconnected) => {
                s.error = tr!("Задача прервана. Повторите сбор.").into()
            }
            Ok(ResultSet::Stopped) => s.error = tr!("Сбор остановлен.").into(),
            Ok(ResultSet::Local(_, _)) if book_key(&self.book.entries) != s.key => {
                s.error = tr!("Список серверов изменился. Откройте сводку заново.").into();
            }
            Ok(ResultSet::Local(mut rows, at)) => {
                s.taken = at;
                rows.sort_by_key(|r| priority(r.status));
                s.report = rows;
                s.offset = 0;
            }
            Ok(ResultSet::Ai(Ok(answer))) => {
                if book_key(&self.book.entries) == s.key {
                    s.answer = Some(Box::new(insights::Insights::new(answer, &s.report, |id| {
                        &self.book.entries[id - 1].name
                    })));
                } else {
                    s.error = tr!("Список серверов изменился. Откройте сводку заново.").into();
                }
            }
            Ok(ResultSet::Ai(Err(e))) => s.error = e,
        }
        s.pending = None;
        s.progress = None;
        s.shown = 0;
        if self.desk.panel == Some(Panel::Fleet) {
            self.redraw();
        }
    }

    pub(super) fn fleet_command(&mut self, cmd: Command) {
        use Command::*;
        let d = &mut self.desk;
        d.panel = Some(Panel::Fleet);
        let entries = &self.book.entries;
        if cmd == Open {
            let key = book_key(entries);
            if d.fleet.key != key {
                let mut next = State::new(key, 0);
                if d.selected < entries.len() {
                    next.selected.insert(d.selected);
                }
                *d.fleet = next;
            }
            return;
        }
        if d.fleet.pending.is_some() {
            if cmd == Stop {
                d.fleet.stop();
            }
            return;
        }
        if let Scroll(step) = cmd {
            if let Some(answer) = d.fleet.answer.as_mut().filter(|a| a.active) {
                answer.scroll(step);
                return;
            }
            let len = if d.fleet.report.is_empty() {
                d.fleet.visible(d).len()
            } else {
                d.fleet.range().len()
            };
            d.fleet.scroll(step, len);
            return;
        }
        let s = &mut d.fleet;
        if matches!(cmd, Collect | Archive) {
            s.answer = None;
            s.report.clear();
            s.offset = 0;
            s.filter = None;
        }
        if !s.report.is_empty() {
            match cmd {
                Filter(key) => {
                    let from_answer = s.answer.as_ref().is_some_and(|a| a.active);
                    if let Some(answer) = &mut s.answer {
                        answer.active = false;
                    }
                    s.filter = (from_answer || s.filter != Some(key)).then_some(key);
                    s.offset = 0;
                }
                Review if s.stale(journal::now()) => {
                    s.error =
                        tr!("Сводке больше 15 минут. Обновите показатели перед отправкой.").into();
                }
                Back => {
                    s.report.clear();
                    s.answer = None;
                    s.error.clear();
                    s.offset = 0;
                }
                Detail(i) => {
                    if let Some(row) = s.report.get(i)
                        && let Some(p) = entries.get(row.id - 1)
                    {
                        dialog(
                            self.hwnd,
                            &format!(
                                "S{} · {} / {}\n{} UTC\n\n{}\n\n{}",
                                row.id,
                                p.group,
                                p.name,
                                journal::fleet_stamp(s.taken),
                                row.detail,
                                row.explanation()
                            ),
                            MB_ICONINFORMATION,
                        );
                    }
                }
                Answer => {
                    if let Some(answer) = &mut s.answer {
                        answer.active = !answer.active;
                    }
                }
                CopyAnswer => {
                    if let Some(answer) = s.answer.as_mut().filter(|a| a.active) {
                        answer.copied = Some(crate::native::copy(self.hwnd, &answer.raw).is_ok());
                    }
                }
                Review => match model::prepare(&s.report, PERIODS[s.period]) {
                    Ok(request) => {
                        if crate::toolbox::approve(
                            self.hwnd,
                            &tr!(format!(
                                "Отправить сводку провайдеру ИИ?\nВместо имён и адресов используются номера S. Команды на серверах не выполняются.\n\n{}",
                                request.preview()
                            )),
                        ) {
                            if s.stale(journal::now()) {
                                s.error = tr!("Сводка устарела. Обновите показатели.").into();
                                return;
                            }
                            s.start(self.hwnd, move || ResultSet::Ai(request.submit()));
                        }
                    }
                    Err(e) => {
                        dialog(self.hwnd, &e, MB_ICONWARNING);
                    }
                },
                _ => {}
            }
            return;
        }
        match cmd {
            Type(ch) => {
                if ch == '\x08' {
                    s.query.pop();
                } else if s.query.len() < 160 {
                    s.query.push(ch);
                }
                s.offset = 0;
            }
            Clear => {
                s.query.clear();
                s.offset = 0;
            }
            All(on) => {
                s.selected.clear();
                if on {
                    s.selected.extend(0..entries.len());
                }
            }
            Toggle(i) if i < entries.len() => {
                if !s.selected.remove(&i) {
                    s.selected.insert(i);
                }
            }
            Group(id) => s.group(&d.directory, id),
            Collect | Archive if !s.selected.is_empty() => {
                if book_key(entries) != s.key {
                    self.fleet_command(Open);
                    return;
                }
                let input = s
                    .selected
                    .iter()
                    .map(|&i| (i + 1, entries[i].clone()))
                    .collect::<Vec<_>>();
                let hours = PERIODS[s.period];
                s.taken = journal::now();
                let events = data::snapshot(self, &input, hours);
                let batch = (cmd == Collect).then(|| refresh::Batch::new(self, &input));
                let progress = Arc::new(refresh::Progress::default());
                let active = batch.is_some().then(|| progress.clone());
                let wake = self.wake_network();
                self.desk.fleet.start(self.hwnd, move || {
                    let updates = batch
                        .map(|b| b.run(hours, &progress, wake))
                        .unwrap_or_default();
                    if progress.stop.load(Ordering::Relaxed) {
                        return ResultSet::Stopped;
                    }
                    let at = journal::now();
                    ResultSet::Local(data::collect(input, hours, events, updates, at), at)
                });
                if self.desk.fleet.pending.is_some() {
                    self.desk.fleet.progress = active;
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn snapshots_expire_before_review_and_after_clock_changes() {
        let s = State::new(0, 1000);
        assert!(!s.stale(900_999));
        assert!(s.stale(901_000));
        assert!(s.stale(999));
    }
    #[test]
    fn picking_parent_toggles_all_descendants_but_not_siblings() {
        let mut d = Desk::new();
        d.saved = ["A", "A\\one", "A\\one\\two", "AA"]
            .into_iter()
            .map(|g| HostInfo {
                group: g.into(),
                ..HostInfo::fixture()
            })
            .collect();
        d.rebuild_directory();
        let mut s = State::default();
        s.group(&d.directory, 0);
        assert_eq!(s.selected, BTreeSet::from([0, 1, 2]));
        s.group(&d.directory, 0);
        assert!(s.selected.is_empty());
        s.scroll(700, 300);
        assert_eq!(s.offset, 293);
        s.scroll(-12, 1);
        assert_eq!(s.offset, 0);
    }
}
