// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! GPUI tests for a cancelled job Windows doesn't stop in time (#3222): the queue goes on without
//! it and nothing waits for it, its card says that it is stopping, and once it comes back the card
//! and the undo history tell what it did.

use super::click_drawn as click;
use super::kit::draw;
use super::*;
use crate::explorer::UndoHistory;
use crate::op_center::{JobState, OpCenter};
use crate::shell::{PutBack, Undo};

/// Recycles `a.txt` and `b.txt` of `C:\g` and cancels it; the shell doesn't stop, and the job is
/// let go. It comes back once something is sent.
fn let_go<'a>(
    cx: &'a mut TestAppContext,
    shell: &Arc<FakeShell>,
) -> (
    Entity<Explorer>,
    &'a mut VisualTestContext,
    flume::Sender<()>,
) {
    let fs = FakeFs::new();
    fs.insert_dir(r"C:\g", vec![file("a.txt", 1), file("b.txt", 1)]);
    let release = super::quiet_toasts::hold_operations(shell);
    let (view, cx) = setup(cx, fs, Arc::clone(shell), r"C:\g");
    wait_until(cx, &view, "load", loaded(r"C:\g"));
    cx.simulate_keystrokes("ctrl-a delete");
    wait_shell_in(cx, "recycling", || !shell.ops().is_empty());
    cx.update(|_, cx| {
        let job = OpCenter::jobs(cx).last().expect("the recycle");
        job.progress.request_cancel();
        OpCenter::backdate_cancels(cx);
    });
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    (view, cx, release)
}

/// The state and the line of the only job.
fn card(cx: &mut VisualTestContext) -> (JobState, String) {
    cx.update(|_, cx| {
        let [job] = OpCenter::jobs(cx) else {
            panic!("one job");
        };
        (job.state.clone(), job.detail())
    })
}

/// Lets the job come back, and undoes it from its card: what was put back.
fn come_back_and_undo(
    cx: &mut VisualTestContext,
    view: &Entity<Explorer>,
    shell: &FakeShell,
    release: &flume::Sender<()>,
) -> (JobState, String, Vec<String>) {
    release.send(()).unwrap();
    wait_until(cx, view, "back", |v| v.running.count() == 0);
    let (state, line) = card(cx);

    // Told a second time, it stays as it is.
    let (id, undo) = cx.update(|_, cx| {
        let job = OpCenter::jobs(cx).last().unwrap();
        (job.id, job.undo.expect("its card offers Undo"))
    });
    cx.update(|_, cx| {
        let again = Ok(crate::shell::OpOutcome::Done);
        OpCenter::finish::<String>(cx, id, "op.copy", &again);
        let again = Err("again".to_owned());
        OpCenter::finish::<String>(cx, id, "op.copy", &again);
    });
    assert_eq!(card(cx), (state.clone(), line.clone()));

    assert!(cx.update(|_, cx| UndoHistory::has(cx, undo)));
    view.update(cx, |v, cx| v.undo_op(undo, cx));
    // The undo runs through the shell too, which no longer holds it.
    wait_until(cx, view, "undone", |v| v.running.count() == 0);
    assert!(
        cx.update(|_, cx| UndoHistory::last(cx).is_none()),
        "one entry, and it is used"
    );
    let undone = shell.undone.lock().clone();
    let [Undo::PutBack(items)] = undone.as_slice() else {
        panic!("one undo: {undone:?}");
    };
    let names = items
        .iter()
        .map(|PutBack { name, .. }| name.clone())
        .collect();
    (state, line, names)
}

/// Let go, it says that it is stopping: no button of its own, nothing waits for it, and "Clear
/// finished" leaves it. Back after all with everything in the bin, it is done like any other.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn a_job_let_go_says_stopping_until_it_is_back(cx: &mut TestAppContext) {
    let shell = Arc::new(FakeShell::default());
    let (view, cx, release) = let_go(cx, &shell);
    let stopping = (JobState::LetGo, t!("ops.state_stopping").into_owned());
    assert_eq!(card(cx), stopping);
    assert!(!cx.update(|_, cx| crate::update_quiet::ops_running(cx)));

    draw(cx);
    click(cx, "op-center");
    draw(cx);
    assert!(cx.debug_bounds("op-center-row-0").is_some());
    assert!(cx.debug_bounds("op-center-action-0").is_none());
    click(cx, "op-center-clear");
    cx.update(|_, cx| OpCenter::clear_finished(cx));
    assert_eq!(card(cx), stopping, "not cleared");

    let (state, _, names) = come_back_and_undo(cx, &view, &shell, &release);
    assert!(matches!(state, JobState::Done { .. }), "{state:?}");
    assert_eq!(names, ["a.txt", "b.txt"]);
    cx.update(|_, cx| {
        OpCenter::clear_finished(cx);
        assert!(OpCenter::jobs(cx).is_empty(), "over, it is cleared");
    });
}

/// Stopped at last with one of two items in the bin: cancelled, saying how many are done, and
/// that one can be put back.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn a_job_let_go_tells_what_it_did_before_it_stopped(cx: &mut TestAppContext) {
    let shell = Arc::new(FakeShell::default());
    *shell.recycles_only.lock() = Some(1);
    let (view, cx, release) = let_go(cx, &shell);
    assert_eq!(card(cx).0, JobState::LetGo);
    let ended = come_back_and_undo(cx, &view, &shell, &release);
    assert_eq!(
        ended,
        (
            JobState::Cancelled,
            tn!("ops.state_cancelled", 1).into_owned(),
            vec!["a.txt".to_owned()]
        )
    );
}

/// Failed at last on one item: the card says why, and the other can be put back.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn a_job_let_go_tells_why_it_failed(cx: &mut TestAppContext) {
    let shell = Arc::new(FakeShell::default());
    shell
        .fail_delete
        .lock()
        .push((PathBuf::from(r"C:\g\b.txt"), FailReason::InUse, Vec::new()));
    let (view, cx, release) = let_go(cx, &shell);
    assert_eq!(card(cx).0, JobState::LetGo);
    let (state, line, names) = come_back_and_undo(cx, &view, &shell, &release);
    assert!(matches!(state, JobState::Failed(_)), "{state:?}");
    assert!(line.contains("b.txt"), "{line}");
    assert_eq!(names, ["a.txt"]);
}
