use super::*;
use veyra_i18n::tr;

pub(super) trait Row {
    fn key(&self) -> &str;
    fn name(&self) -> &str;
    fn description(&self) -> &str;
    fn display_state(&self) -> &str;
    fn running(&self) -> bool;
    fn fault(&self) -> bool;
    fn extra_search(&self) -> &str {
        ""
    }
    fn in_secondary_scope(&self) -> bool {
        self.fault()
    }
    fn breakdown(_rows: &[Self]) -> String
    where
        Self: Sized,
    {
        String::new()
    }
}
impl Row for Container {
    fn key(&self) -> &str {
        &self.id
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn description(&self) -> &str {
        &self.image
    }
    fn display_state(&self) -> &str {
        &self.status
    }
    fn running(&self) -> bool {
        self.state == "running"
    }
    fn extra_search(&self) -> &str {
        &self.ports
    }
    fn breakdown(rows: &[Self]) -> String {
        if rows.first().is_some_and(Container::jail) {
            return String::new();
        }
        let count = |state: &str| rows.iter().filter(|c| c.state == state).count();
        let unhealthy = rows.iter().filter(|c| c.running() && c.fault()).count();
        tr!(format!(
            " · running с unhealthy {unhealthy}, restarting {}, dead {}, exited {}",
            count("restarting"),
            count("dead"),
            count("exited")
        ))
    }
    fn fault(&self) -> bool {
        matches!(self.state.as_str(), "dead" | "restarting")
            || self.status.contains("unhealthy")
            || (self.state == "exited" && !self.status.starts_with("Exited (0)"))
    }
}
impl Row for Unit {
    fn key(&self) -> &str {
        &self.name
    }
    fn name(&self) -> &str {
        if self.load == "enabled" {
            &self.name
        } else {
            self.name.trim_end_matches(".service")
        }
    }
    fn description(&self) -> &str {
        &self.description
    }
    fn display_state(&self) -> &str {
        &self.sub
    }
    fn running(&self) -> bool {
        self.active == "active"
    }
    fn fault(&self) -> bool {
        self.active == "failed" || self.load == "error"
    }
    fn in_secondary_scope(&self) -> bool {
        if self.load == "enabled" {
            self.sub == "stopped"
        } else {
            self.fault()
        }
    }
}

pub(super) struct List<R> {
    rows: Vec<R>,
    filtered: Vec<usize>,
    selected: Option<usize>,
    offset: usize,
    scope: usize,
    updated: Option<std::time::Instant>,
    pub query: String,
    pub error: String,
}
impl<R> Default for List<R> {
    fn default() -> Self {
        Self {
            rows: vec![],
            filtered: vec![],
            selected: None,
            offset: 0,
            scope: 0,
            updated: None,
            query: String::new(),
            error: String::new(),
        }
    }
}
impl<R: Row> List<R> {
    pub(super) fn summary(&self, label: &str) -> Option<context::Summary> {
        let age = self.updated?.elapsed().as_secs();
        if !self.error.is_empty() {
            return None;
        }
        let active = self.rows.iter().filter(|r| r.running()).count();
        let faults = self.rows.iter().filter(|r| r.fault()).count();
        Some(context::Summary {
            brief: tr!(format!(
                "Активны {active} из {}   ·   Сбои {faults}",
                self.rows.len()
            )),
            message: tr!(format!(
                "{label} · в выборке {}, активны {active}, признаки сбоя у {faults}{} · {age} с назад",
                self.rows.len(),
                R::breakdown(&self.rows)
            )),
        })
    }
    pub(super) fn candidates(&self) -> impl Iterator<Item = &R> {
        self.rows.iter().filter(|r| r.fault())
    }
    fn selected(&self) -> Option<&R> {
        self.rows.get(self.selected?)
    }
    pub fn update(&mut self, rows: Result<Vec<R>, String>) {
        self.updated = Some(std::time::Instant::now());
        match rows {
            Ok(rows) => {
                self.error.clear();
                let key = self.selected().map(|r| r.key().to_owned());
                self.rows = rows;
                self.selected = key.and_then(|key| self.rows.iter().position(|v| v.key() == key));
                self.refilter();
            }
            Err(e) => {
                self.error = e;
                self.rows.clear();
                self.reset();
            }
        }
    }
    fn refilter(&mut self) {
        let q = self.query.to_lowercase();
        self.filtered.clear();
        for (i, r) in self.rows.iter().enumerate() {
            if self.scope == 1 && !r.running() || self.scope == 2 && !r.in_secondary_scope() {
                continue;
            }
            if q.is_empty()
                || [
                    r.name(),
                    r.description(),
                    r.display_state(),
                    r.key(),
                    r.extra_search(),
                ]
                .iter()
                .any(|s| s.to_lowercase().contains(&q))
            {
                self.filtered.push(i);
            }
        }
        self.offset = self.offset.min(self.filtered.len().saturating_sub(1));
        if self.selected.is_none_or(|i| !self.filtered.contains(&i)) {
            self.selected = self.filtered.get(self.offset).copied();
        }
    }
    pub fn reset(&mut self) {
        self.offset = 0;
        self.selected = None;
        self.refilter();
    }
    pub fn action(&mut self, op: Op, visible: usize) {
        match op {
            Op::Scope(i) => {
                self.scope = i;
                self.reset();
            }
            Op::Pick(i) if self.filtered.contains(&i) => self.selected = Some(i),
            Op::Scroll(step) => {
                let max = self.filtered.len().saturating_sub(visible);
                self.offset = self.offset.min(max).saturating_add_signed(step).min(max)
            }
            _ => {}
        }
    }
}
impl Monitor {
    fn usage(&self, item: &Container) -> Option<&Stats> {
        if self.freebsd || item.jail() || !item.running() {
            return None;
        }
        self.stats.iter().find(|s| s.id == item.id)
    }
    pub(super) fn selected(&self, page: Page) -> Option<(Source, String)> {
        match page {
            Docker => self
                .docker
                .selected()
                .filter(|c| !self.freebsd && !c.kubernetes() && !c.jail())
                .map(|c| (Source::Docker(c.id.clone()), c.name.clone())),
            Services => {
                let unit = self.units.selected()?;
                let source = if self.freebsd {
                    if unit.load != "enabled" || !matches!(unit.sub.as_str(), "running" | "stopped")
                    {
                        return None;
                    }
                    Source::Rc(unit.name.clone())
                } else {
                    Source::Service(unit.name.clone())
                };
                Some((source, unit.name.clone()))
            }
            _ => None,
        }
    }
    pub(super) fn details(&self, page: Page) -> Option<String> {
        if page == Docker {
            let c = self.docker.selected()?;
            if c.jail() {
                return Some(format!(
                    "FreeBSD jail · {}\n{}\nHostname   {}\nIP   {}",
                    c.status,
                    c.name,
                    c.image,
                    ports(c)
                ));
            }
            if c.kubernetes() {
                return Some(format!("Kubernetes\n{}\n{}\n{}", c.name, c.image, c.status));
            }
            let mut text = tr!(format!(
                "{}\n{}\n\n{}\n{} · {}\n\nПорты   {}",
                c.name,
                c.id,
                c.image,
                c.state,
                c.status,
                ports(c)
            ));
            if let Some(s) = self.usage(c) {
                text += &tr!(format!(
                    "\n\nПоследний снимок Docker\nCPU   {}\nRAM   {}\nСеть   {}\nВвод-вывод   {}\nPID   {}",
                    s.cpu, s.memory, s.net, s.io, s.pids
                ));
            }
            Some(text)
        } else {
            let u = self.units.selected()?;
            Some(format!(
                "{}\n\n{}\n\n{} · {} · {}",
                u.name, u.description, u.load, u.active, u.sub
            ))
        }
    }
}
fn ports(c: &Container) -> &str {
    if c.ports.is_empty() { "—" } else { &c.ports }
}
pub(super) fn layout(b: Rect, docker: bool) -> (Rect, f32, usize) {
    let strip = if docker { 158. } else { 128. };
    let table = rect(b.x, b.y + 51., b.w, b.h - 61. - strip);
    let step = if table.h > 340. { 47. } else { 37. };
    (
        table,
        step,
        ((table.h - 45.) / step).floor().max(1.) as usize,
    )
}
impl Frame<'_> {
    pub(super) fn inventory(&self, b: Rect, m: &Monitor, page: Page) {
        let (c, p) = (self.c, &self.p);
        let (x, y, w) = (b.x, b.y, b.w);
        let end = x + w;
        let docker = page == Docker;
        let jails = docker && m.freebsd;
        let (query, scope) = if docker {
            (&m.docker.query, m.docker.scope)
        } else {
            (&m.units.query, m.units.scope)
        };
        let space = if docker && !jails {
            if m.cluster {
                79.
            } else if w >= 690. {
                209.
            } else {
                125.
            }
        } else {
            0.
        };
        self.filter(
            rect(x, y, if jails { w } else { w - 314. - space }, 40.),
            query,
            if jails {
                tr!("Поиск jail")
            } else if docker {
                tr!("Поиск контейнера")
            } else {
                tr!("Поиск службы")
            },
        );
        if !jails {
            self.segments(
                rect(end - 303. - space, y, 303., 40.),
                &[
                    tr!("Все"),
                    tr!("Активны"),
                    if m.freebsd {
                        tr!("Остановлены")
                    } else {
                        tr!("Сбои")
                    },
                ],
                scope,
                |i| Watch(Op::Scope(i)),
            );
        }
        if docker && !jails {
            self.button(
                rect(end - 73., y, 73., 40.),
                Watch(Op::Cluster),
                "K8s",
                "",
                m.cluster,
            );
        }
        if docker && space == 125. {
            self.ib(end - 119., y, Watch(Op::Stats), "equalizer");
        } else if docker && space > 125. {
            self.button(
                rect(end - 202., y, 123., 40.),
                Watch(Op::Stats),
                if m.pending {
                    tr!("Загрузка…")
                } else {
                    tr!("CPU и RAM")
                },
                "equalizer",
                false,
            );
        }
        let (table, step, visible) = layout(b, docker);
        let strip = b.h - table.h - 61.;
        c.fill(table, 22., p.card);
        if docker {
            self.draw_rows(table, &m.docker, step, visible, jails);
        } else {
            self.draw_rows(table, &m.units, step, visible, false);
        }
        if docker && let Some(item) = m.docker.selected().filter(|c| c.kubernetes() || c.jail()) {
            let top = y + b.h - strip;
            c.fill(rect(x, top, w, strip), 22., p.warm);
            c.label(
                rect(x + 18., top + 10., w - 96., 32.),
                &item.name,
                Font::Title,
                p.ink,
            );
            self.ib(end - 52., top + 7., Watch(Op::Details), "more_horiz");
            self.text(rect(x + 18., top + 47., w - 36., 25.), &item.image);
            let status = if item.jail() {
                format!("{}   ·   IP   {}", item.status, ports(item))
            } else {
                item.status.clone()
            };
            self.text(rect(x + 18., top + 78., w - 36., 25.), &status);
            self.small(
                rect(x + 18., top + 108., w - 36., 30.),
                if item.jail() {
                    tr!("FreeBSD jails · только чтение")
                } else if m.cluster {
                    tr!("Kubernetes · текущий контекст kubectl · только чтение")
                } else {
                    tr!("Kubernetes · локальный узел · только чтение")
                },
            );
            return;
        }
        let selected = m.selected(page);
        let name = match &selected {
            Some((_, name)) => name,
            None if m.freebsd && !docker => {
                let Some(item) = m.units.selected() else {
                    return;
                };
                &item.name
            }
            None => return,
        };
        let top = y + b.h - strip;
        let r = rect(x, top, w, strip);
        c.fill(r, 22., p.warm);
        let (active, description, extra) = if let Some((Source::Docker(id), _)) = &selected {
            let item = m.docker.selected().unwrap();
            let usage = m.usage(item).map_or_else(
                || format!("{}   ·   {}", &id[..12], item.image),
                |s| {
                    tr!(format!(
                        "Снимок    CPU  {}      RAM  {}      Сеть  {}      PID  {}",
                        s.cpu, s.memory, s.net, s.pids
                    ))
                },
            );
            (
                item.running(),
                tr!(format!("{}   ·   Порты   {}", item.status, ports(item))),
                Some(usage),
            )
        } else {
            let item = m.units.selected().unwrap();
            let description = if m.freebsd {
                format!("{}   ·   {}", item.sub, item.description)
            } else {
                format!(
                    "{}   ·   {}   ·   {}",
                    item.active, item.sub, item.description
                )
            };
            (item.running(), description, None)
        };
        c.label(
            rect(x + 18., top + 10., w - 96., 32.),
            name,
            Font::Title,
            p.ink,
        );
        self.ib(end - 52., top + 7., Watch(Op::Details), "more_horiz");
        self.text(rect(x + 18., top + 42., w - 38., 25.), &description);
        if let Some(extra) = extra {
            c.label(
                rect(x + 18., top + 69., w - 36., 24.),
                &extra,
                Font::Heavy,
                p.fg,
            );
        }
        let y = top + strip - 53.;
        let system_log = m.freebsd && w >= 530.;
        self.button(
            rect(x + 14., y, if system_log { 190. } else { 118. }, 40.),
            Watch(if m.freebsd {
                Op::ShowLogs
            } else {
                Op::InspectLogs
            }),
            if system_log {
                tr!("Системный журнал")
            } else {
                tr!("Логи")
            },
            "article",
            true,
        );
        if !m.pending && selected.is_some() {
            self.button(
                rect(end - 311., y, 151., 40.),
                Watch(Op::Change(Action::Restart)),
                tr!("Перезапустить"),
                "restart_alt",
                false,
            );
            self.button(
                rect(end - 154., y, 140., 40.),
                Watch(Op::Change(if active {
                    Action::Stop
                } else {
                    Action::Start
                })),
                if active {
                    tr!("Остановить")
                } else {
                    tr!("Запустить")
                },
                if active { "stop" } else { "play_arrow" },
                false,
            );
        }
    }
    fn draw_rows<R: Row>(&self, b: Rect, list: &List<R>, step: f32, visible: usize, jails: bool) {
        let count = list.filtered.len();
        let (p, c) = (&self.p, self.c);
        let (x, y, w) = (b.x, b.y, b.w);
        let end = x + w;
        if count == 0 {
            let msg = if list.updated.is_none() {
                tr!("Запрос по SSH…")
            } else if !list.error.is_empty() {
                &list.error
            } else if list.rows.is_empty() {
                tr!("Список пуст")
            } else {
                tr!("Ничего не найдено")
            };
            c.center(b.inset(12.), msg, Font::Body, p.sub);
            return;
        }
        let from = list.offset.min(count.saturating_sub(visible));
        let mid = x + w * 0.36;
        let state = x + w * 0.71;
        self.small(
            rect(x + 20., y + 4., w * 0.35, 35.),
            &tr!(format!(
                "{}   ·   {}–{} из {count}",
                if jails {
                    "Jail"
                } else if self.d.page == Docker {
                    "Контейнер"
                } else {
                    "Служба"
                },
                from + 1,
                (from + visible).min(count)
            )),
        );
        self.small(
            rect(mid, y + 4., w * 0.32, 35.),
            if jails {
                "Hostname"
            } else if self.d.page == Docker {
                tr!("Образ")
            } else {
                tr!("Описание")
            },
        );
        self.small(
            rect(state, y + 4., w * 0.18, 35.),
            if jails {
                "JID"
            } else {
                tr!("Состояние")
            },
        );
        if from > 0 {
            self.ib(
                end - 84.,
                y + 3.,
                Watch(Op::Scroll(-(visible as isize))),
                "arrow_upward",
            );
        }
        if from + visible < count {
            self.ib(
                end - 47.,
                y + 3.,
                Watch(Op::Scroll(visible as isize)),
                "keyboard_arrow_down",
            );
        }
        for (pos, &i) in list.filtered.iter().skip(from).take(visible).enumerate() {
            let row = &list.rows[i];
            let hit = Watch(Op::Pick(i));
            let sel = Some(i) == list.selected;
            let block = rect(x + 7., y + 39. + step * pos as f32, w - 14., step - 3.);
            c.fill(
                block,
                if sel { 17. } else { 8. },
                if sel {
                    p.sel
                } else if self.d.hover == Some(hit) {
                    p.hover
                } else {
                    p.high
                },
            );
            let color = if row.fault() {
                p.error
            } else if row.running() {
                p.green
            } else {
                p.sub
            };
            c.dot(x + 24., block.y + block.h / 2., 4., color);
            c.label(
                rect(x + 39., block.y, mid - x - 48., block.h),
                row.name(),
                Font::Heavy,
                if sel { p.fg } else { p.ink },
            );
            self.small(
                rect(mid, block.y, state - mid - 12., block.h),
                row.description(),
            );
            c.label(
                rect(state, block.y, end - state - 19., block.h),
                row.display_state(),
                Font::Heavy,
                color,
            );
            self.bind(block, hit);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn freebsd_rc_unknown_status_has_details_but_no_action_target() {
        let mut m = Monitor {
            freebsd: true,
            ..Default::default()
        };
        let units = veyra_ssh::monitor::services::parse_freebsd_services(
            "/etc/rc.d/cleanvar\tunknown\n/etc/rc.d/syslogd\trunning\n/etc/rc.d/cron\tstopped\n",
        )
        .unwrap();
        m.units.update(Ok(units));
        assert!(m.selected(Services).is_none());
        assert!(m.details(Services).unwrap().contains("/etc/rc.d/cleanvar"));
        m.units.action(Op::Scope(1), 5);
        assert_eq!(
            m.selected(Services).unwrap().0,
            Source::Rc("syslogd".into())
        );
        m.units.action(Op::Scope(2), 5);
        assert_eq!(m.selected(Services).unwrap().0, Source::Rc("cron".into()));
        assert_eq!(m.units.filtered.len(), 1);
        assert_eq!(m.units.candidates().count(), 0);
    }

    #[test]
    fn jail_details_and_ip_search_do_not_enable_docker_actions() {
        let mut m = Monitor {
            freebsd: true,
            ..Default::default()
        };
        m.docker.update(Ok(vec![Container {
            id: "jail:1".into(),
            name: "demo".into(),
            image: "demo.test".into(),
            state: "running".into(),
            status: "JID 1".into(),
            ports: "192.0.2.1".into(),
        }]));
        m.docker.query = "192.0.2".into();
        m.docker.reset();
        assert!(m.selected(Docker).is_none());
        let details = m.details(Docker).unwrap();
        assert!(details.contains("demo.test") && details.contains("192.0.2.1"));
        let summary = m.docker.summary("Jails").unwrap().message;
        assert!(!summary.contains("demo") && !summary.contains("unhealthy"));
    }
    #[test]
    fn failed_refresh_and_stopped_containers_hide_stale_usage() {
        use veyra_ssh::monitor::services::{parse_docker, parse_stats};
        let id = "a".repeat(64);
        let mut container = parse_docker(&format!("{id}\tapp\tweb\trunning\tUp\t\n"))
            .unwrap()
            .remove(0);
        let stats = parse_stats(&format!("{id}\t42%\t1MiB\t0B\t0B\t1\n")).unwrap();
        let mut m = Monitor::default();
        m.update_stats(Ok(stats));
        assert_eq!(m.usage(&container).unwrap().cpu, "42%");
        container.state = "exited".into();
        assert!(m.usage(&container).is_none());
        container.state = "running".into();
        m.pending = true;
        m.update_stats(Err("offline".into()));
        assert!(!m.pending && m.usage(&container).is_none());
        assert_eq!(m.notice, "offline");
    }
    fn row(name: &str) -> Unit {
        Unit {
            name: name.into(),
            load: "loaded".into(),
            active: "active".into(),
            sub: "running".into(),
            description: String::new(),
        }
    }
    #[test]
    fn summaries_drop_names_and_fail_closed() {
        let mut list = List::default();
        assert!(list.summary("systemd").is_none());
        let mut failed = row("untrusted.service");
        failed.active = "failed".into();
        failed.description = "TOKEN=untrusted".into();
        list.update(Ok(vec![failed, row("untrusted-2.service")]));
        let summary = list.summary("systemd").unwrap();
        assert!(!summary.brief.contains("untrusted"));
        assert!(!summary.message.contains("untrusted"));
        assert!(summary.message.contains("активны 1"));
        assert!(summary.message.contains("сбоя у 1"));
        list.update(Err("offline".into()));
        assert!(list.summary("systemd").is_none());
    }
    #[test]
    fn problematic_containers_precede_old_exits_and_details_keep_names_local() {
        let mut m = Monitor::default();
        let mut rows: Vec<_> = (0..8)
            .map(|i| Container {
                id: format!("{i:064x}"),
                name: format!("private-{i}"),
                image: "private".into(),
                state: "exited".into(),
                status: "Exited (1) 3d ago".into(),
                ports: String::new(),
            })
            .collect();
        rows[6].state = "running".into();
        rows[6].status = "Up 4h (unhealthy)".into();
        rows[7].state = "restarting".into();
        rows[7].status = "Restarting (1)".into();
        m.docker.update(Ok(rows));
        let mut unit = row("sshd.service");
        unit.active = "failed".into();
        m.units.update(Ok(vec![unit]));
        let probes = m.probes();
        assert_eq!(probes.len(), 6);
        assert_eq!(probes[0].fault(), "restarting");
        assert_eq!(probes[1].fault(), "failed");
        assert_eq!(probes[2].fault(), "running · unhealthy");
        let text = m.docker.summary("Docker").unwrap().message;
        assert!(text.contains("running с unhealthy 1, restarting 1"));
        assert!(!text.contains("private"));
    }
    #[test]
    fn refresh_tracks_target_by_identity() {
        let mut list = List::default();
        list.update(Ok(vec![row("a.service"), row("b.service")]));
        list.action(Op::Scroll(4), 2);
        assert_eq!(list.offset, 0);
        list.action(Op::Pick(1), 2);
        list.update(Ok(vec![row("b.service"), row("a.service")]));
        assert_eq!(list.selected().unwrap().key(), "b.service");
        list.query = "A.SERVICE".into();
        list.reset();
        assert_eq!(list.selected().unwrap().key(), "a.service");
        list.update(Err("offline".into()));
        assert!(list.selected().is_none());
    }
}
