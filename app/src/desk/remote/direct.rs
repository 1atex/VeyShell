use super::*;
use crate::tabs::Tab;
use std::{
    cell::Cell,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};
use veyra_i18n::tr;
use veyra_ssh::sftp::{
    Directory,
    direct::{Notice, Peer, Plan},
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DirectAction {
    Open,
    Close,
    Choose,
    Server(u64),
    Entry(usize, usize),
    Send,
    Stop,
}
use DirectAction as Action;

#[derive(Default)]
struct Pane {
    epoch: u64,
    request: Option<u64>,
    listing: Option<(Peer, Directory)>,
    offset: usize,
    last: Cell<usize>,
}
impl Pane {
    fn dir(&self) -> Option<&Directory> {
        self.listing.as_ref().map(|(_, d)| d)
    }
    fn path(&self) -> &str {
        self.dir().map_or("", |d| &d.path)
    }
    fn online<'a>(&self, tabs: &'a [Tab]) -> Option<&'a Tab> {
        tabs.iter()
            .find(|t| t.epoch == self.epoch && t.has_terminal())
    }
    fn read(&mut self, tabs: &[Tab], path: String) -> Result<(), String> {
        let session = self
            .online(tabs)
            .and_then(|t| t.session.as_ref())
            .ok_or(tr!("Выберите подключённый SSH-сервер"))?;
        let id = ticket();
        if !session.files(Request::PeerList(id, path)) {
            return Err(tr!("Очередь SFTP заполнена").into());
        }
        self.request = Some(id);
        Ok(())
    }
}
struct Job {
    id: u64,
    stop: Arc<AtomicBool>,
    total: u64,
    sent: u64,
}
impl Drop for Job {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

#[derive(Default)]
pub(in crate::desk) struct State {
    sides: [Pane; 2],
    source: usize,
    marks: Vec<usize>,
    job: Option<Job>,
    status: String,
}

fn ticket() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

impl State {
    pub(in crate::desk) fn escape(&self) -> Act {
        if self.marks.is_empty() {
            Between(Action::Close)
        } else {
            ClearPick
        }
    }
    pub(in crate::desk) fn running(&self) -> bool {
        self.job.is_some()
    }
    pub(in crate::desk) fn scroll(&mut self, right: bool, step: isize) {
        let pane = &mut self.sides[usize::from(right)];
        let last = pane.last.get();
        pane.offset = pane
            .offset
            .min(last)
            .saturating_add_signed(step.saturating_mul(2))
            .min(last);
    }
    fn read(&mut self, tabs: &[Tab], side: usize, path: String) -> Result<(), String> {
        if self.source == side {
            self.marks.clear()
        }
        self.sides[side].read(tabs, path)
    }
    fn select(&mut self, tabs: &[Tab], side: usize, idx: usize) -> Result<(), String> {
        let pane = &self.sides[side];
        if pane.request.is_some() {
            return Ok(());
        }
        let Some((name, info)) = pane.dir().and_then(|d| d.entries.get(idx)) else {
            return Ok(());
        };
        if info.link {
            return Err(tr!("Для передачи выберите обычный файл без ссылки").into());
        }
        if info.size.is_none() {
            return self.read(tabs, side, child(1, pane.path(), name));
        }
        if side != self.source {
            self.source = side;
            self.marks.clear();
        }
        if let Some(j) = self.marks.iter().position(|&n| n == idx) {
            self.marks.remove(j);
        } else if self.marks.len() < 32 {
            self.marks.push(idx);
        } else {
            return Err(tr!("За раз можно передать до 32 файлов").into());
        }
        Ok(())
    }
    fn send(&mut self, app: &Workspace) -> Result<(), String> {
        let from = &self.sides[self.source];
        let to = &self.sides[1 - self.source];
        if from.request.is_some() || to.request.is_some() {
            return Err(tr!("Дождитесь загрузки обеих папок").into());
        }
        let (src, folder) = from
            .listing
            .as_ref()
            .ok_or(tr!("Обновите папку источника"))?;
        let (dest, other) = to
            .listing
            .as_ref()
            .ok_or(tr!("Выберите сервер и папку назначения"))?;
        if src.label() == dest.label() {
            return Err(tr!("Выберите другой сервер").into());
        }
        let mut files = Vec::new();
        for &idx in &self.marks {
            let (name, info) = folder
                .entries
                .get(idx)
                .ok_or(tr!("Обновите список файлов"))?;
            if other.entries.iter().any(|(n, _)| n == name) {
                return Err(tr!(format!("Имя занято · {name}")));
            }
            if info.link {
                return Err(tr!("Ссылки не поддерживаются").into());
            }
            files.push((
                name.clone(),
                info.size.ok_or(tr!("Выберите обычные файлы"))?,
            ));
        }
        let plan = Plan {
            peer: dest.clone(),
            source: folder.path.clone(),
            dest: other.path.clone(),
            files,
        };
        let total = plan.validate().map_err(|e| e.to_string())?;
        let names = plan
            .files
            .iter()
            .map(|(n, _)| n.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let text = tr!(format!(
            "Передать напрямую по SSH?  ·  Файлов {}  ·  {}\n\nИз  {}  {}\nВ  {}  {}\n\nНа обоих серверах запустится Python 3. Источник подключится к получателю своим стандартным SSH-ключом без пароля. Файлы получат права 600. Перезаписи нет. При остановке готовые файлы останутся.\n\n{}",
            plan.files.len(),
            size(total),
            src.label(),
            plan.source,
            dest.label(),
            plan.dest,
            names
        ));
        if !crate::toolbox::approve(app.hwnd, &text) {
            return Ok(());
        }
        to.online(&app.tabs).ok_or(tr!("Получатель отключён"))?;
        let s = from
            .online(&app.tabs)
            .and_then(|t| t.session.as_ref())
            .ok_or(tr!("Источник отключён"))?;
        let id = ticket();
        let stop = Arc::new(AtomicBool::new(false));
        if !s.files(Request::Direct(id, Box::new(plan), stop.clone())) {
            return Err(tr!("Очередь SFTP заполнена").into());
        }
        self.job = Some(Job {
            id,
            stop,
            total,
            sent: 0,
        });
        Ok(())
    }
    fn handle(&mut self, app: &Workspace, a: Act) -> Result<(), String> {
        let tabs = &app.tabs;
        if let Some(job) = &self.job {
            if a == Between(Action::Stop) {
                job.stop.store(true, Ordering::Release);
                if self.sides[self.source].online(tabs).is_none() {
                    self.job = None;
                    self.status = tr!("Источник отключён. Проверьте папку назначения").into();
                }
            }
            return Ok(());
        }
        self.status.clear();
        match a {
            Between(Action::Open) => {
                let tab = &tabs[app.current];
                self.sides[0].epoch = tab.epoch;
                let path = tab
                    .browser
                    .as_ref()
                    .map(|b| b.files.paths[1].clone())
                    .unwrap_or_default();
                self.read(tabs, 0, path)?;
                let mut others = tabs
                    .iter()
                    .filter(|t| t.epoch != tab.epoch && t.has_terminal());
                if let (Some(t), None) = (others.next(), others.next()) {
                    self.handle(app, Between(Action::Server(t.epoch)))?;
                }
            }
            Between(Action::Choose) => {
                self.sides[1] = Pane::default();
                if self.source == 1 {
                    self.marks.clear()
                }
            }
            Between(Action::Server(epoch)) => {
                let t = tabs
                    .iter()
                    .find(|t| {
                        t.epoch == epoch && t.has_terminal() && t.epoch != self.sides[0].epoch
                    })
                    .ok_or(tr!("Сессия недоступна"))?;
                let path = t
                    .browser
                    .as_ref()
                    .map(|b| b.files.paths[1].clone())
                    .unwrap_or_default();
                self.sides[1] = Pane {
                    epoch,
                    ..Default::default()
                };
                self.read(tabs, 1, path)?;
            }
            Between(Action::Entry(i, j)) => self.select(tabs, i, j)?,
            Between(Action::Send) => self.send(app)?,
            Refresh(i) => self.read(tabs, i, self.sides[i].path().into())?,
            Home(i) => self.read(tabs, i, String::new())?,
            Up(i) => {
                let path = self.sides[i].path().rsplit_once('/').map_or("", |v| v.0);
                self.read(
                    tabs,
                    i,
                    if path.is_empty() {
                        "/".into()
                    } else {
                        path.into()
                    },
                )?;
            }
            ClearPick => self.marks.clear(),
            _ => {}
        }
        Ok(())
    }
}

impl Workspace {
    pub(super) fn between_action(&mut self, a: Act) {
        let tab = &mut self.tabs[self.current];
        if !tab.has_terminal() {
            return;
        }
        let Some(browser) = &mut tab.browser else {
            return;
        };
        let mut state = match browser.direct.take() {
            None if a == Between(Action::Open) => Box::<State>::default(),
            None => return,
            Some(s) if a == Between(Action::Close) && !s.running() => {
                if let Some(session) = &tab.session {
                    browser.refresh(session, 1)
                }
                self.desk.hits.borrow_mut().clear();
                return;
            }
            Some(s) => s,
        };
        if let Err(e) = state.handle(self, a) {
            state.status = e;
        }
        if let Some(b) = &mut self.tabs[self.current].browser {
            b.direct = Some(state)
        }
        self.desk.hits.borrow_mut().clear();
        self.desk.down = None;
    }

    pub(super) fn peer_update(&mut self, id: u64, event: Notice) {
        let Some(owner) = self.tabs.iter().position(|t| {
            t.browser
                .as_ref()
                .and_then(|b| b.direct.as_ref())
                .is_some_and(|s| {
                    s.job.as_ref().is_some_and(|j| j.id == id)
                        || s.sides.iter().any(|p| p.request == Some(id))
                })
        }) else {
            return;
        };
        let mut state = self.tabs[owner]
            .browser
            .as_mut()
            .unwrap()
            .direct
            .take()
            .unwrap();
        let invalidate = !matches!(event, Notice::Progress(_));
        match event {
            Notice::Listed(result) => {
                if let Some(pane) = state.sides.iter_mut().find(|p| p.request == Some(id)) {
                    pane.request = None;
                    match result {
                        Ok(listing) => {
                            pane.offset = 0;
                            pane.listing = Some(listing);
                        }
                        Err(e) => state.status = e,
                    }
                }
            }
            Notice::Progress(n) => {
                if let Some(job) = &mut state.job {
                    job.sent = n;
                }
            }
            Notice::Done(result) => {
                state.job = None;
                state.marks.clear();
                state.status = match result {
                    Ok(()) => tr!("Готово · SHA-256 совпадает").into(),
                    Err(e) => e,
                };
                let i = 1 - state.source;
                let path = state.sides[i].path().to_owned();
                let _ = state.read(&self.tabs, i, path);
            }
        }
        self.tabs[owner].browser.as_mut().unwrap().direct = Some(state);
        if invalidate
            && owner == self.current
            && self.desk.page == Sftp
            && self.desk.panel.is_none()
        {
            self.desk.hits.borrow_mut().clear();
            self.desk.down = None;
        }
    }
}

impl Frame<'_> {
    pub(in crate::desk) fn between_view(&self, r: Rect, s: &State) {
        let (p, c) = (&self.p, self.c);
        let end = r.x + r.w;
        let y = r.y + r.h - 54.;
        let top = r.y + 52.;
        let h = y - top - 12.;
        let w = (r.w - 8.) / 2.;
        self.title(rect(r.x, r.y, r.w - 183., 40.), tr!("Между серверами"));
        if !s.running() {
            self.button(
                rect(end - 172., r.y, 172., 40.),
                Between(Action::Close),
                tr!("Локальные"),
                "computer",
                false,
            );
        } else {
            self.small(rect(end - 173., r.y, 173., 40.), "SSH  ·  SHA-256");
        }
        for (i, pane) in s.sides.iter().enumerate() {
            let x = r.x + (w + 8.) * i as f32;
            let source = s.source == i && !s.marks.is_empty();
            c.group(
                rect(x, top, w, h),
                28.,
                7.,
                i == 0,
                true,
                if source { p.sage } else { p.card },
            );
            let Some(t) = pane.online(&self.app.tabs) else {
                if i == 1 && !s.running() {
                    self.choose_peer(rect(x, top, w, h), s);
                } else {
                    self.small(
                        rect(x + 20., top + 20., w - 40., 28.),
                        tr!("Сессия закрыта"),
                    );
                }
                continue;
            };
            let name = rect(x + 14., top + 9., w - 112., 38.);
            if i == 1 && !s.running() {
                self.button(
                    name,
                    Between(Action::Choose),
                    t.title(),
                    "swap_horiz",
                    false,
                );
            } else {
                c.symbol("dns", rect(x + 15., top + 11., 30., 32.), 21., p.fg);
                c.label(
                    rect(x + 52., top + 9., w - 145., 38.),
                    t.title(),
                    Font::Label,
                    p.ink,
                );
            }
            if !s.running() {
                self.ib(x + w - 90., top + 10., Refresh(i), "sync");
                self.ib(x + w - 50., top + 10., Home(i), "home");
            }
            c.fill(rect(x + 11., top + 54., w - 22., 36.), 18., p.base);
            if !s.running() {
                self.ib(x + 13., top + 54., Up(i), "arrow_upward");
            }
            c.label(
                rect(x + 53., top + 54., w - 69., 36.),
                &tail(pane.path(), ((w - 73.) / 7.35) as usize),
                Font::SmallMono,
                p.ink,
            );
            let rows = pane.dir().map_or(&[][..], |d| d.entries.as_slice());
            let step = ((h - 114.) / 7.).clamp(29., 43.);
            let count = ((h - 110.) / step) as usize;
            pane.last.set(rows.len().saturating_sub(count));
            let first = pane.offset.min(pane.last.get());
            if pane.request.is_some() || rows.is_empty() {
                self.small(
                    rect(x + 22., top + 103., w - 44., 30.),
                    if pane.request.is_some() {
                        tr!("Чтение каталога…")
                    } else if pane.dir().is_some() {
                        tr!("Папка пуста")
                    } else {
                        tr!("Обновите папку")
                    },
                );
                continue;
            }
            for (j, (name, info)) in rows.iter().enumerate().skip(first).take(count) {
                let row = rect(
                    x + 10.,
                    top + 99. + step * (j - first) as f32,
                    w - 23.,
                    step - 2.,
                );
                let a = Between(Action::Entry(i, j));
                let selected = source && s.marks.contains(&j);
                if !s.running() {
                    self.bind(row, a);
                }
                if selected || self.d.hover == Some(a) {
                    c.fill(
                        row,
                        8. + 6. * self.fade(a),
                        if selected { p.sel } else { p.hover },
                    );
                }
                let icon = if selected {
                    "check"
                } else if info.link {
                    "north_east"
                } else if info.size.is_none() {
                    "folder-fill"
                } else {
                    "code_blocks"
                };
                c.symbol(
                    icon,
                    rect(row.x + 4., row.y, 29., row.h),
                    18.,
                    if info.size.is_none() { p.amber } else { p.fg },
                );
                let details = w > 300. && info.size.is_some() && !info.link;
                c.label(
                    rect(
                        row.x + 37.,
                        row.y,
                        row.w - if details { 125. } else { 42. },
                        row.h,
                    ),
                    name,
                    Font::Label,
                    p.ink,
                );
                if details && let Some(n) = info.size {
                    self.small(rect(x + w - 98., row.y, 84., row.h), &size(n));
                }
            }
            if count > 0 && rows.len() > count {
                let rail = h - 118.;
                let thumb = (rail * count as f32 / rows.len() as f32).max(16.);
                c.fill(
                    rect(
                        x + w - 9.,
                        top + 99. + (rail - thumb) * first as f32 / (rows.len() - count) as f32,
                        3.,
                        thumb,
                    ),
                    1.5,
                    p.fg,
                );
            }
        }
        c.fill(rect(r.x, y, r.w, 54.), 24., p.card);
        if let Some(task) = &s.job {
            let progress = task.sent as f64 / task.total.max(1) as f64;
            let msg = if task.stop.load(Ordering::Acquire) {
                tr!("Останавливаем…").into()
            } else if task.sent == task.total {
                tr!("Проверка SHA-256…").into()
            } else {
                tr!(format!(
                    "{} из {}  ·  {}%",
                    size(task.sent),
                    size(task.total),
                    percent(task.sent, task.total)
                ))
            };
            c.label(
                rect(r.x + 22., y + 5., r.w - 206., 27.),
                &msg,
                Font::Label,
                p.ink,
            );
            let bar = rect(r.x + 22., y + 36., r.w - 206., 5.);
            c.fill(bar, 2.5, p.high);
            c.fill(
                rect(bar.x, bar.y, bar.w * progress as f32, bar.h),
                2.5,
                p.fg,
            );
            self.button(
                rect(end - 165., y + 6., 159., 42.),
                Between(Action::Stop),
                tr!("Остановить"),
                "close",
                false,
            );
        } else {
            let selected = !s.marks.is_empty();
            let ready = selected
                && s.sides.iter().all(|side| {
                    side.request.is_none()
                        && side.dir().is_some()
                        && side.online(&self.app.tabs).is_some()
                });
            let message = if !s.status.is_empty() {
                &s.status
            } else if selected {
                tr!("Передача по SSH · Без перезаписи")
            } else {
                tr!("Выберите файлы слева или справа · До 32 за раз")
            };
            self.small(
                rect(r.x + 20., y, r.w - if ready { 272. } else { 45. }, 54.),
                message,
            );
            if ready {
                self.ib(end - 249., y + 9., ClearPick, "close");
                let label = tr!(format!(
                    "{} · {}",
                    if s.source == 0 {
                        "Копия вправо"
                    } else {
                        "Копия влево"
                    },
                    s.marks.len()
                ));
                self.button(
                    rect(end - 201., y + 6., 195., 42.),
                    Between(Action::Send),
                    &label,
                    if s.source == 0 {
                        "north_east"
                    } else {
                        "south_west"
                    },
                    true,
                );
            }
        }
    }

    fn choose_peer(&self, r: Rect, s: &State) {
        let candidates = self
            .app
            .tabs
            .iter()
            .filter(|t| t.has_terminal() && t.epoch != s.sides[0].epoch);
        let count = candidates.clone().count();
        let limit = ((r.h - 62.) / 47.) as usize;
        let pane = &s.sides[1];
        pane.last.set(count.saturating_sub(limit));
        self.c.label(
            rect(r.x + 21., r.y + 10., r.w - 42., 38.),
            tr!("Второй сервер"),
            Font::Label,
            self.p.ink,
        );
        if count == 0 {
            self.small(
                rect(r.x + 21., r.y + 54., r.w - 42., 35.),
                tr!("Откройте ещё одну вкладку SSH"),
            );
        }
        for (row, t) in candidates
            .skip(pane.offset.min(pane.last.get()))
            .take(limit)
            .enumerate()
        {
            let label = format!("{} · {}", t.title(), t.view.account);
            self.button(
                rect(r.x + 12., r.y + 51. + row as f32 * 47., r.w - 24., 42.),
                Between(Action::Server(t.epoch)),
                &label,
                "dns",
                false,
            );
        }
    }
}
