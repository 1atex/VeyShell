use crate::{Canvas, Font, Rect, rect, tone::*};
#[derive(Clone, Copy, Default)]
pub enum State {
    #[default]
    Idle,
    Hover,
    Pressed,
    Focused,
}
pub enum Action {
    Primary,
    Stop,
    Selected,
    Plain,
}
impl Canvas {
    pub fn button(&self, r: Rect, label: &str, action: Action, state: State) {
        let (bg, hg, fg) = match action {
            Action::Primary => (ACCENT, ACCENT_HOVER, ON_ACCENT),
            Action::Stop => (0x503539, 0x603e43, ERROR),
            Action::Selected => (SECONDARY, 0x3e4c5a, ACCENT),
            Action::Plain => (FIELD, HOVER, MUTED),
        };
        let radius = if matches!(action, Action::Plain) {
            10.
        } else {
            r.h / 2.
        };
        let (r, radius) = match state {
            State::Focused => {
                self.fill(r.inset(-3.), radius + 3., INK);
                self.fill(r.inset(-1.5), radius + 1.5, BASE);
                (r, radius)
            }
            State::Pressed => (r.inset(1.), 12.),
            _ => (r, radius),
        };
        self.fill(
            r,
            radius,
            if matches!(state, State::Hover | State::Pressed) {
                hg
            } else {
                bg
            },
        );
        self.center(r, label, Font::Label, fg);
    }
    pub fn field(&self, r: Rect, title: &str, focus: bool) {
        if focus {
            self.fill(r, 15., ACCENT)
        }
        self.fill(
            r.inset(if focus { 2. } else { 0. }),
            if focus { 13. } else { 15. },
            FIELD,
        );
        self.label(
            rect(r.x + 15., r.y + 6., r.w - 23., 17.),
            title,
            Font::Caption,
            if focus { ACCENT } else { MUTED },
        );
    }
    pub fn badge(&self, r: Rect, text: &str, fg: u32, bg: u32) {
        self.fill(r, r.h / 2., bg);
        self.dot(r.x + 15., r.y + r.h / 2., 3.5, fg);
        self.center(
            rect(r.x + 16., r.y, r.w - 20., r.h),
            text,
            Font::Caption,
            fg,
        );
    }
}
