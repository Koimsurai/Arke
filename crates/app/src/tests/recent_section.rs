// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! GPUI tests for the sidebar's recent folders (`workspace/sidebar/recent.rs`, #1779): off until
//! the layout editor turns them on, the last ones visited first, without the favorites and the
//! folder shown, each with the folder it is in; a click and Enter open one, its menu takes it off
//! the list and the heading's clears it.

use super::kit::{
    bounds, change_and_settle as change, click_and_settle as click, current, drawn, p, settle,
};
use super::side_menus::{labels, pick, right_click};
use super::*;
use crate::layout::{EditLayout, Item};
use crate::settings::{SettingsStore, SidebarSection};

/// Folders of `C:\`, each empty, and two of the same name.
const FOLDERS: [&str; 9] = [
    r"C:\w",
    r"C:\one",
    r"C:\two",
    r"C:\three",
    r"C:\four",
    r"C:\five",
    r"C:\six",
    r"C:\work\Reports",
    r"C:\home\Reports",
];

/// A window on `C:\w` with the section shown, and `recent` as visited before, newest first.
fn window<'a>(
    cx: &'a mut TestAppContext,
    recent: &[&str],
) -> (Entity<Workspace>, &'a mut VisualTestContext) {
    let fs = FakeFs::new();
    for dir in FOLDERS {
        fs.insert_many(dir, 1);
    }
    let (ws, cx) = setup_workspace(cx, fs, r"C:\w");
    let view = ws.update(cx, |ws, _| ws.active_view().clone());
    wait_until(cx, &view, "load", loaded(r"C:\w"));
    cx.simulate_resize(gpui::size(gpui::px(1200.), gpui::px(900.)));
    let visited: Vec<PathBuf> = recent.iter().map(|path| p(path)).collect();
    cx.update(|_, cx| {
        (SettingsStore::global(cx).read(cx).state).change(|st| st.recent = visited);
    });
    change(cx, |st| st.sidebar_recent = true);
    (ws, cx)
}

/// The section's rows from top to bottom, of `names`.
fn listed(cx: &mut VisualTestContext, names: &[&str]) -> Vec<String> {
    let mut rows: Vec<_> = names
        .iter()
        .filter(|name| drawn(cx, &format!("recent {name}")))
        .map(|name| ((*name).to_owned(), *name))
        .collect();
    rows.sort_by(|a, b| {
        let mut top = |name: &str| f32::from(bounds(cx, &format!("recent {name}")).top());
        top(a.1).total_cmp(&top(b.1))
    });
    rows.into_iter().map(|(name, _)| name).collect()
}

fn visited(cx: &mut VisualTestContext) -> Vec<PathBuf> {
    cx.update(|_, cx| {
        SettingsStore::global(cx)
            .read(cx)
            .state
            .get()
            .recent
            .clone()
    })
}

const NAMES: [&str; 7] = ["w", "one", "two", "three", "four", "five", "six"];

/// As built there is no such section, and no menu speaks of it. The layout editor has it among
/// those off, a click there shows it, and resetting the sidebar takes it away again.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn the_section_is_shown_from_the_layout_editor(cx: &mut TestAppContext) {
    let (_ws, cx) = window(cx, &[r"C:\one"]);
    change(cx, |st| {
        st.sidebar_recent = false;
        st.layout_tip_seen = true;
    });
    assert!(!crate::settings::Settings::default().sidebar_recent);
    assert!(!drawn(cx, "recent-header") && !drawn(cx, "recent one"));
    right_click(cx, "this-pc-header");
    let rows = labels(cx).expect("a menu");
    let show = t!("layout.show_hidden").into_owned();
    assert!(!rows.contains(&show), "off as built: {rows:?}");
    cx.simulate_keystrokes("escape");
    settle(cx);

    cx.dispatch_action(EditLayout);
    settle(cx);
    click(cx, "layout-piece-recent_folders");
    click(cx, "layout-done");
    assert!(current(cx).sidebar_recent);
    let (above, heading, below) = (
        bounds(cx, "pin-list-label"),
        bounds(cx, "recent-header"),
        bounds(cx, "this-pc-header"),
    );
    assert!(above.bottom() <= heading.top() && heading.bottom() <= below.top());
    assert_eq!(listed(cx, &NAMES), ["one"]);
    assert_eq!(
        crate::layout::foot(&current(cx)),
        [Item::Shelf, Item::RecycleBin],
        "the bottom row is as it was"
    );

    cx.update(|_, cx| {
        SettingsStore::global(cx).update(cx, |s, cx| {
            s.update(
                |st| {
                    crate::layout::reset(st, crate::layout::Area::Sidebar);
                },
                cx,
            );
        });
    });
    settle(cx);
    assert!(!drawn(cx, "recent-header"));
}

/// The last five visited, newest first; the folder shown and the favorites aren't among them, and
/// a folder that is left comes in at the top at once.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn it_lists_the_last_ones_but_the_favorites_and_the_one_shown(cx: &mut TestAppContext) {
    let (ws, cx) = window(
        cx,
        &[
            r"C:\w",
            r"C:\one",
            r"C:\two",
            r"c:\ONE\",
            r"C:\three",
            r"C:\four",
            r"C:\five",
            r"C:\six",
        ],
    );
    change(cx, |st| {
        st.favorites = Some(vec![p(r"C:\two")]);
        st.pinned = vec![p(r"C:\four")];
    });
    assert_eq!(listed(cx, &NAMES), ["one", "three", "five", "six"]);
    // With the favorites hidden, theirs are places like any other.
    change(cx, |st| {
        st.hidden_sections = vec![SidebarSection::Favorites];
    });
    assert_eq!(listed(cx, &NAMES), ["one", "two", "three", "four", "five"]);
    change(cx, |st| st.hidden_sections.clear());

    let view = ws.update(cx, |ws, _| ws.active_view().clone());
    click(cx, "recent three");
    wait_until(cx, &view, "the folder opens", loaded(r"C:\three"));
    settle(cx);
    assert_eq!(listed(cx, &NAMES), ["w", "one", "five", "six"]);
}

/// Two of the same name are told apart by the folder each is in, which a screen reader reads too.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn a_row_says_which_folder_it_is_in(cx: &mut TestAppContext) {
    let (_ws, cx) = window(cx, &[r"C:\work\Reports", r"C:\home\Reports", r"C:\one"]);
    screen::connect(cx);
    settle(cx);
    let screen = screen::Screen::read(cx);
    let nodes = screen.in_order();
    let read: Vec<&str> = (nodes.iter())
        .filter(|n| n.role() == "TreeItem")
        .map(screen::Node::label)
        .filter(|label| label.starts_with("Reports") || label.starts_with("one"))
        .collect();
    let said = |name: &str, parent: &str| crate::a11y::item_label(name, &[parent]);
    assert_eq!(
        read,
        [
            said("Reports", "work"),
            said("Reports", "home"),
            said("one", "C:")
        ]
    );
}

/// The heading collapses the section, and the arrows walk from it through the rows; Enter opens
/// one.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn the_keyboard_walks_the_section(cx: &mut TestAppContext) {
    let (ws, cx) = window(cx, &[r"C:\one", r"C:\two"]);
    let cursor =
        |cx: &mut VisualTestContext| ws.update(cx, |ws, cx| ws.sidebar().read(cx).cursor());
    let press = |cx: &mut VisualTestContext, keys: &str| {
        cx.simulate_keystrokes(keys);
        settle(cx);
    };
    press(cx, "f6");
    press(cx, "home");
    for _ in 0..40 {
        if cursor(cx).as_deref() == Some("section-recent-header") {
            break;
        }
        press(cx, "down");
    }
    assert_eq!(cursor(cx).as_deref(), Some("section-recent-header"));
    press(cx, "left");
    assert!(current(cx).is_collapsed(SidebarSection::RecentFolders));
    assert!(!drawn(cx, "recent one"));
    press(cx, "right");
    assert!(drawn(cx, "recent one"));
    press(cx, "down");
    press(cx, "down");
    assert_eq!(cursor(cx).as_deref(), Some(r"recent-C:\two"));
    press(cx, "enter");
    let view = ws.update(cx, |ws, _| ws.active_view().clone());
    wait_until(cx, &view, "the folder opens", loaded(r"C:\two"));
}

/// A row's menu is a folder's, with "Remove from this list" at its end; the heading's forgets them
/// all, and says so where the rows were.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn a_folder_is_taken_off_and_the_list_cleared(cx: &mut TestAppContext) {
    let (_ws, cx) = window(cx, &[r"C:\one", r"c:\ONE\", r"C:\two"]);
    let row = bounds(cx, "recent one");
    right_click(cx, "recent one");
    let rows = labels(cx).expect("the folder's menu");
    let remove = t!("sidebar.forget_share").into_owned();
    let new_tab = t!("sidebar.open_in_new_tab").into_owned();
    assert!(rows.contains(&new_tab), "{rows:?}");
    pick(cx, &remove);
    settle(cx);
    assert_eq!(listed(cx, &NAMES), ["two"], "gone at once");
    assert_eq!(visited(cx), [p(r"C:\two")], "however it was spelled");

    right_click(cx, "recent-header");
    pick(cx, &t!("menu.clear_history"));
    settle(cx);
    assert!(visited(cx).is_empty());
    assert!(drawn(cx, "recent-none") && !drawn(cx, "recent two"));
    let icon = crate::theme::s_8() + crate::theme::icon() + crate::theme::s_8();
    let none = bounds(cx, "recent-none");
    assert_eq!(none.left(), row.left() + icon, "where names start");
    right_click(cx, "recent-header");
    let rows = labels(cx).expect("the heading's menu");
    assert!(
        !rows.contains(&t!("menu.clear_history").into_owned()),
        "nothing left to clear: {rows:?}"
    );
}
