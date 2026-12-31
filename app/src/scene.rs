use crate::layout::*;
use veyra_i18n::tr;
use veyra_terminal::{BACKGROUND, Terminal};
use veyra_ui::{Canvas, Font, rect, tone::*};

#[derive(PartialEq, Default)]
pub enum Phase {
    #[default]
    Idle,
    Connecting,
    Online,
    Ended,
}
#[derive(Default)]
pub struct View {
    pub phase: Phase,
    pub interruption: Option<String>,
    pub account: String,
    pub endpoint: String,
    pub received: usize,
    pub sent: usize,
    pub key: bool,
    pub filename: Option<String>,
    pub expanded: bool,
    pub hover: Option<Button>,
    pub pressed: Option<Button>,
    pub focus: Option<Button>,
    pub editing: Option<usize>,
}
pub fn count(n: usize) -> String {
    match n {
        0..1024 => tr!(format!("{n} Б")),
        1024..1048576 => tr!(format!("{:.1} КиБ", n as f64 / 1024.)),
        _ => tr!(format!("{:.1} МиБ", n as f64 / 1048576.)),
    }
}
impl View {
    pub fn busy(&self) -> bool {
        matches!(self.phase, Phase::Online | Phase::Connecting)
    }
    pub fn draw(
        &self,
        c: &Canvas,
        l: &Layout,
        t: &Terminal,
        background: crate::desk::background::Background,
    ) {
        let r = l.panel;
        background.terminal(c, r, 24.);
        c.symbol(
            "terminal",
            rect(r.x + 15., r.y + 10., 38., 38.),
            23.,
            ACCENT,
        );
        c.label(
            rect(r.x + 60., r.y + 10., r.w - 130., 38.),
            &self.account,
            Font::Label,
            INK,
        );
        if !l.divided {
            c.symbol(
                "close_fullscreen",
                rect(r.x + r.w - 49., r.y + 10., 36., 36.),
                20.,
                MUTED,
            );
        }
        draw_terminal(c, l, t);
        c.label(
            rect(r.x + 19., r.y + r.h - 40., r.w - 143., 32.),
            &format!(
                "SSH-2    │    UTF-8     ↓ {}     ↑ {}",
                count(self.received),
                count(self.sent)
            ),
            Font::Caption,
            MUTED,
        );
    }
}
#[derive(Default, Clone, Copy, PartialEq)]
struct Style {
    fg: u32,
    bg: u32,
    bold: bool,
    underline: bool,
}

fn prompt_icon(ch: char) -> bool {
    matches!(ch,'\u{e000}'..='\u{f8ff}'|'\u{f0000}'..='\u{ffffd}')
}

pub fn draw_terminal(c: &Canvas, l: &Layout, t: &Terminal) {
    crate::transcript::draw_scrollbar(c, l, t);
    let mut text = String::with_capacity(l.size.cols);
    let mut style = Style::default();
    let mut bounds = rect(0., 0., 0., l.metrics.height);
    let paint = |r: veyra_ui::Rect, s: Style, text: &str| {
        if r.w == 0. {
            return;
        }
        if s.bg != BACKGROUND {
            c.fill(r, 0., s.bg)
        }
        let visible = text.trim_end_matches(' ');
        if visible.chars().next().is_some_and(prompt_icon) {
            c.prompt_icon(r, visible, s.fg)
        } else if !visible.is_empty() {
            c.label(
                r,
                visible,
                if s.bold {
                    Font::TerminalBold
                } else {
                    Font::Terminal
                },
                s.fg,
            )
        }
        if s.underline {
            c.fill(rect(r.x, r.y + r.h - 2., r.w, 1.), 0., s.fg)
        }
    };
    t.draw(|g| {
        let next = Style {
            fg: g.fg,
            bg: g.bg,
            bold: g.bold,
            underline: g.underline,
        };
        let separate = g.wide || !g.marks.is_empty() || prompt_icon(g.ch);
        if style != next || g.col == 0 || separate || bounds.w == 0. {
            paint(bounds, style, &text);
            bounds = rect(
                l.grid.x + g.col as f32 * l.metrics.width,
                l.grid.y + g.row as f32 * l.metrics.height,
                0.,
                l.metrics.height,
            );
            style = next;
            text.clear();
        }
        bounds.w += if g.wide {
            l.metrics.width * 2.
        } else {
            l.metrics.width
        };
        text.push(g.ch);
        if separate {
            text.extend(g.marks);
            paint(bounds, style, &text);
            bounds.w = 0.;
        }
    });
    paint(bounds, style, &text);
}
