// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! GPUI tests for a middle click with Ctrl and Shift held (#2634): what it is on opens in a window
//! of its own, wherever it is listed, and no tab opens.

use gpui::{Modifiers, MouseButton, Pixels, Point, point, px};

use super::kit::{change, refresh};
use super::*;
use crate::instance::take_new_windows;

fn middle(cx: &mut VisualTestContext, at: Point<Pixels>) {
    let held = Modifiers {
        control: true,
        shift: true,
        ..Modifiers::default()
    };
    cx.simulate_mouse_down(at, MouseButton::Middle, held);
    cx.simulate_mouse_up(at, MouseButton::Middle, held);
    cx.run_until_parked();
}

fn middle_on(cx: &mut VisualTestContext, selector: &'static str) {
    refresh(cx);
    let at = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"))
        .center();
    middle(cx, at);
}

#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn a_folder_opens_in_a_window_of_its_own(cx: &mut TestAppContext) {
    let fs = FakeFs::new();
    fs.insert_dir(
        r"C:\t",
        vec![dir("a"), file("go.lnk", 1), file("note.txt", 1)],
    );
    fs.insert_many(r"C:\t\a", 1);
    let shell = Arc::new(FakeShell::default());
    shell.shortcuts.lock().push((
        PathBuf::from(r"C:\t\go.lnk"),
        PathBuf::from(r"C:\target"),
        true,
    ));
    let (ws, cx) = setup_workspace_with(cx, fs, shell, r"C:\t");
    let view = ws.update(cx, |ws, _| ws.active_view().clone());
    wait_until(cx, &view, "load", loaded(r"C:\t"));
    cx.run_until_parked();
    take_new_windows();

    let (bounds, row) = view.update(cx, |v, _| (v.list_bounds_for_test(), v.row_height()));
    let at = |n: f32| point(bounds.left() + px(60.), bounds.top() + row * (n + 0.5));
    middle(cx, at(0.));
    assert_eq!(take_new_windows(), [Some(PathBuf::from(r"C:\t\a"))]);

    // A shortcut leads to its folder, known once it is read; any other file opens nothing.
    middle(cx, at(2.));
    middle(cx, at(1.));
    let mut opened = Vec::new();
    wait(cx, "the shortcut's folder", |_| {
        opened.extend(take_new_windows());
        !opened.is_empty()
    });
    assert_eq!(opened, [Some(PathBuf::from(r"C:\target"))]);

    // The path bar, and a favorite in the sidebar.
    middle_on(cx, "crumb-1");
    assert_eq!(take_new_windows(), [Some(PathBuf::from(r"C:\t"))]);
    change(cx, |st| st.favorites = Some(vec![PathBuf::from(r"C:\t\a")]));
    middle_on(cx, "tile a");
    assert_eq!(take_new_windows(), [Some(PathBuf::from(r"C:\t\a"))]);

    assert_eq!(ws.update(cx, |ws, _| ws.tab_views().count()), 1, "no tab");
}
