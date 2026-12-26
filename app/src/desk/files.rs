use super::*;
use std::collections::BTreeMap;
use veyra_i18n::tr;
pub struct Job {
    pub name: String,
    pub size: String,
    pub dest: String,
    pub to: usize,
    pub progress: usize,
    pub paused: bool,
    pub ticket: Option<super::remote::Ticket>,
}
pub(super) struct Selection {
    pub side: usize,
    pub rows: Vec<usize>,
    anchor: usize,
}

impl Selection {
    pub(super) fn one(side: usize, row: usize) -> Self {
        Self {
            side,
            rows: vec![row],
            anchor: row,
        }
    }
    pub(super) fn single(&self) -> Option<(usize, usize)> {
        (self.rows.len() == 1).then(|| (self.side, self.rows[0]))
    }
    pub(super) fn contains(&self, side: usize, row: usize) -> bool {
        self.side == side && self.rows.binary_search(&row).is_ok()
    }
}

pub struct Files {
    pub paths: [String; 2],
    pub data: [BTreeMap<String, Vec<(String, String)>>; 2],
    pub(super) pick: Option<Selection>,
    pub reverse: bool,
    pub queue: Vec<Job>,
    pub first_job: usize,
}
impl Files {
    pub(super) fn single(&self) -> Option<(usize, usize)> {
        self.pick.as_ref()?.single()
    }
    pub(super) fn selected(&self, side: usize, row: usize) -> bool {
        self.pick.as_ref().is_some_and(|s| s.contains(side, row))
    }
    pub(super) fn select_drag(&mut self, side: usize, row: usize) {
        if !self.selected(side, row) {
            self.pick = Some(Selection::one(side, row));
        }
    }
    pub(super) fn choose(
        &mut self,
        side: usize,
        row: usize,
        toggle: bool,
        range: bool,
    ) -> Result<(), &'static str> {
        fn msg_limit() -> &'static str {
            tr!("Выберите до 32 файлов и папок за раз.")
        }
        if self.data[side][&self.paths[side]].get(row).is_none() {
            return Err(tr!("Обновите список файлов."));
        }
        let Some(s) = self.pick.as_mut().filter(|s| s.side == side) else {
            self.pick = Some(Selection::one(side, row));
            return Ok(());
        };
        if range {
            let from = row.min(s.anchor);
            let to = row.max(s.anchor);
            if to - from >= 32 {
                return Err(msg_limit());
            }
            let mut rows: Vec<_> = (from..=to).collect();
            if toggle {
                rows.extend(s.rows.iter().copied());
                rows.sort_unstable();
                rows.dedup();
                if rows.len() > 32 {
                    return Err(msg_limit());
                }
            }
            s.rows = rows;
        } else if toggle {
            if let Ok(index) = s.rows.binary_search(&row) {
                s.rows.remove(index);
                if s.rows.is_empty() {
                    self.pick = None;
                } else if s.anchor == row {
                    s.anchor = s.rows[index.min(s.rows.len() - 1)];
                }
            } else {
                if s.rows.len() >= 32 {
                    return Err(msg_limit());
                }
                s.rows.push(row);
                s.rows.sort_unstable();
                s.anchor = row;
            }
        } else if s.single() == Some((side, row)) {
            self.pick = None;
        } else {
            self.pick = Some(Selection::one(side, row));
        }
        Ok(())
    }
}
impl Frame<'_> {
    pub fn files(&self, r: Rect) {
        let (d, c, p) = (self.d, self.c, &self.p);
        let tab = &self.app.tabs[self.app.current];
        let Some(browser) = tab.browser.as_ref() else {
            return;
        };
        let f = &browser.files;
        let b = r.inset(if r.h > 700. { 22. } else { 12. });
        self.live_header(b);
        let x = b.x;
        let y = b.y + if r.h > 700. { 84. } else { 72. };
        if let Some(state) = &browser.direct {
            self.between_view(rect(x, y, b.w, b.y + b.h - y), state);
            return;
        }
        let end = x + b.w;
        self.title(rect(x, y, 135., 40.), tr!("Файлы SFTP"));
        self.ib(x + 140., y + 2., ToggleComputer, "computer");
        if browser.computer && browser.error.is_empty() && f.pick.is_none() && b.w > 700. {
            self.ib(x + 179., y + 2., Swap, "swap_horiz");
        }
        if !browser.error.is_empty() {
            if browser.files.pick.is_some() && end - x < 600. {
                self.ib(x + 178., y + 2., FileError, "error");
            } else {
                self.button(
                    rect(x + 187., y, 98., 39.),
                    FileError,
                    tr!("Ошибка"),
                    "error",
                    false,
                );
            }
        }
        if browser.editing {
            self.small(rect(end - 206., y, 206., 40.), tr!("Проверяю файл…"));
        } else if browser.opening {
            self.small(
                rect(end - 206., y, 206., 40.),
                tr!("Загрузка для просмотра…"),
            );
        } else if let Some(pick) = &f.pick {
            let side = pick.side;
            let j = pick.rows[0];
            if pick.rows.len() > 1 {
                c.label(
                    rect(end - 308., y, 124., 40.),
                    &tr!(format!("Выбрано · {}", pick.rows.len())),
                    Font::Label,
                    p.fg,
                );
                self.ib(end - 181., y + 2., ClearPick, "close");
            } else {
                let item = browser.items[side][j];
                if item.link || (side == 1 && item.mode.is_some()) {
                    self.button(
                        rect(end - 309., y + 2., 80., 36.),
                        Permissions,
                        if item.link {
                            tr!("Цель")
                        } else {
                            tr!("Права")
                        },
                        "",
                        false,
                    );
                }
                self.ib(end - 226., y + 2., Rename, "edit");
                self.ib(end - 183., y + 2., Remove, "delete");
            }
            self.button(
                rect(end - 134., y, 134., 40.),
                Transfer,
                if side == 0 {
                    tr!("Загрузить")
                } else {
                    tr!("Скачать")
                },
                if side == 0 {
                    "north_east"
                } else {
                    "south_west"
                },
                true,
            )
        } else {
            if !tab.has_terminal() || b.w > 770. {
                self.small(
                    rect(
                        end - if tab.has_terminal() { 465. } else { 245. },
                        y,
                        245.,
                        40.,
                    ),
                    if browser.can_paste() {
                        tr!("Вставить сюда · Ctrl+V")
                    } else {
                        tr!("Перетащите из Проводника")
                    },
                );
            }
            if tab.has_terminal() {
                self.button(
                    rect(end - 212., y, 212., 40.),
                    Between(super::remote::DirectAction::Open),
                    tr!("Между серверами"),
                    "swap_horiz",
                    false,
                )
            }
        }
        let top = y + 55.;
        let w = if browser.computer {
            (b.w - 7.) / 2.
        } else {
            b.w
        };
        let queue_height = match f.queue.len() {
            0 => 78.,
            1 => 118.,
            _ => 170.,
        };
        let height = (b.y + b.h - top - 6. - queue_height).max(204.);
        for pane in 0..if browser.computer { 2 } else { 1 } {
            let i = if !browser.computer {
                1
            } else if f.reverse {
                1 - pane
            } else {
                pane
            };
            let x = x + pane as f32 * (w + 7.);
            c.group(
                rect(x, top, w, height),
                28.,
                7.,
                pane == 0,
                true,
                if i == 0 { p.card } else { p.sage },
            );
            let head = rect(x + 15., top + 13., 41., 41.);
            c.shape(
                head,
                1,
                if i == 0 { 1 } else { 3 },
                self.fade(Swap),
                if i == 0 { p.sel } else { p.green },
            );
            c.symbol(
                if i == 0 { "computer" } else { "dns" },
                head,
                23.,
                if i == 0 { p.fg } else { p.base },
            );
            let link_button = i == 1 && w > 360.;
            if link_button {
                self.button(
                    rect(x + w - 224., top + 15., 88., 34.),
                    MakeLink,
                    tr!("+ Ссылка"),
                    "",
                    false,
                );
            }
            c.label(
                rect(
                    x + 66.,
                    top + 10.,
                    w - if link_button { 293. } else { 199. },
                    25.,
                ),
                if i == 0 {
                    tr!("Этот компьютер")
                } else {
                    tab.title()
                },
                Font::Label,
                p.ink,
            );
            self.small(
                rect(
                    x + 66.,
                    top + 34.,
                    w - if link_button { 293. } else { 199. },
                    21.,
                ),
                if i == 0 {
                    tr!("Локальные файлы")
                } else {
                    "SFTP · Linux"
                },
            );
            self.ib(x + w - 129., top + 14., MakeDir(i), "create_new_folder");
            self.ib(x + w - 90., top + 14., Refresh(i), "sync");
            self.bind(rect(x + 51., top + 64., w - 65., 36.), PathEdit(i));
            self.ib(x + w - 50., top + 14., Home(i), "home");
            c.fill(rect(x + 12., top + 64., w - 24., 36.), 18., p.base);
            self.ib(x + 14., top + 64., Up(i), "arrow_upward");
            c.label(
                rect(x + 53., top + 64., w - 79., 36.),
                &tail(&f.paths[i], ((w - 79.) / 7.35) as usize),
                Font::SmallMono,
                p.ink,
            );
            let rows = &f.data[i][&f.paths[i]];
            let inset = if height > 345. {
                self.small(
                    rect(x + 23., top + 109., w - 178., 25.),
                    &tr!(format!("Имя  ·  {}", rows.len())),
                );
                if w > 390. {
                    self.small(rect(x + w - 140., top + 109., 52., 25.), tr!("Права"));
                }
                self.small(rect(x + w - 88., top + 109., 75., 25.), tr!("Размер"));
                142.
            } else {
                108.
            };
            let step = ((height - inset - 10.) / 6.).clamp(29., 45.);
            let limit = ((height - inset - 8.) / step) as usize;
            self.drop_area(rect(x + 6., top + 102., w - 12., height - 108.), i);
            let skip = browser
                .first_row(i, limit)
                .min(rows.len().saturating_sub(limit));
            let s = browser;
            if rows.is_empty() || s.loading[i] {
                self.small(
                    rect(x + 20., top + inset, w - 40., 28.),
                    if s.loading[i] {
                        tr!("Чтение каталога…")
                    } else if f.paths[i].is_empty() {
                        tr!("Нажмите ↻ для повтора")
                    } else {
                        tr!("Папка пуста")
                    },
                );
                if s.loading[i] {
                    continue;
                }
            }
            for (j, (name, size)) in rows.iter().enumerate().skip(skip).take(limit) {
                let a = Select(i, j);
                let y = top + inset + (j - skip) as f32 * step;
                let row = rect(x + 12., y, w - 24., step - 2.);
                let picked = f.selected(i, j);
                if picked || d.hover == Some(a) {
                    c.fill(
                        row,
                        7. + (row.h / 2. - 7.) * self.fade(a),
                        if picked { p.sel } else { p.hover },
                    )
                }
                let info = Some(browser.items[i][j]);
                let mode = info.and_then(|m| m.mode).filter(|_| w > 390.);
                let folder = size.is_empty();
                let icon = if picked {
                    "check"
                } else if folder {
                    "folder-fill"
                } else if info.is_some_and(|m| m.link) {
                    "north_east"
                } else if name.ends_with("gz") {
                    "inventory_2"
                } else {
                    "code_blocks"
                };
                let mark = rect(x + 19., y + 3., step - 8., step - 8.);
                c.fill(
                    mark,
                    if picked { 17. } else { 9. },
                    if picked { p.fg } else { p.high },
                );
                c.symbol(
                    icon,
                    mark,
                    18.,
                    if picked {
                        p.on
                    } else if folder {
                        p.amber
                    } else {
                        p.green
                    },
                );
                c.label(
                    rect(
                        x + 20. + step,
                        y,
                        w - step - if mode.is_some() { 168. } else { 114. },
                        row.h,
                    ),
                    name,
                    Font::Body,
                    if picked { p.fg } else { p.ink },
                );
                if let Some(bits) = mode {
                    c.label(
                        rect(x + w - 140., y, 50., row.h),
                        &format!("{bits:04o}"),
                        Font::SmallMono,
                        p.sub,
                    );
                }
                if folder {
                    c.symbol(
                        "chevron_right",
                        rect(x + w - 45., y, 24., row.h),
                        17.,
                        p.sub,
                    )
                } else {
                    c.label(
                        rect(x + w - 83., y, 76., row.h),
                        size,
                        Font::SmallMono,
                        p.sub,
                    )
                }
                self.bind(row, a);
                self.bind(mark, PickEntry(i, j));
            }
            if rows.len() > limit {
                let track = height - inset - 10.;
                let thumb = (limit as f32 * track / rows.len() as f32).max(18.);
                let pos = skip as f32 * (track - thumb) / (rows.len() - limit) as f32;
                c.fill(rect(x + w - 8., top + inset + pos, 3., thumb), 2., p.sub)
            }
        }
        let y = top + height + 6.;
        let h = b.y + b.h - y;
        c.fill(rect(x, y, b.w, h), 26., p.warm);
        c.fill(rect(x, y, b.w, 36.), 7., p.warm);
        self.title(
            rect(x + 17., y + 8., 284., 31.),
            &tr!(format!("Передачи  ·  {}", f.queue.len())),
        );
        if f.queue.iter().any(Job::finished) {
            self.button(
                rect(end - 184., y + 6., 171., 32.),
                ClearDone,
                tr!("Убрать завершённые"),
                "mop",
                false,
            )
        }
        if f.queue.is_empty() {
            self.small(
                rect(x + 19., y + 38., b.w - 40., 28.),
                tr!("Нет активных передач"),
            )
        }
        if f.first_job > 0 {
            self.ib(x + 250., y + 4., Queue(f.first_job - 1), "arrow_upward");
        }
        if f.first_job + 2 < f.queue.len() {
            self.ib(
                x + 288.,
                y + 4.,
                Queue(f.first_job + 1),
                "keyboard_arrow_down",
            );
        }
        let step = ((h - 43.) / f.queue.len().clamp(1, 2) as f32).min(67.);
        for (i, job) in f.queue.iter().enumerate().skip(f.first_job).take(2) {
            let y =
                y + if f.queue.len() == 1 { 48. } else { 42. } + (i - f.first_job) as f32 * step;
            let icon = if job.to == 1 {
                "north_east"
            } else {
                "south_west"
            };
            let tile = rect(x + 19., y + 1., 40., 40.);
            let fill = if job.to == 1 { p.fg } else { p.green };
            c.fill(tile, 10. + 10. * (1. - self.fade(Pause(i))), fill);
            c.symbol(icon, tile, 21., p.on);
            if !job.finished() {
                self.bind(tile, Pause(i));
            }
            let right = end - 101.;
            let status = if job.progress == 100 && job.ticket.is_none() {
                tr!("Готово")
            } else if job.ticket.as_ref().is_some_and(|t| t.recovered) {
                tr!("Восстановлено")
            } else if job.ticket.as_ref().is_some_and(|t| t.retry) {
                tr!("Ошибка · Повторить")
            } else if job.paused {
                tr!("На паузе")
            } else {
                job.ticket
                    .as_ref()
                    .map(|t| t.label.as_str())
                    .unwrap_or(tr!("В процессе"))
            };
            let text_x = x + 73.;
            let big = step >= 56.;
            let compact;
            let label = if big {
                &job.name
            } else {
                compact = format!("{status}  ·  {}", job.name);
                &compact
            };
            c.label(
                rect(text_x, y, right - text_x - 44., 22.),
                label,
                Font::Heavy,
                p.ink,
            );
            if big {
                let col = (right - text_x) * 0.42;
                let prefix = if job.to == 1 {
                    tr!("На сервер")
                } else {
                    tr!("На компьютер")
                };
                self.small(
                    rect(text_x, y + 35., col, 22.),
                    &format!(
                        "{prefix} · {}",
                        tail(&job.dest, ((col - 103.) / 7.) as usize)
                    ),
                );
                c.label(
                    rect(text_x + col, y + 35., right - text_x - col + 10., 22.),
                    &format!("{status}  ·  {}", job.size),
                    Font::Caption,
                    if job.ticket.as_ref().is_some_and(|t| t.retry) {
                        ERROR
                    } else if job.progress == 100 {
                        p.green
                    } else {
                        p.sub
                    },
                );
            }
            self.small(
                rect(right - 41., y, 45., 21.),
                &format!("{}%", job.progress),
            );
            let track = rect(text_x, y + 28., right - text_x - 3., 9.);
            if job.paused || job.finished() {
                let width = track.w * job.progress as f32 / 100.;
                let color = if job.progress == 100 { p.green } else { p.sub };
                c.fill(rect(track.x, track.y - 2., track.w, 4.), 2., p.hover);
                if width > 0. {
                    c.fill(rect(track.x, track.y - 2., width, 4.), 2., color);
                    c.dot(track.x + width, track.y, 3., color);
                }
            } else {
                self.wave(track, job.progress, p.fg, p.hover);
            }
            if !job.finished() {
                self.button(
                    rect(end - 89., y, 35., 35.),
                    Pause(i),
                    "",
                    if job.paused {
                        "play_arrow-fill"
                    } else {
                        "pause-fill"
                    },
                    true,
                );
                self.ib(end - 50., y, Cancel(i), "close")
            } else {
                c.symbol(
                    if job.progress == 100 {
                        "check_circle"
                    } else {
                        "error"
                    },
                    rect(end - 78., y, 40., 34.),
                    22.,
                    if job.progress == 100 { p.green } else { ERROR },
                )
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ctrl_shift_and_drag_preserve_one_ordered_source() {
        let mut f = crate::desk::Browser::new().files;
        f.pick = Some(Selection::one(0, 2));
        for side in &mut f.data {
            side.get_mut("").unwrap().resize(5, Default::default());
        }
        f.choose(0, 0, true, false).unwrap();
        assert_eq!(f.pick.as_ref().unwrap().rows, [0, 2]);
        assert_eq!(f.single(), None);
        f.select_drag(0, 2);
        assert!(f.selected(0, 0));
        f.choose(0, 3, false, true).unwrap();
        assert_eq!(f.pick.as_ref().unwrap().rows, [0, 1, 2, 3]);
        f.choose(0, 2, true, false).unwrap();
        f.choose(0, 1, true, true).unwrap();
        assert_eq!(f.pick.as_ref().unwrap().rows, [0, 1, 3]);
        f.choose(0, 1, false, true).unwrap();
        assert_eq!(f.pick.as_ref().unwrap().rows, [0, 1]);
        f.select_drag(0, 4);
        assert_eq!(f.single(), Some((0, 4)));
        f.choose(1, 2, true, false).unwrap();
        assert_eq!(f.single(), Some((1, 2)));
        f.choose(1, 2, true, false).unwrap();
        assert!(f.pick.is_none());
    }
    #[test]
    fn oversized_range_is_not_silently_truncated() {
        let mut f = crate::desk::Browser::new().files;
        f.pick = Some(Selection::one(0, 2));
        for side in &mut f.data {
            side.get_mut("").unwrap().resize(5, Default::default());
        }
        f.data[0]
            .get_mut(&f.paths[0])
            .unwrap()
            .resize(90, ("a".into(), "".into()));
        f.choose(0, 33, false, true).unwrap();
        assert_eq!(f.pick.as_ref().unwrap().rows.len(), 32);
        assert!(f.choose(0, 34, false, true).is_err());
        assert!(f.choose(0, 55, true, false).is_err());
        assert!(f.choose(0, 98, false, true).is_err());
        assert!(f.selected(0, 33));
        assert!(!f.selected(0, 34));
    }
}
