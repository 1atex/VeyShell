use veyra_i18n::tr;
mod export;
use super::*;
use crate::native::dialog;
use std::path::{Component, Path, PathBuf, Prefix};
use veyra_ssh::sftp::{Request, Spec};
use windows::Win32::{
    Foundation::{POINT, WPARAM},
    UI::{
        Shell::{DragFinish, DragQueryFileW, DragQueryPoint, HDROP},
        WindowsAndMessaging::{IDYES, MB_DEFBUTTON2, MB_ICONWARNING, MB_YESNO},
    },
};

impl Desk {
    pub(super) fn dock_rect(&self) -> Option<Rect> {
        if !self.docked {
            return None;
        }
        let r = self.body();
        let (ratio, cap) = [(0.35, 340.), (0.40, 410.), (0.45, 500.)][self.custom.dock];
        let w = (r.w * ratio)
            .clamp(254., cap)
            .min((r.w - 407.).max(254.))
            .round();
        Some(rect(
            if self.dock_left { r.x } else { r.x + r.w - w },
            r.y + 71.,
            w,
            r.h - 71.,
        ))
    }

    pub(super) fn drop_area_at(&self, x: f32, y: f32) -> Option<usize> {
        if self.panel.is_some() || !(self.page == Sftp || (self.page == Terminal && self.docked)) {
            return None;
        }
        for &(r, action) in self.hits.borrow().iter().rev() {
            if r.contains(x, y) {
                match action {
                    DropArea(i) => return Some(i),
                    Select(..) | PickEntry(..) => continue,
                    _ => return None,
                }
            }
        }
        None
    }

    pub(super) fn drag_transfer(&self, old: Option<Act>, x: f32, y: f32) -> Option<(usize, usize)> {
        let (Select(i, j) | PickEntry(i, j)) = old? else {
            return None;
        };
        (i < 2 && self.drop_area_at(x, y)? == 1 - i).then_some((i, j))
    }
}

impl Workspace {
    pub(crate) fn sync_dock(&mut self) {
        self.desk.docked = self.on_desk()
            && self.desk.page == Terminal
            && self.tabs[self.current].has_terminal()
            && self.tabs[self.current]
                .browser
                .as_ref()
                .is_some_and(|b| b.docked);
        self.desk.drop_hover = None;
        if matches!(self.desk.down, Some(Select(0..=1, _) | PickEntry(..))) {
            self.desk.down = None;
        }
    }

    pub(super) fn toggle_dock(&mut self) {
        if !self.live_term() {
            return;
        }
        if self.tabs[self.current].browser.is_none() {
            self.open_files();
        }
        if let Some(b) = &mut self.tabs[self.current].browser {
            b.docked = !b.docked;
        }
    }

    pub(crate) fn receive_drop(&mut self, w: WPARAM) {
        let handle = HDROP(w.0 as _);
        let mut point = POINT::default();
        let accepted = self.on_desk()
            && self.tabs[self.current].is_online()
            && unsafe { DragQueryPoint(handle, &mut point) }.as_bool()
            && self
                .desk
                .drop_area_at(point.x as f32 / self.scale, point.y as f32 / self.scale)
                == Some(1);
        let input = accepted.then(|| read_drop(handle));
        unsafe { DragFinish(handle) }
        let Some(input) = input else { return };
        let tab = &mut self.tabs[self.current];
        let (Some(b), Some(s)) = (&mut tab.browser, &tab.session) else {
            return;
        };
        let specs = match input.and_then(|paths| b.prepare_drop(paths)) {
            Ok(specs) => specs,
            Err(e) => {
                b.error = e.into();
                self.redraw();
                return;
            }
        };
        let names = summary(&specs);
        let warning = if specs.iter().any(|s| {
            let path = s.local.join(&s.name);
            sensitive(&path) || tab.key.as_ref().is_some_and(|key| key.starts_with(path))
        }) {
            tr!("\n\nПроверьте выбор. Среди файлов могут быть закрытые ключи или секреты.")
        } else {
            ""
        };
        let question = tr!(format!(
            "Загрузить на сервер? Объектов: {}\n{} · {}\n{}\n\n{names}{warning}\n\nПапки копируются со всем содержимым. Существующие файлы сохранятся.",
            specs.len(),
            tab.view.account,
            tab.view.endpoint,
            tail(&b.files.paths[1], 160)
        ));
        if dialog(
            self.hwnd,
            &question,
            MB_YESNO | MB_DEFBUTTON2 | MB_ICONWARNING,
        ) == IDYES
        {
            b.submit_files(s, Request::DropUpload(specs));
            self.redraw();
        }
    }
}

pub(super) fn summary(specs: &[Spec]) -> String {
    let mut names = specs
        .iter()
        .take(6)
        .map(|s| tail(&s.name, 62))
        .collect::<Vec<_>>()
        .join("\n");
    if specs.len() > 6 {
        names.push_str(&tr!(format!("\nЕщё {}", specs.len() - 6)));
    }
    names
}

fn read_drop(handle: HDROP) -> Result<Vec<PathBuf>, &'static str> {
    let count = unsafe { DragQueryFileW(handle, u32::MAX, None) };
    if !(1..=32).contains(&count) {
        return Err(tr!("Перетащите от 1 до 32 файлов или папок."));
    }
    let mut paths = Vec::with_capacity(count as usize);
    for i in 0..count {
        let len = unsafe { DragQueryFileW(handle, i, None) };
        if !(1..=32767).contains(&len) {
            return Err(tr!("Недопустимая длина пути."));
        }
        let mut buf = vec![0; len as usize + 1];
        if unsafe { DragQueryFileW(handle, i, Some(&mut buf)) } != len {
            return Err(tr!("Не удалось получить путь из Проводника."));
        }
        let path =
            String::from_utf16(&buf[..len as usize]).map_err(|_| tr!("Некорректное имя файла."))?;
        paths.push(PathBuf::from(path));
    }
    Ok(paths)
}

pub(super) fn sensitive(path: &Path) -> bool {
    path.iter().any(|part| {
        let name = part.to_string_lossy().to_ascii_lowercase();
        matches!(
            name.as_str(),
            ".ssh" | ".gnupg" | ".aws" | ".env" | "id_rsa" | "id_ed25519" | "id_ecdsa" | "id_dsa"
        ) || name.starts_with(".env.")
            || [".pem", ".key", ".ppk", ".pfx"]
                .iter()
                .any(|s| name.ends_with(s))
    })
}

impl Browser {
    fn prepare_drop(&self, paths: Vec<PathBuf>) -> Result<Vec<Spec>, &'static str> {
        let f = &self.files;
        let dest = &f.paths[1];
        if self.pending || self.loading[1] || dest.is_empty() {
            return Err(tr!("Дождитесь загрузки каталога и очереди."));
        }
        if paths.is_empty() || f.queue.len() + paths.len() > 32 {
            return Err(tr!(
                "Недостаточно места в очереди. Уберите завершённые передачи."
            ));
        }
        let mut names = std::collections::BTreeSet::new();
        let mut specs = Vec::with_capacity(paths.len());
        for path in paths {
            let mut parts = path.components();
            if !matches!(parts.next(),Some(Component::Prefix(p)) if matches!(p.kind(),Prefix::Disk(_)))
                || parts.next() != Some(Component::RootDir)
                || parts.any(
                    |p| !matches!(p,Component::Normal(s) if !s.to_string_lossy().contains(':')),
                )
            {
                return Err(tr!("Перетащите локальный файл с диска компьютера."));
            }
            let name = path
                .file_name()
                .and_then(|v| v.to_str())
                .ok_or(tr!("Нельзя передать весь диск."))?;
            if !names.insert(name.to_owned())
                || f.data[1][dest].iter().any(|(n, _)| n == name)
                || f.queue
                    .iter()
                    .any(|j| !j.finished() && j.to == 1 && &j.dest == dest && j.name == name)
            {
                return Err(tr!(
                    "Имя повторяется в папке, очереди или выбранной группе. Загрузка не начата."
                ));
            }
            specs.push(Spec {
                local: path.parent().unwrap().to_owned(),
                remote: dest.clone(),
                name: name.into(),
                upload: true,
                folder: false,
                merge: false,
            });
        }
        Ok(specs)
    }

    pub(crate) fn adding_files(&self) -> bool {
        (self.pending && !self.files.paths[1].is_empty())
            || self.direct.as_ref().is_some_and(|s| s.running())
    }
}

impl Frame<'_> {
    pub(super) fn drop_area(&self, r: Rect, i: usize) {
        self.bind(r, DropArea(i));
        if self.d.drop_hover == Some(i) {
            self.c.fill(r, 12., self.p.sel);
            self.c
                .fill(rect(r.x + 1., r.y + 6., 3., r.h - 12.), 1.5, self.p.fg);
        }
    }

    pub(super) fn file_dock(&self, r: Rect) {
        let Some(b) = &self.app.tabs[self.app.current].browser else {
            return;
        };
        let (p, c, d) = (&self.p, self.c, self.d);
        let f = &b.files;
        let (x, y, w, end) = (r.x, r.y, r.w, r.x + r.w);
        self.bind(r, Surface);
        c.fill(rect(x, y, w, 45.), 18., p.card);
        self.title(rect(x + 12., y, 58., 45.), "SFTP");
        self.segments(
            rect(x + 69., y + 6., w - 114., 33.),
            &[tr!("Слева"), tr!("Справа")],
            (!d.dock_left) as usize,
            DockSide,
        );
        self.ib(end - 40., y + 4., DockFiles, "close");
        let room = r.h - 96.;
        let local = if b.computer {
            ((room - 5.) / 2.).floor()
        } else {
            38.
        };
        self.dock_list(rect(x, y + 50., w, room - local - 5.), 1, b);
        let top = y + 50. + room - local;
        if b.computer {
            self.dock_list(rect(x, top, w, local), 0, b);
            self.bind(rect(x, top, w - 122., 38.), ToggleComputer);
        } else {
            self.button(
                rect(x, top, w, local),
                ToggleComputer,
                tr!("Показать компьютер"),
                "computer",
                false,
            );
        }
        let bottom = y + r.h - 41.;
        c.fill(rect(x, bottom, w, 41.), 18., p.card);
        let error = !b.error.is_empty();
        let right = end - if error { 42. } else { 5. };
        if error {
            self.ib(end - 40., bottom + 2., FileError, "error");
        }
        if b.editing {
            self.small(
                rect(x + 12., bottom, right - x - 24., 41.),
                tr!("Проверяю файл…"),
            );
        } else if b.opening {
            self.small(
                rect(x + 12., bottom, right - x - 24., 41.),
                tr!("Загрузка для просмотра…"),
            );
        } else if let Some(pick) = &f.pick {
            let i = pick.side;
            let width = right - x - 151.;
            let name = if let Some((_, j)) = pick.single() {
                tail(&f.data[i][&f.paths[i]][j].0, (width / 7.5) as usize)
            } else {
                tr!(format!("Выбрано · {}", pick.rows.len()))
            };
            self.ib(right - 141., bottom + 2., ClearPick, "close");
            c.label(
                rect(x + 10., bottom, width, 41.),
                &name,
                Font::Caption,
                p.ink,
            );
            self.button(
                rect(right - 101., bottom + 4., 101., 33.),
                Transfer,
                if i == 0 {
                    tr!("Загрузить")
                } else {
                    tr!("Скачать")
                },
                "",
                true,
            );
        } else if let Some(job) = f
            .queue
            .iter()
            .find(|j| !j.finished() && !j.paused)
            .or_else(|| f.queue.last())
        {
            self.bind(rect(x, bottom, right - x, 41.), Go(Sftp));
            c.symbol(
                if job.to == 1 {
                    "north_east"
                } else {
                    "south_west"
                },
                rect(x + 5., bottom, 28., 41.),
                17.,
                p.fg,
            );
            let name = tail(&job.name, ((right - x - 120.) / 7.5) as usize);
            let state = if job.paused {
                tr!("Пауза").into()
            } else if job.finished() && job.progress < 100 {
                tr!("Отмена").into()
            } else {
                format!("{}%", job.progress)
            };
            c.label(
                rect(x + 35., bottom, right - x - 111., 41.),
                &name,
                Font::Caption,
                p.ink,
            );
            c.center(
                rect(right - 78., bottom, 55., 41.),
                &state,
                Font::SmallMono,
                p.fg,
            );
            c.symbol(
                "chevron_right",
                rect(right - 24., bottom, 24., 41.),
                18.,
                p.sub,
            );
        } else {
            self.bind(
                rect(x, bottom, right - x, 41.),
                if error {
                    FileError
                } else if b.can_paste() {
                    RemotePaste
                } else {
                    Go(Sftp)
                },
            );
            c.center(
                rect(x, bottom, right - x, 41.),
                if error {
                    tr!("Ошибка SFTP")
                } else if b.pending {
                    tr!("Подготовка…")
                } else {
                    if b.can_paste() {
                        tr!("Вставить сюда · Ctrl+V")
                    } else {
                        tr!("Перетащите из Проводника")
                    }
                },
                Font::Caption,
                if error { p.error } else { p.sub },
            );
        }
    }

    fn dock_list(&self, r: Rect, i: usize, b: &Browser) {
        let (p, c, d) = (&self.p, self.c, self.d);
        let f = &b.files;
        let (x, y, w, end) = (r.x, r.y, r.w, r.x + r.w);
        let remote = i == 1;
        c.fill(r, 18., if remote { p.sage } else { p.card });
        c.symbol(
            if remote { "dns" } else { "computer" },
            rect(x + 8., y + 2., 27., 36.),
            19.,
            p.fg,
        );
        c.label(
            rect(x + 40., y + 2., w - if remote { 194. } else { 155. }, 36.),
            if remote {
                tr!("Сервер")
            } else {
                tr!("Скрыть ПК")
            },
            Font::Heavy,
            p.ink,
        );
        if remote {
            let toggle = rect(end - 152., y + 5., 40., 30.);
            self.bind(toggle, FollowDir);
            let active = !b.follow.paused;
            c.fill(
                toggle,
                15.,
                if d.hover == Some(FollowDir) {
                    p.hover
                } else if active {
                    p.sel
                } else {
                    p.base
                },
            );
            c.center(
                toggle,
                "cd",
                Font::SmallMono,
                if active { p.fg } else { p.sub },
            );
            if active && b.follow.unavailable {
                c.dot(end - 117., y + 10., 3., p.amber);
            }
        }
        self.ib(end - 112., y + 2., Home(i), "home");
        self.ib(end - 76., y + 2., MakeDir(i), "create_new_folder");
        self.ib(end - 40., y + 2., Refresh(i), "sync");
        c.fill(rect(x + 7., y + 40., w - 14., 34.), 15., p.base);
        self.ib(x + 7., y + 39., Up(i), "arrow_upward");
        let path = rect(x + 44., y + 40., w - 60., 34.);
        c.label(
            path,
            &tail(&f.paths[i], (path.w / 7.4) as usize),
            Font::SmallMono,
            p.ink,
        );
        self.bind(path, PathEdit(i));
        let list = rect(x + 5., y + 79., w - 10., r.h - 85.);
        let rows = &f.data[i][&f.paths[i]];
        if !b.loading[i] && !f.paths[i].is_empty() {
            self.drop_area(list, i);
        }
        if b.loading[i] || rows.is_empty() {
            c.center(
                list,
                if b.loading[i] {
                    tr!("Чтение каталога…")
                } else if f.paths[i].is_empty() {
                    tr!("Обновите каталог")
                } else if remote {
                    tr!("Перетащите из Проводника")
                } else {
                    tr!("Папка пуста")
                },
                Font::Caption,
                p.sub,
            );
            return;
        }
        let limit = (list.h / 29.).floor().max(1.) as usize;
        let step = list.h / limit as f32;
        let skip = b.first_row(i, limit);
        for (j, (name, size)) in rows.iter().enumerate().skip(skip).take(limit) {
            let selected = f.selected(i, j);
            let folder = size.is_empty();
            let a = Select(i, j);
            let row = rect(
                list.x + 2.,
                list.y + (j - skip) as f32 * step,
                list.w - 5.,
                step - 1.,
            );
            let mark = rect(row.x + 1., row.y, 30., row.h);
            self.bind(row, a);
            self.bind(mark, PickEntry(i, j));
            if selected || d.hover == Some(a) || d.hover == Some(PickEntry(i, j)) {
                c.fill(row, 9., if selected { p.sel } else { p.hover });
            }
            c.symbol(
                if selected {
                    "check"
                } else if folder {
                    "folder-fill"
                } else if b.items[i][j].link {
                    "north_east"
                } else {
                    "code_blocks"
                },
                mark,
                17.,
                if folder && !selected { p.amber } else { p.fg },
            );
            c.label(
                rect(
                    row.x + 33.,
                    row.y,
                    row.w - if folder { 58. } else { 108. },
                    row.h,
                ),
                name,
                Font::Caption,
                if selected { p.fg } else { p.ink },
            );
            if folder {
                c.symbol(
                    "chevron_right",
                    rect(end - 33., row.y, 22., row.h),
                    16.,
                    p.sub,
                );
            } else {
                c.center(
                    rect(end - 82., row.y, 70., row.h),
                    size,
                    Font::Caption,
                    p.sub,
                );
            }
        }
        if rows.len() > limit {
            let thumb = (list.h * limit as f32 / rows.len() as f32).max(16.);
            let offset = (list.h - thumb) * skip as f32 / (rows.len() - limit) as f32;
            c.fill(rect(end - 6., list.y + offset, 3., thumb), 1.5, p.sub);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::{
        System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock},
        UI::Shell::DROPFILES,
    };

    #[test]
    fn native_drop_decodes_multiple_unicode_paths_and_client_position() {
        let bytes: Vec<u16> = "C:\\A\\один.txt\0D:\\B\\two.txt\0\0"
            .encode_utf16()
            .collect();
        let size = size_of::<DROPFILES>();
        let mut pt = POINT::default();
        let paths = unsafe {
            let allocation =
                GlobalAlloc(GMEM_MOVEABLE, size + bytes.len() * size_of::<u16>()).unwrap();
            let start = GlobalLock(allocation).cast::<DROPFILES>();
            assert!(!start.is_null());
            start.write(DROPFILES {
                pFiles: size as u32,
                pt: POINT { x: 340, y: 740 },
                fNC: false.into(),
                fWide: true.into(),
            });
            start
                .add(1)
                .cast::<u16>()
                .copy_from_nonoverlapping(bytes.as_ptr(), bytes.len());
            let _ = GlobalUnlock(allocation);
            let handle = HDROP(allocation.0);
            let client = DragQueryPoint(handle, &mut pt).as_bool();
            let paths = read_drop(handle);
            DragFinish(handle);
            assert!(client);
            paths.unwrap()
        };
        assert_eq!((pt.x, pt.y), (340, 740));
        assert_eq!(
            paths,
            [
                PathBuf::from(r"C:\A\один.txt"),
                PathBuf::from(r"D:\B\two.txt")
            ]
        );
    }

    #[test]
    fn dock_uses_remaining_terminal_grid_on_both_sides() {
        let mut d = Desk::new();
        assert!(!d.inspector);
        d.inspector = true;
        d.page = Terminal;
        d.docked = true;
        for width in [864., 1000., 1144., 1660.] {
            d.width = width;
            for left in [false, true] {
                d.dock_left = left;
                let pane = d.console();
                let dock = d.dock_rect().unwrap();
                assert_eq!(pane.w + dock.w + 7., d.body().w);
                assert!(pane.w >= 400.);
                if left {
                    assert_eq!(dock.x + dock.w + 7., pane.x)
                } else {
                    assert_eq!(pane.x + pane.w + 7., dock.x)
                }
                let mut layout = Layout::new(width, d.height, false);
                d.terminal_layout(&mut layout);
                assert!(
                    layout.grid.x >= pane.x && layout.grid.x + layout.grid.w <= pane.x + pane.w
                );
                assert_eq!(d.inspect_width(), 0.);
            }
        }
        d.width = 1144.;
        assert_eq!(d.sidebar(), 0.);
        d.dock_hosts = Some(true);
        assert!(d.sidebar() > 0.);
        d.docked = false;
        assert!(d.dock_rect().is_none() && d.inspect_width() > 0.);
        d.custom.ssh_only = true;
        assert_eq!(d.inspect_width(), 0.);
        assert_eq!(d.console().w, d.body().w);
        d.custom.ssh_only = false;
        assert!(d.inspect_width() > 0.);
    }

    #[test]
    fn drag_requires_opposite_live_list_without_overlay() {
        let mut d = Desk::new();
        d.page = Terminal;
        d.docked = true;
        let server = rect(0., 0., 100., 100.);
        d.hits.borrow_mut().extend([
            (server, DropArea(1)),
            (server, Select(1, 2)),
            (rect(0., 110., 100., 100.), DropArea(0)),
        ]);
        let file = Some(Select(0, 7));
        assert_eq!(d.drag_transfer(file, 50., 50.), Some((0, 7)));
        assert_eq!(
            d.drag_transfer(Some(PickEntry(1, 6)), 50., 150.),
            Some((1, 6))
        );
        assert!(d.drag_transfer(file, 50., 150.).is_none());
        assert!(d.drag_transfer(file, 120., 50.).is_none());
        d.docked = false;
        assert!(d.drag_transfer(file, 50., 50.).is_none());
        d.page = Sftp;
        assert!(d.drag_transfer(file, 50., 50.).is_some());
        d.panel = Some(Panel::Editor);
        assert!(d.drag_transfer(file, 50., 50.).is_none());
        d.panel = None;
        d.hits.borrow_mut().push((server, Surface));
        assert!(d.drag_transfer(file, 50., 50.).is_none());
    }

    #[test]
    fn explorer_drop_binds_a_single_destination_and_never_merges() {
        let mut b = Browser::new();
        b.files.paths[1] = "/tmp/in".into();
        b.files.data[1].insert("/tmp/in".into(), vec![("taken".into(), String::new())]);
        let file = PathBuf::from(r"C:\src\ok.txt");
        let jobs = b
            .prepare_drop(vec![file.clone(), r"D:\folder".into()])
            .unwrap();
        assert_eq!(jobs.len(), 2);
        assert!(
            jobs.iter()
                .all(|j| j.upload && !j.merge && j.remote == "/tmp/in")
        );
        assert_eq!(jobs[0].local, Path::new(r"C:\src"));
        assert_eq!(jobs[0].name, "ok.txt");
        assert!(
            b.prepare_drop(vec![file.clone(), r"D:\other\ok.txt".into()])
                .is_err()
        );
        assert!(b.prepare_drop(vec![file.clone(); 33]).is_err());
        for path in [
            r"D:\taken",
            r"\\example\share\file",
            r"foo",
            r"C:\",
            r"C:\..\file",
            r"C:\file:stream",
        ] {
            assert!(b.prepare_drop(vec![path.into()]).is_err(), "{path}");
        }
        assert!(sensitive(Path::new(r"C:\test\.ssh\identity")));
        assert!(sensitive(Path::new(r"C:\test\key.PEM")));
        assert!(!sensitive(&file));
        b.loading[1] = true;
        assert!(b.prepare_drop(vec![file]).is_err());
    }
}
