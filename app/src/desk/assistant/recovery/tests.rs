use super::*;
use veyra_ssh::monitor::services::{Container, Unit};

fn draft() -> Recovery {
    let docker = Container {
        id: "ab".repeat(32),
        name: "private-worker".into(),
        image: "private-image".into(),
        state: "running".into(),
        status: "Up 3 minutes (unhealthy)".into(),
        ports: String::new(),
    };
    let service = Unit {
        name: "private-api.service".into(),
        load: "loaded".into(),
        active: "failed".into(),
        sub: "failed".into(),
        description: "private-description".into(),
    };
    let mut d = Job::new(Probe::container(&docker).unwrap(), 1);
    let mut s = Job::new(Probe::unit(&service).unwrap(), 2);
    d.step = Step::container(&docker);
    s.step = Step::unit(&service);
    Recovery {
        phase: Draft,
        jobs: vec![d, s],
        scanned_at: Some(Instant::now()),
        ticket: 8,
        ..Recovery::default()
    }
}

// Start at the boundary where the SSH worker has accepted the first request.
fn running() -> Recovery {
    let mut r = draft();
    for job in &mut r.jobs {
        job.selected = true;
    }
    r.phase = Running(0);
    r
}

fn outcome(verified: bool) -> Outcome {
    Outcome {
        attempted: true,
        changed: true,
        verified,
        detail: "private-probe-output".into(),
    }
}

#[test]
fn manual_selection_and_model_order_require_separate_approval() {
    let mut r = draft();
    let endpoint = "fixture@localhost";
    assert!(r.approval(endpoint).is_none());
    r.approve(None);
    assert!(r.editable());
    r.jobs[0].selected = true;
    r.suggest(&["S2".into()]);
    let manual = r.approval(endpoint).unwrap();
    assert!(manual.contains(endpoint));
    assert!(manual.contains(r.jobs[0].step.as_ref().unwrap().command()));
    assert!(!manual.contains(r.jobs[1].step.as_ref().unwrap().command()));
    assert!(!r.jobs[0].recommended);

    r.consulting = true;
    r.submitted();
    assert!(r.linked && !r.editable() && r.approval(endpoint).is_none());
    r.approve(None);
    assert!(r.phase == Draft);
    r.suggest(&["S2".into(), "D1".into()]);
    assert!(r.editable() && r.jobs.iter().all(|j| j.recommended && j.selected));
    assert_eq!([r.jobs[0].id(), r.jobs[1].id()], ["S2", "D1"]);
    let plan = r.approval(endpoint).unwrap();
    let first = r.jobs[0].step.as_ref().unwrap();
    assert!(
        plan.find(first.command()).unwrap()
            < plan
                .find(r.jobs[1].step.as_ref().unwrap().command())
                .unwrap()
    );
    assert!(plan.contains(first.risk()) && plan.contains(first.expected()));
    r.jobs[0].selected = false;
    r.suggest(&["S2".into()]);
    assert_eq!(r.approval(endpoint).unwrap(), manual);
    assert_eq!(r.ticket, 8);
}

#[test]
fn cancelled_scan_and_expired_draft_cannot_dispatch() {
    let mut r = draft();
    r.start();
    let ticket = r.ticket;
    r.leave();
    r.scanned(vec![], vec![], None);
    assert!(r.phase == Stopped && r.jobs.is_empty() && !r.fresh());
    r.start();
    assert!(r.ticket > ticket);
    r.scanned(vec![], vec![], None);
    assert!(r.editable() && r.approval("fixture").is_none());

    let mut expired = draft();
    expired.jobs[0].selected = true;
    expired.scanned_at = Instant::now().checked_sub(Duration::from_secs(121));
    assert!(!expired.editable() && expired.approval("fixture").is_none());
    expired.consulting = true;
    assert!(expired.expired_preview());
    assert!(expired.detail(expired.jobs[0].probe.source()).is_none());
    expired.approve(None);
    assert!(expired.phase == Draft);
    assert_eq!(expired.ticket, 8);
}

#[test]
fn missing_session_at_approval_fails_without_retry_or_reported_write() {
    let mut r = draft();
    r.jobs[1].selected = true;
    assert!(r.approval("fixture").is_some());
    let ticket = r.ticket;
    r.approve(None);
    assert!(r.phase == Failed && r.ticket == ticket + 1);
    assert!(r.jobs.iter().all(|job| job.outcome.is_none()));
    assert!(r.approval("fixture").is_none());
    r.approve(None);
    assert_eq!(r.ticket, ticket + 1);
}

#[test]
fn stale_inspection_and_completion_tickets_are_ignored() {
    let mut r = draft();
    r.phase = Inspecting(1);
    r.inspected(r.ticket - 1, Finding::default(), None);
    assert!(r.phase == Inspecting(1) && r.jobs[1].evidence.is_empty());
    r.inspected(r.ticket, Finding::default(), None);
    assert!(r.editable());
    assert_eq!(r.jobs[1].evidence, Finding::default().summary());

    let mut r = running();
    assert!(!r.completed(r.ticket - 1, outcome(false), None));
    assert!(r.phase == Running(0) && r.jobs[0].outcome.is_none());
    r.inspected(r.ticket, Finding::default(), None);
    assert!(r.jobs[0].evidence.is_empty());
}

#[test]
fn leaving_finishes_current_verification_without_dispatching_next_step() {
    let mut r = running();
    r.leave();
    assert!(r.running() && r.stop);
    assert!(r.completed(r.ticket, outcome(true), None));
    assert!(r.phase == Stopped);
    assert_eq!(r.jobs[0].outcome, Some(outcome(true)));
    assert!(r.jobs[1].outcome.is_none());
    assert_eq!(r.ticket, 8);
}

#[test]
fn successful_write_with_failed_verification_stops_the_plan() {
    let mut r = running();
    assert!(r.completed(r.ticket, outcome(false), None));
    assert!(r.phase == Failed && r.jobs[1].outcome.is_none());
    assert_eq!(r.jobs[0].status(), "Не подтверждено");
    assert!(!r.completed(r.ticket, outcome(true), None));
    r.approve(None);
    assert_eq!(r.jobs[0].outcome, Some(outcome(false)));
    assert_eq!(r.ticket, 8);
}

#[test]
fn completed_plan_cannot_replay_or_run_skipped_steps() {
    let mut r = running();
    r.jobs[1].selected = false;
    assert!(r.completed(r.ticket, outcome(true), None));
    assert!(r.phase == Done && r.approval("fixture").is_none());
    assert!(!r.completed(r.ticket, outcome(false), None));
    r.approve(None);
    assert!(r.phase == Done && r.jobs[1].outcome.is_none());
    assert_eq!(r.jobs[0].outcome, Some(outcome(true)));
    assert_eq!(r.ticket, 8);
}

#[test]
fn shared_actions_and_results_only_contain_selected_source_labels_and_statuses() {
    let mut r = running();
    assert_eq!(
        r.model_input().1,
        [Candidate::Unhealthy.label(1), Candidate::Failed.label(2)]
    );
    r.jobs[0].evidence = "private-local-evidence".into();
    r.jobs[0].outcome = Some(outcome(true));
    r.phase = Running(1);
    assert!(r.completed(r.ticket, outcome(false), None));
    assert_eq!(r.shared([true, false, false, true, true]), (vec![], vec![]));
    let (actions, results) = r.shared([false, true, false, false, false]);
    assert_eq!(actions, ["D1 · Docker · unhealthy · перезапуск"]);
    assert_eq!(results, ["D1 · Проверено"]);
    let (actions, results) = r.shared([false, false, true, false, false]);
    assert_eq!(actions, ["S2 · systemd · failed · запуск"]);
    assert_eq!(results, ["S2 · Не подтверждено"]);
    r.scanned_at = Some(Instant::now() - Duration::from_secs(121));
    assert_eq!(r.shared([true; 5]), (vec![], vec![]));
    let (review, labels) = r.model_input();
    assert!(labels.is_empty() && review.contains("готовность не подтверждена"));
    assert!(!review.contains("private") && !review.contains("service-start"));
    assert!(
        !review.contains(r.jobs[0].step.as_ref().unwrap().target())
            && !review.contains(r.jobs[1].step.as_ref().unwrap().target())
    );
}

#[test]
fn no_action_until_preflight_and_no_recommendation_for_excluded_targets() {
    let mut r = draft();
    r.phase = Inspecting(1);
    r.inspected(r.ticket, Finding::default(), None);
    let (context, choices) = r.model_input();
    assert_eq!(choices, [Candidate::Unhealthy.label(1)]);
    assert!(context.contains("S2 · systemd · failed") && !context.contains("private"));
    r.waiting = true;
    r.suggest(&["S2".into()]);
    assert!(r.jobs.iter().all(|j| !j.selected && !j.recommended));
    r.jobs.iter_mut().find(|j| j.id() == "S2").unwrap().selected = true;
    assert!(r.approval("local").is_none());
    r.approve(None);
    assert!(r.editable());
}
