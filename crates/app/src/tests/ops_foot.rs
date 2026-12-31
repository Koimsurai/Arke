// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! GPUI tests for the file operations' button in the sidebar's bottom row (#1793): in the title
//! row as built; moved from the layout editor, by dragging or with the keyboard, it is in the
//! bottom row while there are operations, its list over it, and in the title row again while the
//! sidebar is collapsed; its menu and a reset put it back.

use std::sync::Arc;

use gpui::{Modifiers, MouseButton, point, px, size};

use super::kit::{
    bounds, change_and_settle as change, click_and_settle as click, current, drawn, settle,
};
use super::side_menus::{labels, pick, right_click};
use super::*;
use crate::layout::{EditLayout, Item};
use crate::op_center::OpCenter;
use crate::shell::{OpOutcome, OpProgress};

const HERE: &str = r"C:\o";

fn window(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    let fs = FakeFs::new();
    fs.insert_dir(HERE, vec![file("a.txt", 1)]);
    let (ws, cx) = setup_workspace(cx, fs, HERE);
    let view = ws.update(cx, |ws, _| ws.active_view().clone());
    wait_until(cx, &view, "load", loaded(HERE));
    cx.simulate_resize(size(px(1400.), px(900.)));
    change(cx, |st| st.layout_tip_seen = true);
    (ws, cx)
}

/// Puts the button in the bottom row, as the editor does.
fn to_foot(cx: &mut VisualTestContext) {
    change(cx, |st| {
        assert!(crate::layout::move_foot(st, Item::Operations, true));
    });
}

/// A copy that runs while what is returned is held.
fn copy(cx: &mut VisualTestContext) -> (u64, Arc<OpProgress>) {
    let job = cx.update(|_, cx| OpCenter::begin(cx, "op.copy", Some(("a.txt".to_owned(), 4))));
    settle(cx);
    job
}

fn in_foot(cx: &mut VisualTestContext) -> bool {
    let button = bounds(cx, "op-center");
    let foot = bounds(cx, "sidebar-foot");
    if foot.contains(&button.center()) {
        return true;
    }
    assert!(
        bounds(cx, "title-row").contains(&button.center()),
        "in one of the two: {button:?}"
    );
    false
}

fn edit(cx: &mut VisualTestContext) {
    cx.dispatch_action(EditLayout);
    settle(cx);
    assert!(drawn(cx, "layout-editor"));
}

fn drag(cx: &mut VisualTestContext, from: &str, to: &str) {
    let from = bounds(cx, from).center();
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    let left = Some(MouseButton::Left);
    cx.simulate_mouse_move(from + point(px(8.), px(-2.)), left, Modifiers::none());
    settle(cx);
    let to = bounds(cx, to).center();
    cx.simulate_mouse_move(to, left, Modifiers::none());
    settle(cx);
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    settle(cx);
}

/// In the bottom row it comes and goes with the operations, before the Shelf and the Recycle Bin;
/// its list opens over it, inside a short window too, and finishing and clearing takes it away.
#[gpui::test]
fn in_the_bottom_row_its_list_opens_over_it(cx: &mut TestAppContext) {
    let (_ws, cx) = window(cx);
    let (id, _progress) = copy(cx);
    assert!(!in_foot(cx), "as built, in the title row");
    to_foot(cx);
    assert!(in_foot(cx));
    let (button, shelf) = (bounds(cx, "op-center"), bounds(cx, "shelf-row"));
    assert!(button.right() <= shelf.left(), "{button:?} / {shelf:?}");
    assert_eq!(button.size.height, shelf.size.height);

    for height in [900., 360.] {
        cx.simulate_resize(size(px(1400.), px(height)));
        settle(cx);
        click(cx, "op-center");
        let (panel, button) = (bounds(cx, "op-center-panel"), bounds(cx, "op-center"));
        assert!(
            panel.top() >= px(0.) && panel.bottom() <= button.top(),
            "over its button: {panel:?} / {button:?}"
        );
        click(cx, "op-center");
        assert!(!drawn(cx, "op-center-panel"));
    }

    cx.update(|_, cx| {
        OpCenter::finish::<String>(cx, id, "op.copy", &Ok(OpOutcome::Done));
        OpCenter::clear_finished(cx);
    });
    settle(cx);
    assert!(!drawn(cx, "op-center"), "nothing to tell");
    assert!(drawn(cx, "shelf-row"));
}

/// The collapsed sidebar has no such row: the button is in the title row until it opens again.
#[gpui::test]
fn collapsed_the_sidebar_leaves_it_to_the_title_row(cx: &mut TestAppContext) {
    let (_ws, cx) = window(cx);
    to_foot(cx);
    let _copy = copy(cx);
    assert!(in_foot(cx));
    change(cx, |st| st.sidebar_collapsed = true);
    let button = bounds(cx, "op-center");
    assert!(bounds(cx, "title-row").contains(&button.center()));
    change(cx, |st| st.sidebar_collapsed = false);
    assert!(in_foot(cx));
}

/// The editor draws it without any operations, and it is dragged from one place to the other. It
/// can't be hidden: over the bin it stays where it was.
#[gpui::test]
fn the_editor_moves_it_both_ways(cx: &mut TestAppContext) {
    let (_ws, cx) = window(cx);
    let foot = |cx: &mut VisualTestContext| crate::layout::foot(&current(cx));
    edit(cx);
    drag(cx, "layout-piece-operations", "layout-tray");
    assert_eq!(foot(cx), [Item::Shelf, Item::RecycleBin]);
    drag(cx, "layout-piece-operations", "layout-piece-shelf");
    let moved = [Item::Operations, Item::Shelf, Item::RecycleBin];
    assert_eq!(foot(cx), moved);
    assert!(
        bounds(cx, "sidebar-foot").contains(&bounds(cx, "layout-piece-operations").center()),
        "drawn there"
    );
    assert!(!drawn(cx, "layout-place-title-bar"), "only while dragged");
    drag(cx, "layout-piece-operations", "layout-place-title-bar");
    assert_eq!(foot(cx), [Item::Shelf, Item::RecycleBin]);
    drag(cx, "layout-piece-operations", "layout-piece-recycle_bin");
    click(cx, "layout-done");
    assert_eq!(foot(cx), moved);
    assert!(!drawn(cx, "op-center"), "nothing to tell");
}

/// The sidebar's keys reach it: Enter opens and closes the list, and its menu takes it back to
/// the title row. A screen reader reads whether the list is open.
#[gpui::test]
fn the_keyboard_opens_it_and_its_menu_puts_it_back(cx: &mut TestAppContext) {
    let (ws, cx) = window(cx);
    to_foot(cx);
    let _copy = copy(cx);
    screen::connect(cx);
    let press = |cx: &mut VisualTestContext, keys: &str| {
        cx.simulate_keystrokes(keys);
        settle(cx);
    };
    let expanded = |cx: &mut VisualTestContext| {
        let name = t!("ops.center_running", count = 1).into_owned();
        let screen = screen::Screen::read(cx);
        let button = screen
            .with_role("Button")
            .find(|n| n.label() == name)
            .expect("the button is read");
        button.json()["aria"]["expanded"].as_bool()
    };
    press(cx, "f6");
    press(cx, "end");
    press(cx, "left");
    press(cx, "left");
    let at = ws.update(cx, |ws, cx| ws.sidebar().read(cx).cursor());
    assert_eq!(at.as_deref(), Some("operations"));
    assert_eq!(expanded(cx), Some(false));
    press(cx, "enter");
    assert!(drawn(cx, "op-center-panel"));
    assert_eq!(expanded(cx), Some(true));
    press(cx, "escape");
    assert!(!drawn(cx, "op-center-panel"));

    right_click(cx, "op-center");
    let back = t!("layout.to_title_bar").into_owned();
    let rows = labels(cx).expect("its menu");
    assert_eq!(rows.first(), Some(&back), "{rows:?}");
    pick(cx, &back);
    settle(cx);
    assert!(!in_foot(cx));
}
