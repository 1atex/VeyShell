pub(crate) mod access_route;
mod actions;
mod ai_key;
pub(super) mod assistant;
mod context;
mod follow;
pub(crate) mod journal;
mod monitor;
mod overview;
mod snippets;
pub use monitor::{Monitor, Op};
use overview::ChartAction;
pub(crate) mod background;
mod badges;
pub(crate) mod bulk;
mod projects;
mod routes;
pub use routes::{RouteAction, Routes};
mod arrange;
pub(crate) mod changes;
mod components;
mod containers;
mod upload;
pub(crate) use components::{Palette, mix};
mod connect;
mod dock;
mod external;
mod files;
mod folders;
mod hardware;
mod marks;
mod remote;
pub use remote::Browser;
mod fleet;
mod maintenance;
pub(crate) mod migration;
mod operations;
mod overlay;
mod preferences;
mod rename;
pub(crate) mod roles;
mod settings;
mod shell;
pub(crate) mod sync;
pub(crate) mod tab_strip;
mod terminal;
pub(crate) mod transcript;
mod typography;

use crate::{
    layout::{Button, Layout},
    workspace::Workspace,
};
use Act::*;
use Page::*;
use components::*;
use files::Files;
use std::cell::RefCell;
use veyra_ui::{Canvas, Font, Rect, rect, tone::*};

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Page {
    #[default]
    Terminal,
    Servers,
    Overview,
    Projects,
    Agent,
    Processes,
    Docker,
    Services,
    Logs,
    Sftp,
    Tunnels,
    History,
    Snippets,
    Settings,
    Connect,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Panel {
    Fleet,
    KeyPicker(usize),
    Background,
    Containers,
    Typography,
    Maintenance,
    Sync,
    Welcome,
    SshRoute,
    FileMenu(usize, u16, u16),
    BookMenu(arrange::Node, u16, u16),
    UploadAccess(arrange::Node),
    Sort,
    Badges,
    Toolbox,
    Roles,
    Create,
    Tools,
    More,
    Search,
    Events,
    Archive,
    Help,
    Pick,
    Alert,
    Source,
    Migration,
    Access,
    Editor,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Act {
    Digest(fleet::Command),
    FleetHours(usize),
    Config(usize),
    SidebarSize(usize),
    DockSize(usize),
    Assign(usize, usize),
    ResetKeys,

    Cloud(sync::Command),
    BackupBook,
    RestoreBook,
    CheckRelease,
    LocalRelease,
    StartupRelease,
    ToggleLaunchCount,
    SshRoute(access_route::Action),
    SortBy(folders::Sort),
    Arrange(arrange::Action),
    Hardware(usize),
    OpenRoles(usize),
    SessionRoles,
    Role(roles::Action),
    Badge(badges::Pick),
    Go(Page),
    Watch(Op),
    Journal(journal::Command),
    Chart(ChartAction),
    Show(Panel),
    Dismiss,
    Surface,
    Login,
    External(Option<usize>),
    ExternalProtocol(usize),
    Load(usize),
    QuickLogin(usize),
    Inspect(usize),
    Pin(usize),
    SetEnvironment(usize, Option<marks::Environment>),
    Fold(usize),
    FoldAll(bool),
    BulkFolder(usize),
    BulkAccess,
    SharedPassword,
    AiSettings,
    CopyGroupMcp(usize),
    RevokeGroupMcp(usize),
    CopyMcp(usize),
    SetUpload(arrange::Node, upload::Level),
    RevokeMcp(usize),
    McpSite,
    PickSite(usize),
    SiteToml,
    SiteJson,
    RevokeSite,
    Privacy,
    SaveAiKey,
    ForgetAiKey,
    CsvPasswords,
    PasswordTemplate,
    LinkKey,
    FillLogins,
    Scope(usize),
    RealTab(usize),
    Close(usize),
    Sidebar,
    Inspectors,
    DockFiles,
    FollowDir,
    DockSide(usize),
    DropArea(usize),
    ToggleComputer,
    RemoteCopy(bool),
    RemotePaste,
    RemoteDrop(usize, usize, bool),
    Split,
    Zoom,
    Clear,
    Copy,
    SshOnly,
    Language(usize),
    HostDetails,
    Accent(usize),
    ThemePreset(usize),
    SurfaceMode(usize),
    SurfaceTint(usize),
    SurfaceLight(usize),
    SurfaceTransparency(usize),
    SurfaceBlur(usize),
    ReadNotice,
    SurfaceColor(usize),
    SurfaceReset,
    SurfaceHex,
    FontFace(usize),
    FontSpacing(usize),
    AnsiPalette(usize),
    EditAnsiColor(usize),
    ClipboardMode(usize),
    FontSize(i8),
    FontReset,
    BackTone(usize),
    BackArea(usize),
    BackLevel(usize),
    BackPick,
    BackReuse,
    BackRemove,
    Density(usize),
    Animations,
    Reconnect,
    KeepShell,
    AutoGroup,
    AutoCountry,
    Ops(crate::toolbox::Action),
    Select(usize, usize),
    Up(usize),
    Home(usize),
    Swap,
    OpenSftp(usize),
    Refresh(usize),
    Between(remote::DirectAction),
    PathEdit(usize),
    MakeDir(usize),
    NewFile(usize),
    ReadFile,
    EditRemote,
    ReviewRemote,
    ReopenDraft,
    CloseDraft,
    Rename,
    Permissions,
    MakeLink,
    Remove,
    PickEntry(usize, usize),
    ClearPick,
    FileError,
    Transfer,
    Pause(usize),
    Cancel(usize),
    ClearDone,
    Queue(usize),
    Style(usize),
    Ask(assistant::Action),
    Snippet(crate::snippets::Action),
    Import,
    CloseReal,
    Disconnect,
    Focus(usize),
    SearchHost,
    Edit,
    Viewer,
    ViewerList,
    ViewerReset,
    UndoLabels,
    RestoreTab,
    RenameProfile(usize),
    SaveEdit,
    NextHost(i32),
    Delete,
    Migrate(migration::Action),
    Route(RouteAction),
    Project(crate::projects::Action),
}
#[derive(Clone)]
pub struct HostInfo {
    hardware: Option<hardware::Spec>,
    badge: crate::profiles::badge::Badge,
    name: String,
    ip: String,
    group: String,
    user: String,
    port: u16,
    city: &'static str,
    icon: &'static str,
    online: bool,
}
static RAIL: veyra_i18n::Pair<[(Page, &str, &str); 8]> = veyra_i18n::pair!([
    (Servers, "dns", "Серверы"),
    (Overview, "space_dashboard", "Обзор"),
    (Terminal, "terminal", "Терминал"),
    (Sftp, "folder_open", "Файлы"),
    (Tunnels, "conversion_path", "Туннели"),
    (History, "history", "История"),
    (Snippets, "code_blocks", "Сниппеты"),
    (Settings, "settings", "Настройки"),
]);
static SECTIONS: veyra_i18n::Pair<[(Page, &str, &str); 5]> = veyra_i18n::pair!([
    (Overview, "space_dashboard", "Обзор"),
    (Processes, "memory", "Процессы"),
    (Docker, "deployed_code", "Контейнеры"),
    (Services, "settings_applications", "Службы"),
    (Logs, "article", "Логи"),
]);
pub struct Desk {
    vault: sync::View,
    startup_updates: bool,
    first_launch: bool,
    count_launch: bool,
    ssh_route: Option<Box<access_route::Editor>>,
    badges: badges::Picker,
    countries: badges::Countries,
    pub page: Page,
    pub panel: Option<Panel>,
    saved: Vec<HostInfo>,
    directory: folders::Directory,
    sort: folders::Sort,
    host_order: Vec<String>,
    book_drag: Option<arrange::Drag>,
    strip: tab_strip::Strip,
    click: Option<actions::Click>,
    hardware_path: Option<std::path::PathBuf>,
    pub selected: usize,
    server_mcp: bool,
    upload_access: crate::auth::mcp::UploadPolicy,
    scope: usize,
    pins: std::collections::BTreeSet<usize>,
    environments: std::collections::BTreeMap<usize, marks::Environment>,
    folded: std::collections::BTreeSet<String>,
    offset: usize,
    collapse: bool,
    inspector: bool,
    dock_left: bool,
    docked: bool,
    dock_hosts: Option<bool>,
    drop_hover: Option<usize>,
    zoom: bool,
    pub light: bool,
    accent: usize,
    fleet: Box<fleet::State>,
    config: usize,
    custom: settings::Custom,
    pub(crate) background: background::Background,
    pub(crate) metrics: crate::layout::Cell,
    typography: typography::Typography,
    has_photo: bool,
    wallpaper_edge: u32,
    wallpaper_seed: Option<u32>,
    containers: containers::Containers,
    color_entry: Option<String>,
    compact: bool,
    pub motion: bool,
    pub reconnect: bool,
    pub tmux: bool,
    pub auto_group: bool,
    pub auto_country: bool,
    pub notifications: journal::Settings,
    pub query: String,
    edit: Vec<String>,
    saved_api: Option<String>,
    edit_idx: usize,
    caret: usize,
    select_all: bool,
    kind: Act,
    notice: String,
    pub hover: Option<Act>,
    pub down: Option<Act>,
    pub hits: RefCell<Vec<(Rect, Act)>>,
    pub width: f32,
    pub height: f32,
}
impl Desk {
    pub fn new() -> Self {
        Self {
            page: Servers,
            vault: Default::default(),
            startup_updates: maintenance::startup_enabled(),
            first_launch: false,
            count_launch: true,
            badges: Default::default(),
            countries: Default::default(),
            panel: None,
            saved: vec![],
            directory: Default::default(),
            sort: Default::default(),
            host_order: vec![],
            book_drag: None,
            strip: Default::default(),
            click: None,
            hardware_path: None,
            selected: 0,
            server_mcp: false,
            upload_access: Default::default(),
            scope: 0,
            pins: Default::default(),
            environments: Default::default(),
            folded: Default::default(),
            offset: 0,
            collapse: false,
            inspector: false,
            dock_left: false,
            docked: false,
            dock_hosts: None,
            drop_hover: None,
            zoom: false,
            light: false,
            accent: 0,
            fleet: Default::default(),
            config: 0,
            custom: Default::default(),
            background: Default::default(),
            metrics: Default::default(),
            typography: Default::default(),
            has_photo: false,
            wallpaper_edge: 0,
            wallpaper_seed: None,
            containers: containers::Containers::default(),
            color_entry: None,
            compact: false,
            motion: true,
            reconnect: true,
            tmux: false,
            auto_group: false,
            auto_country: false,
            notifications: Default::default(),
            query: String::new(),
            ssh_route: None,
            edit: vec![],
            saved_api: None,
            edit_idx: 0,
            caret: 0,
            select_all: false,
            kind: SearchHost,
            notice: String::new(),
            hover: None,
            down: None,
            hits: RefCell::default(),
            width: 1144.,
            height: 715.,
        }
    }
    pub fn sync_profiles(&mut self, book: &crate::profiles::Book) {
        self.click = None;
        let initial = self.saved.is_empty();
        self.remap_markers(book);
        let hardware = self.hardware_snapshot();
        self.saved = book
            .entries
            .iter()
            .map(|p| HostInfo {
                hardware: None,
                badge: p.badge,
                name: p.name.clone(),
                ip: p.host.clone(),
                port: p.port,
                user: p.user.clone(),
                group: p.group.clone(),
                city: p.badge.country(),
                icon: "dns",
                online: false,
            })
            .collect();
        self.restore_hardware(hardware);
        self.rebuild_directory();
        self.selected = if initial {
            self.directory.first_host()
        } else {
            self.selected.min(self.saved.len().saturating_sub(1))
        };
    }
    pub fn sync_online(&mut self, book: &crate::profiles::Book, tabs: &[crate::tabs::Tab]) {
        for h in &mut self.saved {
            h.online = false;
        }
        for t in tabs.iter().filter(|t| t.is_online()) {
            if let Some(p) = &t.selected
                && t.view.account == format!("{}@{}", p.user, p.host)
                && t.view.endpoint == format!("{} · {}", p.host, p.port)
                && let Some(i) = book.entries.iter().position(|v| v == p)
            {
                self.saved[i].online = true;
            }
        }
    }
    pub fn hit(&self, x: f32, y: f32) -> Option<Act> {
        self.hits
            .borrow()
            .iter()
            .rev()
            .find(|(r, _)| r.contains(x, y))
            .map(|(_, a)| *a)
    }
    pub(crate) fn selection(&self, a: Act) -> Option<usize> {
        Some(match a {
            Scope(_) => self.scope,
            ExternalProtocol(_) => match self.kind {
                ExternalProtocol(i) => i,
                _ => return None,
            },
            FleetHours(_) => self.fleet.period,
            Config(_) => self.config,
            SidebarSize(_) => self.custom.sidebar,
            DockSize(_) => self.custom.dock,
            Style(_) => self.light as usize,
            FontFace(_) => self.typography.face,
            FontSpacing(_) => self.typography.spacing,
            AnsiPalette(_) => self.typography.ansi_mode(),
            ClipboardMode(_) => self.typography.classic_clipboard as usize,
            SurfaceMode(_)
            | SurfaceLight(_)
            | SurfaceTint(_)
            | SurfaceTransparency(_)
            | SurfaceBlur(_) => self.containers.selection(a),
            BackArea(_) => self.background.area,
            BackLevel(_) => self.background.level,
            Density(_) => self.compact as usize,
            DockSide(_) => (!self.dock_left) as usize,
            Inspect(_) => self.selected,
            _ => return None,
        })
    }
    fn rail(&self) -> f32 {
        if self.zoom { 0. } else { 80. }
    }
    fn top(&self) -> f32 {
        if self.zoom { 0. } else { 60. }
    }
    fn sidebar(&self) -> f32 {
        let visible = if self.docked {
            self.dock_hosts
                .unwrap_or(!self.collapse && self.width >= 1360.)
        } else {
            !self.collapse
        };
        if !visible || matches!(self.page, Servers | Connect) || self.zoom || self.width < 1000. {
            0.
        } else {
            [239.0_f32, 280., 332.][self.custom.sidebar].min((self.width - 760.).max(239.))
        }
    }
    fn body(&self) -> Rect {
        let x = self.rail() + self.sidebar();
        rect(
            x + 10.,
            self.top(),
            self.width - x - 20.,
            self.height - self.top() - 10.,
        )
    }
    fn inspect_width(&self) -> f32 {
        if !self.custom.ssh_only
            && !self.docked
            && self.inspector
            && !self.zoom
            && self.body().w > 790.
        {
            if self.width > 1260. { 268. } else { 204. }
        } else {
            0.
        }
    }
    fn console(&self) -> Rect {
        let p = self.body();
        let width = self
            .dock_rect()
            .map_or_else(|| self.inspect_width(), |r| r.w);
        rect(
            p.x + if self.docked && self.dock_left {
                width + 7.
            } else {
                0.
            },
            p.y + 71.,
            p.w - width - if width > 0. { 7. } else { 0. },
            p.h - 71.,
        )
    }
    pub fn terminal_layout(&self, l: &mut Layout) {
        let p = self.console();
        l.set_grid(
            rect(p.x + 18., p.y + 15., p.w - 36., p.h - 76.),
            self.metrics,
        );
    }
}
impl Workspace {
    pub fn on_desk(&self) -> bool {
        self.desk.page != Connect && self.split.is_none() && !self.tabs[self.current].view.expanded
    }
    pub fn live_term(&self) -> bool {
        self.on_desk()
            && self.desk.page == Terminal
            && self.tabs[self.current].text_surface()
            && self.desk.panel.is_none()
    }
    pub fn draw_desk(&self, c: &Canvas) {
        let d = &self.desk;
        d.hits.borrow_mut().clear();
        let ui = Frame::new(c, self);
        let hosts = &d.saved;
        let b = d.body();
        d.containers.prepare(c, d);
        d.background
            .surface(c, rect(0., 0., d.width, d.height), ui.p.workspace, d.light);
        ui.shell(hosts);
        let step = self.page_progress(d.page);
        c.transform(b, 1., 9. * (1. - step));
        match d.page {
            Servers | Connect => ui.servers(b, hosts),
            Settings => ui.settings(b),
            Terminal if self.tabs[self.current].embedded.is_some() => ui.embedded(),
            Terminal if self.tabs[self.current].has_terminal() => ui.terminal(),
            Sftp if self.tabs[self.current].browser.is_some() => ui.files(b),
            Tunnels => ui.routes(b),
            Agent => ui.agent(b),
            Snippets => ui.live_snippets(b),
            Projects => ui.projects(b),
            Overview | Processes | Docker | Services | Logs | History => ui.monitor(b),
            _ => ui.unavailable(b),
        }
        c.reset_transform();
        c.tint(b, ui.p.workspace, 0.6 * (1. - step));
        if d.page == Connect {
            d.hits.borrow_mut().clear();
            ui.connect();
        }
        if d.panel.is_none() {
            ui.alert_banner();
            ui.drag_marker();
            ui.undo_bar();
        }
        if let Some(panel) = d.panel {
            d.hits.borrow_mut().clear();
            ui.overlay(panel)
        } else if !self.connecting_form() {
            self.tab_overlay(c);
        }
    }
}
