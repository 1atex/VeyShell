use super::*;
use crate::{layout::Button, native::*, scene::Phase};
use veyra_i18n::tr;
use windows::Win32::UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*};
use zeroize::Zeroize;

#[derive(Clone, Copy)]
pub(super) struct Click {
    index: usize,
    time: u32,
    x: i32,
    y: i32,
}

impl Click {
    fn follows(&self, first: Self, delay: u32, dx: i32, dy: i32) -> bool {
        self.index == first.index
            && self.time.wrapping_sub(first.time) <= delay
            && (self.x - first.x).abs() <= dx
            && (self.y - first.y).abs() <= dy
    }
}
#[cfg(test)]
#[test]
fn double_click_requires_same_row_time_and_position() {
    let a = Click {
        index: 4,
        time: u32::MAX - 100,
        x: 11,
        y: 12,
    };
    let b = Click { time: 23, ..a };
    assert!(b.follows(a, 300, 3, 3));
    assert!(!b.follows(a, 100, 3, 3));
    assert!(!Click { index: 5, ..b }.follows(a, 300, 3, 3));
    assert!(!Click { x: 18, ..b }.follows(a, 300, 3, 3));
}
fn agent_shortcut(k: VIRTUAL_KEY, ctrl: bool) -> Option<assistant::Action> {
    use assistant::Action as A;
    Some(match k {
        VK_RETURN if ctrl => A::Send,
        VK_RETURN => A::Preview,
        VK_ESCAPE => A::Back,
        VK_Q if !ctrl => A::Question,
        VK_F5 => A::Collect,
        VK_UP => A::Scroll(-1),
        VK_DOWN => A::Scroll(1),
        VK_PRIOR => A::Scroll(-10),
        VK_NEXT => A::Scroll(10),
        VK_HOME => A::Scroll(-100_000),
        VK_END => A::Scroll(100_000),
        _ if !ctrl && (VK_1.0..=VK_5.0).contains(&k.0) => A::Toggle((k.0 - VK_1.0) as usize),
        _ => return None,
    })
}
impl Desk {
    pub(super) fn deck_editor(&self) -> bool {
        matches!(
            self.kind,
            Ops(crate::toolbox::Action::Change(..) | crate::toolbox::Action::Describe(_))
        )
    }
    pub(crate) fn go(&mut self, page: Page) {
        self.page = page;
        self.panel = None;
        self.zoom = false;
        self.offset = 0;
        self.scope = 0;
        self.query.clear();
    }
    pub(super) fn info(&mut self, s: &str) {
        self.panel = Some(Panel::Alert);
        self.notice = s.into()
    }
    pub(super) fn edit(&mut self, a: Act, values: Vec<String>) {
        self.panel = Some(Panel::Editor);
        self.clear_api_key();
        self.kind = a;
        self.edit = values;
        self.caret = self.edit.first().map_or(0, String::len);
        self.api_defaults();
        if self.api_secret(2)
            && let Some(field) = self.edit.get_mut(2)
        {
            field.reserve_exact(4 * 4096);
        }
        self.select_all = false;
        self.edit_idx = 0;
    }
}
impl Workspace {
    pub fn show_desk(&mut self, page: Page) {
        self.desk.go(page);
        self.desk.down = None;
        self.desk.hover = None;
        self.tabs[self.current].view.expanded = false;
        self.desk.selected = self
            .desk
            .selected
            .min(self.book.entries.len().saturating_sub(1));
        self.layout();
        focus(self.hwnd)
    }
    fn open_login(&mut self, index: Option<usize>) {
        if self.tabs[self.current].view.busy() || self.tabs[self.current].pinned {
            let was = self.current;
            self.new_tab();
            if self.current == was {
                return;
            }
        }
        self.desk.go(Connect);
        let t = &mut self.tabs[self.current];
        t.files_only = false;
        t.x11 = false;
        t.view.phase = Phase::Idle;
        t.view.expanded = false;
        t.view.account.clear();
        self.animate(Button::NewProfile);
        self.layout();
        if let Some(i) = index {
            self.desk.selected = i;
            self.activate(Button::Select(i))
        } else {
            self.activate(Button::NewProfile)
        }
    }
    pub fn desk_action(&mut self, a: Act) {
        if a == Surface || self.bulk.busy() {
            return;
        }
        self.high_surrogate = None;
        let editor = self.desk.panel == Some(Panel::Editor);
        if self.migration.is_some() && !matches!(a, Dismiss | Migrate(_) | Focus(_) | SaveEdit) {
            return;
        }
        if a == Dismiss && editor && matches!(self.desk.kind, Role(_)) && self.roles.is_some() {
            self.desk.panel = Some(Panel::Roles);
            self.layout();
            self.redraw();
            return;
        }
        let a = if a == Dismiss && self.desk.panel == Some(Panel::Roles) {
            Role(roles::Action::Back)
        } else {
            a
        };
        if a == Dismiss && self.migration.is_some() {
            if editor {
                self.desk.clear_api_key();
                self.bulk.clear();
                self.desk.panel = Some(Panel::Migration);
            } else {
                self.finish_migration();
            }
            self.layout();
            self.redraw();
            return;
        }
        let a = if editor
            && a == Ops(crate::toolbox::Action::Describe(true))
            && self.desk.kind == Ops(crate::toolbox::Action::Describe(false))
        {
            self.desk.kind = a;
            SaveEdit
        } else {
            a
        };
        if editor && self.desk.kind == Viewer && matches!(a, ViewerList | ViewerReset | SaveEdit) {
            use crate::viewer;
            let input = self.desk.edit[0].trim();
            let result = match a {
                ViewerList => viewer::describe(),
                ViewerReset => viewer::assign(input, None).map(|_| {
                    tr!("Для указанных расширений будет использоваться Блокнот.").to_owned()
                }),
                _ => {
                    if input.is_empty() {
                        dialog(self.hwnd, tr!("Введите расширение файла"), MB_ICONWARNING);
                        return;
                    }
                    let Some(path) = choose_viewer(self.hwnd) else {
                        return;
                    };
                    viewer::assign(input, Some(&path))
                        .map(|_| format!("{}   →   {}", input, path.display()))
                }
            };
            match result {
                Ok(msg) => {
                    dialog(self.hwnd, &msg, MB_ICONINFORMATION);
                    if a != ViewerList {
                        self.desk.panel = None;
                    }
                }
                Err(e) => {
                    dialog(self.hwnd, &e, MB_ICONWARNING);
                }
            }
            self.redraw();
            return;
        }
        if editor && self.desk.deck_editor() && a == Dismiss {
            self.desk.clear_api_key();
            self.desk.panel = Some(Panel::Toolbox);
            self.layout();
            self.redraw();
            return;
        }
        if editor && !matches!(a, Focus(_) | SaveEdit | SaveAiKey | ForgetAiKey) {
            self.desk.clear_api_key();
        }
        let access = self.desk.panel == Some(Panel::Access);
        if (access
            && !matches!(
                a,
                SharedPassword | CsvPasswords | PasswordTemplate | FillLogins | LinkKey
            ))
            || (editor
                && matches!(self.desk.kind, SharedPassword | FillLogins)
                && !matches!(a, Focus(_) | SaveEdit))
        {
            self.bulk.clear();
        }
        if a == Dismiss && self.desk.panel == Some(Panel::Fleet) {
            self.desk.fleet.stop();
        }
        if self.desk.panel == Some(Panel::Archive) && !matches!(a, Journal(_)) {
            self.alerts.close_archive();
        }
        let editing_font = self.desk.panel == Some(Panel::Typography);
        let welcome = self.desk.panel == Some(Panel::Welcome);
        if welcome && self.desk.first_launch && !matches!(a, Language(_) | ToggleLaunchCount) {
            self.desk.first_launch = false;
            if self.desk.count_launch
                && self.desk.height >= 472.
                && matches!(a, Login | Import | RestoreBook | Cloud(sync::Command::Open))
            {
                let _ = std::thread::Builder::new()
                    .name("first-launch".into())
                    .spawn(crate::update::share_first_launch);
            }
        }
        self.desk.panel = None;
        if self.desk.motion && a != Animations {
            self.animate(Button::Ui(a))
        }
        let d = &mut self.desk;
        match a {
            Dismiss if editor && matches!(d.kind, SshRoute(_)) => d.panel = Some(Panel::SshRoute),
            Dismiss => d.ssh_route = None,
            Surface => {}
            ReadNotice => {
                crate::native::dialog(
                    self.hwnd,
                    &d.notice,
                    windows::Win32::UI::WindowsAndMessaging::MB_ICONINFORMATION,
                );
            }
            Cloud(op) => self.sync_action(op),
            BackupBook | RestoreBook | CheckRelease | LocalRelease | StartupRelease => {
                self.maintain(a);
                if welcome && self.desk.panel == Some(Panel::Maintenance) {
                    self.desk.panel = Some(Panel::Welcome);
                }
            }
            SshRoute(action) => self.ssh_route(action),
            SaveEdit if editor && matches!(d.kind, SshRoute(_)) => self.ssh_filter(),
            Arrange(action) => self.arrange(action, false),
            SaveEdit if editor && matches!(d.kind, Arrange(_)) => {
                let Arrange(action) = d.kind else { return };
                self.arrange(action, true);
            }
            SortBy(sort) => {
                if d.page == Servers {
                    if d.sort != sort {
                        self.changes.order((d.sort, d.host_order.clone()), false);
                    }
                    d.sort = sort;
                    d.offset = 0;
                    d.rebuild_directory();
                    self.save_preferences();
                }
            }
            OpenRoles(i) => {
                if let Some(profile) = self.book.entries.get(i).cloned() {
                    self.open_roles(profile);
                }
            }
            SessionRoles => {
                if let Some(source) = self.tabs[self.current].monitor.history.as_ref() {
                    self.open_roles(source.profile.as_ref().clone());
                }
            }
            Role(a) => self.role_action(a),
            SaveEdit if editor && matches!(d.kind, Role(_)) => self.role_submit(),
            Hardware(i) => d.edit_hardware(i),
            SaveEdit if editor && d.kind == Journal(journal::Command::Telegram) => {
                self.save_telegram()
            }
            AiSettings | SaveAiKey | ForgetAiKey => self.ai_settings(a, editor),
            McpSite => self.site_editor(),
            SaveEdit | SiteToml | SiteJson | RevokeSite if editor && d.kind == McpSite => {
                self.preview_site_config(a)
            }
            PickSite(i @ (0 | 5)) if editor && d.kind == McpSite => {
                d.panel = Some(Panel::Editor);
                let path = if i == 0 {
                    crate::native::choose_site_index(self.hwnd).and_then(|path| {
                        if !path.file_name()?.eq_ignore_ascii_case("index.html") {
                            dialog(
                                self.hwnd,
                                tr!("Выберите файл index.html в папке сайта."),
                                MB_ICONWARNING,
                            );
                            return None;
                        }
                        path.parent().map(std::path::Path::to_owned)
                    })
                } else {
                    crate::native::choose_file(self.hwnd, false)
                };
                if let Some(path) = path.and_then(|p| p.into_os_string().into_string().ok()) {
                    d.edit[i] = path;
                    d.edit_idx = i;
                    d.select_all = false;
                    d.caret = d.edit[i].len();
                }
            }
            SiteToml | SiteJson | RevokeSite | PickSite(_) => {}
            Privacy if d.page == Settings => {
                if !open_privacy() {
                    d.info(tr!("Откройте политику конфиденциальности в браузере\nhttps://veyshell.tech/privacy/"));
                }
            }
            Privacy => {}
            SaveEdit if editor && d.kind == AiSettings => self.ai_settings(SaveAiKey, true),
            SaveEdit if editor && matches!(d.kind, Hardware(_)) => self.save_hardware(),
            BulkAccess => {
                let targets = if d.page == Servers {
                    d.filtered_profiles()
                } else {
                    (0..self.book.entries.len()).collect()
                };
                self.bulk_access(targets);
            }
            FillLogins => {
                if access && self.bulk.missing() {
                    d.edit(FillLogins, vec![String::new()])
                }
            }
            SaveEdit if editor && d.kind == FillLogins => self.fill_logins(),
            SharedPassword => {
                if access {
                    d.edit(SharedPassword, vec![String::new(), String::new()])
                }
            }
            LinkKey => {
                if access {
                    self.prepare_key()
                }
            }
            PasswordTemplate => {
                if access {
                    d.panel = Some(Panel::Access);
                    self.save_template();
                }
            }
            CsvPasswords => {
                if access {
                    self.prepare_batch(true)
                }
            }
            SaveEdit if editor && d.kind == SharedPassword => self.prepare_batch(false),
            Ops(op) => self.operation(op),
            SaveEdit if editor && matches!(d.kind, Ops(_)) => self.submit_op(),
            Badge(action) => self.badge_action(action),
            Viewer if d.page == Settings => d.edit(Viewer, vec![String::new()]),
            Viewer | ViewerList | ViewerReset => {}
            UndoLabels => self.undo_book(),
            RestoreTab => return self.restore_tab(),
            RenameProfile(i) => {
                if d.page == Servers
                    && let Some(profile) = self.book.entries.get(i)
                {
                    d.selected = i;
                    d.edit(a, vec![profile.name.clone()]);
                    d.select_all = true;
                }
            }
            SaveEdit if matches!(d.kind, RenameProfile(_)) => {
                if editor && let RenameProfile(i) = d.kind {
                    self.rename_profile(i);
                }
            }
            Go(Terminal)
                if self.tabs[self.current].is_online() && self.tabs[self.current].files_only =>
            {
                let selected = self.tabs[self.current]
                    .selected
                    .as_ref()
                    .and_then(|p| self.book.entries.iter().position(|v| v == p));
                return self.open_login(selected);
            }
            Go(Sftp) => {
                d.go(Sftp);
                self.open_files();
            }
            OpenSftp(i) => {
                if let Some(idx) = self.tabs.iter().position(|t| {
                    t.is_online()
                        && t.selected.as_ref() == self.book.entries.get(i)
                        && self.book.entries.get(i).is_some_and(|p| {
                            t.view.endpoint == format!("{} · {}", p.host, p.port)
                                && t.view.account == format!("{}@{}", p.user, p.host)
                        })
                }) {
                    self.switch(idx);
                    self.desk.go(Sftp);
                    self.open_files();
                } else {
                    self.open_login(Some(i));
                    if self.connecting_form() {
                        self.tabs[self.current].files_only = true;
                    }
                    return;
                }
            }
            Ask(action) => self.agent_action(action),
            Snippet(action) => self.snippet_action(action),
            SaveEdit if editor && matches!(d.kind, Ask(_)) => self.save_agent(),
            SaveEdit if editor && matches!(d.kind, Snippet(_)) => self.save_snippet(),
            Chart(action) => self.chart_action(action),
            SaveEdit if editor && d.kind == Chart(ChartAction::Filter) => {
                self.chart_action(ChartAction::Apply)
            }
            Journal(cmd) => self.journal_command(cmd),
            Show(Panel::Events) => self.journal_command(journal::Command::Events),
            Watch(op) => self.monitor_action(op),
            SaveEdit if editor && d.kind == Watch(Op::Filter) => self.monitor_action(Op::Apply),
            Go(Logs) => self.monitor_action(Op::ShowLogs),
            Project(action) => self.project_action(action),
            SaveEdit if editor && matches!(d.kind, Project(_)) => self.save_project(),
            Route(action) => self.route_action(action),
            SaveEdit if editor && matches!(d.kind, Route(_)) => self.save_route(),
            Go(Overview) if d.page == Overview => {
                self.tabs[self.current].monitor.trends.close_analytics();
                d.go(Overview);
            }
            Go(page) => d.go(page),
            Show(Panel::Containers) => d.set_containers(a),
            Show(Panel::UploadAccess(node)) => self.upload_settings(node, None),
            SetUpload(node, level) => self.upload_settings(node, Some(level)),
            Show(panel) => {
                if let Panel::BookMenu(arrange::Node::Host(i), ..) = panel {
                    d.server_mcp = self
                        .book
                        .entries
                        .get(i)
                        .is_some_and(crate::auth::mcp::active);
                }
                if let Panel::BookMenu(arrange::Node::Folder(i), ..) = panel {
                    d.server_mcp = d
                        .directory
                        .folder(i)
                        .is_some_and(crate::auth::mcp::group_active);
                }
                d.panel = Some(panel);
            }
            CopyGroupMcp(i) | RevokeGroupMcp(i) => {
                if let Some(path) = d.directory.folder(i) {
                    match crate::server_agent::configure_group(
                        self.hwnd,
                        path,
                        &self.book.entries,
                        matches!(a, RevokeGroupMcp(_)),
                    ) {
                        Ok(Some(msg)) => self.desk.info(msg),
                        Ok(None) => {}
                        Err(msg) => {
                            dialog(self.hwnd, &msg, MB_ICONWARNING);
                        }
                    }
                }
            }
            CopyMcp(i) | RevokeMcp(i) => {
                if let Some(profile) = self.book.entries.get(i) {
                    match crate::server_agent::configure(
                        self.hwnd,
                        profile,
                        &self.book.entries,
                        matches!(a, RevokeMcp(_)),
                    ) {
                        Ok(Some(msg)) => self.desk.info(msg),
                        Ok(None) => {}
                        Err(msg) => {
                            dialog(self.hwnd, &msg, MB_ICONWARNING);
                        }
                    }
                }
            }
            Import => d.panel = Some(Panel::Source),
            Migrate(action) => self.migrate(action),
            SaveEdit if editor && matches!(d.kind, Migrate(_)) => {
                if let Migrate(action) = d.kind {
                    self.migrate_submit(action)
                }
            }
            Login => return self.open_login(None),
            External(index) => d.open_external(index),
            ExternalProtocol(i) if editor => d.select_external(i),
            ExternalProtocol(_) => {}
            SaveEdit if editor && matches!(d.kind, ExternalProtocol(_)) => self.submit_external(),
            Load(i) => return self.open_login(Some(i)),
            QuickLogin(i) => {
                if self.book.entries.get(i).is_none() {
                    return;
                }
                self.open_login(Some(i));
                let tab = &self.tabs[self.current];
                if self.connecting_form()
                    && tab.session.is_none()
                    && (tab.managed_key()
                        || tab.access.stored
                        || tab.selected.as_ref().is_some_and(|p| {
                            access_route::Options::read(p)
                                .is_ok_and(|o| o.method != veyra_ssh::Method::Form)
                        }))
                    && tab.selected.as_ref() == self.book.entries.get(i)
                {
                    self.activate(Button::Submit);
                }
                return;
            }
            Edit => {
                let id = d.selected;
                if self.book.entries.get(id).is_some() {
                    return self.open_login(Some(id));
                }
            }
            Delete => {
                let id = d.selected;
                if self.book.entries.get(id).is_some()
                    && let Err(e) = self.manage(Button::Delete(id))
                {
                    dialog(self.hwnd, &e.to_string(), MB_ICONWARNING);
                }
            }
            RealTab(i) => {
                self.switch(i);
                if self.tabs[i].is_online() || self.tabs[i].embedded.is_some() {
                    self.show_desk(self.tabs[i].home())
                } else {
                    self.desk.go(Connect);
                    self.layout();
                    self.restore_focus()
                }
                return;
            }
            Close(i) => return self.close_at(i),
            CloseReal => return self.close_tab(),
            Inspect(i) => d.selected = i,
            Pin(i) | SetEnvironment(i, _) => {
                if let Some(p) = self.book.entries.get(i) {
                    let before = d.markers(i);
                    let mut after = before;
                    if let SetEnvironment(_, env) = a {
                        after.env = env;
                    } else {
                        after.pinned = !after.pinned;
                    }
                    if after != before {
                        self.changes.markers(p, before);
                        d.set_markers(i, after);
                        self.save_preferences();
                    }
                }
            }
            Fold(i) => d.toggle_folder(i),
            FoldAll(closed) => d.fold_all(closed),
            BulkFolder(i) => {
                let indices = d.folder_profiles(i);
                if !indices.is_empty() {
                    self.bulk_access(indices);
                }
            }
            NextHost(step) => d.scroll_hosts(step),
            Scope(i) => {
                d.scope = i;
                d.offset = 0
            }
            Sidebar if d.docked && d.page != Settings => d.dock_hosts = Some(d.sidebar() == 0.),
            Sidebar => d.collapse = !d.collapse,
            Inspectors => d.inspector = !d.inspector,
            DockFiles => self.toggle_dock(),
            FollowDir => self.toggle_follow(),
            DockSide(i) => d.dock_left = i == 0,
            DropArea(_) => {}
            Split => {
                self.toggle_split();
                return;
            }
            Zoom => d.zoom = !d.zoom,
            Clear => {
                self.send(vec![12]);
                return;
            }
            Copy => {
                let text = if d.page == Terminal {
                    Some(self.fields.text(0))
                } else {
                    self.book.entries.get(d.selected).map(|p| p.host.clone())
                };
                if let Some(s) = text {
                    let _ = copy(self.hwnd, &s);
                }
            }
            ToggleLaunchCount => {
                if welcome {
                    d.panel = Some(Panel::Welcome);
                    if d.first_launch {
                        d.count_launch = !d.count_launch;
                    }
                }
            }
            Language(mode) => {
                if welcome {
                    d.panel = Some(Panel::Welcome);
                }
                if veyra_i18n::select(mode).is_ok() {
                    for (row, profile) in d.saved.iter_mut().zip(&self.book.entries) {
                        row.city = profile.badge.country();
                    }
                    for tab in &mut self.tabs {
                        tab.assistant.clear_preview();
                    }
                } else {
                    dialog(self.hwnd, tr!("Не удалось сохранить язык."), MB_ICONWARNING);
                }
            }
            HostDetails => d.custom.details = !d.custom.details,
            SshOnly => d.custom.ssh_only = !d.custom.ssh_only,
            Style(i) => d.light = i == 1,
            Digest(cmd) => self.fleet_command(cmd),
            FleetHours(i) => {
                d.fleet.period = i;
                d.panel = Some(Panel::Fleet);
            }
            Config(i) => d.config = i,
            SidebarSize(i) => d.custom.sidebar = i,
            DockSize(i) => d.custom.dock = i,
            Assign(i, j) => d.custom.keys[i] = j,
            ResetKeys => d.custom.keys = settings::Custom::default().keys,
            Accent(i) => d.accent = i,
            ThemePreset(i) => {
                if let Some((accent, background)) = settings::preset(i) {
                    d.accent = accent;
                    d.background = background;
                    d.containers = containers::Containers::default();
                    self.canvas.clear_wallpaper();
                }
            }
            SurfaceColor(_)
            | SurfaceMode(_)
            | SurfaceTint(_)
            | SurfaceLight(_)
            | SurfaceTransparency(_)
            | SurfaceBlur(_)
            | SurfaceReset
            | SurfaceHex => d.set_containers(a),
            FontFace(_) | FontSpacing(_) | FontSize(_) | FontReset | AnsiPalette(_)
            | EditAnsiColor(_) | ClipboardMode(_) => self.typography_command(a, editing_font),
            BackTone(_) | BackArea(_) | BackLevel(_) | BackPick | BackReuse | BackRemove => {
                self.background_command(a)
            }
            Density(i) => d.compact = i == 1,
            Animations => d.motion = !d.motion,
            Reconnect => d.reconnect = !d.reconnect,
            KeepShell => d.tmux = !d.tmux,
            AutoGroup => d.auto_group = !d.auto_group,
            AutoCountry => {
                if d.auto_country {
                    d.auto_country = false;
                    d.countries.cancel();
                } else {
                    d.auto_country = crate::toolbox::approve(
                        self.hwnd,
                        tr!(
                            "Определять страну новых серверов?\n\nПри добавлении VeyShell отправит публичный IP-адрес сервера в api.country.is по HTTPS. Доменные имена, локальные адреса и данные входа не передаются. Флаг можно изменить вручную."
                        ),
                    );
                }
            }
            ToggleComputer | RemoteCopy(_) | RemotePaste | RemoteDrop(..) | Between(_)
            | PathEdit(_) | MakeDir(_) | NewFile(_) | ReadFile | EditRemote | ReviewRemote
            | ReopenDraft | CloseDraft | Rename | Permissions | MakeLink | Remove | Refresh(_)
            | PickEntry(..) | ClearPick | FileError => self.file_action(a),
            SaveEdit
                if editor
                    && matches!(
                        d.kind,
                        PathEdit(_) | MakeDir(_) | NewFile(_) | Rename | Permissions | MakeLink
                    ) =>
            {
                self.file_action(a)
            }
            Select(..) | Up(_) | Home(_) | Transfer | Swap | Pause(_) | Cancel(_) | ClearDone
            | Queue(_) => self.file_action(a),
            SearchHost => {
                if d.sidebar() == 0. && d.page != Servers && d.page != Processes {
                    d.go(Servers)
                }
                d.edit(SearchHost, vec![d.query.clone()])
            }
            SaveEdit if editor && d.kind == SearchHost => {
                d.query = d.edit[0].clone();
                d.offset = 0;
            }
            SaveEdit => {}
            Focus(i) => {
                if editor {
                    d.select_all = false;
                    d.edit_idx = i;
                    d.panel = Some(Panel::Editor)
                }
            }
            Disconnect => {
                self.activate(Button::Submit);
                return;
            }
        }
        if matches!(
            a,
            HostDetails
                | SshOnly
                | Style(_)
                | SidebarSize(_)
                | DockSize(_)
                | Assign(..)
                | ResetKeys
                | Accent(_)
                | ThemePreset(_)
                | SurfaceColor(_)
                | SurfaceMode(_)
                | SurfaceTint(_)
                | SurfaceLight(_)
                | SurfaceTransparency(_)
                | SurfaceBlur(_)
                | SurfaceReset
                | Density(_)
                | Animations
                | Reconnect
                | KeepShell
                | AutoGroup
                | AutoCountry
                | Sidebar
                | Inspectors
                | DockSide(_)
        ) {
            self.save_preferences();
        }
        if let Some(panel) = self.desk.panel
            && matches!(
                panel,
                Panel::Editor | Panel::Source | Panel::Toolbox | Panel::Access
            )
            && !matches!(a, Focus(_) | ExternalProtocol(_))
        {
            self.animate(Button::Ui(Show(panel)));
        }
        self.layout();
        focus(self.hwnd)
    }
    pub fn desk_input(&mut self, m: &MSG) -> bool {
        if m.hwnd != self.hwnd && m.message != WM_KEYDOWN {
            return false;
        }
        let (x, y) = (
            m.lParam.0 as i16 as f32 / self.scale,
            (m.lParam.0 >> 16) as i16 as f32 / self.scale,
        );
        let live = self.live_term();
        let d = &mut self.desk;
        let hit = d.hit(x, y);
        if matches!(m.message, WM_LBUTTONDOWN | WM_RBUTTONUP)
            && d.panel.is_none()
            && let Some(b) = self.tabs[self.current].browser.as_mut()
        {
            b.remote_focus = d.drop_area_at(x, y) == Some(1)
                || matches!(hit, Some(Up(1) | Home(1) | Refresh(1) | PathEdit(1)));
        }
        match m.message {
            WM_RBUTTONUP if matches!(d.panel, Some(Panel::FileMenu(..) | Panel::BookMenu(..))) => {
                self.desk_action(Dismiss);
            }
            WM_RBUTTONUP if d.down.is_none() && !self.selecting => {
                if let Some(node) = d.book_node(hit) {
                    d.hover = None;
                    self.desk_action(Show(Panel::BookMenu(node, x as u16, y as u16)));
                    self.redraw();
                    return true;
                }
                let Some(side) = d.drop_area_at(x, y) else {
                    return false;
                };
                if let Some(b) = self.tabs[self.current].browser.as_mut()
                    && b.target_context(side, hit)
                {
                    d.hover = None;
                    self.desk_action(Show(Panel::FileMenu(side, x as u16, y as u16)));
                }
            }
            WM_LBUTTONDOWN => {
                if !matches!(hit, Some(Inspect(_))) {
                    d.click = None;
                }
                d.drop_hover = None;
                if d.panel.is_some() && hit.is_none() {
                    self.desk_action(Dismiss);
                    return true;
                }
                if live && hit.is_none() {
                    return false;
                }
                d.down = hit;
                d.start_book_drag(hit, x, y);
                if hit == Some(Badge(badges::Pick::Search)) {
                    focus(self.hwnd);
                    d.badges.click(x, d.width);
                }
                unsafe {
                    SetCapture(self.hwnd);
                }
            }
            WM_LBUTTONUP => {
                if live && self.selecting {
                    return false;
                }
                let old = d.down.take();
                d.drop_hover = None;
                let book_drag = d.book_drag.is_some_and(|drag| drag.active());
                if !book_drag {
                    d.book_drag = None;
                }
                let dropped = d.drag_transfer(old, x, y);
                let export = d.export_row(old, x, y);
                let internal = match (old, hit) {
                    (
                        Some(Select(1, src) | PickEntry(1, src)),
                        Some(Select(1, dest) | PickEntry(1, dest)),
                    ) if src != dest && d.drop_area_at(x, y) == Some(1) => {
                        Some(RemoteDrop(src, dest, pressed(VK_CONTROL)))
                    }
                    _ => None,
                };
                unsafe {
                    if (book_drag || dropped.is_some() || export.is_some() || internal.is_some())
                        && GetCapture() != self.hwnd
                    {
                        d.book_drag = None;
                        self.redraw();
                        return true;
                    }
                    let _ = ReleaseCapture();
                }
                if book_drag {
                    d.click = None;
                    self.finish_book_drag(x, y);
                } else if let Some(action) = internal {
                    self.desk_action(action);
                } else if let Some(row) = export {
                    self.export_file(row, m.lParam);
                } else if let Some(pick) = dropped
                    && let Some(b) = &mut self.tabs[self.current].browser
                {
                    b.files.select_drag(pick.0, pick.1);
                    self.desk_action(Transfer);
                } else if let Some(a) = hit
                    && old == hit
                {
                    let a = if let Inspect(index) = a {
                        let click = Click {
                            index,
                            time: m.time,
                            x: m.pt.x,
                            y: m.pt.y,
                        };
                        let double = d.click.take().is_some_and(|first| unsafe {
                            click.follows(
                                first,
                                GetDoubleClickTime(),
                                GetSystemMetrics(SM_CXDOUBLECLK) / 2,
                                GetSystemMetrics(SM_CYDOUBLECLK) / 2,
                            )
                        });
                        if double {
                            QuickLogin(index)
                        } else {
                            d.click = Some(click);
                            a
                        }
                    } else {
                        a
                    };
                    const MK_SHIFT: usize = 4;
                    const MK_CONTROL: usize = 8;
                    if let Select(side @ 0..=1, row) | PickEntry(side, row) = a
                        && d.panel.is_none()
                        && (d.page == Sftp || (d.page == Terminal && d.docked))
                        && m.wParam.0 & (MK_SHIFT | MK_CONTROL) != 0
                        && let Some(browser) = &mut self.tabs[self.current].browser
                    {
                        if let Err(e) = browser.files.choose(
                            side,
                            row,
                            m.wParam.0 & MK_CONTROL != 0,
                            m.wParam.0 & MK_SHIFT != 0,
                        ) {
                            browser.error = e.into();
                        }
                    } else {
                        self.desk_action(a)
                    }
                }
                if self.desk.docked {
                    self.sync_follow();
                }
            }
            WM_MOUSEMOVE => {
                if d.book_drag.is_some() {
                    if unsafe { GetCapture() } != self.hwnd {
                        d.book_drag = None;
                        d.down = None;
                        self.redraw();
                        return true;
                    } else if m.wParam.0 & 1 != 0 && d.track_book_drag(x, y) {
                        d.hover = None;
                        self.redraw();
                        return true;
                    }
                }
                if d.panel == Some(Panel::Badges) {
                    let cursor = if hit == Some(Badge(badges::Pick::Search)) {
                        IDC_IBEAM
                    } else {
                        IDC_ARROW
                    };
                    unsafe {
                        SetCursor(LoadCursorW(None, cursor).ok());
                    }
                }
                if live && self.selecting {
                    return false;
                }
                let target = d.drag_transfer(d.down, x, y).map(|(i, _)| 1 - i);
                if matches!(d.down, Some(Select(1, _) | PickEntry(1, _)))
                    && unsafe { GetCapture() } == self.hwnd
                {
                    if d.export_row(d.down, x, y).is_some() {
                        Self::export_cursor(self.hwnd, m.lParam);
                    } else {
                        unsafe {
                            SetCursor(LoadCursorW(None, IDC_ARROW).ok());
                        }
                    }
                }
                let changed = d.drop_hover != target;
                d.drop_hover = target;
                if d.hover == hit && !changed {
                    return true;
                }
                d.hover = hit
            }
            WM_MOUSEWHEEL => {
                let step = if (m.wParam.0 >> 16) as i16 > 0 { -1 } else { 1 };
                if d.book_drag.is_some_and(|drag| drag.active()) {
                    d.scroll_hosts(step as i32);
                    self.redraw();
                    return true;
                }
                if live {
                    if let Some(area) = d.dock_rect() {
                        let mut pt = windows::Win32::Foundation::POINT {
                            x: m.lParam.0 as i16 as i32,
                            y: (m.lParam.0 >> 16) as i16 as i32,
                        };
                        unsafe {
                            let _ =
                                windows::Win32::Graphics::Gdi::ScreenToClient(self.hwnd, &mut pt);
                        }
                        let (x, y) = (pt.x as f32 / self.scale, pt.y as f32 / self.scale);
                        if area.contains(x, y) {
                            if let Some(i) = d.drop_area_at(x, y)
                                && let Some(b) = &mut self.tabs[self.current].browser
                            {
                                b.scroll((i == 1) ^ b.files.reverse, step);
                                self.redraw();
                            }
                            return true;
                        }
                    }
                    return false;
                }
                if d.panel == Some(Panel::Events) {
                    self.desk_action(Journal(journal::Command::Scroll(step * 3)));
                    self.redraw();
                    return true;
                }
                if d.panel == Some(Panel::Fleet) {
                    self.desk_action(Digest(fleet::Command::Scroll(step as i32 * 3)));
                    return true;
                }
                if d.panel == Some(Panel::Migration) {
                    self.desk_action(Migrate(migration::Action::Scroll(step * 3)));
                    self.redraw();
                    return true;
                }
                if d.panel == Some(Panel::SshRoute) {
                    self.desk_action(SshRoute(access_route::Action::Page(step)));
                    self.redraw();
                    return true;
                }
                if d.panel == Some(Panel::Badges) {
                    self.desk_action(Badge(badges::Pick::Page(step)));
                    self.redraw();
                    return true;
                }
                if d.panel.is_some() {
                    return true;
                }
                if d.page == Snippets {
                    self.desk_action(Snippet(crate::snippets::Action::Step(step)))
                } else if d.page == Agent {
                    self.desk_action(Ask(assistant::Action::Scroll(step as i32)))
                } else if d.page == Processes {
                    self.desk_action(Chart(ChartAction::Scroll(step)))
                } else if matches!(d.page, Docker | Services | Logs) {
                    self.desk_action(Watch(Op::Scroll(step)))
                } else if d.page == Sftp {
                    let mut pt = windows::Win32::Foundation::POINT {
                        x: m.lParam.0 as i16 as i32,
                        y: (m.lParam.0 >> 16) as i16 as i32,
                    };
                    unsafe {
                        let _ = windows::Win32::Graphics::Gdi::ScreenToClient(self.hwnd, &mut pt);
                    }
                    let body = d.body();
                    if let Some(f) = &mut self.tabs[self.current].browser {
                        let right = pt.x as f32 / self.scale > body.x + body.w * 0.5;
                        if let Some(state) = f.direct.as_mut() {
                            state.scroll(right, step);
                        } else {
                            f.scroll(right, step);
                        }
                    }
                } else if d.panel.is_none() {
                    self.desk_action(NextHost(step as i32))
                }
            }
            WM_KEYDOWN => {
                d.click = None;
                let k = VIRTUAL_KEY(m.wParam.0 as u16);
                if k == VK_ESCAPE
                    && (d.book_drag.is_some()
                        || matches!(d.down, Some(Select(0..=1, _) | PickEntry(..))))
                {
                    d.book_drag = None;
                    d.down = None;
                    d.drop_hover = None;
                    unsafe {
                        if GetCapture() == self.hwnd {
                            let _ = ReleaseCapture();
                        }
                    }
                    if self.desk.docked {
                        self.sync_follow();
                    }
                    self.redraw();
                    return true;
                }
                let ctrl = pressed(VK_CONTROL);
                let editor = d.panel == Some(Panel::Editor);
                if d.panel.is_none() {
                    if ctrl && !pressed(VK_MENU) && m.hwnd == self.hwnd && d.page != Connect {
                        if k == VK_OEM_COMMA && !pressed(VK_SHIFT) {
                            self.desk_action(Go(Settings));
                            return true;
                        }
                        if pressed(VK_SHIFT)
                            && (VK_1.0..=VK_6.0).contains(&k.0)
                            && let Some(a) = d.custom.shortcut((k.0 - VK_1.0) as usize)
                        {
                            if m.lParam.0 & (1 << 30) == 0 {
                                self.desk_action(a);
                            }
                            return true;
                        }
                    }
                    if ctrl
                        && !pressed(VK_SHIFT)
                        && !pressed(VK_MENU)
                        && m.hwnd == self.hwnd
                        && (d.page == Sftp || d.docked)
                        && let Some(b) = &self.tabs[self.current].browser
                        && b.direct.is_none()
                        && (d.page == Sftp || b.remote_focus)
                        && let Some(action) = match k {
                            VK_C | VK_X if b.files.pick.as_ref().is_some_and(|p| p.side == 1) => {
                                Some(RemoteCopy(k == VK_X))
                            }
                            VK_V if b.can_paste() => Some(RemotePaste),
                            _ => None,
                        }
                    {
                        if m.lParam.0 & (1 << 30) == 0 {
                            self.desk_action(action);
                        }
                        return true;
                    }
                    if live
                        && self.tabs[self.current].has_terminal()
                        && ctrl
                        && pressed(VK_SHIFT)
                        && k == VK_F
                    {
                        if m.lParam.0 & (1 << 30) == 0 {
                            self.desk_action(DockFiles);
                        }
                        return true;
                    }
                    if ctrl && pressed(VK_SHIFT) && k == VK_M {
                        self.desk_action(Ops(crate::toolbox::Action::Open));
                        return true;
                    }
                    let shortcut = match d.page {
                        Sftp if k == VK_ESCAPE
                            && self.tabs[self.current]
                                .browser
                                .as_ref()
                                .is_some_and(|b| b.direct.is_some()) =>
                        {
                            self.tabs[self.current]
                                .browser
                                .as_ref()
                                .and_then(|b| b.direct.as_ref())
                                .map(|s| s.escape())
                        }
                        Sftp if k == VK_ESCAPE
                            && self.tabs[self.current]
                                .browser
                                .as_ref()
                                .is_some_and(|b| b.files.pick.is_some()) =>
                        {
                            Some(ClearPick)
                        }
                        Servers if k == VK_F9 => {
                            Some(Journal(journal::Command::Profile(d.selected)))
                        }
                        Overview | History if k == VK_F9 => {
                            Some(Journal(journal::Command::Current))
                        }
                        Servers if ctrl && k == VK_Z && m.lParam.0 & (1 << 30) == 0 => {
                            Some(UndoLabels)
                        }
                        Servers if k == VK_F3 => Some(OpenRoles(d.selected)),
                        Overview if k == VK_F3 => Some(SessionRoles),
                        Servers if k == VK_F6 => Some(Show(Panel::Sort)),
                        Servers if k == VK_F8 => {
                            Some(SshRoute(access_route::Action::Open(d.selected)))
                        }
                        Servers if k == VK_F7 => Some(Hardware(d.selected)),
                        Overview if !ctrl && self.tabs[self.current].has_terminal() => {
                            let trends = &self.tabs[self.current].monitor.trends;
                            if k == VK_SPACE && trends.comparing() {
                                Some(Watch(Op::Group))
                            } else {
                                trends.overview_key(k).map(Chart)
                            }
                        }
                        Snippets => crate::snippets::shortcut(k, ctrl).map(Snippet),
                        Agent => agent_shortcut(k, ctrl).map(Ask),
                        _ => None,
                    };
                    if let Some(action) = shortcut {
                        if matches!(
                            action,
                            Ask(assistant::Action::Send)
                                | Watch(Op::Group)
                                | Chart(ChartAction::Analytics | ChartAction::Servers(_))
                        ) && m.lParam.0 & (1 << 30) != 0
                        {
                            return true;
                        }
                        self.desk_action(action);
                        self.redraw();
                        return true;
                    }
                }
                match k {
                    VK_SPACE
                        if d.panel == Some(Panel::Welcome)
                            && d.first_launch
                            && d.height >= 472. =>
                    {
                        if m.lParam.0 & (1 << 30) == 0 {
                            self.desk_action(ToggleLaunchCount);
                        }
                    }
                    VK_RETURN if d.panel == Some(Panel::Welcome) => self.desk_action(Login),
                    VK_I if ctrl && d.panel == Some(Panel::Welcome) => self.desk_action(Import),
                    VK_ESCAPE if d.panel.is_some() => self.desk_action(Dismiss),
                    _ if d.panel == Some(Panel::Containers) => {
                        if k == VK_RETURN {
                            if let Some(value) =
                                d.color_entry.as_deref().and_then(containers::parse_hex)
                            {
                                self.desk_action(SurfaceColor(value as usize));
                            } else if d.color_entry.is_none() {
                                self.desk_action(Dismiss);
                            }
                        } else if ctrl && k == VK_V {
                            if let Some(value) =
                                paste(self.hwnd).as_deref().and_then(containers::parse_hex)
                            {
                                d.color_entry = Some(format!("{value:06X}"));
                                self.redraw();
                            }
                        } else if ctrl && k == VK_A {
                            d.color_entry = Some(String::new());
                            self.redraw();
                        } else {
                            return false;
                        }
                        return true;
                    }
                    _ if d.panel == Some(Panel::Fleet) => match k {
                        VK_TAB => self.desk_action(Digest(fleet::Command::Answer)),
                        VK_PRIOR | VK_NEXT => {
                            self.desk_action(Digest(fleet::Command::Scroll(if k == VK_PRIOR {
                                -7
                            } else {
                                7
                            })))
                        }
                        VK_UP | VK_DOWN => {
                            self.desk_action(Digest(fleet::Command::Scroll(if k == VK_UP {
                                -1
                            } else {
                                1
                            })))
                        }
                        VK_A if ctrl => self.desk_action(Digest(fleet::Command::All(true))),
                        VK_BACK => self.desk_action(Digest(fleet::Command::Type('\x08'))),
                        _ => return false,
                    },
                    _ if d.panel == Some(Panel::SshRoute) => {
                        use access_route::Action as S;
                        let a = match k {
                            VK_RETURN => S::Save,
                            VK_1 | VK_2 | VK_3 => S::Choose((k.0 - VK_1.0) as usize),
                            VK_4 | VK_5 | VK_6 | VK_7 => S::Use((k.0 - VK_4.0) as usize),
                            VK_NEXT => S::Page(1),
                            VK_PRIOR => S::Page(-1),
                            VK_DELETE => S::Direct,
                            VK_S => S::Proxy(veyra_ssh::ProxyKind::Socks5),
                            VK_H => S::Proxy(veyra_ssh::ProxyKind::Http),
                            VK_F if ctrl => S::Find,
                            _ => return true,
                        };
                        self.desk_action(SshRoute(a));
                    }
                    _ if matches!(d.panel, Some(Panel::Archive | Panel::Events)) => {
                        if let Some(cmd) = self.alerts.key(k, d.panel == Some(Panel::Archive)) {
                            self.desk_action(Journal(cmd));
                        }
                        return true;
                    }
                    VK_NEXT | VK_PRIOR if d.panel == Some(Panel::Migration) => {
                        self.desk_action(Migrate(migration::Action::Scroll(if k == VK_NEXT {
                            5
                        } else {
                            -5
                        })))
                    }
                    _ if d.panel == Some(Panel::Migration) => return true,
                    _ if d.panel == Some(Panel::Sort) => {
                        if (VK_1.0..=VK_5.0).contains(&k.0) {
                            self.desk_action(SortBy(folders::Sort::pick(
                                (k.0 - VK_1.0) as usize,
                                pressed(VK_SHIFT),
                            )));
                        }
                    }
                    VK_RETURN if d.panel == Some(Panel::Badges) => {
                        self.desk_action(Badge(badges::Pick::Enter))
                    }
                    VK_NEXT | VK_PRIOR if d.panel == Some(Panel::Badges) => self
                        .desk_action(Badge(badges::Pick::Page(if k == VK_NEXT { 1 } else { -1 }))),
                    _ if d.panel == Some(Panel::Badges) => {
                        if !d.badges.key(k, ctrl, self.hwnd) {
                            return false;
                        }
                    }
                    VK_LEFT | VK_RIGHT
                        if ctrl
                            && d.page == Servers
                            && d.panel.is_none()
                            && d.query.trim().is_empty() =>
                    {
                        self.desk_action(FoldAll(k == VK_LEFT));
                    }
                    VK_HOME | VK_END | VK_PRIOR | VK_NEXT
                        if d.page == Servers && d.panel.is_none() =>
                    {
                        let step = match k {
                            VK_HOME => i32::MIN,
                            VK_END => i32::MAX,
                            VK_PRIOR => -5,
                            _ => 5,
                        };
                        self.desk_action(NextHost(step));
                    }
                    VK_F2 if d.page == Servers && d.panel.is_none() => {
                        let index = d.selected;
                        self.desk_action(RenameProfile(index))
                    }
                    VK_F4 if d.page == Servers && d.panel.is_none() => {
                        let index = d.selected;
                        self.desk_action(Badge(badges::Pick::Open(index)))
                    }
                    VK_LEFT | VK_RIGHT | VK_HOME | VK_END | VK_DELETE
                        if editor && d.deck_editor() =>
                    {
                        let line = &mut d.edit[0];
                        match k {
                            VK_HOME => d.caret = 0,
                            VK_END => d.caret = line.len(),
                            VK_LEFT => {
                                d.caret = line.floor_char_boundary(d.caret.saturating_sub(1))
                            }
                            VK_RIGHT => d.caret = line.ceil_char_boundary(d.caret + 1),
                            VK_DELETE if d.select_all => {
                                line.zeroize();
                                d.caret = 0;
                            }
                            VK_DELETE if d.caret < line.len() => {
                                line.remove(d.caret);
                            }
                            _ => {}
                        }
                        d.select_all = false;
                    }
                    VK_1 | VK_2 | VK_3 | VK_4
                        if ctrl && editor && matches!(d.kind, ExternalProtocol(_)) =>
                    {
                        self.desk_action(ExternalProtocol((k.0 - VK_1.0) as usize));
                    }
                    VK_TAB if editor => {
                        d.select_all = false;
                        d.edit_idx = (d.edit_idx + 1) % d.edit.len()
                    }
                    VK_RETURN if editor => self.desk_action(SaveEdit),
                    VK_F if ctrl && d.panel.is_none() && d.page == Processes => {
                        self.desk_action(Chart(ChartAction::Filter))
                    }
                    VK_F if ctrl
                        && d.panel.is_none()
                        && matches!(d.page, Docker | Services | Logs) =>
                    {
                        self.desk_action(Watch(Op::Filter))
                    }
                    VK_F5
                        if d.panel.is_none()
                            && matches!(
                                d.page,
                                Overview | History | Processes | Docker | Services | Logs
                            ) =>
                    {
                        self.desk_action(Watch(Op::Refresh))
                    }
                    VK_F if ctrl && d.page == Servers && d.panel.is_none() => {
                        self.desk_action(SearchHost)
                    }
                    VK_F5 if d.page == Sftp && d.panel.is_none() => {
                        self.desk_action(Refresh(0));
                        self.desk_action(Refresh(1));
                    }
                    VK_DELETE if d.page == Sftp && d.panel.is_none() => self.desk_action(Remove),
                    VK_F7 if d.page == Sftp && d.panel.is_none() => self.desk_action(MakeLink),
                    VK_F4 if d.page == Sftp && d.panel.is_none() => self.desk_action(Permissions),
                    VK_F2 if d.page == Sftp && d.panel.is_none() => self.desk_action(Rename),
                    VK_A if ctrl && editor => d.select_all = true,
                    VK_C if ctrl && editor && d.api_secret(d.edit_idx) => {}
                    VK_C if ctrl && editor && d.select_all => {
                        let _ = copy(self.hwnd, &d.edit[d.edit_idx]);
                    }
                    VK_DELETE if editor && d.select_all => {
                        d.edit[d.edit_idx].zeroize();
                        d.select_all = false;
                    }
                    VK_TAB if ctrl && d.panel.is_none() => {
                        self.cycle_tab(pressed(VK_SHIFT));
                    }
                    VK_K if ctrl && d.panel.is_none() => self.desk_action(Show(Panel::Search)),
                    VK_V if ctrl && editor => {
                        if let Some(mut s) = paste(self.hwnd) {
                            match d.proxy_paste(&s) {
                                Ok(false) => {}
                                result => {
                                    s.zeroize();
                                    if let Err(e) = result {
                                        dialog(self.hwnd, &e, MB_ICONWARNING);
                                    }
                                    self.redraw();
                                    return true;
                                }
                            }
                            if d.kind == SharedPassword
                                && (s.chars().any(char::is_control) || s.len() > 4096)
                            {
                                s.zeroize();
                                dialog(
                                    self.hwnd,
                                    tr!(
                                        "Пароль содержит перенос строки, управляющий символ или слишком длинный текст."
                                    ),
                                    MB_ICONWARNING,
                                );
                                return true;
                            }
                            if matches!(
                                d.kind,
                                RenameProfile(_)
                                    | FillLogins
                                    | Role(_)
                                    | Arrange(_)
                                    | McpSite
                                    | ExternalProtocol(_)
                            ) && s.chars().any(char::is_control)
                            {
                                s.zeroize();
                                dialog(
                                    self.hwnd,
                                    tr!("Введите значение в одну строку без управляющих знаков."),
                                    MB_ICONWARNING,
                                );
                                self.redraw();
                                return true;
                            }
                            if (matches!(d.kind, Snippet(_)) && !crate::snippets::safe_line(&s))
                                || (matches!(
                                    d.kind,
                                    Ask(assistant::Action::EditCommand)
                                        | Ops(crate::toolbox::Action::Compose
                                            | crate::toolbox::Action::Change(..))
                                ) && veyra_ssh::monitor::shell::Command::parse(&s).is_err())
                            {
                                s.zeroize();
                                dialog(
                                    self.hwnd,
                                    tr!("Нужна одна строка до 512 байт без управляющих символов."),
                                    MB_ICONWARNING,
                                );
                                self.redraw();
                                return true;
                            }
                            if d.deck_editor() {
                                let line = &mut d.edit[0];
                                let room = if d.select_all {
                                    512
                                } else {
                                    512usize.saturating_sub(line.chars().count())
                                };
                                if s.chars().any(char::is_control) || s.chars().count() > room {
                                    dialog(
                                        self.hwnd,
                                        tr!("Вставьте одну строку. Лимит поля 512 знаков."),
                                        MB_ICONWARNING,
                                    );
                                } else {
                                    if d.select_all {
                                        line.zeroize();
                                        d.caret = 0;
                                        d.select_all = false;
                                    }
                                    line.insert_str(d.caret, &s);
                                    d.caret += s.len();
                                }
                                s.zeroize();
                                self.redraw();
                                return true;
                            }
                            let field = &mut d.edit[d.edit_idx];
                            if d.select_all {
                                field.zeroize();
                                d.select_all = false;
                            }
                            field.extend(
                                s.chars()
                                    .filter(|ch| !ch.is_control())
                                    .take(4096usize.saturating_sub(field.chars().count())),
                            );
                            s.zeroize();
                        }
                    }
                    VK_F1 | VK_F11
                        if live
                            && self.tabs[self.current].term.alternate()
                            && !(ctrl && pressed(VK_SHIFT)) =>
                    {
                        return false;
                    }
                    VK_F11 if d.page == Terminal => self.desk_action(Zoom),
                    VK_ESCAPE if d.zoom && !live => self.desk_action(Zoom),
                    VK_F1 => self.desk_action(Show(Panel::Help)),
                    VK_T if ctrl && pressed(VK_SHIFT) => self.desk_action(Login),
                    VK_S if ctrl && pressed(VK_SHIFT) && d.page == Terminal => {
                        self.desk_action(Split)
                    }
                    _ if live => return false,
                    _ if editor => {
                        return false;
                    }
                    _ => {}
                }
            }
            WM_CHAR => {
                if d.panel == Some(Panel::Containers) {
                    if let Some(s) = &mut d.color_entry
                        && let Some(ch) = char::from_u32(m.wParam.0 as u32)
                    {
                        if ch == '\x08' {
                            s.pop();
                        } else if ch.is_ascii_hexdigit() && s.len() < 6 {
                            s.push(ch.to_ascii_uppercase());
                        }
                        self.redraw();
                    }
                    return true;
                }
                if d.panel == Some(Panel::Fleet) {
                    if let Some(ch) = char::from_u32(m.wParam.0 as u32)
                        && !ch.is_control()
                    {
                        self.desk_action(Digest(fleet::Command::Type(ch)));
                    }
                    return true;
                }
                if live {
                    return false;
                }
                if d.panel == Some(Panel::Editor) && d.deck_editor() {
                    let line = &mut d.edit[0];
                    let code = m.wParam.0;
                    if d.select_all && (code >= 32 || code == 8) {
                        line.zeroize();
                        d.caret = 0;
                        d.select_all = false;
                    }
                    if code == 8 {
                        self.high_surrogate = None;
                        if d.caret > 0 {
                            d.caret = line.floor_char_boundary(d.caret - 1);
                            line.remove(d.caret);
                        }
                    } else if let Some(c) =
                        crate::input::decode_char(&mut self.high_surrogate, code as u16)
                        && !c.is_control()
                        && line.chars().count() < 512
                    {
                        line.insert(d.caret, c);
                        d.caret += c.len_utf8();
                    }
                    self.redraw();
                    return true;
                }
                if d.panel == Some(Panel::Badges) {
                    d.badges
                        .character(&mut self.high_surrogate, m.wParam.0 as u16);
                    self.redraw();
                    return true;
                }
                let s = if d.panel == Some(Panel::Editor) {
                    if d.select_all && (m.wParam.0 >= 32 || m.wParam.0 == 8) {
                        d.edit[d.edit_idx].zeroize();
                        d.select_all = false;
                    }
                    &mut d.edit[d.edit_idx]
                } else {
                    return true;
                };
                if m.wParam.0 == 8 {
                    self.high_surrogate = None;
                    s.pop();
                } else if let Some(c) =
                    crate::input::decode_char(&mut self.high_surrogate, m.wParam.0 as u16)
                    && !c.is_control()
                    && s.len() < 4096
                {
                    s.push(c)
                }
            }
            _ => return false,
        }
        self.redraw();
        true
    }
}
