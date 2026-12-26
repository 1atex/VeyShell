use super::*;
use crate::{native::dialog, profiles::Profile};
use marks::Markers;
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};
use veyra_i18n::tr;
use windows::Win32::UI::WindowsAndMessaging::{KillTimer, MB_ICONWARNING, SetTimer};

pub(crate) const TIMER: usize = crate::motion::TIMER + 2;
const GRACE: Duration = Duration::from_secs(12);

type Order = (folders::Sort, Vec<String>);
enum Change {
    Markers(Profile, Markers),
    Order(Order),
    Names(Option<Order>),
    Removed {
        rows: Vec<(Profile, Markers)>,
        expires: Instant,
    },
}

#[derive(Default)]
pub(crate) struct History(VecDeque<Change>);

impl History {
    pub(super) fn available(&self) -> bool {
        !self.0.is_empty()
    }
    pub(super) fn deleting(&self) -> bool {
        self.0.iter().any(|e| matches!(e, Change::Removed { .. }))
    }
    pub(super) fn markers(&mut self, p: &Profile, was: Markers) {
        self.record(Change::Markers(p.clone(), was));
    }
    pub(super) fn names(&mut self) {
        self.record(Change::Names(None));
    }
    pub(super) fn order(&mut self, previous: Order, moved: bool) {
        if moved && let Some(Change::Names(order)) = self.0.back_mut() {
            *order = Some(previous);
        } else {
            self.record(Change::Order(previous));
        }
    }
    fn pending_account(&self, p: &Profile) -> bool {
        self.0.iter().any(|e| match e {
            Change::Removed { rows, .. } => rows
                .iter()
                .any(|(q, _)| crate::access::matches_account(p, q)),
            _ => false,
        })
    }
    fn record(&mut self, c: Change) {
        if !matches!(c, Change::Removed { .. })
            && self
                .0
                .iter()
                .filter(|v| !matches!(v, Change::Removed { .. }))
                .count()
                >= 10
            && let Some(index) = self
                .0
                .iter()
                .position(|v| !matches!(v, Change::Removed { .. }))
        {
            self.0.remove(index);
        }
        self.0.push_back(c);
    }
}

fn recover(current: &[Profile], rows: &[(Profile, Markers)]) -> Result<Vec<Profile>, String> {
    if rows
        .iter()
        .any(|(p, _)| current.iter().any(|q| q.conflicts(p)))
    {
        return Err(tr!("Одно из имён уже занято. Профили остались без изменений.").into());
    }
    let mut next = current.to_vec();
    next.extend(rows.iter().map(|(p, _)| p.clone()));
    Ok(next)
}

impl Workspace {
    pub(crate) fn remove_profiles(&mut self, indices: &[usize]) -> std::io::Result<()> {
        let mut removed = Vec::new();
        let mut keep = Vec::new();
        let mut mask = vec![false; self.book.entries.len()];
        for &i in indices {
            if let Some(slot) = mask.get_mut(i) {
                *slot = true;
            }
        }
        for (i, p) in self.book.entries.iter().enumerate() {
            if mask[i] {
                removed.push((p.clone(), self.desk.markers(i)));
            } else {
                keep.push(p.clone())
            }
        }
        if removed.is_empty() {
            return Ok(());
        }
        self.book.save(keep)?;
        for (p, _) in &removed {
            self.cancel_country(p);
        }
        self.changes.record(Change::Removed {
            rows: removed,
            expires: Instant::now() + GRACE,
        });
        self.arm_removal();
        self.desk.sync_profiles(&self.book);
        self.desk.scroll_hosts(0);
        self.save_preferences();
        self.layout();
        Ok(())
    }

    pub(crate) fn arm_removal(&mut self) {
        unsafe {
            let _ = KillTimer(Some(self.hwnd), TIMER);
            if let Some(deadline) = self.changes.0.iter().find_map(|e| match e {
                Change::Removed { expires, .. } => Some(*expires),
                _ => None,
            }) {
                let delay = deadline
                    .saturating_duration_since(Instant::now())
                    .as_millis() as u32
                    + 1;
                if SetTimer(Some(self.hwnd), TIMER, delay, None) == 0 {
                    self.expire_deletions(true)
                }
            }
        }
    }

    pub(crate) fn expire_deletions(&mut self, all: bool) {
        let now = Instant::now();
        let mut refresh = false;
        while let Some(i) = self
            .changes
            .0
            .iter()
            .position(|e| matches!(e,Change::Removed{expires,..} if all||*expires<=now))
        {
            let Some(Change::Removed { rows, .. }) = self.changes.0.remove(i) else {
                unreachable!()
            };
            for (p, _) in rows {
                if self.book.entries.contains(&p) {
                    continue;
                }
                if !self.changes.pending_account(&p) {
                    self.release_access(&p);
                }
                for tab in self.tabs.iter_mut().chain(self.closed.tabs_mut()) {
                    if tab.selected.as_ref() == Some(&p) {
                        tab.selected = None;
                    }
                }
            }
            refresh = true;
        }
        if refresh {
            self.arm_removal();
            self.redraw();
        }
    }

    pub(super) fn undo_book(&mut self) {
        let Some(change) = self.changes.0.pop_back() else {
            self.undo_labels();
            return;
        };
        let d = &mut self.desk;
        let order = match change {
            Change::Removed { rows, expires } => {
                let result = recover(&self.book.entries, &rows)
                    .and_then(|next| self.book.save(next).map_err(|e| e.to_string()));
                if let Err(e) = result {
                    self.changes.0.push_back(Change::Removed { rows, expires });
                    dialog(self.hwnd, &e, MB_ICONWARNING);
                    return;
                }
                d.sync_profiles(&self.book);
                d.folded.clear();
                d.scope = 0;
                d.query.clear();
                for (p, markers) in rows.iter().rev() {
                    if let Ok(i) = self
                        .book
                        .entries
                        .binary_search_by(|q| (&q.group, &q.name).cmp(&(&p.group, &p.name)))
                    {
                        d.set_markers(i, *markers);
                        d.selected = i;
                    }
                }
                d.offset = d
                    .host_rows(&d.saved)
                    .iter()
                    .position(|r| matches!(r,folders::Row::Host{index,..} if *index==d.selected))
                    .unwrap_or(0)
                    .saturating_sub(2);
                d.scroll_hosts(0);
                self.arm_removal();
                None
            }
            Change::Markers(p, was) => {
                if let Some(i) = self
                    .book
                    .entries
                    .iter()
                    .position(|q| q.same_endpoint(&p) && q.name == p.name && q.group == p.group)
                {
                    d.set_markers(i, was);
                }
                None
            }
            Change::Order(previous) => Some(previous),
            Change::Names(previous) => match self.undo_labels() {
                operations::UndoNames::Applied => previous,
                operations::UndoNames::Skipped => None,
                operations::UndoNames::Cancelled => {
                    self.changes.0.push_back(Change::Names(previous));
                    return;
                }
            },
        };
        if let Some((sort, ids)) = order {
            self.desk.host_order = ids;
            self.desk.sort = sort;
            self.desk.rebuild_directory();
        }
        self.save_preferences();
        self.layout();
    }
}

impl Frame<'_> {
    pub(super) fn undo_bar(&self) {
        let (action, label) = if !self.app.closed.is_empty() {
            (RestoreTab, tr!("Вкладка закрыта"))
        } else if let Some(Change::Removed { rows, .. }) = self.app.changes.0.back() {
            (
                UndoLabels,
                if rows.len() == 1 {
                    tr!("Сервер удалён")
                } else {
                    tr!("Серверы удалены")
                },
            )
        } else {
            return;
        };
        let bar = rect((self.d.width - 394.) / 2., self.d.height - 74., 394., 54.);
        self.c.fill(bar.inset(-1.), 22., self.p.sub);
        self.c.fill(bar, 22., self.p.high);
        self.text(rect(bar.x + 18., bar.y, 178., 54.), label);
        self.button(
            rect(bar.x + 193., bar.y + 7., 193., 40.),
            action,
            tr!("Отменить · Ctrl+Z"),
            "",
            true,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn profile(group: &str) -> Profile {
        Profile {
            group: group.into(),
            name: "web".into(),
            host: "web.invalid".into(),
            port: 22,
            user: "deploy".into(),
            badge: Default::default(),
        }
    }
    #[test]
    fn deleted_branch_is_restored_together_or_not_at_all() {
        let rows = [
            (profile("prod"), Markers::default()),
            (profile("prod/db"), Markers::default()),
        ];
        let book = [profile("prod2")];
        assert_eq!(recover(&book, &rows).unwrap().len(), 3);
        assert!(recover(&[profile("prod/db")], &rows).is_err());
    }
}
