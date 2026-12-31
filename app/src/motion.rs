use crate::{
    desk::{Act, Page},
    layout::Button,
    workspace::Workspace,
};
use std::time::{Duration, Instant};
use windows::{
    Win32::{
        Foundation::{HANDLE, HWND, WAIT_FAILED},
        Graphics::Dwm::{DWM_TIMING_INFO, DwmGetCompositionTimingInfo},
        System::Threading::{
            CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, CreateWaitableTimerExW, SetWaitableTimer,
            TIMER_ALL_ACCESS,
        },
        UI::WindowsAndMessaging::*,
    },
    core::Owned,
};

pub const TIMER: usize = 101;
const FADE: [f32; 4] = [0.31, 0.94, 0.34, 1.];
// A pill is the largest possible radius. Decelerate into it without overshoot.
const HOST_SHAPE: [f32; 4] = [0.22, 0., 0.12, 1.];
const NORMAL: [f32; 4] = [0.38, 1.21, 0.22, 1.];
const FAST: [f32; 4] = [0.42, 1.67, 0.21, 0.9];

fn bezier(t: f32, [x1, y1, x2, y2]: [f32; 4]) -> f32 {
    if t <= 0. || t >= 1. {
        return t.clamp(0., 1.);
    }
    let b = |v: f32, p: f32, q: f32| {
        let w = 1. - v;
        3. * w * v * (w * p + v * q) + v * v * v
    };
    let (mut lo, mut hi) = (0., 1.);
    for _ in 0..13 {
        let v = (lo + hi) * 0.5;
        if b(v, x1, x2) < t { lo = v } else { hi = v }
    }
    b((lo + hi) * 0.5, y1, y2)
}

fn index(target: Button) -> Option<usize> {
    use Act::*;
    Some(match target {
        Button::Ui(
            FleetHours(i)
            | Config(i)
            | SidebarSize(i)
            | DockSize(i)
            | Style(i)
            | FontFace(i)
            | FontSpacing(i)
            | AnsiPalette(i)
            | ClipboardMode(i)
            | SurfaceMode(i)
            | SurfaceTint(i)
            | SurfaceLight(i)
            | SurfaceTransparency(i)
            | SurfaceBlur(i)
            | BackArea(i)
            | BackLevel(i)
            | Density(i)
            | Scope(i)
            | Inspect(i)
            | RealTab(i),
        ) => i,
        Button::Key => 1,
        Button::Password => 0,
        Button::Protocol(v) => v as usize,
        _ => return None,
    })
}
fn same_control(a: Button, b: Button) -> bool {
    use Button::*;
    match (a, b) {
        (Key | Password, Key | Password)
        | (Protocol(_), Protocol(_))
        | (Ui(Act::Go(_)), Ui(Act::Go(_))) => true,
        (Ui(x), Ui(y)) if index(a).is_some() && index(b).is_some() => {
            std::mem::discriminant(&x) == std::mem::discriminant(&y)
        }
        _ => a == b,
    }
}

struct Track {
    target: Button,
    previous: Option<usize>,
    start: Instant,
    duration: Duration,
    curve: [f32; 4],
    from: f32,
    color_from: f32,
    tempo: f32,
}
impl Track {
    fn elapsed(&self, now: Instant) -> f32 {
        now.saturating_duration_since(self.start).as_secs_f32() / self.tempo
    }
    fn progress(&self, now: Instant, delay: f32, span: f32) -> f32 {
        let t = self.elapsed(now) / self.duration.as_secs_f32();
        self.from + (1. - self.from) * bezier((t - delay) / span, self.curve)
    }
    fn effect(&self, now: Instant) -> f32 {
        self.color_from + (1. - self.color_from) * bezier(self.elapsed(now) / 0.15, FADE)
    }
}

fn period() -> Duration {
    let mut info = DWM_TIMING_INFO {
        cbSize: std::mem::size_of::<DWM_TIMING_INFO>() as u32,
        ..Default::default()
    };
    if unsafe { DwmGetCompositionTimingInfo(HWND::default(), &mut info) }.is_ok() {
        let ratio = info.rateRefresh;
        let hz = ratio.uiNumerator as f64 / ratio.uiDenominator as f64;
        if hz.is_finite() && hz >= 30. {
            return Duration::from_secs_f64(1. / hz.min(120.));
        }
    }
    Duration::from_secs_f64(1. / 60.)
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct HostWeight {
    pub color: f32,
    pub shape: f32,
}

impl HostWeight {
    fn settled(selected: bool) -> Self {
        let weight = f32::from(selected);
        Self {
            color: weight,
            shape: weight,
        }
    }

    fn toward(self, selected: bool, t: Self) -> Self {
        let end = f32::from(selected);
        Self {
            color: self.color + (end - self.color) * t.color,
            shape: self.shape + (end - self.shape) * t.shape,
        }
    }
}

pub struct Transition {
    tracks: Vec<Track>,
    hosts: Vec<(usize, HostWeight)>,
    frame: Instant,
    next: Instant,
    period: Duration,
    timer: Option<Owned<HANDLE>>,
}
impl Transition {
    fn new(now: Instant) -> Self {
        let timer = unsafe {
            CreateWaitableTimerExW(
                None,
                None,
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                TIMER_ALL_ACCESS.0,
            )
            .ok()
            .map(|h| Owned::new(h))
        };
        let period = period();
        Self {
            tracks: Vec::with_capacity(8),
            hosts: Vec::new(),
            frame: now,
            next: now + period,
            period,
            timer,
        }
    }
    fn host_progress(&self, current: usize) -> Option<HostWeight> {
        let track = self
            .tracks
            .iter()
            .find(|t| t.target == Button::Ui(Act::Inspect(current)))?;
        Some(HostWeight {
            color: track.effect(self.frame),
            shape: track.progress(self.frame, 0., 1.),
        })
    }
    fn host_weight(&self, index: usize, current: usize) -> HostWeight {
        let Some(t) = self.host_progress(current) else {
            return HostWeight::settled(index == current);
        };
        self.hosts
            .iter()
            .find(|(i, _)| *i == index)
            .map(|(_, weight)| *weight)
            .unwrap_or_default()
            .toward(index == current, t)
    }
    fn capture_hosts(&mut self, previous: usize) {
        // A third row can interrupt the morph after the color has finished.
        let t = self
            .host_progress(previous)
            .unwrap_or(HostWeight::settled(true));
        let mut weight = t;
        self.hosts.retain_mut(|(i, w)| {
            *w = w.toward(*i == previous, t);
            if *i == previous {
                weight = *w;
                return false;
            }
            w.color.max(w.shape) >= 1. / 255.
        });
        if weight.color.max(weight.shape) > 0. {
            self.hosts.push((previous, weight));
        }
    }
    fn start(&mut self, target: Button, previous: Option<usize>, tempo: f32, now: Instant) {
        let (ms, curve) = match target {
            Button::Ui(Act::Inspect(_)) => {
                if let Some(i) = previous {
                    self.capture_hosts(i);
                }
                (300, HOST_SHAPE)
            }
            Button::Ui(Act::Go(_) | Act::Show(_) | Act::Sidebar | Act::Inspectors | Act::Split)
            | Button::NewProfile
            | Button::Trust => (500, NORMAL),
            _ => (350, FAST),
        };
        let mut track = Track {
            target,
            previous,
            start: now,
            duration: Duration::from_millis(ms),
            curve,
            from: 0.,
            color_from: 0.,
            tempo,
        };
        if let Some(i) = self
            .tracks
            .iter()
            .position(|m| same_control(target, m.target))
        {
            let old = self.tracks.swap_remove(i);
            let reverse = matches!(target, Button::Ui(Act::Sidebar | Act::Inspectors))
                || (previous.is_some()
                    && old.previous == index(target)
                    && previous == index(old.target));
            if reverse && !matches!(target, Button::Ui(Act::Inspect(_))) {
                track.from = 1. - old.progress(self.frame, 0., 1.);
                track.color_from = 1. - old.effect(self.frame);
            }
        }
        if self.tracks.len() == 24 {
            self.tracks.remove(0);
        }
        self.tracks.push(track);
    }
    fn wait(&self, remaining: Duration) -> bool {
        unsafe {
            let due = -(remaining.as_nanos().div_ceil(100) as i64);
            let handles = self
                .timer
                .as_deref()
                .filter(|h| SetWaitableTimer(**h, &due, 0, None, None, false).is_ok())
                .map(std::slice::from_ref);
            let timeout = if handles.is_some() {
                u32::MAX
            } else {
                remaining.as_millis().max(1) as u32
            };
            MsgWaitForMultipleObjectsEx(handles, timeout, QS_ALLINPUT, MWMO_INPUTAVAILABLE)
                != WAIT_FAILED
        }
    }
}

fn animations_enabled() -> bool {
    let mut enabled = 0i32;
    unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&mut enabled as *mut i32).cast()),
            Default::default(),
        )
        .is_ok()
            && enabled != 0
    }
}
impl Workspace {
    pub fn animate(&mut self, target: Button) {
        let t = &self.tabs[self.current];
        let previous = match target {
            Button::Ui(Act::Go(p)) if self.desk.page == p => return,
            Button::Ui(Act::RealTab(_)) => Some(self.current),
            Button::Ui(a) => self.desk.selection(a),
            Button::Password | Button::Key => Some(t.view.key as usize),
            Button::Protocol(_) => Some(t.files_only as usize),
            _ => None,
        };
        self.animate_from(target, previous);
    }
    pub(crate) fn animate_from(&mut self, target: Button, previous: Option<usize>) {
        if !self.desk.motion || previous.is_some() && previous == index(target) {
            return;
        }
        if self.motion.is_none() && !animations_enabled() {
            return;
        }
        let tempo = 1.;
        let now = Instant::now();
        self.motion
            .get_or_insert_with(|| Transition::new(now))
            .start(target, previous, tempo, now);
    }
    fn track(&self, target: Button) -> Option<(&Track, Instant)> {
        let m = self.motion.as_ref()?;
        Some((m.tracks.iter().find(|t| t.target == target)?, m.frame))
    }
    pub fn previous(&self, target: Button) -> Option<usize> {
        self.track(target)?.0.previous
    }
    pub fn spring(&self, target: Button) -> f32 {
        self.staggered(target, 0., 1.)
    }
    pub fn staggered(&self, target: Button, delay: f32, span: f32) -> f32 {
        self.track(target)
            .map_or(1., |(t, now)| t.progress(now, delay, span))
    }
    pub fn effect(&self, target: Button) -> f32 {
        self.track(target).map_or(1., |(t, now)| t.effect(now))
    }
    pub(crate) fn host_weight(&self, index: usize) -> HostWeight {
        let selected = self.desk.selected;
        if self.desk.motion
            && let Some(m) = &self.motion
        {
            m.host_weight(index, selected)
        } else {
            HostWeight::settled(index == selected)
        }
    }
    pub fn page_progress(&self, page: Page) -> f32 {
        self.track(Button::Ui(Act::Go(page)))
            .map_or(1., |(t, now)| bezier(t.elapsed(now) / 0.22, FADE))
    }
    pub fn begin_frame(&mut self) {
        if let Some(m) = &mut self.motion {
            let now = Instant::now();
            m.frame = now;
            m.tracks
                .retain(|t| t.elapsed(now) < t.duration.as_secs_f32());
            if m.tracks.is_empty() {
                self.motion = None;
            }
        }
    }
    pub fn next_message(&mut self, msg: &mut MSG) -> bool {
        while let Some(m) = &mut self.motion {
            if !self.desk.motion || unsafe { IsIconic(self.hwnd) }.as_bool() {
                self.motion = None;
                self.redraw();
                break;
            }
            if unsafe { PeekMessageW(msg, None, 0, 0, PM_REMOVE) }.as_bool() {
                return msg.message != WM_QUIT;
            }
            let now = Instant::now();
            if now >= m.next {
                m.next += m.period;
                if m.next <= now {
                    m.next = now + m.period;
                }
                self.redraw();
            } else if !m.wait(m.next - now) {
                self.motion = None;
                self.redraw();
            }
        }
        unsafe { GetMessageW(msg, None, 0, 0).0 > 0 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn server_shape_and_color_continue_when_interrupting_or_reversing() {
        let now = Instant::now();
        let mut m = Transition::new(now);
        let inspect = |i| Button::Ui(Act::Inspect(i));
        let weights = |m: &Transition, selected| [0, 1, 2].map(|i| m.host_weight(i, selected));
        m.start(inspect(1), Some(0), 1., now);
        let initial = [true, false, false].map(HostWeight::settled);
        assert_eq!(weights(&m, 1), initial);
        for (old, new, delay) in [(1, 2, 32), (2, 1, 32), (1, 0, 156)] {
            m.frame += Duration::from_millis(delay);
            let before = weights(&m, old);
            assert!(before[old].shape > 0. && before[old].shape < 1.);
            assert!(before[old].shape < before[old].color);
            m.start(inspect(new), Some(old), 1., m.frame);
            for (a, b) in before.into_iter().zip(weights(&m, new)) {
                assert!((a.color - b.color).abs() < 0.004);
                assert!((a.shape - b.shape).abs() < 0.004);
            }
        }
        m.frame += Duration::from_millis(301);
        assert_eq!(weights(&m, 0), initial);
    }

    #[test]
    fn motion_preserves_spring_overshoot() {
        assert_eq!(bezier(0., NORMAL), 0.);
        assert!(bezier(0.55, NORMAL) > 1.);
        assert_eq!(bezier(1., NORMAL), 1.);
    }
    #[test]
    fn reversing_a_toggle_does_not_interrupt_other_tracks() {
        let now = Instant::now();
        let mut m = Transition::new(now);
        let toggle = Button::Ui(Act::Sidebar);
        m.start(toggle, None, 1., now);
        m.frame = now + Duration::from_millis(45);
        let old = m.tracks[0].progress(m.frame, 0., 1.);
        m.start(Button::Ui(Act::Inspect(3)), Some(2), 1., m.frame);
        m.start(toggle, None, 1., m.frame);
        assert_eq!(m.tracks.len(), 2);
        assert!((m.tracks[1].progress(m.frame, 0., 1.) + old - 1.).abs() < 1e-5);
    }
}
