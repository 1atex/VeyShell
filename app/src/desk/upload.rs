use super::*;
use crate::{
    auth::mcp::{self, UploadPolicy},
    native::dialog,
    server_agent::pick_folder,
};
use veyra_i18n::tr;
use windows::Win32::UI::WindowsAndMessaging::MB_ICONWARNING;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Disabled,
    Ask,
    Folder,
}

impl Workspace {
    pub(super) fn upload_settings(&mut self, node: arrange::Node, level: Option<Level>) {
        let run = || -> Result<UploadPolicy, String> {
            let id = match node {
                arrange::Node::Host(i) => mcp::binding_id(self.book.entries.get(i), None)?,
                arrange::Node::Folder(i) => mcp::binding_id(None, self.desk.directory.folder(i))?,
            };
            let next = match level {
                None => return mcp::upload_policy(&id),
                Some(Level::Disabled) => UploadPolicy::Disabled,
                Some(Level::Ask) => UploadPolicy::Ask,
                Some(Level::Folder) => match pick_folder(self.hwnd)? {
                    Some(dir) => UploadPolicy::Folder(dir),
                    None => return mcp::upload_policy(&id),
                },
            };
            mcp::set_upload_policy(&id, &next)?;
            Ok(next)
        };
        match run() {
            Ok(policy) => {
                self.desk.upload_access = policy;
                self.desk.panel = Some(Panel::UploadAccess(node));
            }
            Err(err) => {
                dialog(self.hwnd, &err, MB_ICONWARNING);
            }
        }
    }
}

impl Frame<'_> {
    pub(super) fn upload_panel(&self, node: arrange::Node) {
        let (p, c, d) = (&self.p, self.c, self.d);
        let area = rect((d.width - 494.) / 2., (d.height - 360.) / 2., 494., 360.);
        let (x, y) = (area.x, area.y);
        self.dialog_surface(area);
        self.bind(area, Surface);
        self.dialog_header(
            rect(x + 20., y + 10., 454., 46.),
            tr!("Доступ SFTP для MCP"),
            "folder",
        );
        self.small(
            rect(x + 24., y + 56., 448., 26.),
            &tail(node.label(d).unwrap_or_default(), 48),
        );
        let current = match &d.upload_access {
            UploadPolicy::Disabled => Level::Disabled,
            UploadPolicy::Ask => Level::Ask,
            UploadPolicy::Folder(_) => Level::Folder,
        };
        for (i, (level, label)) in [
            (Level::Disabled, tr!("Запретить загрузку")),
            (Level::Ask, tr!("Спрашивать перед отправкой")),
            (Level::Folder, tr!("Без запроса из выбранной папки…")),
        ]
        .into_iter()
        .enumerate()
        {
            let row = rect(x + 18., y + 88. + i as f32 * 54., 458., 50.);
            let a = SetUpload(node, level);
            let active = current == level;
            c.fill(
                row,
                if active { 22. } else { 12. },
                if active {
                    p.sel
                } else if d.hover == Some(a) {
                    p.high
                } else {
                    p.card
                },
            );
            if active {
                c.symbol("check", rect(row.x + 12., row.y, 26., row.h), 20., p.fg);
            }
            c.label(
                rect(row.x + 44., row.y, row.w - 58., row.h),
                label,
                Font::Label,
                if active { p.fg } else { p.ink },
            );
            self.bind(row, a);
        }
        let dir = if let UploadPolicy::Folder(path) = &d.upload_access {
            tail(&path.to_string_lossy(), 54).to_string()
        } else {
            tr!("В режиме папки остальные пути запрещены.").to_owned()
        };
        self.small(rect(x + 24., y + 254., 446., 26.), &dir);
        self.small(
            rect(x + 24., y + 279., 446., 26.),
            tr!("Только sftp_upload. Права команд SSH не меняются."),
        );
        self.small(
            rect(x + 24., y + 304., 446., 30.),
            tr!("Настройка действует сразу. Выбирайте папку без секретов."),
        );
    }
}
