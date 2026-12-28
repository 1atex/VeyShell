use super::*;
use veyra_i18n::tr;
use windows::Win32::UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Item {
    Pin,
    Close,
}

#[derive(Clone, Copy)]
enum Gesture {
    Drag {
        index: usize,
        start: f32,
        target: Option<usize>,
    },
    Menu {
        index: usize,
        hot: Option<Item>,
        down: Option<Item>,
    },
}

#[derive(Default)]
pub(super) struct Strip(Option<Gesture>);

impl Strip {
    pub(super) fn active(&self) -> bool {
        self.0.is_some()
    }
}

pub(crate) fn pin(c: &Canvas, tab: Rect, color: u32) {
    if tab.w < 52. {
        c.fill(
            rect(tab.x + tab.w / 2. - 5., tab.y + tab.h - 7., 10., 3.),
            1.5,
            color,
        );
    } else {
        glyph(c, tab.x + tab.w - 17., tab.y + tab.h / 2., color);
    }
}

fn glyph(c: &Canvas, x: f32, y: f32, color: u32) {
    c.fill(rect(x - 4., y - 7., 8., 2.), 1., color);
    c.fill(rect(x - 2.5, y - 6., 5., 7.), 1., color);
    c.fill(rect(x - 5.5, y, 11., 2.), 1., color);
    c.line((x, y + 2.), (x, y + 7.), 1.6, color);
}

fn menu_row(area: Rect, item: Item) -> Rect {
    let top = if item == Item::Pin { 51. } else { 96. };
    rect(area.x + 10., area.y + top, area.w - 20., 42.)
}

fn menu_item(area: Rect, x: f32, y: f32) -> Option<Item> {
    [Item::Pin, Item::Close].into_iter().find(|&item| {
        let row = menu_row(area, item);
        row.y + row.h <= area.y + area.h && row.contains(x, y)
    })
}

impl Workspace {
    fn tab_rect(&self, index: usize) -> Option<Rect> {
        if self.on_desk() {
            self.desk
                .hits
                .borrow()
                .iter()
                .find(|(_, a)| *a == RealTab(index))
                .map(|(r, _)| *r)
        } else {
            self.layout
                .buttons
                .iter()
                .find(|(b, _)| *b == Button::Tab(index))
                .map(|(_, r)| *r)
        }
    }

    fn tab_hit(&self, x: f32, y: f32, include_close: bool) -> Option<usize> {
        let id = if self.on_desk() {
            match self.desk.hit(x, y)? {
                RealTab(i) => i,
                Close(i) if include_close => i,
                _ => return None,
            }
        } else if let Button::Tab(i) = self.layout.hit(x, y)? {
            i
        } else {
            return None;
        };
        (id < self.tabs.len()).then_some(id)
    }

    pub(crate) fn show_tab_menu(&mut self, index: usize) {
        if self.connecting_form() || self.desk.panel.is_some() {
            return;
        }
        self.desk.strip.0 = Some(Gesture::Menu {
            index,
            hot: None,
            down: None,
        });
        self.redraw();
    }

    fn popup(&self, index: usize) -> Rect {
        let anchor = self.tab_rect(index).unwrap_or(rect(12., 9., 40., 40.));
        let h = if self.tabs[index].pinned { 103. } else { 148. };
        overlay::popup_bounds(
            rect(anchor.x, anchor.y + anchor.h + 5., 266., h),
            self.desk.width,
            self.desk.height,
        )
    }

    pub(crate) fn tab_overlay(&self, c: &Canvas) {
        let Some(gesture) = self.desk.strip.0 else {
            return;
        };
        let frame = Frame::new(c, self);
        let p = &frame.p;
        match gesture {
            Gesture::Drag {
                index,
                target: Some(to),
                ..
            } if index != to => {
                let (Some(a), Some(b)) = (self.tab_rect(index), self.tab_rect(to)) else {
                    return;
                };
                let x = if a.x < b.x {
                    b.x + b.w + 1.5
                } else {
                    b.x - 1.5
                };
                c.fill(rect(x - 1.5, b.y, 3., b.h), 1.5, p.fg);
                c.fill(rect(a.x + 6., a.y + a.h + 1., a.w - 12., 3.), 1.5, p.fg);
            }
            Gesture::Menu { index, hot, down } if index < self.tabs.len() => {
                let tab = &self.tabs[index];
                let r = self.popup(index);
                frame.popup_title(r, "tab", tab.display_title());
                for item in [Item::Pin, Item::Close] {
                    if item == Item::Close && tab.pinned {
                        break;
                    }
                    let row = menu_row(r, item);
                    let hover = hot == Some(item);
                    let pressed = hover && down == hot;
                    frame.menu_background(
                        row,
                        item == Item::Pin,
                        tab.pinned || item == Item::Close,
                        hover,
                        pressed,
                        if pressed {
                            p.hover
                        } else if hover {
                            p.sel
                        } else {
                            p.high
                        },
                    );
                    let icon = rect(row.x + 10., row.y, 30., row.h);
                    let label = if item == Item::Pin {
                        glyph(c, icon.x + 15., row.y + 21., p.fg);
                        if tab.pinned {
                            tr!("Открепить вкладку")
                        } else {
                            tr!("Закрепить вкладку")
                        }
                    } else {
                        c.symbol("close", icon, 20., p.error);
                        tr!("Закрыть вкладку")
                    };
                    c.label(
                        rect(row.x + 48., row.y, row.w - 58., row.h),
                        label,
                        Font::Label,
                        if item == Item::Close { p.error } else { p.ink },
                    );
                }
            }
            _ => {}
        }
    }

    fn drop_tab_target(&self, index: usize, x: f32, y: f32) -> Option<usize> {
        let to = self.tab_hit(x, y, true)?;
        (self.tabs[to].pinned == self.tabs[index].pinned).then_some(to)
    }

    fn cancel_strip(&mut self) {
        if let Some(gesture) = self.desk.strip.0.take() {
            if matches!(gesture, Gesture::Drag { .. }) && unsafe { GetCapture() } == self.hwnd {
                unsafe {
                    let _ = ReleaseCapture();
                }
            }
            self.redraw()
        }
    }

    pub(crate) fn tab_input(&mut self, m: &MSG) -> bool {
        if m.hwnd != self.hwnd {
            return false;
        }
        if self.connecting_form() || self.desk.panel.is_some() || self.bulk.busy() {
            self.cancel_strip();
            return false;
        }
        let x = m.lParam.0 as i16 as f32 / self.scale;
        let y = (m.lParam.0 >> 16) as i16 as f32 / self.scale;
        match self.desk.strip.0 {
            Some(Gesture::Menu { index, hot, down }) => {
                let item = menu_item(self.popup(index), x, y);
                match m.message {
                    WM_MOUSEMOVE => {
                        if hot != item {
                            self.desk.strip.0 = Some(Gesture::Menu {
                                index,
                                hot: item,
                                down,
                            });
                            self.redraw();
                        }
                    }
                    WM_KEYDOWN => {
                        self.cancel_strip();
                        if m.wParam.0 == VK_RETURN.0 as usize {
                            self.pin_tab(index);
                        }
                    }
                    WM_LBUTTONDOWN if item.is_some() => {
                        self.desk.strip.0 = Some(Gesture::Menu {
                            index,
                            hot: item,
                            down: item,
                        });
                        self.redraw();
                    }
                    WM_LBUTTONUP => {
                        self.cancel_strip();
                        if down == item {
                            match item {
                                Some(Item::Pin) => self.pin_tab(index),
                                Some(Item::Close) => self.close_at(index),
                                None => {}
                            }
                        }
                    }
                    WM_LBUTTONDOWN | WM_RBUTTONUP | WM_MOUSEWHEEL => self.cancel_strip(),
                    _ => return false,
                }
            }
            Some(Gesture::Drag {
                index,
                start,
                target,
            }) => {
                if unsafe { GetCapture() } != self.hwnd {
                    self.cancel_strip();
                    return false;
                }
                match m.message {
                    WM_MOUSEMOVE => {
                        if target.is_some() || (x - start).abs() >= 5. {
                            let to = self.drop_tab_target(index, x, y).unwrap_or(index);
                            if Some(to) != target {
                                self.desk.strip.0 = Some(Gesture::Drag {
                                    index,
                                    start,
                                    target: Some(to),
                                });
                                self.redraw();
                            }
                            unsafe {
                                SetCursor(LoadCursorW(None, IDC_SIZEWE).ok());
                            }
                        }
                    }
                    WM_LBUTTONUP => {
                        self.cancel_strip();
                        if target.is_some() || (x - start).abs() >= 5. {
                            if let Some(to) = self.drop_tab_target(index, x, y) {
                                self.move_tab(index, to);
                            }
                        } else if self.tab_hit(x, y, false) == Some(index) {
                            if self.on_desk() {
                                self.desk_action(RealTab(index));
                            } else {
                                self.switch(index);
                            }
                        }
                    }
                    WM_KEYDOWN | WM_RBUTTONUP => self.cancel_strip(),
                    _ => return false,
                }
            }
            None => {
                if self.selecting
                    || self.desk.down.is_some()
                    || !matches!(m.message, WM_RBUTTONUP | WM_LBUTTONDOWN)
                {
                    return false;
                }
                let Some(index) = self.tab_hit(x, y, m.message == WM_RBUTTONUP) else {
                    return false;
                };
                self.desk.click = None;
                if m.message == WM_RBUTTONUP {
                    self.show_tab_menu(index);
                } else {
                    self.desk.strip.0 = Some(Gesture::Drag {
                        index,
                        start: x,
                        target: None,
                    });
                    unsafe {
                        SetCapture(self.hwnd);
                    }
                }
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tab_menu_only_hits_visible_rows_and_excludes_the_gap() {
        let pinned = rect(10., 20., 266., 103.);
        let normal = rect(10., 20., 266., 148.);
        for area in [pinned, normal] {
            assert!(menu_item(area, 60., 100.) == Some(Item::Pin));
            assert!(menu_item(area, 60., 114.).is_none());
        }
        assert!(menu_item(pinned, 60., 119.).is_none());
        assert!(menu_item(normal, 60., 119.) == Some(Item::Close));
        assert!(menu_item(normal, 60., 160.).is_none());
    }
}
