use veyra_i18n::tr;
mod continuity;
pub(crate) use continuity::Continuity;

use crate::{
    NETWORK,
    layout::{Button, Layout},
    native::*,
    profiles::Book,
    scene::Phase,
    tabs::Tab,
};
use std::path::PathBuf;
use veyra_ssh::{Event, Input, Login, Session};
use veyra_terminal::Terminal;
use veyra_ui::{Canvas, tone};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::InvalidateRect,
        UI::{HiDpi::GetDpiForWindow, WindowsAndMessaging::*},
    },
    core::Result,
};
use zeroize::Zeroizing;

pub struct Workspace {
    pub(crate) vault_sync: crate::desk::sync::Runtime,
    pub(crate) update_check: Option<std::sync::mpsc::Receiver<crate::update::Check>>,
    pub(crate) alerts: crate::desk::journal::Center,
    pub(crate) migration: Option<crate::desk::migration::Wizard>,
    pub(crate) bulk: crate::desk::bulk::Batch,
    pub(crate) roles: Option<crate::desk::roles::Editor>,
    pub(crate) toolbox: crate::toolbox::Toolbox,
    pub desk: crate::desk::Desk,
    pub hwnd: HWND,
    pub fields: Fields,
    pub layout: Layout,
    pub peer: Option<Layout>,
    pub tabs: Vec<Tab>,
    pub(crate) closed: crate::tabs::Closed,
    pub(crate) changes: crate::desk::changes::History,
    pub current: usize,
    pub split: Option<[usize; 2]>,
    pub book: Book,
    pub snippets: crate::snippets::Library,
    pub projects: crate::projects::Projects,
    pub motion: Option<crate::motion::Transition>,
    pub selecting: bool,
    pub(crate) transcript: crate::transcript::Controls,
    pub high_surrogate: Option<u16>,
    pub scale: f32,
    pub(crate) canvas: Canvas,
    caption_light: Option<(bool, u32)>,
    pixels: (u32, u32, u32),
}
impl Workspace {
    pub fn new(hwnd: HWND) -> Result<Self> {
        let layout = Layout::new(1100., 700., false);
        let data = std::env::var_os("LOCALAPPDATA")
            .ok_or_else(|| windows::core::Error::new(E_FAIL, tr!("LOCALAPPDATA недоступен")))?;
        let book = Book::open(PathBuf::from(&data).join("Veyra/profiles.tsv")).map_err(|e| {
            windows::core::Error::new(
                E_FAIL,
                tr!(format!("Не удалось прочитать профили VeyShell. {e}")),
            )
        })?;
        let mut desk = crate::desk::Desk::new();
        if book.entries.is_empty() {
            desk.panel = Some(crate::desk::Panel::Welcome)
        }
        desk.sync_profiles(&book);
        if std::env::args_os().any(|a| a == "--connect") {
            desk.panel = None;
            desk.page = crate::desk::Page::Connect;
        }
        desk.load_preferences(&PathBuf::from(&data).join("Veyra"));
        let mut app = Self {
            vault_sync: Default::default(),
            update_check: None,
            alerts: Default::default(),
            migration: None,
            bulk: Default::default(),
            roles: None,
            toolbox: crate::toolbox::Toolbox {
                undo: crate::toolbox::history::History::load(&PathBuf::from(&data).join("Veyra")),
                ..Default::default()
            },
            desk,
            hwnd,
            canvas: Canvas::new(hwnd)?,
            caption_light: None,
            fields: Fields::new(hwnd)?,
            tabs: vec![Tab::new(&layout)],
            current: 0,
            closed: Default::default(),
            changes: Default::default(),
            split: None,
            book,
            snippets: crate::snippets::Library::open(),
            projects: crate::projects::Projects::open(),
            motion: None,
            layout,
            peer: None,
            selecting: false,
            transcript: Default::default(),
            high_surrogate: None,
            scale: 1.,
            pixels: (0, 0, 96),
        };
        app.reload_background();
        app.load_typography();
        app.layout();
        Ok(app)
    }
    pub fn redraw(&self) {
        unsafe {
            let _ = InvalidateRect(Some(self.hwnd), None, false);
        }
    }
    pub fn other(&self) -> Option<usize> {
        self.split
            .and_then(|pair| pair.into_iter().find(|&i| i != self.current))
    }
    pub fn layout(&mut self) {
        if self.desk.page != crate::desk::Page::Agent {
            self.tabs[self.current].assistant.clear_preview();
        }
        self.sync_monitor();
        let mut r = RECT::default();
        let dpi = unsafe { GetDpiForWindow(self.hwnd) };
        if unsafe { GetClientRect(self.hwnd, &mut r) }.is_err() || r.right == 0 || r.bottom == 0 {
            return;
        }
        self.scale = dpi as f32 / 96.;
        self.pixels = (r.right as u32, r.bottom as u32, dpi);
        self.sync_dock();
        self.sync_follow();
        let (w, h) = (r.right as f32 / self.scale, r.bottom as f32 / self.scale);
        let tab = &self.tabs[self.current];
        self.desk.width = w;
        self.desk.height = h;
        let hidden = !self.connecting_form() || tab.view.busy();
        let mut l = if let Some([_, right]) = self.split {
            let right_active = right == self.current;
            self.peer = Some(Layout::half(w, h, !right_active));
            Layout::half(w, h, right_active)
        } else {
            self.peer = None;
            Layout::new(w, h, tab.view.expanded)
        };
        l.set_grid(l.grid, self.desk.metrics);
        if let Some(peer) = self.peer.as_mut() {
            peer.set_grid(peer.grid, self.desk.metrics);
        }
        if self.on_desk() {
            l.buttons.clear();
            if self.tabs[self.current].text_surface() {
                if self.tabs[self.current].embedded.is_some() {
                    self.desk.embedded_layout(&mut l);
                } else {
                    self.desk.terminal_layout(&mut l);
                }
            }
        }
        if self.connecting_form() {
            self.form_layout(&mut l);
        } else if !self.on_desk() {
            self.tab_buttons(&mut l, w);
        } else {
            self.desk.hits.borrow_mut().clear();
            self.desk.sync_online(&self.book, &self.tabs);
        }
        crate::desk::Palette::publish(&self.desk);
        let color = self.desk.caption_color();
        if self.caption_light != Some((self.desk.light, color)) {
            self.caption_light = Some((self.desk.light, color));
            crate::update_caption(self.hwnd, self.desk.light, color);
        }
        self.fields.layout(l.fields, dpi, hidden);
        self.tabs[self.current].resize(&l);
        if let (Some(i), Some(peer)) = (self.other(), &self.peer) {
            self.tabs[i].resize(peer)
        }
        self.layout = l;
        self.redraw()
    }
    pub fn paint(&mut self) -> Result<()> {
        let (w, h, dpi) = self.pixels;
        let t = &mut self.tabs[self.current];
        t.view.editing = self.fields.editing();
        if t.view.editing.is_some() {
            t.view.focus = None
        }
        for attempt in 0..2 {
            let result = self.canvas.begin(w, h, dpi, tone::BASE).and_then(|_| {
                let c = &self.canvas;
                if self.on_desk() || self.connecting_form() {
                    self.draw_desk(c);
                    if self.live_term() && self.tabs[self.current].embedded.is_none() {
                        self.draw_transcript(c);
                    }
                    return c.finish();
                }
                if self.desk.background.custom_surface() {
                    self.desk.background.surface(
                        c,
                        veyra_ui::rect(0., 0., self.desk.width, self.desk.height),
                        tone::BASE,
                        self.desk.light,
                    );
                }
                let t = &self.tabs[self.current];
                t.view.draw(c, &self.layout, &t.term, self.desk.background);

                if let (Some(i), Some(peer)) = (self.other(), &self.peer) {
                    let other = &self.tabs[i];
                    other.view.draw(c, peer, &other.term, self.desk.background);
                    let p = self.layout.panel;
                    c.fill(
                        veyra_ui::rect(p.x + 26., p.y, p.w - 52., 3.),
                        1.5,
                        tone::ACCENT,
                    );
                }
                self.draw_transcript(c);
                self.draw_tabs(c);
                c.finish()
            });
            if result.is_ok() || attempt == 1 {
                return result;
            }
            self.canvas = Canvas::new(self.hwnd)?;
            self.reload_background();
            self.load_typography();
        }
        Ok(())
    }
    pub fn send(&mut self, bytes: Vec<u8>) {
        if !self.tabs[self.current].text_surface() {
            return;
        }
        // Even a rejected write can race a disconnect. Never save the input
        // itself or replay it to a new shell.
        if self.tabs[self.current].is_online() && !bytes.is_empty() {
            self.tabs[self.current].continuity.typed = true;
        }
        let enter =
            !bytes.starts_with(b"\x1b[200~") && bytes.iter().any(|b| matches!(b, b'\r' | b'\n'));
        if self.write(self.current, bytes) {
            self.tabs[self.current].term.input_sent(enter);
        }
        self.tabs[self.current].term.follow();
        self.redraw()
    }
    pub(crate) fn write(&mut self, i: usize, bytes: Vec<u8>) -> bool {
        let t = &mut self.tabs[i];
        if let Some(text) = t.text_connection() {
            let count = bytes.len();
            if text.send(bytes) {
                t.view.sent += count;
                return true;
            }
            if text.online() {
                dialog(self.hwnd, tr!("Очередь ввода переполнена"), MB_ICONWARNING);
            }
            return false;
        }
        if let Some(s) = &t.session {
            let count = bytes.len();
            let entered = bytes.iter().any(|b| matches!(b, b'\r' | b'\n' | 3));
            if s.send(Input::Data(bytes)) {
                if entered && let Some(b) = &mut t.browser {
                    b.terminal_input(s);
                }
                t.view.sent += count;
                return true;
            } else if !s.ended() {
                let reason = t.interrupted().unwrap_or_default();
                self.stop(i);
                dialog(
                    self.hwnd,
                    &tr!(format!(
                        "Очередь ввода переполнена. Сеанс закрыт.\n{reason}"
                    )),
                    MB_ICONERROR,
                );
            }
        }
        false
    }
    pub(crate) fn wake_network(&self) -> impl Fn() + Send + Sync + 'static + use<> {
        let hwnd = self.hwnd.0 as usize;
        move || unsafe {
            let _ = PostMessageW(Some(HWND(hwnd as *mut _)), NETWORK, WPARAM(0), LPARAM(0));
        }
    }
    fn start(&mut self, enroll: bool) -> std::result::Result<(), String> {
        let profile = self.current_profile();
        let host = profile.host.clone();
        let user = profile.user.clone();
        let port = profile.port;
        let t = &mut self.tabs[self.current];
        let options = crate::desk::access_route::Options::read(&profile)?;
        let form = options.method == veyra_ssh::Method::Form;
        let key = if form && t.view.key {
            Some(t.key.clone().ok_or(tr!("Выберите файл ключа"))?)
        } else {
            None
        };
        let address = format!("{user}@{host}");
        let pins =
            PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or(tr!("LOCALAPPDATA недоступен"))?)
                .join("Veyra/known_hosts");
        let jump = options.jump(&self.book.entries, &pins)?;
        if enroll && (!form || jump.is_some() || options.proxy.is_some()) {
            return Err(tr!(
                "Установка ключа доступна только при прямом входе с паролем. Проверьте F8."
            )
            .into());
        }
        let secret = if form {
            t.access.secret(
                profile.clone(),
                key.as_ref(),
                Zeroizing::new(self.fields.text(3)),
            )?
        } else {
            t.access.cancel();
            if !Zeroizing::new(self.fields.text(3)).is_empty() {
                return Err(tr!("Поле пароля должно быть пустым. Для этого сервера выбран SSH Agent или интерактивный вход. Настройки доступны по F8.").into());
            }
            Zeroizing::default()
        };
        let login = Login {
            method: options.method,
            proxy: options.connection_proxy(&profile)?,
            jump,
            host,
            port,
            user,
            key,
            secret,
            pins,
            files_only: t.files_only,
        };
        let x11 = t.x11 && !t.files_only && !enroll;
        let continuation = if x11 {
            if !crate::toolbox::approve(
                self.hwnd,
                &tr!(format!(
                    "Разрешить X11 для {} на время этого сеанса?\n\nДоверяйте только знакомому серверу. Приложения получат доступ к окнам и вводу на локальном X-дисплее. По умолчанию VeyShell сам запустит X-сервер. Для этого сеанса tmux и автоподключение отключены.",
                    profile.endpoint()
                )),
            ) {
                t.access.cancel();
                return Ok(());
            }
            Continuity::default()
        } else {
            Continuity::new(
                &login,
                &t.access,
                self.desk.tmux && !enroll && !login.files_only,
            )?
        };
        let size = self.layout.size;
        let dimensions = (size.cols as u32, size.rows as u32);
        let wake = self.wake_network();
        let session = if enroll {
            login.validate().map_err(|e| e.to_string())?;
            if !self.begin_enrollment(&profile)? {
                self.tabs[self.current].access.cancel();
                return Ok(());
            }
            let job = self.tabs[self.current]
                .access
                .enrollment
                .as_ref()
                .ok_or(tr!("Установка отменена"))?;
            Session::open_enrolling(login, dimensions, job.generator(), wake)
        } else if x11 {
            Session::open_x11(login, dimensions, wake)
        } else {
            Session::open_with(login, dimensions, continuation.tmux, wake)
        }
        .map_err(|e| e.to_string())?;
        let t = &mut self.tabs[self.current];
        t.x11 = false;
        self.fields.clear_secret();
        self.fields.enable(false);
        t.view.interruption = None;
        t.view.phase = Phase::Connecting;
        t.view.hover = None;
        t.monitor.bind_history(&profile);
        t.view.account = address;
        t.view.endpoint = format!("{} · {}", self.fields.text(0), port);
        t.view.received = 0;
        t.view.sent = 0;
        t.continuity = continuation;
        t.attach(session);
        t.term = Terminal::new(size);
        self.layout();
        focus(self.hwnd);
        Ok(())
    }
    fn reset_session(&mut self, i: usize) {
        self.drop_project_snapshot(i);
        if i == self.current {
            self.desk.clear_api_key();
            self.high_surrogate = None;
            self.selecting = false;
            self.transcript = Default::default();
        }
        let t = &mut self.tabs[i];
        t.access.cancel();
        t.routes = Default::default();
        t.monitor = Default::default();
        t.assistant = Default::default();
        t.recovery = Default::default();
        t.shell = Default::default();
        t.browser = None;
        t.verification = None;
        t.session = None;
        t.epoch = 0;
        t.preset_pending = false;
        t.view.expanded = false;
        t.view.hover = None;
        t.view.pressed = None;
        t.view.focus = None;
    }
    fn stop(&mut self, i: usize) {
        self.stop_with_notice(i, None);
    }
    fn stop_with_notice(&mut self, i: usize, notice: Option<String>) {
        self.reset_session(i);
        let t = &mut self.tabs[i];
        t.view.interruption = notice.map(|detail| {
            if t.continuity.typed {
                tr!(format!("Ввод не повторён. {detail}"))
            } else {
                detail
            }
        });
        t.continuity = Default::default();
        t.term = Terminal::new(t.term.size());
        if t.view.phase == Phase::Connecting && t.view.interruption.is_none() {
            t.view.phase = Phase::Idle;
            t.view.account.clear()
        } else {
            t.view.phase = Phase::Ended
        }
        let paired = self.split.is_some_and(|p| p.contains(&i));
        if paired {
            self.split = None
        }
        if i == self.current {
            self.desk.page = crate::desk::Page::Connect;
            self.desk.panel = None;
            self.fields.enable(true);
            self.layout();
            self.restore_focus();
        } else if paired {
            self.layout()
        } else {
            self.desk.sync_online(&self.book, &self.tabs);
        }
    }
    pub fn network(&mut self) {
        self.poll_keys();
        self.poll_projects();
        for t in &mut self.tabs {
            let busy = t.assistant.busy();
            t.assistant.poll();
            if busy && !t.assistant.busy() {
                t.recovery.suggest(&t.assistant.recommendations);
                t.shell.receive(std::mem::take(&mut t.assistant.proposals));
            }
        }
        for i in 0..self.tabs.len() {
            for _ in 0..64 {
                let Some(event) = self.tabs[i].session.as_ref().and_then(Session::next_event)
                else {
                    break;
                };
                match event {
                    Event::Challenge { message, reply } => {
                        if !reply.is_closed() {
                            let answer = challenge(self.hwnd, &message);
                            let _ = reply.send(answer);
                        }
                    }
                    ev @ Event::Verify { .. } => {
                        self.tabs[i].verification = Some(ev);
                        if self.current == i {
                            self.animate(Button::Trust);
                            self.layout();
                        }
                    }
                    Event::Monitor(update) => self.monitor_update(i, update),
                    Event::Route(update) => self.route_update(i, update),
                    Event::Files(update) => self.file_update(i, update),
                    Event::Enrollment(status) => {
                        if let Some(job) = self.tabs[i].access.enrollment.as_mut() {
                            job.status = status;
                        }
                    }
                    Event::ConfirmKey { path, reply } => {
                        if !reply.is_closed() {
                            let outcome = self.bind_verified(i, &path);
                            if reply.send(outcome.is_ok()).is_ok()
                                && outcome.is_ok()
                                && let Some(job) = &self.tabs[i].access.enrollment
                            {
                                job.committing();
                            }
                            if let Err(e) = outcome {
                                dialog(
                                    self.hwnd,
                                    &tr!(format!("Не удалось сохранить вход по ключу.\n{e}")),
                                    MB_ICONWARNING,
                                );
                            }
                        }
                    }
                    Event::Ready {
                        fingerprint,
                        tmux,
                        gateway,
                    } => {
                        self.tabs[i].continuity.set_gateway_pin(gateway);
                        if let Some(path) = self.tabs[i].access.finish_enrollment() {
                            self.tabs[i].select_key(path, true);
                        }
                        self.commit_login(i);
                        let t = &mut self.tabs[i];
                        t.connected(fingerprint, tmux);
                        t.view.phase = Phase::Online;
                        t.view.focus = None;
                        t.notify_size();
                        self.sync_collector(i);
                        if self.current == i && self.desk.page == crate::desk::Page::Connect {
                            if self.tabs[i].files_only {
                                self.show_desk(crate::desk::Page::Sftp);
                                self.open_files();
                            } else {
                                self.show_desk(crate::desk::Page::Terminal)
                            }
                        } else {
                            self.desk.sync_online(&self.book, &self.tabs);
                        }
                    }
                    Event::Directory(id, dir) => self.directory(i, id, dir),
                    Event::Output(bytes) => {
                        let t = &mut self.tabs[i];
                        if let (Some(b), Some(s)) = (&mut t.browser, &t.session) {
                            b.terminal_output(s, &bytes);
                        }
                        t.view.received += bytes.len();
                        let reply = t.term.feed(&bytes);
                        if !reply.is_empty() {
                            self.write(i, reply);
                        }
                    }
                    Event::Lost(reason) => {
                        self.connection_lost(i, reason);
                        break;
                    }
                    Event::Closed(error) => {
                        let account = self.tabs[i].view.account.clone();
                        // An explicit disconnect from the server ends the session
                        // without auto-retry. Keep other tabs usable while idle.
                        if self.tabs[i].is_online()
                            && self.tabs[i].interrupted().is_none()
                            && error.is_some()
                        {
                            self.stop_with_notice(i, error);
                            break;
                        }
                        let error = if let Some(info) = self.tabs[i].interrupted() {
                            Some(tr!(format!(
                                "Соединение прервано. {info}\n{}",
                                error.unwrap_or_default()
                            )))
                        } else {
                            error
                        };
                        self.stop(i);
                        if let Some(e) = error {
                            dialog(self.hwnd, &format!("{account}\n{e}"), MB_ICONERROR);
                        }
                    }
                }
            }
        }
        self.redraw();
    }
    pub fn activate(&mut self, id: Button) {
        if matches!(
            id,
            Button::Select(_)
                | Button::Save
                | Button::Password
                | Button::Key
                | Button::Protocol(_)
                | Button::Submit
        ) {
            self.animate(id)
        }
        let t = &mut self.tabs[self.current];
        t.view.focus = None;
        if t.access.generating()
            && matches!(
                id,
                Button::Save
                    | Button::Submit
                    | Button::Enroll
                    | Button::Generate
                    | Button::Key
                    | Button::Password
                    | Button::Browse
                    | Button::PublicKey
            )
        {
            return;
        }
        if t.embedded.is_some() {
            match id {
                Button::Submit | Button::CancelForm | Button::Reject => return self.close_tab(),
                Button::Expand => return self.desk_action(crate::desk::Act::Zoom),
                Button::Split | Button::Enroll | Button::Help => return,
                _ => {}
            }
        }
        match id {
            Button::NewTab => self.new_tab(),
            Button::CloseTab => self.close_tab(),
            Button::Split => self.toggle_split(),
            Button::Tab(i) => self.switch(i),
            Button::Trust => {
                if let Some(Event::Verify { reply, .. }) = t.verification.take() {
                    let _ = reply.send(true);
                }
                self.layout()
            }
            Button::CancelForm | Button::Reject if t.view.busy() => {
                if self.confirm_recovery_exit(&self.tabs[self.current]) {
                    self.stop(self.current);
                }
            }
            Button::Directory | Button::CancelForm | Button::Reject => {
                self.fields.clear_secret();
                self.show_desk(crate::desk::Page::Servers)
            }
            Button::Ui(action) => self.desk_action(action),
            Button::Submit | Button::Enroll => {
                if t.session.is_some() {
                    let transferring = t.transferring();
                    if self.confirm_recovery_exit(&self.tabs[self.current])
                        && (!transferring || self.confirm_interrupt())
                    {
                        self.stop(self.current)
                    }
                } else if let Err(e) = self.start(id == Button::Enroll) {
                    self.tabs[self.current].access.cancel();
                    dialog(self.hwnd, &e, MB_ICONWARNING);
                }
            }
            Button::Expand => {
                if self.split.is_some() {
                    self.split = None;
                    t.view.expanded = true
                } else {
                    t.view.expanded = !t.view.expanded
                }
                self.layout();
                self.restore_focus()
            }
            Button::Help => {
                dialog(
                    self.hwnd,
                    tr!(
                        "Enter     Подключиться из формы\nTab / Shift+Tab     Перейти между полями\nF11     Скрыть или вернуть панель\nEsc     Отменить подключение\nCtrl+Shift+T / W     Открыть / закрыть вкладку\nCtrl+Tab     Сменить вкладку\nCtrl+Shift+S     Разделить / объединить\nCtrl+Shift+C / V     Копировать / вставить\nShift+PgUp / PgDn     Листать вывод\nCtrl+Shift+D     Завершить сеанс"
                    ),
                    MB_ICONINFORMATION,
                );
            }
            _ if t.session.is_some() => {}
            Button::Remember => {
                t.access.remember = !t.access.remember;
                self.layout();
            }
            Button::ForgetPassword => self.forget_password(),
            Button::Generate => self.generate_key(),
            Button::PublicKey => self.copy_public(self.current),
            Button::X11 => {
                t.x11 = !t.x11;
                self.layout()
            }
            Button::Protocol(files) => {
                t.x11 = false;
                t.files_only = files;
                self.layout()
            }
            Button::Key | Button::Password => {
                if t.view.key != (id == Button::Key) {
                    self.fields.clear_secret()
                }
                t.view.key = id == Button::Key;
                self.layout();
                focus(
                    self.fields.ids[if self.tabs[self.current].managed_key() {
                        5
                    } else {
                        3
                    }],
                )
            }
            Button::Browse => {
                if let Some(path) = choose_file(self.hwnd, false) {
                    let generated = crate::auth::public(&path).is_ok();
                    t.select_key(path, generated);
                    self.fields.clear_secret();
                    self.layout();
                    focus(
                        self.fields.ids[if self.tabs[self.current].managed_key() {
                            5
                        } else {
                            3
                        }],
                    )
                }
            }
            _ => {
                if let Err(e) = self.manage(id) {
                    dialog(
                        self.hwnd,
                        &tr!(format!("Профили не изменены.\n{e}")),
                        MB_ICONWARNING,
                    );
                } else if matches!(id, Button::Save | Button::Delete(_)) {
                    self.activate(Button::Directory);
                }
            }
        }
        self.redraw();
    }
}
