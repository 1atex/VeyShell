use super::*;
use crate::{assistant::Proposal, native::dialog, tabs::Tab};
use std::time::{Duration, Instant};
use veyra_i18n::tr;
use veyra_ssh::monitor::{
    Request as MonitorRequest,
    shell::{Command, Output},
};
use windows::Win32::UI::WindowsAndMessaging::{IDYES, MB_DEFBUTTON2, MB_ICONWARNING, MB_YESNO};
use zeroize::Zeroizing;

pub(super) struct Item {
    pub proposal: Proposal,
    pub edited: bool,
    pub result: Option<Output>,
}
#[derive(Default)]
pub struct Shell {
    pub(super) items: Vec<Item>,
    pub(super) current: usize,
    pub(super) offset: usize,
    received: Option<Instant>,
    ticket: u64,
    active: Option<u64>,
}

impl Shell {
    pub fn running(&self) -> bool {
        self.active.is_some()
    }
    pub(super) fn empty(&self) -> bool {
        self.items.is_empty()
    }
    pub(super) fn clear(&mut self) {
        if !self.running() {
            *self = Self {
                ticket: self.ticket,
                ..Default::default()
            };
        }
    }
    pub fn receive(&mut self, proposals: Vec<Proposal>) {
        if self.running() {
            return;
        }
        self.clear();
        if proposals.is_empty() {
            return;
        }
        self.received = Some(Instant::now());
        self.items = proposals
            .into_iter()
            .map(|proposal| Item {
                proposal,
                edited: false,
                result: None,
            })
            .collect();
    }
    pub fn interrupted(&self) -> Option<String> {
        self.active.map(|_| {
            tr!(format!("Команда {} отправлена на выполнение. Итог неизвестен. Проверьте сервер перед повтором.", self.current+1))
        })
    }
    pub(super) fn fresh(&self) -> bool {
        self.received
            .is_some_and(|t| t.elapsed() < Duration::from_secs(300))
    }
    fn pending(&self) -> Option<&Command> {
        if self.running() || !self.fresh() {
            return None;
        }
        self.items
            .get(self.current)
            .filter(|i| i.result.is_none())
            .map(|i| &i.proposal.command)
    }
    fn replace(&mut self, cmd: Command) -> Result<(), String> {
        if self.pending().is_none() {
            return Err(tr!("Обновите предложения команд.").into());
        }
        if self
            .items
            .iter()
            .enumerate()
            .any(|(i, item)| i != self.current && item.proposal.command == cmd)
        {
            return Err(tr!("Эта команда уже есть в списке.").into());
        }
        let item = &mut self.items[self.current];
        if item.proposal.command != cmd {
            item.proposal.command = cmd;
            item.edited = true;
            self.offset = 0;
        }
        Ok(())
    }
    fn switch(&mut self, n: i32) {
        if self.running() {
            return;
        }
        self.current = self
            .current
            .saturating_add_signed(n as isize)
            .min(self.items.len().saturating_sub(1));
        self.offset = 0;
    }
    fn dispatch(&mut self, approved: Command, send: impl FnOnce(MonitorRequest) -> bool) -> bool {
        if self.pending() != Some(&approved) {
            return false;
        }
        self.ticket += 1;
        if !send(MonitorRequest::Shell(self.ticket, approved)) {
            return false;
        }
        self.active = Some(self.ticket);
        self.offset = 0;
        true
    }
    pub fn complete(&mut self, id: u64, output: Output) {
        if self.active == Some(id) {
            self.active = None;
            self.items[self.current].result = Some(output);
            self.offset = 0;
        }
    }
}

fn run(tab: &mut Tab, hwnd: windows::Win32::Foundation::HWND, index: usize) -> Result<(), String> {
    if tab.recovery.running()
        || tab.monitor.pending
        || tab.monitor.collecting
        || tab.assistant.busy()
    {
        return Err(tr!("Дождитесь окончания текущей операции.").into());
    }
    let Some(session) = tab.session.as_ref() else {
        return Err(tr!("Сеанс SSH закрыт.").into());
    };
    let identity = super::super::projects::server(tab);
    let shell = &mut tab.shell;
    let Some(command) = shell.pending().cloned() else {
        return Err(tr!("Команда уже запускалась или истёк срок подтверждения.").into());
    };
    if identity.chars().any(crate::projects::api::hidden) {
        return Err(tr!("В имени сеанса есть скрытые символы.").into());
    }
    let script = if command.as_str().is_ascii() {
        ""
    } else {
        tr!(" · есть кириллица")
    };
    let message = tr!(format!(
        "Сеанс {}   ·   {}\nКоманда {} из {}   ·   {} байт{script}\n\n{}\n\nВся строка будет передана оболочке с правами текущего пользователя. Возможны изменение данных и сетевые запросы. Автоматического отката нет.\n\nВыполнить эту команду один раз?",
        index + 1,
        identity,
        shell.current + 1,
        shell.items.len(),
        command.as_str().len(),
        command.as_str()
    ));
    if dialog(hwnd, &message, MB_YESNO | MB_DEFBUTTON2 | MB_ICONWARNING) != IDYES {
        return Ok(());
    }
    if !shell.dispatch(command, |req| session.monitor.request(req)) {
        return Err(
            tr!("Команда не отправлена. Проверьте срок подтверждения и соединение.").into(),
        );
    }
    Ok(())
}

impl Workspace {
    pub(super) fn command_action(&mut self, action: Action) -> bool {
        let tab = &mut self.tabs[self.current];
        if !tab.has_terminal() {
            return action == Action::Commands;
        }
        if !tab.assistant.result || tab.shell.empty() {
            return false;
        }
        let s = &mut tab.shell;
        match action {
            Action::Scroll(n) => s.scroll(area(self.desk.body()), n, &tab.assistant.answer),
            _ if s.running() => {}
            Action::SwitchCommand(n) => s.switch(n),
            Action::EditCommand => {
                if let Some(command) = s.pending() {
                    self.desk.edit(Ask(action), vec![command.as_str().into()]);
                }
            }
            Action::RunCommand => {
                if let Err(e) = run(tab, self.hwnd, self.current) {
                    self.desk.info(&e);
                }
            }
            Action::ForgetCommands => {
                s.clear();
                tab.assistant.answer.clear();
                tab.assistant.result = false;
            }
            Action::Back => tab.assistant.result = false,
            _ => {}
        }
        true
    }
    pub(super) fn save_command_edit(&mut self) {
        let t = &mut self.tabs[self.current];
        let value = Zeroizing::new(std::mem::take(&mut self.desk.edit[0]));
        if !t.has_terminal() || !t.assistant.result {
            return;
        }
        if let Err(err) = Command::parse(&value).and_then(|cmd| t.shell.replace(cmd)) {
            self.desk.info(&err);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn shell() -> Shell {
        let mut s = Shell::default();
        s.receive(
            ["uname -s", "pwd"]
                .map(|cmd| Proposal {
                    purpose: "Цель".into(),
                    risk: "Риск".into(),
                    command: Command::parse(cmd).unwrap(),
                })
                .into(),
        );
        s
    }
    fn result() -> Output {
        Output {
            code: Some(0),
            stdout: "ok".into(),
            stderr: String::new(),
            note: String::new(),
            truncated: false,
        }
    }
    #[test]
    fn approval_bound_to_exact_command_and_time() {
        let mut s = shell();
        let first = s.pending().unwrap().clone();
        s.replace(Command::parse("uname -r").unwrap()).unwrap();
        assert!(!s.dispatch(first, |_| panic!()));
        assert!(s.replace(Command::parse("pwd").unwrap()).is_err());
        let approved = s.pending().unwrap().clone();
        s.received = Instant::now().checked_sub(Duration::from_secs(301));
        assert!(!s.dispatch(approved, |_| panic!()));
    }
    #[test]
    fn one_shot_execution_never_advances_on_its_own() {
        let mut s = shell();
        let first = s.pending().unwrap().clone();
        assert!(!s.dispatch(first.clone(), |_| false));
        assert!(s.dispatch(
            first.clone(),
            |req| matches!(req,MonitorRequest::Shell(2,ref cmd) if *cmd==first)
        ));
        s.switch(1);
        s.complete(1, result());
        assert!(s.running() && s.interrupted().is_some() && s.current == 0);
        s.complete(2, result());
        assert!(s.items[0].result.as_ref().unwrap().success());
        assert!(!s.dispatch(first, |_| panic!()));
        assert_eq!(s.current, 0);
        s.switch(1);
        assert!(s.dispatch(s.pending().unwrap().clone(), |_| true));
        s.complete(2, result());
        assert!(s.running() && s.items[1].result.is_none());
        s.complete(3, result());
        s.clear();
        assert!(s.empty());
    }
}
