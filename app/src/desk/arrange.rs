use super::*;
use crate::{native::dialog, profiles::Profile, toolbox::approve};
use veyra_i18n::tr;
use windows::Win32::UI::WindowsAndMessaging::MB_ICONWARNING;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Node {
    Host(usize),
    Folder(usize),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Rename(usize),
    Move(Node),
    Up(Node),
    Root(Node),
    Remove(usize),
    Erase(usize),
}
use Action as A;
use Node::{Folder, Host as Server};

fn split(path: &str) -> (&str, &str) {
    path.rsplit_once('\\').unwrap_or(("", path))
}
fn join(parent: &str, leaf: &str) -> String {
    if parent.is_empty() {
        leaf.to_owned()
    } else if leaf.is_empty() {
        parent.to_owned()
    } else {
        format!("{parent}\\{leaf}")
    }
}
pub(super) use crate::profiles::normalized_group as normalized;

impl Node {
    fn path(self, d: &Desk) -> Option<&str> {
        match self {
            Server(i) => d.saved.get(i).map(|_| d.directory.group(i)),
            Folder(i) => d.directory.folder(i),
        }
    }
    fn parent(self, d: &Desk) -> Option<&str> {
        let path = self.path(d)?;
        Some(match self {
            Server(_) => path,
            Folder(_) => split(path).0,
        })
    }
    fn includes(self, d: &Desk, index: usize) -> bool {
        match self {
            Server(i) => i == index,
            Folder(i) => folders::under(d.directory.group(index), d.directory.path(i)),
        }
    }
    fn from_hit(a: Act) -> Option<Self> {
        match a {
            Inspect(i) | Load(i) | Badge(badges::Pick::Open(i)) => Some(Server(i)),
            Fold(i) => Some(Folder(i)),
            _ => None,
        }
    }
    pub(super) fn label(self, d: &Desk) -> Option<&str> {
        match self {
            Server(i) => d.saved.get(i).map(|h| h.name.as_str()),
            Folder(i) => d.directory.folder(i).map(|p| split(p).1),
        }
    }
}

#[derive(Clone, Copy)]
enum Placement {
    Inside(Node),
    Alongside(Node, bool),
    Root,
}
#[derive(Clone, Copy)]
pub(super) struct Drag {
    from: Node,
    start: (f32, f32),
    at: Option<(f32, f32)>,
}
impl Drag {
    pub(super) fn active(self) -> bool {
        self.at.is_some()
    }
}
impl Desk {
    pub(super) fn book_node(&self, hit: Option<Act>) -> Option<Node> {
        if self.panel.is_some() {
            return None;
        }
        let node = Node::from_hit(hit?)?;
        if matches!(node, Folder(_)) && node.path(self)?.is_empty() {
            return None;
        }
        node.label(self)?;
        Some(node)
    }
    pub(super) fn start_book_drag(&mut self, hit: Option<Act>, x: f32, y: f32) {
        self.book_drag = self.book_node(hit).map(|from| Drag {
            from,
            start: (x, y),
            at: None,
        });
    }
    pub(super) fn track_book_drag(&mut self, x: f32, y: f32) -> bool {
        if let Some(drag) = &mut self.book_drag
            && (drag.at.is_some() || (drag.start.0 - x).abs().max((drag.start.1 - y).abs()) >= 6.)
        {
            drag.at = Some((x, y));
            return true;
        }
        false
    }
    fn root_target(&self) -> Rect {
        rect(14., 8., 222., 44.)
    }
    fn placement(&self, from: Node, x: f32, y: f32) -> Option<(Placement, Rect)> {
        let root = self.root_target();
        if root.contains(x, y) {
            return Some((Placement::Root, root));
        }
        self.hits.borrow().iter().rev().find_map(|&(r, a)| {
            if !matches!(a, Fold(_) | Load(_) | Inspect(_)) || !r.contains(x, y) {
                return None;
            }
            let node = Node::from_hit(a)?;
            if from == node {
                return None;
            }
            let pos = (y - r.y) / r.h;
            let inside = match node {
                Server(_) => matches!(from, Folder(_)),
                Folder(_) => {
                    matches!(from, Server(_))
                        || node.path(self)?.is_empty()
                        || (0.23..=0.77).contains(&pos)
                }
            };
            Some((
                if inside {
                    Placement::Inside(node)
                } else {
                    Placement::Alongside(node, pos > 0.5)
                },
                r,
            ))
        })
    }

    fn destination(&self, source: Node, place: Placement) -> Option<String> {
        let parent = match place {
            Placement::Inside(node) => node.path(self)?,
            Placement::Alongside(node, _) => node.parent(self)?,
            Placement::Root => "",
        };
        match source {
            Folder(_) => Some(join(parent, source.label(self)?)),
            Server(_) => Some(parent.to_owned()),
        }
    }

    fn changes(
        &self,
        book: &[Profile],
        source: Node,
        to: &str,
        remove: bool,
    ) -> Result<Vec<(Profile, Profile)>, String> {
        let origin = source.path(self).ok_or(tr!("Обновите список серверов."))?;
        if origin == to {
            return Ok(vec![]);
        }
        if matches!(source, Folder(_)) {
            if origin.is_empty() || folders::under(to, origin) {
                return Err(tr!("Папку нельзя вложить в саму себя.").into());
            }
            if !remove
                && self
                    .directory
                    .hosts()
                    .any(|i| folders::under(self.directory.group(i), to))
            {
                return Err(tr!("Папка с таким именем уже существует.").into());
            }
        }
        let mut pairs = Vec::new();
        for index in self.directory.hosts().filter(|&i| source.includes(self, i)) {
            let p = &book[index];
            let mut new = p.clone();
            let relative = self.directory.group(index)[origin.len()..].trim_start_matches('\\');
            new.group = join(to, relative);
            if !new.valid() {
                return Err(tr!("Проверьте название папки и длину пути (до 256 символов).").into());
            }
            pairs.push((p.clone(), new));
        }
        Ok(pairs)
    }

    fn reordered(&self, from: Node, target: Node, after: bool) -> Vec<usize> {
        let (moved, mut rest): (Vec<_>, Vec<_>) = self
            .directory
            .hosts()
            .partition(|&i| from.includes(self, i));
        let pos = if after {
            rest.iter()
                .rposition(|&i| target.includes(self, i))
                .map(|i| i + 1)
        } else {
            rest.iter().position(|&i| target.includes(self, i))
        };
        if let Some(i) = pos {
            rest.splice(i..i, moved);
            rest
        } else {
            vec![]
        }
    }
}

impl Workspace {
    pub(super) fn finish_book_drag(&mut self, x: f32, y: f32) {
        let d = &mut self.desk;
        let Some(Drag {
            from, at: Some(_), ..
        }) = d.book_drag.take()
        else {
            return;
        };
        if d.panel.is_some() {
            return;
        }
        if let Some((place, _)) = d.placement(from, x, y)
            && let Some(to) = d.destination(from, place)
            && let Err(e) = self.move_book(from, to, Some(place), false)
        {
            dialog(self.hwnd, &e, MB_ICONWARNING);
        }
    }

    fn move_book(
        &mut self,
        from: Node,
        to: String,
        place: Option<Placement>,
        remove: bool,
    ) -> Result<(), String> {
        let d = &mut self.desk;
        let pairs = d.changes(&self.book.entries, from, &to, remove)?;
        let order = if let Some(Placement::Alongside(target, after)) = place {
            d.reordered(from, target, after)
        } else {
            vec![]
        };
        if pairs.is_empty() && order.is_empty() {
            return Ok(());
        }
        if remove
            && !approve(
                self.hwnd,
                &tr!(format!(
                    "Удалить папку «{}»?\n\nВложенных серверов — {}. Они и вложенные папки будут перенесены на уровень выше. Подключения сохранятся.",
                    from.path(d).unwrap(),
                    pairs.len()
                )),
            )
        {
            return Ok(());
        }
        let ids = order
            .iter()
            .map(|&i| {
                let p = &self.book.entries[i];
                let group = if !pairs.is_empty() && from.includes(d, i) {
                    let relative = d.directory.group(i)[from.path(d).unwrap().len()..]
                        .trim_start_matches('\\');
                    join(&to, relative)
                } else {
                    p.group.clone()
                };
                preferences::identity(&group, &p.name)
            })
            .collect::<Vec<_>>();
        let first = d.directory.hosts().find(|&i| from.includes(d, i));
        if let Some(i) = first {
            d.selected = i
        }
        let moved = !pairs.is_empty();
        let previous = (!ids.is_empty()).then(|| (d.sort, d.host_order.clone()));
        if moved {
            self.move_names(pairs)?;
        }
        let d = &mut self.desk;
        if let Some(previous) = previous {
            self.changes.order(previous, moved);
            d.host_order = ids;
            d.sort = folders::Sort::MANUAL;
            d.rebuild_directory();
        }
        let selected = d.selected;
        let pos = d
            .host_rows(&d.saved)
            .iter()
            .position(|row| matches!(row,folders::Row::Host{index,..} if *index==selected));
        if let Some(pos) = pos {
            d.offset = pos.saturating_sub(3);
            d.scroll_hosts(0);
        }
        self.save_preferences();
        Ok(())
    }

    pub(super) fn arrange(&mut self, action: A, save: bool) {
        if let Err(e) = self.edit_book(action, save) {
            if save {
                self.desk.panel = Some(Panel::Editor)
            }
            dialog(self.hwnd, &e, MB_ICONWARNING);
        }
    }

    fn edit_book(&mut self, action: A, save: bool) -> Result<(), String> {
        let d = &mut self.desk;
        let node = match action {
            A::Erase(i) => {
                let folder = d
                    .directory
                    .folder(i)
                    .filter(|path| !path.is_empty())
                    .ok_or(tr!("Папка не найдена."))?;
                let rows: Vec<_> = d
                    .directory
                    .hosts()
                    .filter(|&j| Folder(i).includes(d, j))
                    .collect();
                if !rows.is_empty()
                    && approve(
                        self.hwnd,
                        &tr!(format!(
                            "Удалить «{folder}» со всеми вложенными папками?\n\nПрофилей в книге: {}. Учитываются и скрытые фильтром. Открытые сеансы продолжат работу.\n\nCtrl+Z вернёт всё в течение 12 секунд. Затем будут удалены неиспользуемые пароли и привязки ключей. Файлы ключей останутся на диске.",
                            rows.len()
                        )),
                    )
                {
                    self.remove_profiles(&rows).map_err(|e| e.to_string())?;
                }
                return Ok(());
            }
            A::Move(n) | A::Up(n) | A::Root(n) => n,
            A::Rename(i) | A::Remove(i) => Folder(i),
        };
        let parent = node
            .parent(d)
            .ok_or(tr!("Выберите папку или сервер ещё раз."))?;
        let label = node.label(d).ok_or(tr!("Нет такого сервера."))?;
        if !save && matches!(action, A::Move(_) | A::Rename(_)) {
            let value = if matches!(action, A::Move(_)) {
                parent
            } else {
                label
            };
            d.edit(Arrange(action), vec![value.to_string()]);
            d.select_all = true;
            return Ok(());
        }
        let dest = match action {
            A::Remove(_) => parent.to_string(),
            A::Rename(_) => {
                let text = d.edit[0].trim();
                if text.is_empty() || text.contains(['\\', '/']) {
                    return Err(tr!("Укажите одно название без разделителей пути.").into());
                }
                join(parent, text)
            }
            _ => {
                let folder = match action {
                    A::Up(_) => split(parent).0.to_owned(),
                    A::Move(_) => normalized(d.edit[0].trim()),
                    _ => String::new(),
                };
                if matches!(node, Server(_)) {
                    folder
                } else {
                    join(&folder, label)
                }
            }
        };
        self.move_book(node, dest, None, matches!(action, A::Remove(_)))
    }
}

impl Frame<'_> {
    pub(super) fn book_menu(&self, node: Node, x: f32, y: f32) {
        let d = self.d;
        let Some(title) = node.label(d) else { return };
        let mut items = Vec::with_capacity(6);
        if let Server(i) = node {
            items.push((
                SshRoute(access_route::Action::Open(i)),
                "conversion_path",
                tr!("Прокси и вход SSH"),
            ));
            items.push((External(Some(i)), "conversion_path", external::LABEL));
            items.push((CopyMcp(i), "content_copy", tr!("Скопировать MCP")));
            if d.server_mcp {
                items.push((
                    Show(Panel::UploadAccess(node)),
                    "folder",
                    tr!("Доступ SFTP для MCP"),
                ));
                items.push((RevokeMcp(i), "link", tr!("Отозвать доступ MCP")));
            }
        }
        if let Folder(i) = node {
            items.push((
                CopyGroupMcp(i),
                "content_copy",
                tr!("Скопировать MCP группы"),
            ));
            if d.server_mcp {
                items.push((
                    Show(Panel::UploadAccess(node)),
                    "folder",
                    tr!("Доступ SFTP для MCP"),
                ));
                items.push((RevokeGroupMcp(i), "link", tr!("Отозвать MCP группы")));
            }
            items.push((Arrange(A::Rename(i)), "edit", tr!("Переименовать")))
        }
        items.push((Arrange(A::Move(node)), "folder_open", tr!("Переместить в…")));
        if let Some(parent) = node.parent(d).filter(|s| !s.is_empty()) {
            items.push((Arrange(A::Up(node)), "arrow_upward", tr!("На уровень выше")));
            if parent.contains('\\') {
                items.push((Arrange(A::Root(node)), "home", tr!("В корень")))
            }
        }
        if let Folder(i) = node {
            items.push((Arrange(A::Remove(i)), "folder_open", tr!("Убрать уровень…")));
            items.push((Arrange(A::Erase(i)), "delete", tr!("Удалить с серверами…")))
        }
        let (icon, server) = match node {
            Server(index) => ("dns", Some(index)),
            Folder(_) => ("folder", None),
        };
        self.context_menu(x, y, icon, title, &items, server);
    }

    pub(super) fn drag_marker(&self) {
        let (c, p, d) = (self.c, &self.p, self.d);
        let Some(Drag {
            from,
            at: Some((x, y)),
            ..
        }) = d.book_drag
        else {
            return;
        };
        let root = d.root_target();
        c.fill(root, 21., if root.contains(x, y) { p.fg } else { p.sel });
        c.center(
            root,
            tr!("В корень"),
            Font::Heavy,
            if root.contains(x, y) { p.on } else { p.fg },
        );
        let mut msg = tr!("На папку или в корень").to_string();
        if let Some((place, r)) = d.placement(from, x, y) {
            match place {
                Placement::Alongside(target, after) => {
                    let top = if after { r.y + r.h - 1. } else { r.y - 2. };
                    c.fill(rect(r.x, top, r.w, 4.), 2., p.fg);
                    let after = if after {
                        tr!("После")
                    } else {
                        tr!("Перед")
                    };
                    msg = format!("{after} · {}", target.label(d).unwrap_or_default());
                }
                Placement::Inside(_) => {
                    c.tint(r, p.fg, 0.22);
                    if let Some(dest) = d.destination(from, place) {
                        msg = if dest.is_empty() {
                            tr!("Без группы").into()
                        } else {
                            dest
                        };
                    }
                }
                Placement::Root => msg = tr!("В корень").into(),
            }
        }
        let hint = rect(
            (x + 15.).min(d.width - 282.).max(8.),
            (y + 19.).min(d.height - 47.).max(8.),
            274.,
            39.,
        );
        c.fill(hint, 18., p.fg);
        c.center(hint, &tail(&msg, 27), Font::Heavy, p.on);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profiles::Book;
    fn profiles(dir: &std::path::Path) -> std::io::Result<(Desk, Book)> {
        let mut book = Book::open(dir.join("profiles.tsv"))?;
        book.save(
            [
                "A",
                "A",
                "A/Child",
                "A/Child/Leaf",
                "B",
                "B/Prod",
                "B/Stage",
            ]
            .iter()
            .enumerate()
            .map(|(i, g)| Profile {
                name: format!("node-{i}"),
                group: g.to_string(),
                user: String::new(),
                host: "localhost".into(),
                port: 22,
                badge: Default::default(),
            })
            .collect(),
        )?;
        let mut d = Desk::new();
        d.sync_profiles(&book);
        Ok((d, book))
    }

    #[test]
    fn move_folder_rejects_cycles_and_covers_hidden_descendants() -> std::io::Result<()> {
        let temp = tempfile::tempdir()?;
        let (mut d, b) = profiles(temp.path())?;
        d.query = "node-0".into();
        d.fold_all(true);
        assert!(
            d.changes(&b.entries, Folder(0), "A\\Child\\A", false)
                .is_err()
        );
        assert!(d.changes(&b.entries, Folder(0), "B", false).is_err());
        let pairs = d.changes(&b.entries, Folder(0), "B\\A", false).unwrap();
        assert_eq!(pairs.len(), 4);
        assert_eq!(pairs[3].1.group, "B\\A\\Child\\Leaf");
        let removed = d.changes(&b.entries, Folder(1), "A", true).unwrap();
        assert_eq!(removed.len(), 2);
        assert_eq!(removed[0].1.group, "A");
        assert_eq!(removed[1].1.group, "A\\Leaf");
        assert!(
            removed
                .iter()
                .chain(&pairs)
                .all(|(p, n)| p.same_endpoint(n) && n.name == p.name)
        );
        assert_eq!(normalized(" / A // B \\ C "), "A\\B\\C");
        Ok(())
    }

    #[test]
    fn manual_folder_and_host_order_keep_siblings_together() -> std::io::Result<()> {
        let temp = tempfile::tempdir()?;
        let (mut d, _) = profiles(temp.path())?;
        let reorder = |d: &mut Desk, from, target, after| {
            let indices = d.reordered(from, target, after);
            d.host_order = indices
                .iter()
                .map(|&i| preferences::identity(&d.saved[i].group, &d.saved[i].name))
                .collect();
            d.sort = folders::Sort::MANUAL;
            d.rebuild_directory();
        };
        reorder(&mut d, Folder(0), Folder(3), true);
        assert_eq!(
            d.directory.hosts().collect::<Vec<_>>(),
            [4, 5, 6, 0, 1, 2, 3]
        );
        reorder(&mut d, Server(1), Server(0), false);
        assert_eq!(
            d.directory.hosts().collect::<Vec<_>>(),
            [4, 5, 6, 1, 0, 2, 3]
        );
        reorder(&mut d, Folder(1), Folder(2), true);
        assert_eq!(
            d.directory.hosts().collect::<Vec<_>>(),
            [4, 6, 5, 1, 0, 2, 3]
        );
        Ok(())
    }

    #[test]
    fn drag_starts_after_threshold_and_targets_folder_edges() -> std::io::Result<()> {
        let temp = tempfile::tempdir()?;
        let (mut d, _) = profiles(temp.path())?;
        d.hits
            .borrow_mut()
            .push((rect(100., 230., 300., 28.), Fold(3)));
        d.start_book_drag(Some(Fold(0)), 124., 124.);
        assert!(!d.track_book_drag(126., 125.));
        assert!(d.track_book_drag(128., 245.));
        for (y, expected) in [(232., "A"), (245., "B\\A"), (256., "A")] {
            let target = d.placement(Folder(0), 128., y).unwrap().0;
            assert_eq!(d.destination(Folder(0), target).as_deref(), Some(expected));
        }
        assert!(d.placement(Folder(0), 10., 122.).is_none());
        Ok(())
    }
}
