use super::*;
use serde::{Deserialize, Serialize};
use std::{borrow::Cow, cmp::Ordering};
use veyra_i18n::tr;

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Field {
    #[default]
    Name,
    Address,
    Cpu,
    Ram,
    Root,
    Manual,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sort {
    field: Field,
    descending: bool,
}

impl Sort {
    pub(super) const MANUAL: Self = Self {
        field: Field::Manual,
        descending: false,
    };
    const FIELDS: [Field; 5] = [
        Field::Name,
        Field::Address,
        Field::Cpu,
        Field::Ram,
        Field::Root,
    ];

    pub(super) fn pick(index: usize, descending: bool) -> Self {
        Self {
            field: Self::FIELDS[index],
            descending,
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self.field {
            Field::Name => tr!("Имя"),
            Field::Address => tr!("Адрес"),
            Field::Cpu => "CPU",
            Field::Ram => "RAM",
            Field::Root => tr!("Диск /"),
            Field::Manual => tr!("Вручную"),
        }
    }

    pub(super) fn by_capacity(self) -> bool {
        matches!(self.field, Field::Cpu | Field::Ram | Field::Root)
    }

    fn order(self, hosts: &[HostInfo], indices: &mut [usize]) {
        let direction = |o: Ordering| if self.descending { o.reverse() } else { o };
        match self.field {
            Field::Name | Field::Address => {
                let keys: Vec<_> = hosts
                    .iter()
                    .map(|h| match self.field {
                        Field::Name => (h.name.to_lowercase(), 0),
                        _ => (h.ip.to_ascii_lowercase(), h.port),
                    })
                    .collect();
                indices.sort_by(|&a, &b| direction(keys[a].cmp(&keys[b])));
            }
            field => {
                let capacity = |i: usize| {
                    let spec = hosts[i].hardware?;
                    Some(match field {
                        Field::Cpu => u64::from(spec.cpu),
                        Field::Ram => spec.ram,
                        _ => spec.root,
                    })
                    .filter(|&n| n != 0)
                };
                indices.sort_by(|&a, &b| match (capacity(a), capacity(b)) {
                    (Some(a), Some(b)) => direction(a.cmp(&b)),
                    (a, b) => b.is_some().cmp(&a.is_some()),
                });
            }
        }
    }
}

impl Frame<'_> {
    pub(super) fn sort_menu(&self, area: Rect) {
        let (c, p, d) = (self.c, &self.p, self.d);
        let x = area.x + 18.;
        let w = area.w - 36.;
        let step = (w - 110.) / 2.;
        for (i, key) in ["1", "2", "3", "4", "5"].into_iter().enumerate() {
            let top = area.y + 76. + i as f32 * 49.;
            c.stacked(
                rect(x, top, w, 46.),
                if i == 0 { 19. } else { 5. },
                if i == Sort::FIELDS.len() - 1 { 19. } else { 5. },
                p.high,
            );
            let hint = rect(x + 11., top + 11., 24., 24.);
            c.fill(hint, 8., p.card);
            c.center(hint, key, Font::SmallMono, p.fg);
            c.label(
                rect(x + 44., top, 66., 46.),
                Sort::pick(i, false).label(),
                Font::Heavy,
                p.ink,
            );
            for (j, label) in [tr!("По возрастанию"), tr!("По убыванию")]
                .iter()
                .enumerate()
            {
                let sort = Sort::pick(i, j == 1);
                let a = SortBy(sort);
                let active = sort == d.sort;
                let down = d.down == Some(a);
                let r = rect(x + 110. + j as f32 * step, top + 5., step - 5., 36.);
                let bg = if active {
                    p.fg
                } else if down || d.hover == Some(a) {
                    p.sel
                } else {
                    p.card
                };
                let fg = if active { p.on } else { p.ink };
                c.fill(
                    r,
                    if down {
                        9.
                    } else if active {
                        18.
                    } else {
                        13.
                    },
                    bg,
                );
                c.center(r, label, Font::Heavy, fg);
                self.bind(r, a);
            }
        }
        let top = area.y + 338.;
        self.button(
            rect(x, top, 141., 44.),
            SortBy(Sort::MANUAL),
            tr!("Вручную"),
            "swap_horiz",
            d.sort == Sort::MANUAL,
        );
        self.small(
            rect(x + 156., top, w - 156., 22.),
            tr!("1–5 по возрастанию · Shift + 1–5 по убыванию"),
        );
        self.small(
            rect(x + 156., top + 22., w - 156., 22.),
            tr!("Перетащите строку · ПКМ открывает действия"),
        );
    }

    pub(super) fn sort_button(&self, r: Rect) {
        let sort = self.d.sort;
        self.button(
            r,
            Show(Panel::Sort),
            if r.w > 90. && sort != Sort::MANUAL {
                sort.label()
            } else {
                ""
            },
            "sort",
            false,
        );
        if r.w > 90. && sort != Sort::MANUAL {
            self.c.symbol(
                if sort.descending {
                    "keyboard_arrow_down"
                } else {
                    "arrow_upward"
                },
                rect(r.x + r.w - 24., r.y, 18., r.h),
                15.,
                self.p.sub,
            );
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Row {
    Folder { id: usize, count: usize },
    Host { index: usize, parent: usize },
}

struct Folder {
    host: usize,
    end: usize,
    depth: usize,
}

#[derive(Default)]
pub(super) struct Directory {
    paths: Vec<String>,
    folders: Vec<Folder>,
    rows: Vec<Row>,
}

pub(super) fn under(path: &str, parent: &str) -> bool {
    path == parent
        || path
            .strip_prefix(parent)
            .is_some_and(|s| s.starts_with('\\'))
}

impl Directory {
    fn sorted(hosts: &[HostInfo], sort: Sort, manual: &[String]) -> Self {
        let paths: Vec<_> = hosts
            .iter()
            .map(|h| crate::profiles::normalized_group(&h.group))
            .collect();
        let mut order: Vec<_> = (0..hosts.len()).collect();
        if sort.field == Field::Manual && !manual.is_empty() {
            use std::collections::HashMap;
            let ranks: HashMap<_, _> = manual.iter().enumerate().map(|(i, k)| (k, i)).collect();
            order.sort_by_cached_key(|&i| {
                ranks
                    .get(&preferences::identity(&hosts[i].group, &hosts[i].name))
                    .copied()
                    .unwrap_or(usize::MAX)
            });
            // First member sets the rank of each ancestor, keeping nested branches contiguous.
            let mut ids = HashMap::new();
            let mut branch = vec![Vec::new(); hosts.len()];
            for &i in &order {
                let mut parent = 0;
                for part in paths[i].split('\\') {
                    let next = ids.len() + 1;
                    parent = *ids.entry((parent, part)).or_insert(next);
                    branch[i].push(parent);
                }
            }
            order.sort_by(|&a, &b| branch[a].cmp(&branch[b]));
        } else {
            sort.order(hosts, &mut order);
            order.sort_by(|&a, &b| paths[a].split('\\').cmp(paths[b].split('\\')));
        }
        let mut tree = Self {
            paths,
            ..Default::default()
        };
        let mut stack = Vec::<usize>::new();
        for index in order {
            let path = &tree.paths[index];
            let mut end = 0;
            for (depth, part) in path.split('\\').enumerate() {
                end += usize::from(depth > 0) + part.len();
                if let Some(&row) = stack.get(depth)
                    && let Row::Folder { id, .. } = tree.rows[row]
                    && tree.path(id) != &path[..end]
                {
                    stack.truncate(depth);
                }
                if depth == stack.len() {
                    let id = tree.folders.len();
                    tree.folders.push(Folder {
                        host: index,
                        end,
                        depth,
                    });
                    stack.push(tree.rows.len());
                    tree.rows.push(Row::Folder { id, count: 0 });
                }
                if let Row::Folder { count, .. } = &mut tree.rows[stack[depth]] {
                    *count += 1;
                }
            }
            tree.rows.push(Row::Host {
                index,
                parent: *stack.last().unwrap(),
            });
        }
        tree
    }

    pub(super) fn rows(&self) -> &[Row] {
        &self.rows
    }
    pub(super) fn hosts(&self) -> impl Iterator<Item = usize> + '_ {
        self.rows.iter().filter_map(|row| match row {
            Row::Host { index, .. } => Some(*index),
            _ => None,
        })
    }

    pub(super) fn group(&self, index: usize) -> &str {
        &self.paths[index]
    }

    pub(super) fn folder(&self, id: usize) -> Option<&str> {
        self.folders.get(id).map(|_| self.path(id))
    }

    pub(super) fn first_host(&self) -> usize {
        self.folders.first().map_or(0, |f| f.host)
    }

    pub(super) fn path(&self, id: usize) -> &str {
        let f = &self.folders[id];
        &self.paths[f.host][..f.end]
    }

    pub(super) fn depth(&self, id: usize) -> usize {
        self.folders[id].depth
    }
}

impl Desk {
    pub(super) fn rebuild_directory(&mut self) {
        self.book_drag = None;
        self.directory = Directory::sorted(&self.saved, self.sort, &self.host_order);
    }
    pub(super) fn directory(&self) -> &Directory {
        &self.directory
    }

    fn accepts(&self, i: usize, h: &HostInfo, query: &str) -> bool {
        (self.scope == 0
            || (self.scope == 1 && h.online)
            || (self.scope == 2 && self.pins.contains(&i)))
            && (query.is_empty() || h.matches_lowercase(query))
    }

    pub(super) fn filtered_profiles(&self) -> Vec<usize> {
        let query = self.query.trim().to_lowercase();
        self.saved
            .iter()
            .enumerate()
            .filter_map(|(i, h)| self.accepts(i, h, &query).then_some(i))
            .collect()
    }

    pub(super) fn folder_profiles(&self, id: usize) -> Vec<usize> {
        if id >= self.directory.folders.len() {
            return vec![];
        }
        let path = self.directory.path(id);
        self.filtered_profiles()
            .into_iter()
            .filter(|&i| under(&self.directory.paths[i], path))
            .collect()
    }

    pub(super) fn fold_all(&mut self, closed: bool) {
        self.folded.clear();
        if closed {
            for (id, folder) in self.directory.folders.iter().enumerate() {
                if folder.depth == 0 {
                    self.folded.insert(self.directory.path(id).to_owned());
                }
            }
        }
        self.offset = 0;
    }

    pub(super) fn toggle_folder(&mut self, id: usize) {
        if self.query.trim().is_empty() && id < self.directory().folders.len() {
            let path = self.directory().path(id).to_owned();
            if !self.folded.remove(&path) {
                let hosts = &self.saved;
                let start = self
                    .host_rows(hosts)
                    .iter()
                    .position(|row| matches!(row, Row::Folder {id: i, ..} if *i == id));
                if let Some(start) = start {
                    self.offset = self.offset.min(start);
                }
                self.folded.insert(path);
            }
            self.scroll_hosts(0);
        }
    }

    pub(super) fn host_rows(&self, hosts: &[HostInfo]) -> Cow<'_, [Row]> {
        let tree = self.directory();
        let query = self.query.trim().to_lowercase();
        if self.scope == 0 && query.is_empty() && self.folded.is_empty() {
            return Cow::Borrowed(&tree.rows);
        }
        let mut rows = Vec::new();
        let mut parents = Vec::new();
        let mut closed = None;
        for &row in &tree.rows {
            match row {
                Row::Folder { id, .. } => {
                    let depth = tree.depth(id);
                    if closed.is_some_and(|d| d < depth) {
                        continue;
                    }
                    closed =
                        (query.is_empty() && self.folded.contains(tree.path(id))).then_some(depth);
                    parents.truncate(depth);
                    parents.push(rows.len());
                    rows.push(Row::Folder { id, count: 0 });
                }
                Row::Host { index, .. } if self.accepts(index, &hosts[index], &query) => {
                    for &n in &parents {
                        if let Row::Folder { count, .. } = &mut rows[n] {
                            *count += 1;
                        }
                    }
                    if closed.is_none() {
                        rows.push(Row::Host {
                            index,
                            parent: *parents.last().unwrap(),
                        });
                    }
                }
                _ => {}
            }
        }
        // Keep host references to their heading valid after removing empty branches.
        let mut parent = 0;
        let mut position = 0;
        rows.retain_mut(|row| {
            match row {
                Row::Folder { count: 0, .. } => return false,
                Row::Folder { .. } => parent = position,
                Row::Host { parent: p, .. } => *p = parent,
            }
            position += 1;
            true
        });
        Cow::Owned(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{import, profiles::Book};
    use std::fmt::Write;

    #[test]
    fn nested_import_survives_reload_filters_and_parent_collapse() -> std::io::Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("profiles.tsv");
        let mut data = String::new();
        for n in 0..300 {
            let group = match n % 5 {
                0 => "Москва",
                1 => r"Москва\ЦОД\API",
                2 => r"Москва\ЦОД\БД",
                3 => "Москва-2/ЦОД/API",
                _ => "Резерв/ЦОД/API",
            };
            writeln!(
                data,
                "[Bookmarks{n}]\nSubRep={group}\nnode-{n}=#109#0%node-{n}.invalid%22%guest"
            )
            .unwrap();
        }
        let report = import::parse(&data);
        assert_eq!((report.items.len(), report.skipped), (300, 0));
        Book::open(path.clone())?.save(report.items)?;
        let book = Book::open(path)?;
        let mut desk = Desk::new();
        desk.sync_profiles(&book);
        let id = |d: &Desk, path: &str| {
            (0..d.directory.folders.len())
                .find(|&i| d.directory.path(i) == path)
                .unwrap()
        };
        assert_eq!(book.entries[desk.selected].group, "Москва");
        let moscow = id(&desk, "Москва");
        let child = id(&desk, r"Москва\ЦОД");
        assert_eq!(desk.folder_profiles(moscow).len(), 180);
        assert_eq!(desk.folder_profiles(child).len(), 120);
        assert!(matches!(desk.host_rows(&desk.saved), Cow::Borrowed(_)));
        desk.fold_all(true);
        assert_eq!(desk.host_rows(&desk.saved).len(), 3);
        desk.fold_all(false);
        desk.toggle_folder(child);
        desk.toggle_folder(moscow);
        let rows = desk.host_rows(&desk.saved);
        assert_eq!(
            rows[0],
            Row::Folder {
                id: moscow,
                count: 180
            }
        );
        assert_eq!(
            rows.iter()
                .filter(|r| matches!(r, Row::Host { .. }))
                .count(),
            120
        );
        assert_eq!(desk.folder_profiles(moscow).len(), 180);
        desk.toggle_folder(moscow);
        assert!(desk.folded.contains(r"Москва\ЦОД"));
        let selected = book
            .entries
            .iter()
            .position(|p| p.name == "node-1")
            .unwrap();
        desk.query = "  цОд  ".into();
        desk.scope = 2;
        desk.pins = [selected].into();
        let rows = desk.host_rows(&desk.saved);
        assert_eq!(rows.len(), 4);
        assert_eq!(
            rows[1],
            Row::Folder {
                id: child,
                count: 1
            }
        );
        assert_eq!(
            rows[3],
            Row::Host {
                index: selected,
                parent: 2
            }
        );
        assert_eq!(desk.folder_profiles(moscow), vec![selected]);
        assert!(desk.folder_profiles(id(&desk, "Москва-2")).is_empty());
        desk.query.clear();
        assert_eq!(desk.host_rows(&desk.saved).len(), 2);
        desk.toggle_folder(child);
        assert_eq!(desk.host_rows(&desk.saved).len(), 4);
        Ok(())
    }
}
