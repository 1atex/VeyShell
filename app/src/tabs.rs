use crate::{
    layout::{Button, Layout},
    native::*,
    profiles::Profile,
    scene::{Phase, View},
    workspace::Workspace,
};
use std::path::PathBuf;
use veyra_i18n::tr;
use veyra_ssh::{Input, Session};
use veyra_terminal::Terminal;
use veyra_ui::{Canvas, Font, Rect, rect, tone::*};
use windows::Win32::UI::WindowsAndMessaging::*;

use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};
pub(crate) const CLOSE_TIMER: usize = crate::motion::TIMER + 1;
const GRACE: Duration = Duration::from_secs(3);
struct ClosedTab {
    tab: Tab,
    index: usize,
    page: crate::desk::Page,
    deadline: Instant,
    placeholder: bool,
}
#[derive(Default)]
pub(crate) struct Closed(VecDeque<ClosedTab>);
impl Closed {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub fn tabs_mut(&mut self) -> impl Iterator<Item = &mut Tab> {
        self.0.iter_mut().map(|t| &mut t.tab)
    }
}
const LIMIT: usize = 8;
const DRAFT: [usize; 5] = [0, 1, 2, 4, 5];

pub struct Tab {
    pub(crate) position: usize,
    pub(crate) pinned: bool,
    pub epoch: u64,
    pub preset_pending: bool,
    pub(crate) continuity: crate::workspace::Continuity,
    pub assistant: crate::assistant::Assistant,
    pub shell: crate::desk::assistant::Shell,
    pub recovery: crate::desk::assistant::Recovery,
    pub monitor: crate::desk::Monitor,
    pub term: Terminal,
    pub view: View,
    pub embedded: Option<Box<crate::embedded::Connection>>,
    pub remote_ready: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    pub session: Option<Session>,
    pub browser: Option<crate::desk::Browser>,
    pub routes: crate::desk::Routes,
    pub files_only: bool,
    pub x11: bool,
    pub verification: Option<veyra_ssh::Event>,
    pub key: Option<PathBuf>,
    pub access: crate::access::Access,
    pub selected: Option<Profile>,
    draft: [String; 5],
}
impl Tab {
    pub fn new(layout: &Layout) -> Self {
        Self {
            position: 0,
            pinned: false,
            epoch: 0,
            preset_pending: false,
            continuity: Default::default(),
            assistant: Default::default(),
            shell: Default::default(),
            recovery: Default::default(),
            monitor: Default::default(),
            term: Terminal::new(layout.size),
            view: View::default(),
            embedded: None,
            remote_ready: None,
            session: None,
            verification: None,
            browser: None,
            routes: Default::default(),
            files_only: false,
            x11: false,
            key: None,
            access: Default::default(),
            selected: None,
            draft: [
                String::new(),
                "22".into(),
                String::new(),
                String::new(),
                String::new(),
            ],
        }
    }
    pub fn resize(&mut self, layout: &Layout) {
        if self.term.size() != layout.size {
            self.term.resize(layout.size);
            self.notify_size()
        }
    }
    pub fn notify_size(&self) {
        if self.files_only {
            return;
        }
        let s = self.term.size();
        if let Some(text) = self.text_connection() {
            text.resize(s.cols as u16, s.rows as u16);
        }
        if let Some(session) = &self.session {
            session.send(Input::Resize(s.cols as u32, s.rows as u32));
        }
    }
    pub fn transferring(&self) -> bool {
        self.browser
            .as_ref()
            .is_some_and(|b| b.adding_files() || b.files.queue.iter().any(|j| !j.finished()))
    }
    pub fn interrupted(&self) -> Option<String> {
        self.shell
            .interrupted()
            .or_else(|| self.recovery.interrupted())
    }
    pub fn has_terminal(&self) -> bool {
        self.is_online() && !self.files_only
    }
    pub fn home(&self) -> crate::desk::Page {
        if self.files_only {
            crate::desk::Page::Sftp
        } else {
            crate::desk::Page::Terminal
        }
    }
    pub fn is_online(&self) -> bool {
        self.embedded.is_none() && self.view.phase == Phase::Online
    }
    pub fn display_title(&self) -> &str {
        if let Some(p) = &self.selected
            && (self.view.account.is_empty()
                || (self.view.account == format!("{}@{}", p.user, p.host)
                    && self.view.endpoint == format!("{} · {}", p.host, p.port)))
        {
            return &p.name;
        }
        self.title()
    }

    pub fn update_profile(&mut self, old: &Profile, new: &Profile) {
        if self.selected.as_ref() == Some(old) {
            self.selected = Some(new.clone());
            if self.draft[3] == old.name {
                self.draft[3].clone_from(&new.name);
            }
            if self.draft[4] == old.group {
                self.draft[4].clone_from(&new.group);
            }
        }
    }
    pub fn title(&self) -> &str {
        if !self.view.account.is_empty() {
            return &self.view.account;
        }
        if let Some(p) = &self.selected {
            return &p.name;
        }
        tr!("Новый сеанс")
    }
}
fn place(tabs: &mut [Tab], index: usize, target: usize) {
    let source = tabs[index].position;
    for t in tabs.iter_mut() {
        if t.position > source && t.position <= target {
            t.position -= 1;
        } else if t.position < source && t.position >= target {
            t.position += 1;
        }
    }
    tabs[index].position = target;
}

fn set_pin(tabs: &mut [Tab], index: usize) {
    let pinned = tabs.iter().filter(|t| t.pinned).count();
    let target = pinned - usize::from(tabs[index].pinned);
    tabs[index].pinned = !tabs[index].pinned;
    place(tabs, index, target);
}

fn remove_tab(tabs: &mut Vec<Tab>, index: usize) -> Tab {
    let tab = tabs.remove(index);
    for other in tabs {
        if other.position > tab.position {
            other.position -= 1;
        }
    }
    tab
}

fn insert_tab(tabs: &mut Vec<Tab>, index: usize, mut tab: Tab) {
    let pinned = tabs.iter().filter(|t| t.pinned).count();
    tab.position = tab.position.clamp(pinned, tabs.len());
    for other in tabs.iter_mut() {
        if other.position >= tab.position {
            other.position += 1;
        }
    }
    tabs.insert(index, tab)
}

fn index_at(tabs: &[Tab], position: usize) -> usize {
    tabs.iter()
        .position(|tab| tab.position == position)
        .expect("tab positions are dense")
}

impl Workspace {
    pub(crate) fn cycle_tab(&mut self, back: bool) {
        let n = self.tabs.len();
        let pos = self.tabs[self.current].position;
        self.switch(index_at(
            &self.tabs,
            (pos + if back { n - 1 } else { 1 }) % n,
        ))
    }

    pub(crate) fn move_tab(&mut self, index: usize, target: usize) {
        if let Some(t) = self.tabs.get(index)
            && self
                .tabs
                .get(target)
                .is_some_and(|other| other.pinned == t.pinned)
        {
            let next = self.tabs[target].position;
            place(&mut self.tabs, index, next);
            self.layout();
        }
    }

    pub(crate) fn pin_tab(&mut self, index: usize) {
        if index < self.tabs.len() {
            set_pin(&mut self.tabs, index);
            self.layout()
        }
    }

    // Both panes stay visible when focus moves within a split. Release the
    // spare rows only when a pane actually leaves the screen.
    fn collapse_panes(&mut self, keep: Option<usize>) {
        if let Some(pair) = self.split.take() {
            for i in pair {
                if Some(i) != keep {
                    self.tabs[i].term.compact();
                }
            }
        } else if Some(self.current) != keep {
            self.tabs[self.current].term.compact();
        }
    }

    fn stash(&mut self) {
        self.leave_embedded();
        self.transcript = Default::default();
        self.desk.clear_api_key();
        self.tabs[self.current].assistant.clear_preview();
        self.tabs[self.current].recovery.leave();
        let t = &mut self.tabs[self.current];
        t.draft = DRAFT.map(|i| self.fields.text(i));
        t.view.hover = None;
        t.view.pressed = None;
        t.view.focus = None;
        self.fields.clear_secret();
        self.high_surrogate = None;
        self.selecting = false;
    }
    fn restore(&mut self) {
        let t = &self.tabs[self.current];
        for (index, value) in DRAFT.into_iter().zip(&t.draft) {
            self.fields.set(index, value)
        }
        self.fields.enable(!t.view.busy());
        if self.split.is_none() {
            self.desk.page = if t.is_online() || t.embedded.is_some() {
                t.home()
            } else {
                crate::desk::Page::Connect
            };
            self.desk.panel = None
        }
        if t.is_online() && t.files_only && t.browser.is_none() {
            self.open_files();
        }
        self.layout();
        self.restore_focus()
    }
    pub fn restore_focus(&self) {
        let t = &self.tabs[self.current];
        focus(if self.on_desk() || t.view.busy() || t.view.expanded {
            self.hwnd
        } else if t.managed_key() {
            self.fields.ids[5]
        } else if t.selected.is_some() {
            self.fields.ids[3]
        } else {
            self.fields.ids[4]
        });
    }
    pub fn switch(&mut self, id: usize) {
        if id == self.current || id >= self.tabs.len() {
            return;
        }
        self.stash();
        if !self.split.is_some_and(|pair| pair.contains(&id)) {
            self.collapse_panes(None);
        }
        self.current = id;
        self.animate(Button::Tab(id));
        self.restore();
    }
    pub fn new_tab(&mut self) {
        if self.tabs.len() >= LIMIT {
            dialog(
                self.hwnd,
                tr!("Открыто восемь вкладок. Закройте одну из них."),
                MB_ICONINFORMATION,
            );
            return;
        }
        let mut tab = Tab::new(&self.layout);
        tab.position = self.tabs.len();
        self.tabs.push(tab);
        self.switch(self.tabs.len() - 1)
    }
    pub fn confirm_interrupt(&self) -> bool {
        dialog(
            self.hwnd,
            tr!(
                "Есть незавершённые передачи SFTP. После следующего входа откройте «Файлы» и нажмите ▶ для продолжения.\n\nСохранить очередь и закрыть соединение?"
            ),
            MB_YESNO | MB_DEFBUTTON2 | MB_ICONWARNING,
        ) == IDYES
    }
    pub fn confirm_recovery_exit(&self, tab: &Tab) -> bool {
        let pending = self
            .toolbox
            .rows
            .iter()
            .any(|r| r.epoch == tab.epoch && r.pending());
        let Some(info) = tab.interrupted().or_else(||pending.then(||tr!("Выполняется пресет или команда MultiExec. Задача может продолжить работу на сервере.").to_owned())) else {
            return true;
        };
        dialog(
            self.hwnd,
            &tr!(format!(
                "{} · {}\n{info}\n\nПрервать проверку и закрыть сеанс?",
                tab.view.account, tab.view.endpoint
            )),
            MB_YESNO | MB_DEFBUTTON2 | MB_ICONWARNING,
        ) == IDYES
    }
    pub fn close_tab(&mut self) {
        self.close_at(self.current)
    }

    pub(crate) fn close_at(&mut self, index: usize) {
        use crate::desk::Page;
        let Some(t) = self.tabs.get(index) else {
            return;
        };
        if t.pinned {
            self.show_tab_menu(index);
            return;
        }
        let position = t.position;
        let active = index == self.current;
        let page = if active {
            self.desk.page
        } else if self.tabs[index].is_online() {
            self.tabs[index].home()
        } else {
            Page::Connect
        };
        if active {
            self.stash();
        }
        self.collapse_panes((!active).then_some(self.current));
        self.drop_project_snapshot(index);
        let tab = remove_tab(&mut self.tabs, index);
        let placeholder = self.tabs.is_empty();
        if placeholder {
            self.tabs.push(Tab::new(&self.layout));
        }
        // A closed desktop or plaintext socket must stop immediately, even during undo grace.
        if tab.embedded.is_some() {
            drop(tab);
        } else {
            if self.closed.0.len() == LIMIT {
                self.closed.0.pop_front();
            }
            self.closed.0.push_back(ClosedTab {
                tab,
                index,
                page,
                placeholder,
                deadline: Instant::now() + GRACE,
            });
            self.arm_closed();
        }
        self.current = if active {
            index_at(&self.tabs, position.min(self.tabs.len() - 1))
        } else {
            self.current - usize::from(index < self.current)
        };
        if active {
            self.restore();
            if !self.tabs[self.current].view.busy() {
                self.show_desk(Page::Servers)
            }
        } else {
            self.layout();
        }
        self.redraw();
    }

    pub(crate) fn arm_closed(&mut self) {
        unsafe {
            let _ = KillTimer(Some(self.hwnd), CLOSE_TIMER);
            if let Some(first) = self.closed.0.front() {
                let ms = first
                    .deadline
                    .saturating_duration_since(Instant::now())
                    .as_millis() as u32;
                if SetTimer(Some(self.hwnd), CLOSE_TIMER, ms + 1, None) == 0 {
                    self.closed.0.clear();
                }
            }
        }
    }

    pub(crate) fn expire_closed(&mut self) {
        let now = Instant::now();
        if self.closed.0.front().is_some_and(|x| x.deadline <= now) {
            while self.closed.0.front().is_some_and(|x| x.deadline <= now) {
                self.closed.0.pop_front();
            }
            self.arm_closed();
            self.redraw();
        }
    }

    pub(crate) fn restore_tab(&mut self) {
        use crate::desk::Page;
        self.expire_closed();
        let Some(last) = self.closed.0.back() else {
            return;
        };
        let placeholder = last.placeholder
            && self.tabs.len() == 1
            && !self.tabs[0].pinned
            && self.desk.page == Page::Servers
            && !self.tabs[0].view.busy()
            && self.tabs[0].selected.is_none()
            && self.tabs[0].assistant.question.is_empty();
        if self.tabs.len() >= LIMIT {
            dialog(
                self.hwnd,
                tr!("Уже открыто восемь вкладок."),
                MB_ICONINFORMATION,
            );
            return;
        }
        self.stash();
        self.collapse_panes(None);
        let last = self.closed.0.pop_back().unwrap();
        self.arm_closed();
        if placeholder {
            self.tabs.clear();
        }
        self.current = last.index.min(self.tabs.len());
        insert_tab(&mut self.tabs, self.current, last.tab);
        self.restore();
        self.desk.page = last.page;
        self.layout();
        self.restore_focus();
        unsafe {
            let _ = PostMessageW(
                Some(self.hwnd),
                crate::NETWORK,
                Default::default(),
                Default::default(),
            );
        }
    }
    pub fn toggle_split(&mut self) {
        if self.split.is_some() {
            self.collapse_panes(Some(self.current));
        } else {
            let current = self.current;
            let other = self
                .tabs
                .iter()
                .enumerate()
                .filter(|(i, t)| *i != current && t.has_terminal())
                .max_by_key(|(_, t)| t.position);
            if !self.tabs[current].has_terminal() || other.is_none() {
                dialog(
                    self.hwnd,
                    tr!(
                        "Подключите два сервера в разных вкладках. Выберите один и нажмите «Разделить». Второй панелью станет последняя другая подключённая вкладка."
                    ),
                    MB_ICONINFORMATION,
                );
                return;
            }
            let mut pair = [current, other.unwrap().0];
            pair.sort_by_key(|&i| self.tabs[i].position);
            self.split = Some(pair);
        }
        self.layout();
        self.restore_focus()
    }
    pub fn tab_buttons(&self, l: &mut Layout, w: f32) {
        let x = if self.split.is_some() || self.tabs[self.current].view.expanded {
            14.
        } else {
            354.
        };
        let right = w - 210.;
        let available = right - x;
        let visible = self.tabs.len();
        let width = (available / visible as f32).min(187.);
        for i in 0..visible {
            l.buttons.push((
                Button::Tab(i),
                rect(
                    x + self.tabs[i].position as f32 * width,
                    14.,
                    width - 4.,
                    42.,
                ),
            ))
        }
        l.buttons.extend([
            (Button::NewTab, rect(right + 4., 14., 42., 42.)),
            (Button::Split, rect(right + 50., 14., 96., 42.)),
            (Button::CloseTab, rect(right + 150., 14., 44., 42.)),
        ])
    }
    pub fn draw_tabs(&self, c: &Canvas) {
        let v = &self.tabs[self.current].view;
        for &(id, r) in &self.layout.buttons {
            let hover = v.hover == Some(id);
            let pressed = v.pressed == Some(id);
            let r = if pressed { r.inset(1.) } else { r };
            match id {
                Button::Tab(i) => {
                    let t = &self.tabs[i];
                    let current = i == self.current;
                    let radius = if current && !pressed {
                        9. + 12. * self.spring(id)
                    } else {
                        9.
                    };
                    if current || hover || !self.desk.background.custom_surface() {
                        c.fill(
                            r,
                            radius,
                            if current {
                                SECONDARY
                            } else if hover {
                                HOVER
                            } else {
                                FIELD
                            },
                        );
                    }
                    if t.pinned {
                        crate::desk::tab_strip::pin(c, r, ACCENT);
                    }
                    let label_w = if t.pinned && r.w >= 52. {
                        r.w - 30.
                    } else {
                        r.w
                    };
                    if label_w < 90. {
                        c.center(
                            Rect { w: label_w, ..r },
                            &(t.position + 1).to_string(),
                            Font::Label,
                            if current { ACCENT } else { INK },
                        );
                        continue;
                    }
                    c.dot(
                        r.x + 15.,
                        r.y + 21.,
                        3.5,
                        match t.view.phase {
                            Phase::Online => OK,
                            Phase::Connecting => ACCENT,
                            _ => FAINT,
                        },
                    );
                    c.label(
                        Rect {
                            x: r.x + 26.,
                            w: label_w - 32.,
                            ..r
                        },
                        t.display_title(),
                        Font::Body,
                        if current { ACCENT } else { INK },
                    );
                }
                Button::NewTab | Button::Split | Button::CloseTab => {
                    let (text, font) = match id {
                        Button::NewTab => ("+", Font::Heading),
                        Button::Split => (
                            if self.split.is_some() {
                                tr!("Объединить")
                            } else {
                                tr!("Разделить")
                            },
                            Font::Caption,
                        ),
                        _ => ("×", Font::Heading),
                    };
                    let main = id == Button::NewTab;
                    c.fill(
                        r,
                        if pressed {
                            9.
                        } else if main {
                            15.
                        } else {
                            21.
                        },
                        if main {
                            ACCENT
                        } else if hover {
                            HOVER
                        } else if id == Button::Split && self.split.is_some() {
                            SECONDARY
                        } else {
                            FIELD
                        },
                    );
                    if id == Button::CloseTab && self.tabs[self.current].pinned {
                        c.symbol("lock", r, 19., MUTED);
                    } else {
                        c.center(r, text, font, if main { ON_ACCENT } else { INK });
                    }
                }
                _ => {}
            }
        }
        self.tab_overlay(c);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn tabs() -> Vec<Tab> {
        let layout = Layout::new(1000., 680., false);
        (0..5)
            .map(|p| {
                let mut t = Tab::new(&layout);
                t.position = p;
                t.epoch = p as u64 + 1;
                t
            })
            .collect()
    }
    fn order(tabs: &[Tab]) -> Vec<u64> {
        (0..tabs.len())
            .map(|pos| tabs[index_at(tabs, pos)].epoch)
            .collect()
    }

    #[test]
    fn drag_and_pin_preserve_session_slots() {
        let mut tabs = tabs();
        place(&mut tabs, 0, 3);
        assert_eq!(order(&tabs), [2, 3, 4, 1, 5]);
        set_pin(&mut tabs, 3);
        set_pin(&mut tabs, 4);
        assert_eq!(order(&tabs), [4, 5, 2, 3, 1]);
        place(&mut tabs, 4, 0);
        assert_eq!(order(&tabs), [5, 4, 2, 3, 1]);
        set_pin(&mut tabs, 4);
        assert_eq!(order(&tabs), [4, 5, 2, 3, 1]);
        assert!(tabs[3].pinned && !tabs[4].pinned);
        assert!(
            tabs.iter()
                .enumerate()
                .all(|(i, t)| t.epoch == i as u64 + 1)
        );
    }

    #[test]
    fn restore_keeps_order_and_new_pins_first() {
        let mut tabs = tabs();
        place(&mut tabs, 2, 0);
        let a = remove_tab(&mut tabs, 2);
        let b = remove_tab(&mut tabs, 3);
        insert_tab(&mut tabs, 3, b);
        assert_eq!(order(&tabs), [1, 2, 4, 5]);
        set_pin(&mut tabs, 1);
        insert_tab(&mut tabs, 2, a);
        assert_eq!(order(&tabs), [2, 3, 1, 4, 5]);
        assert!(tabs[1].pinned);
    }
}
