use super::*;
use veyra_i18n::tr;
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_TIP, NIIF_RESPECT_QUIET_TIME, NIIF_WARNING, NIM_ADD, NIM_DELETE,
    NIM_MODIFY, NOTIFYICONDATAW, Shell_NotifyIconW,
};

#[derive(Default)]
pub(in crate::desk) struct Detector {
    history: VecDeque<[Option<f32>; 7]>,
    high: [bool; 3],
}
impl Detector {
    pub(super) fn push(
        &mut self,
        policy: Policy,
        gap: bool,
        sample: [Option<f32>; 7],
    ) -> Vec<(usize, String)> {
        if gap {
            self.history.clear();
            self.high = [false; 3];
        }
        if policy == Policy::Render {
            self.high[0] = false;
        }
        let mut events = vec![];
        for (k, v) in sample.into_iter().enumerate() {
            if (k == 0 && policy == Policy::Render) || (k >= 3 && policy != Policy::Detailed) {
                continue;
            }
            let Some(v) = v else { continue };
            let mut prev = self
                .history
                .iter()
                .rev()
                .map_while(|row| row[k])
                .map(f64::from);
            if k < 3 {
                if v < 85. {
                    self.high[k] = false;
                }
                if v >= 90. && prev.clone().take_while(|n| *n >= 90.).take(2).count() == 2 {
                    if !self.high[k] {
                        events.push((
                            k,
                            tr!(format!(
                                "{} · {} · от 90% три замера подряд",
                                NAMES[k],
                                value(k, Some(v))
                            )),
                        ));
                        self.high[k] = true;
                    }
                    continue;
                }
            }
            if policy != Policy::Detailed {
                continue;
            }
            let n = prev.clone().count();
            if n < 11 {
                continue;
            }
            let avg = prev.clone().sum::<f64>() / n as f64;
            let sigma = (prev.by_ref().map(|x| (x - avg).powi(2)).sum::<f64>() / n as f64).sqrt();
            let delta = f64::from(v) - avg;
            if delta.abs() >= overview::ANOMALY_FLOOR[k].max(3. * sigma) {
                let direction = if delta > 0. {
                    tr!("Всплеск")
                } else {
                    tr!("Спад")
                };
                events.push((
                    k,
                    tr!(format!(
                        "{direction} · {} {} · обычно {}",
                        NAMES[k],
                        value(k, Some(v)),
                        value(k, Some(avg as f32))
                    )),
                ));
            }
        }
        if self.history.len() == 24 {
            self.history.pop_front();
        }
        self.history.push_back(sample);
        events
    }
}

fn icon(hwnd: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        ..Default::default()
    }
}
fn send_windows(hwnd: HWND, message: &str) -> bool {
    let mut data = icon(hwnd);
    data.uFlags = NIF_ICON | NIF_TIP;
    data.hIcon =
        windows::Win32::UI::WindowsAndMessaging::HICON(
            unsafe { GetClassLongPtrW(hwnd, GCLP_HICON) } as *mut _,
        );
    for (out, ch) in data.szTip.iter_mut().zip("VeyShell".encode_utf16()) {
        *out = ch;
    }
    unsafe {
        if !Shell_NotifyIconW(NIM_ADD, &data).as_bool()
            && !Shell_NotifyIconW(NIM_MODIFY, &data).as_bool()
        {
            return false;
        }
        data.uFlags = NIF_INFO;
        data.dwInfoFlags = NIIF_WARNING | NIIF_RESPECT_QUIET_TIME;
        for (out, ch) in data
            .szInfoTitle
            .iter_mut()
            .zip(tr!("VeyShell · Мониторинг").encode_utf16())
        {
            *out = ch;
        }
        for (out, ch) in data.szInfo.iter_mut().take(255).zip(message.encode_utf16()) {
            *out = ch;
        }
        let _ = Shell_NotifyIconW(NIM_MODIFY, &data);
    }
    true
}

impl Center {
    fn accept(&mut self, mut event: Event) -> bool {
        let previous = self.events.iter().find(|e| {
            e.source.file == event.source.file
                && match (e.signal, event.signal) {
                    (Signal::Http { port: a, .. }, Signal::Http { port: b, .. }) => a == b,
                    (Signal::Job { .. }, Signal::Job { .. }) => true,
                    (a, b) => a == b,
                }
        });
        if previous.is_some_and(|e| {
            e.signal == event.signal && event.ms.checked_sub(e.ms).is_some_and(|age| age < 300_000)
        }) {
            return false;
        }
        if self.events.len() == 64 {
            self.events.pop_back();
        }
        event.source.file = event.source.file.reader();
        self.events.push_front(event);
        self.unread = true;
        true
    }
    pub(super) fn post(&mut self, event: Event, hwnd: HWND, mode: Mode) -> bool {
        if !self.accept(event) {
            return false;
        }
        if !self.banner {
            self.banner = true;
            if mode == Mode::Windows {
                let e = &self.events[0];
                self.native_icon = send_windows(hwnd, &format!("{}\n{}", e.source.label, e.title));
            }
            unsafe {
                SetTimer(Some(hwnd), ALERT_TIMER, 8500, None);
            }
        }
        true
    }
}

impl Workspace {
    pub(crate) fn clear_banner(&mut self) {
        unsafe {
            let _ = KillTimer(Some(self.hwnd), ALERT_TIMER);
            if self.alerts.native_icon {
                let _ = Shell_NotifyIconW(NIM_DELETE, &icon(self.hwnd));
            }
        }
        self.alerts.native_icon = false;
        self.alerts.banner = false;
        self.redraw();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pressure_is_latched_until_recovery() {
        let mut d = Detector::default();
        for (i, p) in [91., 91., 92., 96., 87., 92., 94., 96., 60., 90., 92., 95.]
            .into_iter()
            .enumerate()
        {
            let mut row = [None; 7];
            row[0] = Some(p);
            let alerts = d.push(Policy::Server, false, row);
            assert_eq!(alerts.len(), usize::from(i == 2 || i == 11));
        }
    }
    #[test]
    fn render_suppresses_normal_activity_and_preserves_capacity_alarms() {
        let mut d = Detector::default();
        for _ in 0..24 {
            assert!(d.push(Policy::Render, false, [Some(0.); 7]).is_empty());
        }
        let mut busy = [Some(100000.); 7];
        busy[..3].copy_from_slice(&[Some(100.), Some(65.), Some(81.)]);
        for _ in 0..24 {
            assert!(d.push(Policy::Render, false, busy).is_empty());
        }
        assert!(d.push(Policy::Render, false, [Some(0.); 7]).is_empty());
        busy[1] = Some(96.);
        busy[2] = Some(97.);
        for _ in 0..2 {
            assert!(d.push(Policy::Render, false, busy).is_empty());
        }
        let alarms = d.push(Policy::Render, false, busy);
        assert_eq!(alarms.iter().map(|x| x.0).collect::<Vec<_>>(), [1, 2]);
        assert!(d.push(Policy::Render, false, busy).is_empty());
    }
    #[test]
    fn policy_persists_per_endpoint() {
        let tmp = tempfile::tempdir().unwrap();
        let host = |port| Archive::new(tmp.path(), "user", "test", port);
        assert_eq!(host(22).alert_policy(), Policy::Server);
        host(22).set_alert_policy(Policy::Render).unwrap();
        assert_eq!(host(22).alert_policy(), Policy::Render);
        assert_eq!(host(2222).alert_policy(), Policy::Server);
    }
    #[test]
    fn spikes_require_uninterrupted_samples() {
        let mut d = Detector::default();
        for _ in 0..11 {
            d.push(Policy::Detailed, false, [Some(10.); 7]);
        }
        let mut x = [Some(10.); 7];
        x[0] = Some(69.);
        let mut normal = Detector::default();
        for _ in 0..11 {
            normal.push(Policy::Server, false, [Some(10.); 7]);
        }
        assert!(normal.push(Policy::Server, false, x).is_empty());
        assert_eq!(d.push(Policy::Detailed, false, x).len(), 1);
        assert!(d.push(Policy::Detailed, true, x).is_empty());
        for _ in 0..100 {
            d.push(Policy::Detailed, false, [Some(10.); 7]);
        }
        assert_eq!(d.history.len(), 24);
        d.push(Policy::Detailed, false, [None; 7]);
        assert!(d.push(Policy::Detailed, false, x).is_empty());
    }
    #[test]
    fn suppress_repeated_metrics_across_tabs_but_not_hosts() {
        let tmp = tempfile::tempdir().unwrap();
        let event = |ms, host: &str| Event {
            ms,
            signal: Signal::Host(1),
            title: String::new(),
            source: Source {
                policy: Policy::Server,
                profile: Arc::new(Profile {
                    user: "user".into(),
                    host: host.to_string(),
                    port: 22,
                    name: "host".into(),
                    group: String::new(),
                    badge: Default::default(),
                }),
                roles: Arc::default(),
                role_error: false,
                file: Archive::new(tmp.path(), "user", host, 22),
                label: String::new(),
            },
        };
        let mut c = Center::default();
        assert!(c.accept(event(0, "a")));
        assert!(!c.accept(event(299999, "A")));
        assert!(c.accept(event(299999, "b")));
        assert!(c.accept(event(300000, "a")));
        let incident = |ms, stalled| Event {
            signal: Signal::Job { stalled },
            ..event(ms, "a")
        };
        assert!(c.accept(incident(300001, true)));
        assert!(!c.accept(incident(300002, true)));
        assert!(c.accept(incident(350000, false)));
        assert!(c.accept(incident(390000, true)));
        for i in 1..100 {
            c.accept(event(i * 600000, "a"));
        }
        assert_eq!(c.events.len(), 64);
    }
}
