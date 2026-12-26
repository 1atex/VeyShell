use super::*;
use crate::{
    native::dialog,
    profiles::Profile,
    roles::{self as store, DEFAULTS, MAX_CUSTOM, Set, Template},
    toolbox::{approve, catalog::PACKS},
};
use veyra_i18n::tr;
use windows::Win32::UI::WindowsAndMessaging::MB_ICONWARNING;
mod view;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Back,
    Page(usize),
    Toggle(usize),
    Clear,
    Port,
    Save,
    New,
    Runner,
    Change(usize),
    Name,
    Http,
    Job,
    Quiet,
    Pack(usize),
    Delete,
    Commit,
}
use Action as A;
const PAGE: usize = 5;

struct Draft {
    index: Option<usize>,
    role: Template,
}

pub(crate) struct Editor {
    profile: Profile,
    original: Set,
    catalog: Vec<Template>,
    selected: Vec<usize>,
    port: u16,
    page: usize,
    draft: Option<Draft>,
    changed: bool,
}

fn path(p: &Profile) -> Result<std::path::PathBuf, String> {
    store::endpoint(&p.user, &p.host, p.port)
}
impl Editor {
    fn new(profile: Profile) -> Result<Self, String> {
        let original = store::read(&path(&profile)?)?;
        let mut catalog = store::defaults();
        catalog.extend(store::read(&store::library()?)?.roles);
        let selected = catalog
            .iter()
            .enumerate()
            .filter(|(_, r)| original.roles.iter().any(|a| a.name == r.name))
            .map(|(i, _)| i)
            .collect::<Vec<_>>();
        let changed = original.roles.iter().any(|r| !catalog.contains(r));
        Ok(Self {
            profile,
            port: original.port,
            original,
            catalog,
            page: selected.first().copied().unwrap_or(0) / PAGE,
            selected,
            draft: None,
            changed,
        })
    }

    fn set(&self) -> Set {
        Set {
            roles: self
                .catalog
                .iter()
                .enumerate()
                .filter(|(i, _)| self.selected.contains(i))
                .map(|(_, r)| r.clone())
                .collect(),
            port: self.port,
        }
    }
    fn save_template(&mut self, delete: bool) -> Result<(), String> {
        let Some(d) = &self.draft else { return Ok(()) };
        let lib = Set {
            roles: self.catalog[DEFAULTS.len()..].to_vec(),
            ..Set::default()
        };
        let mut next = lib.clone();
        let i = d.index.unwrap_or(self.catalog.len());
        if delete {
            next.roles.remove(i - DEFAULTS.len());
        } else {
            if !Template::valid_name(&d.role.name) {
                return Err(tr!("Укажите имя роли.").into());
            }
            if !d.role.render && !d.role.http && !d.role.job && d.role.packs.is_empty() {
                return Err(tr!("Выберите правило или набор команд.").into());
            }
            if d.index.is_some() {
                next.roles[i - DEFAULTS.len()] = d.role.clone();
            } else {
                next.roles.push(d.role.clone());
            }
        }
        store::replace(&store::library()?, &lib, &next)?;
        self.catalog.truncate(DEFAULTS.len());
        self.catalog.extend(next.roles);
        if delete {
            self.selected.retain(|v| *v != i);
            for v in &mut self.selected {
                if *v > i {
                    *v -= 1
                }
            }
        } else if d.index.is_none() {
            self.selected.push(i);
        }
        self.changed = self
            .original
            .roles
            .iter()
            .any(|r| !self.catalog.contains(r));
        self.page = i.min(self.catalog.len() - 1) / PAGE;
        self.draft = None;
        Ok(())
    }

    fn confirm(&self, next: &Set) -> String {
        let a = next.assignment();
        let names = if a.names.is_empty() {
            tr!("Без ролей").into()
        } else {
            a.names.join(", ")
        };
        let packs = a
            .packs
            .iter()
            .map(|&i| PACKS[i].title)
            .collect::<Vec<_>>()
            .join(", ");
        let mut msg = format!(
            "{}@{} · {}\n{}\n\n",
            self.profile.user, self.profile.host, self.profile.port, names
        );
        if self.changed {
            msg.push_str(tr!("Библиотека изменилась. Удалённые роли будут сняты, для изменённых применится текущая версия.\n\n"));
        }
        if !packs.is_empty() {
            msg.push_str(&tr!(format!(
                "Пресеты · {packs}\nКоманды не запустятся.\n\n"
            )))
        }
        msg.push_str(if a.render {
            tr!("На ПК предупреждения CPU отключены для всего сервера.\n")
        } else {
            tr!("На ПК действуют правила из настроек сборщика.\n")
        });
        if a.checks.active() {
            msg.push_str(tr!(
                "При опросе в «Обзоре» VeyShell будет проверять на сервере\n"
            ));
            if a.checks.port != 0 {
                msg.push_str(&format!("GET http://127.0.0.1:{}/health\n", a.checks.port));
            }
            if a.checks.job {
                msg.push_str(tr!("Файл прогресса /var/lib/veyra-job/status для root или $HOME/.local/state/veyra-job/status для пользователя.\n"));
            }
        } else {
            msg.push_str(tr!("Проверки приложений на ПК выключены.\n"))
        }
        msg.push_str(tr!("\nTelegram сохранит старые правила до нажатия «Применить к боту».\n\nСохранить роли этого подключения?"));
        msg
    }
}

impl Workspace {
    pub(in crate::desk) fn open_roles(&mut self, profile: Profile) {
        match Editor::new(profile) {
            Ok(editor) => {
                self.roles = Some(editor);
                self.desk.panel = Some(Panel::Roles);
            }
            Err(e) => {
                dialog(self.hwnd, &e, MB_ICONWARNING);
            }
        }
    }

    pub(in crate::desk) fn role_action(&mut self, a: A) {
        if let Err(e) = self.do_role(a) {
            dialog(self.hwnd, &e, MB_ICONWARNING);
        }
    }
    fn do_role(&mut self, a: A) -> Result<(), String> {
        let Some(e) = self.roles.as_mut() else {
            return Ok(());
        };
        self.desk.panel = Some(Panel::Roles);
        if a == A::Back {
            if e.draft.take().is_none() {
                self.roles = None;
                self.desk.panel = None;
            }
            return Ok(());
        }
        if let Some(d) = &mut e.draft {
            match a {
                A::Name => self.desk.edit(Role(A::Name), vec![d.role.name.clone()]),
                A::Quiet => d.role.render = !d.role.render,
                A::Http => d.role.http = !d.role.http,
                A::Job => d.role.job = !d.role.job,
                A::Pack(i) if i < PACKS.len() => toggle(&mut d.role.packs, i),
                A::Delete if d.index.is_some() => {
                    let name = &d.role.name;
                    if approve(
                        self.hwnd,
                        &tr!(format!(
                            "Удалить «{name}» из библиотеки на этом ПК? Сохранённые назначения продолжат действовать до их обновления."
                        )),
                    ) {
                        e.save_template(true)?;
                    }
                }
                A::Commit => e.save_template(false)?,
                _ => {}
            }
            return Ok(());
        }
        match a {
            A::Page(i) if i < e.catalog.len().div_ceil(PAGE) => e.page = i,
            A::Toggle(i) if i < e.catalog.len() => toggle(&mut e.selected, i),
            A::Clear => e.selected.clear(),
            A::Port => {
                self.desk.edit(Role(A::Port), vec![e.port.to_string()]);
                self.desk.select_all = true;
            }
            A::New | A::Runner => {
                if e.catalog.len() >= DEFAULTS.len() + MAX_CUSTOM {
                    return Err(tr!(format!("Можно создать до {MAX_CUSTOM} своих ролей.")));
                }
                e.draft = Some(Draft {
                    index: None,
                    role: if a == A::Runner {
                        Template::runner()
                    } else {
                        Template::default()
                    },
                });
                if a == A::New {
                    self.desk.edit(Role(A::Name), vec![String::new()]);
                }
            }
            A::Change(i) if i >= DEFAULTS.len() && i < e.catalog.len() => {
                e.draft = Some(Draft {
                    index: Some(i),
                    role: e.catalog[i].clone(),
                });
            }
            A::Save => {
                let next = e.set();
                if approve(self.hwnd, &e.confirm(&next)) {
                    store::replace(&path(&e.profile)?, &e.original, &next)?;
                    let profile = e.profile.clone();
                    self.roles = None;
                    self.desk.panel = None;
                    self.roles_changed(&profile, next.assignment());
                }
            }
            _ => {}
        }
        Ok(())
    }

    pub(in crate::desk) fn role_submit(&mut self) {
        let Some(e) = self.roles.as_mut() else { return };
        let value = self.desk.edit[0].trim();
        self.desk.panel = Some(Panel::Roles);
        let err = match self.desk.kind {
            Role(A::Name) => {
                let Some(d) = e.draft.as_mut() else { return };
                if Template::valid_name(value) {
                    d.role.name = value.to_owned();
                    return;
                }
                tr!("Введите до 32 знаков. Подойдут буквы, цифры, пробел и знаки -_./()+#.")
            }
            Role(A::Port) => {
                if let Ok(p) = value.parse::<u16>()
                    && p > 0
                {
                    e.port = p;
                    return;
                }
                tr!("Укажите порт от 1 до 65535.")
            }
            _ => return,
        };
        self.desk.panel = Some(Panel::Editor);
        dialog(self.hwnd, err, MB_ICONWARNING);
    }
}
fn toggle(ids: &mut Vec<usize>, i: usize) {
    if let Some(at) = ids.iter().position(|v| *v == i) {
        ids.remove(at);
    } else {
        ids.push(i);
    }
}
