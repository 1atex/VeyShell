use super::*;
use serde::{Deserialize, Serialize};
use veyra_i18n::tr;

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Environment {
    Prod,
    Stage,
    Dev,
}

impl Environment {
    fn label(self) -> &'static str {
        match self {
            Self::Prod => "PROD",
            Self::Stage => "STAGE",
            Self::Dev => "DEV",
        }
    }

    fn color(self, p: &Palette) -> u32 {
        match self {
            Self::Prod => p.error,
            Self::Stage => p.amber,
            Self::Dev => p.green,
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Markers {
    pub env: Option<Environment>,
    pub pinned: bool,
}

impl Desk {
    pub(super) fn markers(&self, index: usize) -> Markers {
        Markers {
            env: self.environments.get(&index).copied(),
            pinned: self.pins.contains(&index),
        }
    }

    pub(super) fn set_markers(&mut self, index: usize, markers: Markers) {
        if let Some(env) = markers.env {
            self.environments.insert(index, env);
        } else {
            self.environments.remove(&index);
        }
        if markers.pinned {
            self.pins.insert(index);
        } else {
            self.pins.remove(&index);
        }
    }
}

impl Frame<'_> {
    pub(super) fn environment_menu(&self, index: usize, area: Rect) {
        let (p, c, d) = (&self.p, self.c, self.d);
        self.small(
            rect(area.x + 10., area.y, area.w - 20., 25.),
            tr!("Окружение"),
        );
        let current = d.environments.get(&index).copied();
        let options = [
            None,
            Some(Environment::Prod),
            Some(Environment::Stage),
            Some(Environment::Dev),
        ];
        let step = (area.w + 3.) / options.len() as f32;
        for (i, option) in options.into_iter().enumerate() {
            let a = SetEnvironment(index, option);
            let active = current == option;
            let r = rect(
                area.x + i as f32 * step,
                area.y + 29.,
                step - 3.,
                area.h - 29.,
            );
            let fg = option.map_or(p.fg, |e| e.color(p));
            let (bg, ink) = if active {
                (fg, p.card)
            } else if d.hover == Some(a) {
                (p.hover, fg)
            } else {
                (p.high, fg)
            };
            let pressed = d.down == Some(a);
            let radius = if pressed {
                9.
            } else if active || i == 0 || i == 3 {
                r.h / 2.
            } else {
                6.
            };
            c.fill(r.inset(if pressed { 1. } else { 0. }), radius, bg);
            if active {
                c.symbol("check", rect(r.x + 4., r.y, 13., r.h), 13., ink);
            }
            let pad = if active { 13. } else { 0. };
            c.center(
                rect(r.x + pad, r.y, r.w - pad, r.h),
                option.map_or(tr!("Нет"), Environment::label),
                Font::Caption,
                ink,
            );
            self.bind(r, a);
        }
    }

    pub(super) fn environment_badge(&self, index: usize, title: Rect, compact: bool) -> Rect {
        let Some(&env) = self.d.environments.get(&index) else {
            return title;
        };
        let color = env.color(&self.p);
        let y = title.y + title.h * 0.5;
        let width = if compact || title.w < 140. {
            self.c.fill(rect(title.x, y - 6., 4., 12.), 2., color);
            9.
        } else {
            let tag = rect(title.x, y - 9.5, 50., 19.);
            self.c.fill(tag, 7., mix(self.p.card, color, 0.12));
            self.c.center(tag, env.label(), Font::Caption, color);
            57.
        };
        rect(title.x + width, title.y, (title.w - width).max(0.), title.h)
    }

    pub(super) fn session_title(&self, title: Rect) -> Rect {
        if self.d.environments.is_empty() {
            return title;
        }
        let tab = &self.app.tabs[self.app.current];
        if let Some(p) = &tab.selected
            && let Ok(i) = self
                .app
                .book
                .entries
                .binary_search_by(|q| (&q.group, &q.name).cmp(&(&p.group, &p.name)))
            && self.app.book.entries[i] == *p
            && tab.view.account == format!("{}@{}", p.user, p.host)
            && tab.view.endpoint == format!("{} · {}", p.host, p.port)
        {
            return self.environment_badge(i, title, false);
        }
        title
    }
}
