// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! The Back and Forward buttons take the step the keys take (#2627), Ctrl+W leaves a pinned tab
//! open (#2537), and a favorite clicked while Home shows goes to the tab already on it (#3099).

use super::kit::{change, click_and_settle, folders, open_tabs, p, settle};
use super::tabs::{split_to, two_tabs_with_history};
use super::*;
use crate::settings::{NavPlace, NavScope};

/// The tab in front, and the folder it is on.
fn here(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> (usize, Option<PathBuf>) {
    settle(cx);
    let view = ws.update(cx, |ws, _| ws.active_view().clone());
    wait_until(cx, &view, "listed", |e| {
        e.model.as_ref().is_some_and(|m| m.complete) && e.display_path() == e.current_path()
    });
    let path = view.update(cx, |e, _| e.current_path().map(Path::to_path_buf));
    (ws.update(cx, |ws, _| ws.active), path)
}

fn count(ws: &Entity<Workspace>, cx: &mut VisualTestContext) -> usize {
    ws.update(cx, |ws, _| ws.tab_views().count())
}

/// Clicks `back` as many times as there are places in `want`, then `forward` the same way
/// through `ahead`.
#[track_caller]
fn walk(
    ws: &Entity<Workspace>,
    cx: &mut VisualTestContext,
    (back, forward): (&str, &str),
    want: &[(usize, &str)],
    ahead: &[(usize, &str)],
) {
    for (button, places) in [(back, want), (forward, ahead)] {
        for &(tab, path) in places {
            click_and_settle(cx, button);
            assert_eq!(here(ws, cx), (tab, Some(p(path))), "{button}");
        }
    }
}

const BACK: [(usize, &str); 3] = [(1, r"C:\c"), (0, r"C:\b"), (0, r"C:\a")];
const AHEAD: [(usize, &str); 3] = [(0, r"C:\b"), (1, r"C:\c"), (1, r"C:\d")];

/// The buttons in the sidebar, in the collapsed sidebar and in the pane's bar go to the tab before
/// once this one is back at its first folder, as Alt+Left does, and forward again.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn the_buttons_cross_tabs_as_the_keys_do(cx: &mut TestAppContext) {
    let fs = folders(&[r"C:\a", r"C:\b", r"C:\c", r"C:\d"]);
    let (ws, cx) = setup_workspace(cx, fs, r"C:\a");
    two_tabs_with_history(&ws, cx);
    walk(&ws, cx, ("back", "forward"), &BACK, &AHEAD);

    change(cx, |s| s.sidebar_collapsed = true);
    settle(cx);
    walk(&ws, cx, ("rail-back", "rail-forward"), &BACK, &AHEAD);

    change(cx, |s| {
        s.sidebar_collapsed = false;
        crate::layout::put_nav_at(s, NavPlace::PaneBar);
    });
    settle(cx);
    walk(&ws, cx, ("back", "forward"), &BACK, &AHEAD);
}

/// With back and forward kept within the tab, the buttons stop at its first folder.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn the_buttons_stay_in_the_tab_when_told_to(cx: &mut TestAppContext) {
    let fs = folders(&[r"C:\a", r"C:\b", r"C:\c", r"C:\d"]);
    let (ws, cx) = setup_workspace(cx, fs, r"C:\a");
    change(cx, |s| s.nav_scope = NavScope::WithinTab);
    two_tabs_with_history(&ws, cx);
    walk(
        &ws,
        cx,
        ("back", "forward"),
        &[(1, r"C:\c"), (1, r"C:\c")],
        &[(1, r"C:\d"), (1, r"C:\d")],
    );
}

/// A tab with no history of its own still has the tab before behind it: the button is on, and off
/// once that tab is closed.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn the_buttons_are_on_while_a_step_is_left(cx: &mut TestAppContext) {
    let (ws, cx) = setup_workspace(cx, folders(&[r"C:\a", r"C:\b"]), r"C:\a");
    let first = ws.update(cx, |ws, _| ws.active_view().clone());
    wait_until(cx, &first, "a", loaded(r"C:\a"));
    let can = |cx: &mut VisualTestContext| {
        settle(cx);
        let (back, forward, _) = ws.update(cx, |ws, cx| ws.active_view().read(cx).nav_state());
        (back, forward)
    };
    assert_eq!(can(cx), (false, false));
    open_tabs(&ws, cx, &[r"C:\b"]);
    assert_eq!(can(cx), (true, false));
    ws.update_in(cx, |ws, window, cx| ws.close_tab(0, window, cx));
    assert_eq!(can(cx), (false, false), "nowhere to go back to");
}

/// Back after closing the tab gone to from here goes on past it at once: going to that tab is no
/// step anymore.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn back_after_closing_the_next_tab_moves_this_one(cx: &mut TestAppContext) {
    let (ws, cx) = setup_workspace(cx, folders(&[r"C:\a", r"C:\b", r"C:\c"]), r"C:\a");
    let first = ws.update(cx, |ws, _| ws.active_view().clone());
    wait_until(cx, &first, "a", loaded(r"C:\a"));
    for by_key in [false, true] {
        first.update(cx, |e, cx| e.navigate(p(r"C:\b"), NavKind::New, cx));
        wait_until(cx, &first, "b", loaded(r"C:\b"));
        open_tabs(&ws, cx, &[r"C:\c"]);
        cx.simulate_keystrokes("ctrl-w");
        assert_eq!(here(&ws, cx), (0, Some(p(r"C:\b"))));
        if by_key {
            cx.simulate_keystrokes("alt-left");
        } else {
            click_and_settle(cx, "back");
        }
        assert_eq!(here(&ws, cx), (0, Some(p(r"C:\a"))), "by key: {by_key}");
    }
}

/// Two folders side by side, each with its own buttons: a button moves the folder it is over, not
/// the one that moved last.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn a_button_over_one_of_two_folders_moves_that_one(cx: &mut TestAppContext) {
    let fs = folders(&[r"C:\a", r"C:\b", r"C:\c", r"C:\d"]);
    let (ws, cx) = setup_workspace(cx, fs, r"C:\a");
    cx.simulate_resize(gpui::size(gpui::px(1700.), gpui::px(900.)));
    let left = ws.update(cx, |ws, _| ws.active_view().clone());
    wait_until(cx, &left, "a", loaded(r"C:\a"));
    left.update(cx, |e, cx| e.navigate(p(r"C:\b"), NavKind::New, cx));
    wait_until(cx, &left, "b", loaded(r"C:\b"));
    let (left, right) = split_to(&ws, cx, r"C:\c");
    let path = |view: &Entity<Explorer>, cx: &mut VisualTestContext| {
        view.update(cx, |e, _| e.current_path().map(Path::to_path_buf))
    };
    let step = |view: &Entity<Explorer>, cx: &mut VisualTestContext, back| {
        view.update(cx, |_, cx| cx.emit(ExplorerEvent::HistoryStep { back }));
        settle(cx);
    };
    // The right side went to c last; the button over the left one takes that one back.
    step(&left, cx, true);
    wait_until(cx, &left, "left back to a", loaded(r"C:\a"));
    assert_eq!(path(&right, cx), Some(p(r"C:\c")));
    assert_eq!(ws.update(cx, |ws, _| ws.active_view().clone()), left);
    step(&left, cx, false);
    wait_until(cx, &left, "left forward to b", loaded(r"C:\b"));
    assert_eq!(path(&right, cx), Some(p(r"C:\c")));
    // The keys still undo what happened last.
    cx.simulate_keystrokes("alt-left");
    wait_until(cx, &left, "left back to a", loaded(r"C:\a"));
    cx.simulate_keystrokes("alt-left");
    wait_until(cx, &right, "right back to b", loaded(r"C:\b"));
}

/// Ctrl+W on a pinned tab: it stays, its pin shakes for a moment and a screen reader hears why.
/// Its menu still closes it, without the key beside the row.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn ctrl_w_leaves_a_pinned_tab_open(cx: &mut TestAppContext) {
    let (ws, cx) = setup_workspace(cx, folders(&[r"C:\a", r"C:\b"]), r"C:\a");
    screen::connect(cx);
    let first = ws.update(cx, |ws, _| ws.active_view().clone());
    wait_until(cx, &first, "a", loaded(r"C:\a"));
    open_tabs(&ws, cx, &[r"C:\b"]);
    ws.update_in(cx, |ws, window, cx| ws.activate(0, window, cx));
    ws.update(cx, |ws, cx| ws.toggle_pin(0, cx));
    settle(cx);
    let pinned = t!("sidebar.tab_pinned").into_owned();
    let said = |cx: &mut VisualTestContext| {
        settle(cx);
        screen::Screen::read(cx).labels("Status").contains(&pinned)
    };
    assert!(!said(cx));

    for collapsed in [false, true] {
        change(cx, |s| s.sidebar_collapsed = collapsed);
        settle(cx);
        cx.simulate_keystrokes("ctrl-w");
        assert_eq!(count(&ws, cx), 2, "the pinned tab stays");
        assert!(said(cx), "collapsed: {collapsed}");
        cx.executor().advance_clock(crate::motion::SHAKE);
        assert!(!said(cx), "over, collapsed: {collapsed}");
    }
    change(cx, |s| s.sidebar_collapsed = false);
    settle(cx);

    side_menus::run_tab_menu(cx, 0, &t!("sidebar.close_tab"));
    settle(cx);
    assert_eq!(count(&ws, cx), 1, "its menu closes it");
    open_tabs(&ws, cx, &[r"C:\a"]);
    cx.simulate_keystrokes("ctrl-w");
    settle(cx);
    assert_eq!(count(&ws, cx), 1, "any other tab closes");
}

/// A favorite clicked in the sidebar while Home shows goes to the tab already on that folder, as
/// the same favorite on Home does; from a folder it opens in place.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn a_favorite_clicked_over_home_goes_to_its_open_tab(cx: &mut TestAppContext) {
    let fs = folders(&[r"C:\a", r"C:\b", r"C:\c"]);
    let (ws, cx) = setup_workspace(cx, fs, r"C:\a");
    change(cx, |s| {
        s.favorites = Some(Vec::new());
        s.pinned = vec![p(r"C:\b"), p(r"C:\c")];
    });
    let first = ws.update(cx, |ws, _| ws.active_view().clone());
    wait_until(cx, &first, "a", loaded(r"C:\a"));
    open_tabs(&ws, cx, &[r"C:\b"]);

    // Home in a tab of its own: the tab on b comes forward and Home's closes.
    open_home(cx, true);
    settle(cx);
    assert_eq!(count(&ws, cx), 3);
    click_and_settle(cx, "pin-row-0");
    assert_eq!(here(&ws, cx), (1, Some(p(r"C:\b"))));
    assert_eq!((count(&ws, cx), shown_page(cx)), (2, None));

    // One no tab is on opens where Home was.
    open_home(cx, true);
    settle(cx);
    click_and_settle(cx, "pin-row-1");
    assert_eq!(here(&ws, cx), (2, Some(p(r"C:\c"))));
    assert_eq!(count(&ws, cx), 3);

    // From a folder: in place, though another tab is on it.
    click_and_settle(cx, "pin-row-0");
    assert_eq!(here(&ws, cx), (2, Some(p(r"C:\b"))));
    assert_eq!(count(&ws, cx), 3);
}
