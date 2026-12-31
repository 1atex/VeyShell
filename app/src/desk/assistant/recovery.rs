use veyra_i18n::tr;
#[cfg(test)]
mod tests;

use crate::assistant::Candidate;
use std::time::{Duration, Instant};
use veyra_ssh::{
    Session,
    monitor::{
        Request,
        evidence::{Finding, Probe},
        remedy::{Outcome, Step},
        services::Source,
    },
};

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum Phase {
    #[default]
    Idle,
    Scanning,
    Inspecting(usize),
    Draft,
    Running(usize),
    Done,
    Failed,
    Stopped,
}
use Phase::*;

pub(super) struct Job {
    pub probe: Probe,
    pub step: Option<Step>,
    pub hint: &'static str,
    pub label: String,
    pub evidence: String,
    pub selected: bool,
    pub recommended: bool,
    pub outcome: Option<Outcome>,
}
impl Job {
    pub fn id(&self) -> &str {
        self.label.split_once(' ').unwrap().0
    }
    fn new(probe: Probe, n: usize) -> Self {
        let (prefix, kind) = match probe.source() {
            Source::Docker(_) => ("D", "Docker"),
            Source::Service(_) => ("S", "systemd"),
            Source::Journal | Source::Rc(_) | Source::Messages | Source::Auth => unreachable!(),
        };
        Self {
            label: format!("{prefix}{n} · {kind} · {}", probe.fault()),
            probe,
            step: None,
            hint: "",
            evidence: String::new(),
            selected: false,
            recommended: false,
            outcome: None,
        }
    }
    fn inspected(&mut self, finding: Finding) {
        self.hint = finding.hint();
        self.evidence = finding.summary();
        self.step = finding.step().cloned();
    }
    pub fn title(&self) -> String {
        self.step.as_ref().map_or_else(
            || format!("{} · {}", self.probe.name(), self.probe.fault()),
            Step::description,
        )
    }
    pub fn action_label(&self) -> Option<String> {
        let kind = match self.step.as_ref()?.observed() {
            "unhealthy" => Candidate::Unhealthy,
            "exited" => Candidate::Exited,
            "failed" => Candidate::Failed,
            _ => return None,
        };
        Some(kind.label(self.id()[1..].parse().ok()?))
    }
    pub fn chosen(&self) -> bool {
        self.selected && self.step.is_some()
    }
    pub fn status(&self) -> &'static str {
        match self.outcome.as_ref() {
            Some(o) if o.verified => tr!("Проверено"),
            Some(o) if o.changed => tr!("Не подтверждено"),
            Some(o) if o.attempted => tr!("Ошибка выполнения"),
            Some(_) => tr!("Отклонено"),
            None if self.step.is_none() => tr!("Только чтение"),
            None if self.selected => tr!("Выбрано"),
            _ => tr!("Пропущено"),
        }
    }
}

#[derive(Default)]
pub struct Recovery {
    pub(super) open: bool,
    pub(super) sharing: bool,
    pub(super) share_status: String,
    pub(super) consulting: bool,
    pub(super) linked: bool,
    pub(super) page: usize,
    pub(super) phase: Phase,
    pub(super) jobs: Vec<Job>,
    pub(super) warnings: Vec<String>,
    pub(super) stop: bool,
    pub(super) before: [String; 3],
    pub(super) after: Option<[String; 3]>,
    ticket: u64,
    scanned_at: Option<Instant>,
    waiting: bool,
}

impl Recovery {
    pub(super) fn start(&mut self) {
        *self = Self {
            phase: Scanning,
            open: true,
            ticket: self.ticket + 1,
            ..Self::default()
        };
    }
    pub fn interrupted(&self) -> Option<String> {
        let Running(i) = self.phase else {
            return None;
        };
        Some(tr!(format!(
            "{}\nРезультат не подтверждён. Команда могла выполниться. Перед повтором проверьте состояние на сервере.",
            self.jobs[i].title()
        )))
    }
    pub(super) fn reviewable(&self) -> bool {
        matches!(self.phase, Done | Failed | Stopped)
            && self.jobs.iter().any(|j| j.outcome.is_some())
    }
    pub fn running(&self) -> bool {
        matches!(self.phase, Running(_))
    }
    pub fn scanning(&self) -> bool {
        matches!(self.phase, Scanning | Inspecting(_))
    }
    pub(super) fn fresh(&self) -> bool {
        self.scanned_at
            .is_some_and(|t| t.elapsed() < Duration::from_secs(120))
    }
    pub(super) fn editable(&self) -> bool {
        self.phase == Draft && !self.waiting && self.fresh()
    }
    pub fn leave(&mut self) {
        if self.scanning() {
            self.phase = Stopped;
        }
        if self.running() {
            self.stop = true;
        }
    }
    pub fn scanned(
        &mut self,
        probes: Vec<Probe>,
        warnings: Vec<String>,
        session: Option<&Session>,
    ) {
        if self.phase != Scanning {
            return;
        }
        self.scanned_at = Some(Instant::now());
        self.warnings = warnings;
        self.jobs = probes
            .into_iter()
            .enumerate()
            .map(|(i, s)| Job::new(s, i + 1))
            .collect();
        self.inspect_next(0, session);
    }
    fn inspect_next(&mut self, i: usize, session: Option<&Session>) {
        let Some(job) = self.jobs.get(i) else {
            self.phase = Draft;
            return;
        };
        self.ticket += 1;
        let req = Request::Inspect(self.ticket, job.probe.clone());
        self.phase = if session.is_some_and(|s| s.monitor.request(req)) {
            Inspecting(i)
        } else {
            Failed
        };
    }
    pub fn inspected(&mut self, id: u64, finding: Finding, session: Option<&Session>) {
        let Inspecting(i) = self.phase else {
            return;
        };
        if self.ticket != id {
            return;
        }
        self.jobs[i].inspected(finding);
        self.inspect_next(i + 1, session);
    }
    pub fn detail(&self, source: &Source) -> Option<String> {
        if self.phase != Draft || !self.fresh() {
            return None;
        }
        let job = self.jobs.iter().find(|job| job.probe.source() == source)?;
        Some(format!(
            "{}\n{}\n\n{}",
            self.plan_age(),
            job.evidence,
            job.hint
        ))
    }
    pub(super) fn expired_preview(&self) -> bool {
        self.consulting && self.phase == Draft && !self.fresh()
    }
    pub(super) fn model_input(&self) -> (String, Vec<String>) {
        if self.reviewable() {
            let mut lines = vec![
                tr!("Итоги выполнения. Что проверено и что ещё стоит проверить без изменений?")
                    .to_owned(),
            ];
            for job in self.jobs.iter().filter(|j| j.chosen()) {
                let status = match job.outcome.as_ref() {
                    Some(o) if o.verified => job.step.as_ref().unwrap().expected(),
                    Some(o) if o.changed => tr!("команда выполнена, готовность не подтверждена"),
                    Some(o) if o.attempted => tr!("результат команды неизвестен"),
                    Some(_) => tr!("команда отклонена при повторной проверке"),
                    None => tr!("команда пропущена"),
                };
                lines.push(format!("{} · {status}", job.label));
            }
            return (lines.join("\n"), Vec::new());
        }
        let mut lines = self.warnings.clone();
        lines.push(self.plan_age());
        let mut options = Vec::new();
        for job in &self.jobs {
            lines.push(format!("{} · {}", job.label, job.evidence));
            if let Some(action) = job.action_label() {
                options.push(action);
            }
        }
        (lines.join("\n"), options)
    }
    pub fn snapshots(&mut self, values: [String; 3]) {
        if self.phase == Scanning {
            self.before = values;
        } else if self.reviewable() && self.after.is_none() {
            self.after = Some(values);
        }
    }
    pub(super) fn submitted(&mut self) {
        self.waiting = std::mem::take(&mut self.consulting);
        self.linked = self.waiting;
    }
    pub fn suggest(&mut self, ids: &[String]) {
        if !std::mem::take(&mut self.waiting) || self.phase != Draft {
            return;
        }
        self.jobs
            .sort_by_key(|j| ids.iter().position(|id| id == j.id()).unwrap_or(usize::MAX));
        for j in &mut self.jobs {
            j.recommended = j.step.is_some() && ids.iter().any(|id| id == j.id());
            j.selected = j.recommended;
        }
        self.page = 0;
    }
    pub(super) fn approval(&self, endpoint: &str) -> Option<String> {
        if !self.editable() {
            return None;
        }
        let steps = self
            .jobs
            .iter()
            .filter(|j| j.selected)
            .filter_map(|j| j.step.as_ref())
            .enumerate()
            .map(|(i, step)| {
                tr!(format!(
                    "{}. {}\n{}\n{}\nПроверка · {}",
                    i + 1,
                    step.description(),
                    step.command(),
                    step.risk(),
                    step.expected()
                ))
            })
            .collect::<Vec<_>>();
        if steps.is_empty() {
            return None;
        }
        Some(tr!(format!(
            "{endpoint}\n\n{}\n\nПри сбое план остановится. Автоматического отката нет.\nВыполнить выбранные действия?",
            steps.join("\n\n")
        )))
    }
    pub(super) fn approve(&mut self, session: Option<&Session>) {
        if self.editable() && self.jobs.iter().any(|j| j.chosen()) {
            self.advance(0, session);
        }
    }
    fn advance(&mut self, from: usize, session: Option<&Session>) {
        let Some(i) = (from..self.jobs.len()).find(|&i| self.jobs[i].chosen()) else {
            self.phase = Done;
            return;
        };
        if self.stop {
            self.phase = Stopped;
            return;
        }
        self.ticket += 1;
        let req = Request::Remedy(self.ticket, self.jobs[i].step.clone().unwrap());
        self.phase = if session.is_some_and(|s| s.monitor.request(req)) {
            Running(i)
        } else {
            Failed
        };
    }
    pub fn completed(&mut self, id: u64, outcome: Outcome, session: Option<&Session>) -> bool {
        let Running(i) = self.phase else {
            return false;
        };
        if self.ticket != id {
            return false;
        }
        let success = outcome.verified;
        self.jobs[i].outcome = Some(outcome);
        if success {
            self.advance(i + 1, session);
        } else {
            self.phase = Failed;
        }
        !self.running()
    }
    pub(super) fn plan_age(&self) -> String {
        tr!(format!(
            "План · снимок {} с назад",
            self.scanned_at.map_or(0, |t| t.elapsed().as_secs())
        ))
    }
    pub(super) fn shared(&self, include: [bool; 5]) -> (Vec<String>, Vec<String>) {
        if !self.fresh() || (self.phase != Draft && !self.reviewable()) {
            return (vec![], vec![]);
        }
        let mut actions = vec![];
        let mut results = vec![];
        for j in &self.jobs {
            if !include[if j.id().starts_with('D') { 1 } else { 2 }] {
                continue;
            }
            if j.selected
                && let Some(label) = j.action_label()
            {
                actions.push(label);
            }
            if j.outcome.is_some() {
                results.push(format!("{} · {}", j.id(), j.status()));
            }
        }
        (actions, results)
    }
}
