use super::*;
use veyra_ssh::{
    Directory, Session,
    sftp::{Request, Update},
};

#[derive(Default)]
pub(super) struct Follow {
    pub(super) paused: bool,
    pub(super) unavailable: bool,
    active: bool,
    sequence: u64,
    busy: bool,
    output: bool,
    last: Option<String>,
    target: Option<String>,
    listing: Option<u64>,
}

impl Follow {
    fn invalidate(&mut self) {
        self.sequence = self.sequence.wrapping_add(1).max(1);
        self.busy = false;
        self.output = false;
        self.target = None;
    }

    pub(super) fn manual(&mut self, s: &Session) {
        self.invalidate();
        s.directory(0);
    }

    fn request(&mut self, s: &Session) {
        if self.active {
            self.invalidate();
            s.directory(self.sequence);
        }
    }

    fn set_active(&mut self, visible: bool, s: &Session) {
        let active = visible && !self.paused;
        if active == self.active {
            return;
        }
        self.active = active;
        self.unavailable = false;
        self.last = None;
        if active {
            self.request(s)
        } else {
            self.manual(s)
        }
    }

    fn receive(&mut self, id: u64, dir: Directory) {
        if id != self.sequence || !self.active {
            return;
        }
        self.unavailable = dir == Directory::Unavailable;
        self.busy = false;
        match dir {
            Directory::Path(path) if self.last.as_ref() != Some(&path) => self.target = Some(path),
            Directory::Busy => self.busy = true,
            _ => {}
        }
    }
}

impl Browser {
    fn free_to_follow(&self, d: &Desk) -> bool {
        self.follow.active
            && d.docked
            && d.page == Terminal
            && d.panel.is_none()
            && d.down.is_none()
            && !self.loading[1]
            && !self.pending
            && self.files.pick.is_none()
    }
    pub(super) fn follow_pending(&mut self, d: &Desk, s: &Session) {
        if self.follow.listing.is_some() || !self.free_to_follow(d) {
            return;
        }
        let Some(path) = self.follow.target.take() else {
            return;
        };
        if path == self.files.paths[1] {
            self.follow.last = Some(path);
        } else if s.files(Request::Follow(self.follow.sequence, path)) {
            self.follow.listing = Some(self.follow.sequence);
        } else {
            self.follow.unavailable = true;
        }
    }

    // Keep the old list visible and interactive until the final directory is ready.
    pub(super) fn follow_result(
        &mut self,
        d: &Desk,
        id: u64,
        dir: Option<veyra_ssh::sftp::Directory>,
    ) -> Option<Update> {
        if self.follow.listing.take() != Some(id) || id != self.follow.sequence {
            return None;
        }
        let Some(dir) = dir else {
            self.follow.unavailable = true;
            return None;
        };
        if !self.free_to_follow(d) {
            self.follow.target = Some(dir.path);
            return None;
        }
        self.follow.last = Some(dir.path.clone());
        (dir.path != self.files.paths[1]).then_some(Update::Listed(true, Ok(dir)))
    }

    pub(crate) fn terminal_input(&mut self, s: &Session) {
        self.follow.request(s);
    }

    pub(crate) fn terminal_output(&mut self, s: &Session, bytes: &[u8]) {
        if !self.follow.active {
            return;
        }
        self.follow.output = true;
        // An OSC prompt can wake a fresh probe. Its untrusted path is never used.
        if self.follow.busy || bytes.windows(4).any(|b| b == b"\x1b]7;") {
            self.follow.request(s);
            self.follow.busy = true;
        }
    }
}

impl Workspace {
    pub(crate) fn sync_follow(&mut self) {
        for (i, t) in self.tabs.iter_mut().enumerate() {
            if let (Some(b), Some(s)) = (&mut t.browser, &t.session) {
                b.follow
                    .set_active(i == self.current && self.desk.docked, s);
                b.follow_pending(&self.desk, s);
            }
        }
    }

    pub(super) fn toggle_follow(&mut self) {
        if self.desk.docked
            && let Some(b) = &mut self.tabs[self.current].browser
        {
            b.follow.paused = !b.follow.paused;
            self.sync_follow();
        }
    }

    pub(crate) fn directory(&mut self, i: usize, id: u64, dir: Directory) {
        let tab = &mut self.tabs[i];
        if i == self.current
            && let (Some(b), Some(s)) = (&mut tab.browser, &tab.session)
        {
            b.follow.receive(id, dir);
            if b.follow.busy && b.follow.output {
                b.follow.request(s);
            }
            b.follow_pending(&self.desk, s);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn superseded_and_repeated_directories_leave_the_list_alone() {
        let mut f = Follow {
            active: true,
            ..Default::default()
        };
        f.invalidate();
        let id = f.sequence;
        f.invalidate();
        f.receive(id, Directory::Path("/obsolete".into()));
        assert!(f.target.is_none());
        f.receive(f.sequence, Directory::Path("/srv".into()));
        assert_eq!(f.target.as_deref(), Some("/srv"));
        f.last = f.target.take();
        f.invalidate();
        f.receive(f.sequence, Directory::Path("/srv".into()));
        assert!(f.target.is_none());
        f.receive(f.sequence, Directory::Busy);
        assert!(f.busy);
    }
    #[test]
    fn stale_drags_and_pauses_never_replace_a_listing() {
        let mut b = Browser::new();
        let mut desk = Desk::new();
        desk.page = Terminal;
        desk.docked = true;
        b.follow.active = true;
        b.follow.sequence = 2;
        let dir = || {
            Some(veyra_ssh::sftp::Directory {
                path: "/tmp".into(),
                entries: vec![],
            })
        };
        b.follow.listing = Some(1);
        assert!(b.follow_result(&desk, 1, dir()).is_none());
        b.follow.listing = Some(2);
        desk.down = Some(Select(1, 1));
        assert!(b.follow_result(&desk, 2, dir()).is_none());
        b.follow.listing = Some(2);
        assert_eq!(b.follow.target.as_deref(), Some("/tmp"));
        desk.down = None;
        b.follow.active = false;
        assert!(b.follow_result(&desk, 2, dir()).is_none());
        b.follow.active = true;
        b.follow.listing = Some(2);
        assert!(matches!(
            b.follow_result(&desk, 2, dir()),
            Some(Update::Listed(true, Ok(_)))
        ));
    }
}
