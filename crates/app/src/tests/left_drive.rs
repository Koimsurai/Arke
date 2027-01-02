// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! GPUI tests: tabs leave a drive that is being removed, and go back to it when the removal is
//! refused.

use super::*;
use crate::workspace::{drive_gone_everywhere, drive_stays_everywhere, leave_drive_everywhere};

const E: &str = r"E:\";

fn home() -> String {
    let home = crate::platform::paths::home();
    home.to_string_lossy().into_owned()
}

/// A window on `E:\photos\trip`, opened from `E:\photos`.
fn window_on_e<'a>(
    cx: &'a mut TestAppContext,
    shell: &Arc<FakeShell>,
) -> (
    Entity<Workspace>,
    Entity<Explorer>,
    &'a mut VisualTestContext,
) {
    let fs = FakeFs::new();
    fs.insert_dir(r"E:\photos", vec![dir("trip")]);
    fs.insert_dir(r"E:\photos\trip", vec![file("a.jpg", 1)]);
    fs.insert_dir(r"C:\w", vec![file("c.txt", 1)]);
    fs.insert_dir(home(), vec![file("b.txt", 1)]);
    let (ws, cx) = setup_workspace_with(cx, fs, Arc::clone(shell), r"E:\photos");
    let view = ws.update(cx, |ws, _| ws.active_view().clone());
    wait_until(cx, &view, "load", loaded(r"E:\photos"));
    go(cx, &view, r"E:\photos\trip");
    (ws, view, cx)
}

fn go(cx: &mut VisualTestContext, view: &Entity<Explorer>, to: &str) {
    view.update(cx, |v, cx| v.navigate(PathBuf::from(to), NavKind::New, cx));
    wait_until(cx, view, to, loaded(to));
}

/// The notice `tell` for the drive, and what follows from it.
fn told(cx: &mut VisualTestContext, tell: fn(&Path, &mut gpui::App), drive: &str) {
    cx.cx.update(|cx| tell(Path::new(drive), cx));
    cx.run_until_parked();
}

fn leaves(cx: &mut VisualTestContext, view: &Entity<Explorer>) {
    told(cx, leave_drive_everywhere, E);
    wait_until(cx, view, "off the drive", loaded(&home()));
}

/// Where Back leads, and whether there is a Forward.
fn ways(cx: &mut VisualTestContext, view: &Entity<Explorer>) -> (Option<PathBuf>, bool) {
    view.read_with(cx, |v, _| {
        let back = v.history.back_target().and_then(|to| to.as_folder());
        (back.map(PathBuf::from), v.history.can_go_forward())
    })
}

/// A program asks Windows to remove the drive, and another one refuses: the tab, pinned or not, is
/// back where it was, and so is its way back.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "Windows drive letters")]
fn a_refused_removal_brings_the_tab_back(cx: &mut TestAppContext) {
    let (ws, view, cx) = window_on_e(cx, &Arc::default());
    for pinned in [false, true] {
        if pinned {
            ws.update(cx, |ws, cx| ws.toggle_pin(0, cx));
        }
        leaves(cx, &view);
        told(cx, drive_stays_everywhere, E);
        wait_until(cx, &view, "back on it", loaded(r"E:\photos\trip"));
        let (back, _) = ways(cx, &view);
        assert_eq!(back, Some(PathBuf::from(r"E:\photos")), "pinned: {pinned}");
    }
}

/// Refused before the user folder was even listed.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "Windows drive letters")]
fn a_removal_refused_at_once_leaves_the_tab_as_it_was(cx: &mut TestAppContext) {
    let (_ws, view, cx) = window_on_e(cx, &Arc::default());
    cx.cx.update(|cx| {
        leave_drive_everywhere(Path::new(E), cx);
        drive_stays_everywhere(Path::new(E), cx);
    });
    cx.run_until_parked();
    wait_until(cx, &view, "on the drive", loaded(r"E:\photos\trip"));
    let as_before = (Some(PathBuf::from(r"E:\photos")), false);
    assert_eq!(ways(cx, &view), as_before);
}

/// A tab the user took elsewhere meanwhile stays there, also when that is the user folder again.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "Windows drive letters")]
fn a_tab_the_user_moved_stays_where_it_is(cx: &mut TestAppContext) {
    let (_ws, view, cx) = window_on_e(cx, &Arc::default());
    leaves(cx, &view);
    go(cx, &view, r"C:\w");
    told(cx, drive_stays_everywhere, E);
    assert!(view.read_with(cx, |v, _| loaded(r"C:\w")(v)), "still there");

    go(cx, &view, r"E:\photos");
    leaves(cx, &view);
    go(cx, &view, r"C:\w");
    go(cx, &view, &home());
    told(cx, drive_stays_everywhere, E);
    assert!(view.read_with(cx, |v, _| loaded(&home())(v)), "still there");
}

/// Listing the user folder again is not going elsewhere.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "Windows drive letters")]
fn a_refresh_meanwhile_changes_nothing(cx: &mut TestAppContext) {
    let (_ws, view, cx) = window_on_e(cx, &Arc::default());
    leaves(cx, &view);
    let again = PathBuf::from(home());
    view.update(cx, |v, cx| v.navigate(again, NavKind::Refresh, cx));
    wait_until(cx, &view, "listed again", loaded(&home()));
    told(cx, drive_stays_everywhere, E);
    wait_until(cx, &view, "back on it", loaded(r"E:\photos\trip"));
}

/// The refusal of another drive's removal, one that comes after the drive was really gone, and the
/// next removal's: none of them moves a tab that had settled.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "Windows drive letters")]
fn only_the_removal_that_moved_a_tab_brings_it_back(cx: &mut TestAppContext) {
    let (_ws, view, cx) = window_on_e(cx, &Arc::default());
    let at_home = |cx: &mut VisualTestContext| view.read_with(cx, |v, _| loaded(&home())(v));
    leaves(cx, &view);
    told(cx, drive_stays_everywhere, r"F:\");
    assert!(at_home(cx), "another drive");
    // The drive was removed; a later one gets its letter, and its removal is refused.
    told(cx, leave_drive_everywhere, E);
    told(cx, drive_stays_everywhere, E);
    assert!(at_home(cx), "the next removal");

    go(cx, &view, r"E:\photos");
    leaves(cx, &view);
    told(cx, drive_gone_everywhere, E);
    told(cx, drive_stays_everywhere, E);
    assert!(at_home(cx), "the drive was gone");
}

/// The Recycle Bin over the tab stays open both ways, and returns to the folder on the drive.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "Windows drive letters")]
fn a_page_over_the_tab_stays_open(cx: &mut TestAppContext) {
    let (_ws, view, cx) = window_on_e(cx, &Arc::default());
    open_recycle(cx);
    cx.run_until_parked();
    let bin = shown_page(cx);
    assert!(bin.is_some(), "the Recycle Bin shows");
    leaves(cx, &view);
    told(cx, drive_stays_everywhere, E);
    wait_until(cx, &view, "back on it", loaded(r"E:\photos\trip"));
    assert_eq!(shown_page(cx), bin, "the Recycle Bin is still open");
}

/// Arke's own eject, refused because a program holds the drive: Windows tells of each try, and the
/// tab waits for the last. Then it is back, with the notice that says why.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "Windows drive letters")]
fn an_eject_that_fails_brings_the_tab_back(cx: &mut TestAppContext) {
    let shell = Arc::new(FakeShell::default());
    let (ws, view, cx) = window_on_e(cx, &shell);
    ws.update(cx, |ws, cx| ws.eject_drive(PathBuf::from(E), cx));
    for _ in 0..2 {
        told(cx, leave_drive_everywhere, E);
        told(cx, drive_stays_everywhere, E);
        let left = view.read_with(cx, |v, _| v.left_on_drive().map(Path::to_path_buf));
        assert_eq!(left, Some(PathBuf::from(r"E:\photos\trip")), "it waits");
    }
    wait_until(cx, &view, "back on it", |v| {
        loaded(r"E:\photos\trip")(v) && v.notice.text.is_some()
    });
    assert_eq!(*shell.ejects.lock(), [PathBuf::from(E)]);
    // The next removal is another program's again.
    leaves(cx, &view);
    told(cx, drive_stays_everywhere, E);
    wait_until(cx, &view, "back on it", loaded(r"E:\photos\trip"));
}
