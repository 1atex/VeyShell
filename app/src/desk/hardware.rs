use super::*;
use crate::profiles::{MAX, Profile};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs, io,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};
use veyra_i18n::tr;
use veyra_ssh::monitor::metrics::Sample;
use windows::Win32::UI::WindowsAndMessaging::MB_ICONWARNING;

type Snapshot = BTreeMap<String, Spec>;
const GIB: f64 = 1073741824.;

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub(super) struct Spec {
    pub cpu: u32,
    pub ram: u64,
    pub root: u64,
    measured: u64,
    manual: bool,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn key(h: &HostInfo) -> String {
    let digest = Sha256::new()
        .chain_update(&h.user)
        .chain_update([0])
        .chain_update(h.ip.to_ascii_lowercase())
        .chain_update(h.port.to_be_bytes())
        .finalize();
    hex::encode(&digest[..16])
}

fn number(bytes: u64) -> String {
    if bytes == 0 {
        return String::new();
    }
    let raw = format!("{:.3}", bytes as f64 / GIB);
    raw.trim_end_matches('0')
        .trim_end_matches('.')
        .replace('.', ",")
}

fn capacity(bytes: u64) -> String {
    if bytes == 0 {
        "—".into()
    } else if bytes < (GIB as u64) {
        tr!(format!("{} МиБ", bytes.div_ceil(1 << 20)))
    } else if bytes >= (GIB as u64) * 1024 {
        tr!(format!("{:.1} ТиБ", bytes as f64 / GIB / 1024.)).replace('.', ",")
    } else {
        tr!(format!("{:.1} ГиБ", bytes as f64 / GIB)).replace('.', ",")
    }
}

impl Spec {
    fn parse(fields: &[String]) -> Result<Option<Self>, &'static str> {
        let read = |s: &str| {
            let s = s.trim();
            if s.is_empty() {
                return Ok(0);
            }
            let n = s.replace(',', ".").parse::<f64>().unwrap_or_default();
            if !(0.001..=1_000_000_000.).contains(&n) {
                return Err(tr!(
                    "Введите объём в ГиБ от 0,001 до 1 000 000 000 или оставьте поле пустым."
                ));
            }
            Ok((n * GIB).round() as u64)
        };
        let cpu = fields[0].trim();
        let cpu = if cpu.is_empty() {
            0
        } else {
            cpu.parse::<u32>().ok().filter(|n| *n > 0).ok_or(tr!(
                "Введите целое число ядер больше нуля или оставьте поле пустым."
            ))?
        };
        let ram = read(&fields[1])?;
        let root = read(&fields[2])?;
        Ok((cpu != 0 || ram != 0 || root != 0).then(|| Self {
            cpu,
            ram,
            root,
            measured: now(),
            manual: true,
        }))
    }

    fn fields(self) -> Vec<String> {
        vec![
            if self.cpu > 0 {
                self.cpu.to_string()
            } else {
                String::new()
            },
            number(self.ram),
            number(self.root),
        ]
    }

    pub(super) fn brief(self) -> String {
        format!("{} CPU · {}", self.cores(), capacity(self.ram))
    }

    fn cores(self) -> String {
        if self.cpu == 0 {
            "—".into()
        } else {
            self.cpu.to_string()
        }
    }

    fn source(self) -> String {
        if self.measured == 0 {
            return tr!("Заполнить вручную").into();
        }
        let source = if self.manual {
            tr!("Вручную")
        } else {
            tr!("Мониторинг")
        };
        let elapsed = now().saturating_sub(self.measured);
        let age = match elapsed {
            0..60 => tr!("сейчас").into(),
            60..3600 => tr!(format!("{} мин назад", elapsed / 60)),
            3600..86400 => tr!(format!("{} ч назад", elapsed / 3600)),
            _ => tr!(format!("{} дн. назад", elapsed / 86400)),
        };
        format!("{source} · {age}")
    }
}

impl Desk {
    pub(super) fn hardware_snapshot(&self) -> Snapshot {
        self.saved
            .iter()
            .filter_map(|h| h.hardware.map(|spec| (key(h), spec)))
            .collect()
    }

    pub(super) fn restore_hardware(&mut self, data: Snapshot) {
        if data.is_empty() {
            return;
        }
        for h in &mut self.saved {
            h.hardware = data.get(&key(h)).copied();
        }
    }

    pub(super) fn load_hardware(&mut self, dir: &Path) {
        let path = dir.join("hardware.json");
        self.hardware_path = Some(path.clone());
        if let Ok(file) = fs::File::open(path)
            && file.metadata().is_ok_and(|m| m.len() <= 1024 * 1024)
            && let Ok(data) = serde_json::from_reader::<_, Snapshot>(io::BufReader::new(file))
            && data.len() <= MAX
        {
            self.restore_hardware(data);
        }
    }

    fn store_hardware(&self) -> io::Result<()> {
        let Some(path) = self.hardware_path.as_ref() else {
            return Ok(());
        };
        let dir = path.parent().unwrap();
        fs::create_dir_all(dir)?;
        let mut file = tempfile::NamedTempFile::new_in(dir)?;
        let bytes = serde_json::to_vec(&self.hardware_snapshot())?;
        io::Write::write_all(&mut file, &bytes)?;
        file.persist(path)?;
        Ok(())
    }

    fn set_spec(&mut self, i: usize, spec: Option<Spec>) -> io::Result<()> {
        let target = &self.saved[i];
        let (user, ip, port) = (target.user.clone(), target.ip.clone(), target.port);
        for h in &mut self.saved {
            if h.port == port && h.user == user && h.ip.eq_ignore_ascii_case(&ip) {
                h.hardware = spec;
            }
        }
        if self.sort.by_capacity() {
            self.rebuild_directory();
        }
        self.store_hardware()
    }

    pub(super) fn observe_hardware(&mut self, p: &Profile, sample: Sample) {
        let Some(i) = self.saved.iter().position(|h| {
            h.port == p.port && h.user == p.user && h.ip.eq_ignore_ascii_case(&p.host)
        }) else {
            return;
        };
        let spec = Spec {
            cpu: sample.cores,
            ram: sample.mem_total,
            root: sample.disk_total,
            measured: now(),
            manual: false,
        };
        if let Some(old) = self.saved[i].hardware
            && old.measured <= spec.measured
            && spec.measured - old.measured < 3600
            && old
                == (Spec {
                    measured: old.measured,
                    ..spec
                })
        {
            return;
        }
        let _ = self.set_spec(i, Some(spec));
    }

    pub(super) fn edit_hardware(&mut self, i: usize) {
        if self.page == Servers
            && self.selected == i
            && let Some(h) = self.saved.get(i)
        {
            self.edit(Hardware(i), h.hardware.unwrap_or_default().fields());
            self.select_all = true;
        }
    }
}

impl Workspace {
    pub(super) fn save_hardware(&mut self) {
        let d = &mut self.desk;
        let Hardware(i) = d.kind else {
            return;
        };
        if d.page != Servers || d.selected != i || i >= d.saved.len() {
            return;
        }
        if d.saved[i].hardware.unwrap_or_default().fields() == d.edit {
            return;
        }
        match Spec::parse(&d.edit) {
            Ok(spec) => {
                if let Err(e) = d.set_spec(i, spec) {
                    crate::native::dialog(
                        self.hwnd,
                        &tr!(format!(
                            "Изменения доступны только в этом окне. Не удалось сохранить характеристики.\n{e}"
                        )),
                        MB_ICONWARNING,
                    );
                }
            }
            Err(msg) => {
                d.panel = Some(Panel::Editor);
                crate::native::dialog(self.hwnd, msg, MB_ICONWARNING);
            }
        }
    }
}

impl Frame<'_> {
    pub(super) fn hardware_card(&self, r: Rect, h: &HostInfo, index: usize) {
        let (c, p) = (self.c, &self.p);
        c.stacked(r, 8., 24., p.card);
        let s = h.hardware.unwrap_or_default();
        let cpu = s.cores();
        let ram = capacity(s.ram);
        let root = capacity(s.root);
        let step = (r.h - 49.) / 6.;
        for (j, (title, value)) in [
            (tr!("Логин"), h.user.as_str()),
            (tr!("Регион"), h.city),
            (tr!("Группа"), &h.group),
            (tr!("CPU · логич."), &cpu),
            ("RAM", &ram),
            (tr!("Диск /"), &root),
        ]
        .into_iter()
        .enumerate()
        {
            let y = r.y + 5. + j as f32 * step;
            if j == 3 {
                c.fill(rect(r.x + 14., y - 1., r.w - 28., 1.), 0., p.high);
            }
            self.small(rect(r.x + 15., y, 92., step), title);
            c.label(
                rect(r.x + 108., y, r.w - 122., step),
                if value.is_empty() { "—" } else { value },
                Font::Heavy,
                p.ink,
            );
        }
        self.button(
            rect(r.x + 8., r.y + r.h - 40., r.w - 16., 33.),
            Hardware(index),
            &s.source(),
            "edit",
            false,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profiles::Book;
    use folders::{Row, Sort};

    #[test]
    fn manual_specs_accept_decimal_comma_clear_and_reject_invalid_values() {
        let spec = Spec::parse(&["8".into(), "1,5".into(), "".into()])
            .unwrap()
            .unwrap();
        assert_eq!((spec.cpu, spec.ram, spec.root), (8, 3 << 29, 0));
        assert_eq!(spec.fields(), ["8", "1,5", ""]);
        assert!(spec.manual);
        for value in ["-3", "NaN", "inf", "0", "99999999999"] {
            assert!(Spec::parse(&["".into(), value.into(), "".into()]).is_err());
        }
        assert!(Spec::parse(&["0".into(), "".into(), "".into()]).is_err());
        assert_eq!(Spec::parse(&vec![String::new(); 3]).unwrap(), None);
    }

    #[test]
    fn observed_specs_follow_aliases_and_renames_only_for_matching_accounts() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("profiles.tsv");
        fs::write(
            &path,
            "a\tProd\tNODE.invalid\t22\tguest\nb\tProd\tnode.invalid\t22\tguest\nc\tProd\tnode.invalid\t2222\tguest\nd\tProd\tnode.invalid\t22\tGuest\n",
        )?;
        let mut book = Book::open(path)?;
        let mut d = Desk::new();
        d.sync_profiles(&book);
        d.load_preferences(dir.path());
        let sample = Sample {
            cores: 4,
            mem_total: 8 << 30,
            disk_total: 0,
            ..Default::default()
        };
        d.observe_hardware(&book.entries[0], sample);
        let spec = d.saved[0].hardware.unwrap();
        assert_eq!(spec.cpu, 4);
        assert!(spec.measured > 0 && !spec.manual);
        assert_eq!(d.saved[1].hardware, Some(spec));
        assert_eq!(d.saved[2].hardware, None);
        assert_eq!(d.saved[3].hardware, None);
        let text = fs::read_to_string(dir.path().join("hardware.json"))?;
        assert!(!text.contains("guest") && !text.contains("invalid"));
        assert_eq!(serde_json::from_str::<Snapshot>(&text)?.len(), 1);
        let idx = book.rename(1, "zzz")?;
        d.sync_profiles(&book);
        assert_eq!(d.saved[idx].hardware, Some(spec));
        let mut next = Desk::new();
        next.sync_profiles(&book);
        next.load_preferences(dir.path());
        assert_eq!(next.saved[idx].hardware, Some(spec));
        next.set_spec(idx, None)?;
        assert!(next.saved.iter().all(|h| h.hardware.is_none()));
        Ok(())
    }

    #[test]
    fn sort_preserves_folders_indices_pins_and_missing_values_last() {
        let mut d = Desk::new();
        d.saved = vec![super::super::HostInfo::fixture(); 4];
        for (i, h) in d.saved.iter_mut().enumerate() {
            h.name = ["Zulu", "alpha", "Beta", "A"][i].into();
            h.group = if i == 3 { "x/y" } else { "x" }.into();
            h.ip = ["b", "a", "c", "d"][i].into();
            h.hardware = if i == 2 {
                None
            } else {
                Some(Spec {
                    cpu: [4, 2, 0, 1][i],
                    ram: [2, 16, 0, 1][i],
                    root: [0, 64, 0, 1][i],
                    ..Default::default()
                })
            };
        }
        d.pins = [1, 3].into();
        for (field, desc, expected) in [
            (0, false, [1, 2, 0, 3]),
            (1, true, [2, 0, 1, 3]),
            (2, false, [1, 0, 2, 3]),
            (2, true, [0, 1, 2, 3]),
            (3, true, [1, 0, 2, 3]),
            (3, false, [0, 1, 2, 3]),
            (4, true, [1, 0, 2, 3]),
        ] {
            d.sort = Sort::pick(field, desc);
            d.rebuild_directory();
            let rows = d.host_rows(&d.saved);
            assert!(matches!(rows, std::borrow::Cow::Borrowed(_)));
            let indices: Vec<_> = rows
                .iter()
                .filter_map(|row| match row {
                    Row::Host { index, .. } => Some(*index),
                    _ => None,
                })
                .collect();
            assert_eq!(indices, expected);
        }
        d.scope = 2;
        assert_eq!(d.folder_profiles(0), [1, 3]);
        assert_eq!(d.folder_profiles(1), [3]);
    }
}
