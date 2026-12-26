use veyra_terminal::Size;
use veyra_ui::{Rect, rect};

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Cell {
    pub width: f32,
    pub height: f32,
}

impl Default for Cell {
    fn default() -> Self {
        Self {
            width: 9.,
            height: 21.,
        }
    }
}

impl Cell {
    fn capacity(self, grid: Rect) -> Size {
        Size {
            cols: ((grid.w / self.width) as usize).max(2),
            rows: ((grid.h / self.height) as usize).max(1),
        }
    }
}
pub const SIDE: f32 = 354.;
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Button {
    Ui(crate::desk::Act),
    Protocol(bool),
    X11,
    Password,
    Key,
    Browse,
    Generate,
    PublicKey,
    Remember,
    Enroll,
    ForgetPassword,
    Submit,
    Help,
    Expand,
    Directory,
    NewTab,
    CloseTab,
    Tab(usize),
    Split,
    Save,
    NewProfile,
    Select(usize),
    Delete(usize),
    Trust,
    Reject,
    CancelForm,
}
pub struct Layout {
    pub panel: Rect,
    pub divided: bool,
    pub grid: Rect,
    pub size: Size,
    pub metrics: Cell,
    pub fields: [Rect; 6],
    pub buttons: Vec<(Button, Rect)>,
}
impl Layout {
    pub fn new(w: f32, h: f32, expanded: bool) -> Self {
        let x = if expanded { 12. } else { SIDE };
        let panel = rect(x, 68., w - x - 14., h - 82.);
        let grid = rect(x + 19., panel.y + 65., panel.w - 38., panel.h - 108.);
        let metrics = Cell::default();
        let size = metrics.capacity(grid);
        let buttons = vec![(Button::Expand, rect(w - 63., 80., 36., 36.))];
        let fields = [Rect::default(); 6];
        Self {
            panel,
            divided: false,
            grid,
            metrics,
            size,
            fields,
            buttons,
        }
    }
    pub fn half(w: f32, h: f32, right: bool) -> Self {
        let mut l = Self::new(w / 2. + 2., h, true);
        if right {
            let dx = w / 2. - 2.;
            l.panel.x += dx;
            l.grid.x += dx;
        }
        l.buttons.clear();
        l.divided = true;
        l
    }
    pub fn set_grid(&mut self, grid: Rect, metrics: Cell) {
        self.grid = grid;
        self.metrics = metrics;
        self.size = metrics.capacity(grid);
    }
    pub fn hit(&self, x: f32, y: f32) -> Option<Button> {
        self.buttons
            .iter()
            .find(|(_, r)| r.contains(x, y))
            .map(|(id, _)| *id)
    }
    pub fn cell(&self, x: f32, y: f32) -> (usize, usize) {
        (
            (((x - self.grid.x) / self.metrics.width) as usize).min(self.size.cols - 1),
            (((y - self.grid.y) / self.metrics.height) as usize).min(self.size.rows - 1),
        )
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn font_resize_preserves_pointer_mapping_for_both_panes() {
        let metrics = Cell {
            width: 12.75,
            height: 26.,
        };
        for right in [true, false] {
            let mut l = Layout::half(1100., 700., right);
            let old = l.size;
            l.set_grid(l.grid, metrics);
            assert!(l.size.cols < old.cols && l.size.rows < old.rows);
            assert_eq!(
                l.cell(
                    l.grid.x + 4. * metrics.width,
                    l.grid.y + 3. * metrics.height
                ),
                (4, 3)
            );
            assert_eq!(l.cell(l.grid.x - 10., l.grid.y - 1.), (0, 0));
            assert_eq!(
                l.cell(l.grid.x + l.grid.w, l.grid.y + l.grid.h),
                (l.size.cols - 1, l.size.rows - 1)
            );
        }
    }
    #[test]
    fn split_panes_fit_minimum_width() {
        let left = Layout::half(864., 616., false);
        let right = Layout::half(864., 616., true);
        assert!(left.panel.x + left.panel.w <= right.panel.x);
        assert!(right.panel.x + right.panel.w <= 864.);
        assert_eq!(left.size.cols, right.size.cols);
        assert!(left.size.cols > 40);
        let normal = Layout::new(864., 616., false);
        assert!(normal.size.cols > 48);
        assert!(Layout::new(864., 616., true).size.cols > normal.size.cols);
    }
}
