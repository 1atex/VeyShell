use super::*;
use veyra_i18n::tr;
use veyra_ssh::monitor::apps::{Checks, Http, Job as Progress, Sample};

#[derive(Default)]
struct Incident {
    open: bool,
    streak: u8,
}

impl Incident {
    fn observe(&mut self, failed: Option<bool>, threshold: u8) -> Option<bool> {
        let Some(bad) = failed.filter(|&bad| bad != self.open) else {
            self.streak = 0;
            return None;
        };
        self.streak += 1;
        if self.streak < if bad { threshold } else { 2 } {
            return None;
        }
        self.open = bad;
        self.streak = 0;
        Some(bad)
    }
}

#[derive(Default)]
pub(in crate::desk) struct AppState {
    http: Incident,
    job: Incident,
    latest: Option<(u64, Sample)>,
}

impl AppState {
    pub(in crate::desk) fn pause(&mut self) {
        self.latest = None;
        self.http.streak = 0;
        self.job.streak = 0;
    }
    fn observe(
        &mut self,
        checks: Checks,
        ms: u64,
        sample: Sample,
    ) -> [Option<(Signal, String)>; 2] {
        if let Some((last, _)) = self.latest
            && !(20_000..=50_000).contains(&ms.saturating_sub(last))
        {
            self.pause();
        }
        self.latest = Some((ms, sample));
        let mut events = [None, None];
        if checks.port != 0 {
            let failed = match sample.http {
                Http::Unknown => None,
                Http::Down => Some(true),
                Http::Response(code, _) => Some(!(200..300).contains(&code)),
            };
            if let Some(down) = self.http.observe(failed, 3) {
                let status = if down {
                    tr!("Сбой")
                } else {
                    tr!("В норме")
                };
                events[0] = Some((
                    Signal::Http {
                        port: checks.port,
                        down,
                    },
                    format!("{status} · {}", http_text(checks.port, sample.http)),
                ));
            }
        }
        if checks.job {
            let stalled = match sample.job {
                Progress::Unknown => None,
                Progress::Stale(_) => Some(true),
                _ => Some(false),
            };
            if let Some(stalled) = self.job.observe(stalled, 2) {
                let title = if stalled {
                    job_text(sample.job)
                } else if sample.job == Progress::Idle {
                    tr!("Задача больше не активна").into()
                } else {
                    tr!("Прогресс возобновился").into()
                };
                events[1] = Some((Signal::Job { stalled }, title));
            }
        }
        events
    }
}

fn http_text(port: u16, status: Http) -> String {
    let value = match status {
        Http::Unknown => tr!("нет данных").into(),
        Http::Response(code, ms) => tr!(format!("{code} · {ms} мс")),
        Http::Down => tr!("нет ответа").into(),
    };
    format!("HTTP :{port}  ·  {value}")
}
fn job_text(job: Progress) -> String {
    match job {
        Progress::Unknown => tr!("Прогресс · нет данных").into(),
        Progress::Idle => tr!("Задача · простой").into(),
        Progress::Active(age) => tr!(format!("Прогресс · {age} с назад")),
        Progress::Stale(age) => tr!(format!("Без прогресса · {} мин", age / 60)),
    }
}

impl Workspace {
    pub(in crate::desk) fn roles_changed(
        &mut self,
        profile: &Profile,
        assignment: crate::roles::Assignment,
    ) {
        let roles = Arc::new(assignment);
        for tab in &mut self.tabs {
            let m = &mut tab.monitor;
            let Some(src) = &mut m.history else { continue };
            let p = &src.profile;
            if p.user != profile.user
                || !p.host.eq_ignore_ascii_case(&profile.host)
                || p.port != profile.port
            {
                continue;
            }
            if src.roles.checks != roles.checks {
                m.apps = AppState::default();
            }
            let policy = effective(&roles, &src.file);
            if src.policy != policy {
                m.detector = Default::default();
            }
            src.policy = policy;
            src.roles = roles.clone();
            src.role_error = false;
        }
        self.sync_monitor();
    }

    pub(in crate::desk) fn app_update(&mut self, i: usize, checks: Checks, sample: Sample) {
        if self.current != i
            || self.desk.page != Overview
            || !self.on_desk()
            || unsafe { IsIconic(self.hwnd) }.as_bool()
            || !self.tabs[i].has_terminal()
        {
            return;
        }
        let m = &mut self.tabs[i].monitor;
        let Some(src) = &m.history else {
            return;
        };
        if src.roles.checks != checks || !checks.active() {
            return;
        }
        let ms = now();
        let signals = m.apps.observe(checks, ms, sample);
        let mode = self.desk.notifications.mode;
        if mode == Mode::Silent {
            return;
        }
        for (signal, title) in signals.into_iter().flatten() {
            let event = Event {
                source: src.clone(),
                ms,
                signal,
                title,
            };
            if self.alerts.post(event, self.hwnd, mode) && self.desk.panel == Some(Panel::Events) {
                self.alerts.unread = false;
            }
        }
    }
}

impl Frame<'_> {
    pub(in crate::desk) fn app_strip(&self, b: Rect) -> Rect {
        let m = &self.app.tabs[self.app.current].monitor;
        let Some(src) = &m.history else { return b };
        if src.role_error {
            let warning = rect(b.x, b.y, b.w, 37.);
            self.c.center(
                warning,
                tr!("Не удалось загрузить роли. Проверки приложений выключены."),
                Font::Body,
                self.p.error,
            );
            self.bind(warning, SessionRoles);
            return rect(b.x, b.y + 43., b.w, b.h - 43.);
        }
        if src.roles.names.is_empty() {
            return b;
        }
        let checks = src.roles.checks;
        let p = &self.p;
        let r = rect(b.x, b.y, b.w, 37.);
        self.c.fill(
            r,
            17.,
            if self.d.hover == Some(SessionRoles) {
                p.hover
            } else {
                p.card
            },
        );
        self.bind(r, SessionRoles);
        self.c
            .symbol("category", rect(r.x + 8., r.y, 30., r.h), 19., p.fg);
        let slots = u8::from(checks.port != 0) + u8::from(checks.job);
        let cell = (b.w * 0.36).min(253.);
        let space = r.w - 74. - cell * slots as f32;
        let names = src.roles.names.join(" + ");
        let label = if names.chars().count() as f32 * 8. > space {
            tr!(format!("Роли · {}", src.roles.names.len()))
        } else {
            names
        };
        self.c
            .label(rect(r.x + 43., r.y, space, r.h), &label, Font::Heavy, p.fg);
        let mut x = r.x + r.w - 30. - cell * slots as f32;
        let mut metric = |text: String, failed: bool| {
            self.c.fill(rect(x, r.y + 9., 1., r.h - 18.), 0., p.hover);
            self.c.center(
                rect(x + 2., r.y, cell - 4., r.h),
                &text,
                Font::Caption,
                if failed { p.error } else { p.ink },
            );
            x += cell;
        };
        let latest = m.apps.latest.map(|(_, v)| v);
        if checks.port != 0 {
            metric(
                latest.map_or_else(
                    || tr!("HTTP · ожидаю замер").into(),
                    |s| http_text(checks.port, s.http),
                ),
                m.apps.http.open,
            );
        }
        if checks.job {
            metric(
                latest.map_or_else(|| tr!("Задача · ожидаю замер").into(), |s| job_text(s.job)),
                m.apps.job.open,
            );
        }
        self.c.symbol(
            "chevron_right",
            rect(r.x + r.w - 30., r.y, 23., r.h),
            18.,
            p.sub,
        );
        rect(b.x, b.y + 43., b.w, b.h - 43.)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const CHECKS: Checks = Checks {
        port: 8080,
        job: true,
    };
    const OK: Sample = Sample {
        http: Http::Response(204, 11),
        job: Progress::Idle,
    };
    const BAD: Sample = Sample {
        http: Http::Response(503, 1),
        job: Progress::Stale(740),
    };
    #[test]
    fn idle_or_short_bursts_never_page() {
        let mut d = AppState::default();
        for i in 0..500 {
            let sample = if i % 3 == 0 { BAD } else { OK };
            assert_eq!(
                d.observe(CHECKS, 30_000 * i, sample)
                    .into_iter()
                    .flatten()
                    .count(),
                0
            );
        }
    }
    #[test]
    fn separate_incidents_recover_only_after_two_good_samples() {
        let mut d = AppState::default();
        let mut step = |i, s| d.observe(CHECKS, 30_000u64 * i, s).map(|v| v.is_some());
        assert_eq!(step(0u64, BAD), [false, false]);
        assert_eq!(step(1, BAD), [false, true]);
        assert_eq!(step(2, BAD), [true, false]);
        assert_eq!(step(3, BAD), [false, false]);
        assert_eq!(step(4, OK), [false, false]);
        assert_eq!(step(5, Sample::default()), [false, false]);
        assert_eq!(step(6, OK), [false, false]);
        assert_eq!(step(9, OK), [false, false]);
        assert_eq!(step(10, OK), [true, true]);
    }
    #[test]
    fn missing_progress_and_pauses_interrupt_streaks() {
        let mut d = AppState::default();
        d.observe(CHECKS, 0, BAD);
        d.pause();
        d.observe(CHECKS, 30_000, BAD);
        d.observe(CHECKS, 60_000, Sample::default());
        d.observe(CHECKS, 90_000, BAD);
        assert!(!d.http.open && !d.job.open);
    }
}
