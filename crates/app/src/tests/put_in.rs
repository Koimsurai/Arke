// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! GPUI tests for "Copy to" and "Move to" (`explorer/menu/put_in.rs`, #2638): what the submenus
//! list, and that a row picked puts the items there.

use super::kit::{change, folders, p, wait};
use super::menu_customize::{highlight, labels_at};
use super::*;
use crate::settings::SettingsStore;

const W: &str = r"C:\w";
const OTHERS: [&str; 7] = [
    r"C:\one",
    r"C:\two",
    r"C:\three",
    r"C:\four",
    r"C:\fav",
    r"C:\work\Reports",
    r"C:\home\Reports",
];

/// A window on `C:\w`, holding the folder `sub` and `a.txt`, with `C:\fav` the only favorite.
fn window<'a>(
    cx: &'a mut TestAppContext,
    shell: &Arc<FakeShell>,
) -> (
    Entity<Workspace>,
    Entity<Explorer>,
    &'a mut VisualTestContext,
) {
    let fs = folders(&OTHERS);
    fs.insert_dir(W, vec![dir("sub"), file("a.txt", 1)]);
    fs.insert_dir(r"C:\w\sub", vec![]);
    let (ws, cx) = setup_workspace_with(cx, fs, Arc::clone(shell), W);
    let view = ws.update(cx, |ws, _| ws.active_view().clone());
    wait_until(cx, &view, "load", loaded(W));
    favorites(cx, &[r"C:\fav"]);
    (ws, view, cx)
}

fn favorites(cx: &mut VisualTestContext, paths: &[&str]) {
    let paths: Vec<PathBuf> = paths.iter().map(|path| p(path)).collect();
    change(cx, |st| {
        st.favorites = Some(paths);
        st.pinned.clear();
    });
    cx.run_until_parked();
}

/// As if something was put into `paths` before, newest first.
fn put_before(cx: &mut VisualTestContext, paths: &[&str]) {
    let paths: Vec<PathBuf> = paths.iter().map(|path| p(path)).collect();
    cx.update(|_, cx| {
        (SettingsStore::global(cx).read(cx).state).change(|st| st.put_in = paths);
    });
}

fn remembered(cx: &mut VisualTestContext) -> Vec<PathBuf> {
    cx.update(|_, cx| {
        let state = &SettingsStore::global(cx).read(cx).state;
        state.get().put_in.clone()
    })
}

/// Opens the menu of row `row` and the submenu called `name`; what that lists.
fn open(
    view: &Entity<Explorer>,
    cx: &mut VisualTestContext,
    row: usize,
    name: &str,
) -> Vec<String> {
    right_click(view, cx, Some(row));
    highlight(cx, name);
    cx.simulate_keystrokes("right");
    cx.run_until_parked();
    labels_at(view, cx, 1)
}

/// The submenu's rows: the folders something was put into, the favorites, and choosing one.
fn rows(recent: &[&str], favorites: &[&str]) -> Vec<String> {
    let mut rows = Vec::new();
    for (title, names) in [
        (t!("menu.put_in_recent"), recent),
        (t!("sidebar.favorites"), favorites),
    ] {
        if !names.is_empty() {
            rows.push(title.into_owned());
            rows.extend(names.iter().map(|name| (*name).to_owned()));
            rows.push("—".to_owned());
        }
    }
    rows.push(t!("menu.choose_folder").into_owned());
    rows
}

const FOLDER: usize = 0;
const FILE: usize = 1;

/// The last three folders something was put into, then the favorites. A folder that is a favorite
/// is listed there only, and one the items are in already, or that is one of them, not at all.
/// The headings aren't rows: the keyboard goes to the first folder.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn the_last_folders_and_the_favorites_are_listed(cx: &mut TestAppContext) {
    let (_ws, view, cx) = window(cx, &Arc::default());
    let copy = t!("menu.copy_to");
    assert_eq!(open(&view, cx, FILE, &copy), rows(&[], &["fav"]));

    put_before(
        cx,
        &[W, r"C:\fav", r"C:\one", r"C:\w\sub", r"C:\two", r"C:\three"],
    );
    let listed = rows(&["one", "sub", "two"], &["fav"]);
    assert_eq!(open(&view, cx, FILE, &copy), listed);
    assert_eq!(open(&view, cx, FILE, &t!("menu.move_to")), listed);
    assert_eq!(
        open(&view, cx, FOLDER, &copy),
        rows(&["one", "two", "three"], &["fav"]),
        "not into itself"
    );

    let screen = screen::Screen::read(cx);
    assert_eq!(
        screen.focused().map(|n| n.label().to_owned()),
        Some("one".into())
    );
    drop(screen);
    cx.simulate_keystrokes("down down down");
    let screen = screen::Screen::read(cx);
    assert_eq!(
        screen.focused().map(|n| n.label().to_owned()),
        Some("fav".into())
    );
}

/// Folders of the same name say where they are.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn folders_of_the_same_name_are_told_apart(cx: &mut TestAppContext) {
    let (_ws, view, cx) = window(cx, &Arc::default());
    favorites(cx, &[r"C:\fav", r"C:\home\Reports"]);
    put_before(cx, &[r"C:\work\Reports", r"C:\one"]);
    let listed = open(&view, cx, FILE, &t!("menu.copy_to"));
    assert_eq!(
        listed,
        rows(&[r"Reports (work)", "one"], &["fav", r"Reports (home)"])
    );
}

/// A row copies or moves the items into its folder, which comes first from then on.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn a_row_puts_the_items_into_its_folder(cx: &mut TestAppContext) {
    let shell = Arc::new(FakeShell::default());
    let (_ws, view, cx) = window(cx, &shell);
    put_before(cx, &[r"C:\one", r"C:\two"]);

    open(&view, cx, FILE, &t!("menu.copy_to"));
    highlight(cx, "two");
    cx.simulate_keystrokes("enter");
    wait(cx, "copied", |cx| {
        cx.run_until_parked();
        shell.ops.lock().len() == 1
    });
    assert!(
        matches!(&shell.ops.lock()[0], FileOp::Copy { sources, dest }
            if *sources == [p(r"C:\w\a.txt")] && *dest == p(r"C:\two")),
    );
    assert_eq!(remembered(cx), [p(r"C:\two"), p(r"C:\one")]);

    open(&view, cx, FOLDER, &t!("menu.move_to"));
    highlight(cx, "fav");
    cx.simulate_keystrokes("enter");
    wait(cx, "moved", |cx| {
        cx.run_until_parked();
        shell.ops.lock().len() == 2
    });
    assert!(
        matches!(&shell.ops.lock()[1], FileOp::Move { sources, dest }
            if *sources == [p(r"C:\w\sub")] && *dest == p(r"C:\fav")),
    );
}

/// A folder that is gone is said to be, nothing is copied, and it isn't listed again.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn a_folder_that_is_gone_is_told_and_forgotten(cx: &mut TestAppContext) {
    let shell = Arc::new(FakeShell::default());
    let (_ws, view, cx) = window(cx, &shell);
    put_before(cx, &[r"C:\gone", r"C:\one"]);
    open(&view, cx, FILE, &t!("menu.copy_to"));
    cx.simulate_keystrokes("enter");
    wait_until(cx, &view, "said", |v| {
        v.error.as_ref().is_some_and(|text| text.contains("gone"))
    });
    assert!(shell.ops.lock().is_empty());
    assert_eq!(remembered(cx), [p(r"C:\one")]);
}

/// "Choose folder…" asks for one, from the folder shown. Moving the items to where they are says
/// so instead of doing nothing.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn a_folder_can_be_chosen(cx: &mut TestAppContext) {
    let shell = Arc::new(FakeShell::default());
    let (_ws, view, cx) = window(cx, &shell);
    let choose = |name: &str, folder: &str, cx: &mut VisualTestContext| {
        shell.picks.lock().push(Some(p(folder)));
        open(&view, cx, FILE, name);
        highlight(cx, &t!("menu.choose_folder"));
        cx.simulate_keystrokes("enter");
    };
    choose(&t!("menu.copy_to"), r"C:\four", cx);
    wait(cx, "copied", |cx| {
        cx.run_until_parked();
        shell.ops.lock().len() == 1
    });
    assert!(matches!(&shell.ops.lock()[0], FileOp::Copy { dest, .. } if *dest == p(r"C:\four")));
    assert_eq!(remembered(cx), [p(r"C:\four")]);
    let asked = shell.pick_requests.lock()[0].clone();
    assert!(asked.folders);
    assert_eq!(asked.title, t!("menu.copy_to"));
    assert_eq!(asked.folder, Some(p(W)));

    choose(&t!("menu.move_to"), W, cx);
    wait_until(cx, &view, "said", |v| {
        v.notice.text.as_deref() == Some(&*t!("ops.already_there"))
    });
    assert_eq!(shell.ops.lock().len(), 1);
}

/// While the view is split, the other pane comes first, with the keys that do the same.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn the_other_pane_comes_first(cx: &mut TestAppContext) {
    let (ws, _, cx) = window(cx, &Arc::default());
    let (left, _right) = super::tabs::split_to(&ws, cx, r"C:\one");
    let mut expected = vec![t!("menu.other_pane").into_owned(), "—".to_owned()];
    expected.extend(rows(&[], &["fav"]));
    for (name, keys) in [("menu.copy_to", "Alt+C"), ("menu.move_to", "Alt+M")] {
        let name = match name {
            "menu.copy_to" => t!("menu.copy_to"),
            _ => t!("menu.move_to"),
        };
        assert_eq!(open(&left, cx, FILE, &name), expected);
        let shown = left.update(cx, |v, _| {
            v.context_menu.open.as_ref().unwrap().shortcut_at(1, 0)
        });
        assert_eq!(shown, Some(keys));
    }
}

/// Whatever puts something into a folder is remembered, the shortcut to the other pane too, but
/// not while folders visited aren't; clearing those clears these.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn only_what_may_be_remembered_is(cx: &mut TestAppContext) {
    let shell = Arc::new(FakeShell::default());
    let (ws, _, cx) = window(cx, &shell);
    let (left, _right) = super::tabs::split_to(&ws, cx, r"C:\one");
    let copy = |cx: &mut VisualTestContext, done: usize| {
        right_click(&left, cx, Some(FILE));
        run_command(&left, cx, MenuCommand::CopyToPeer);
        wait(cx, "copied", |cx| {
            cx.run_until_parked();
            shell.ops.lock().len() == done
        });
    };
    change(cx, |st| st.remember_folders = false);
    copy(cx, 1);
    assert!(remembered(cx).is_empty());
    change(cx, |st| st.remember_folders = true);
    copy(cx, 2);
    assert_eq!(remembered(cx), [p(r"C:\one")]);
    cx.update(|_, cx| crate::session_state::clear_recent_folders(cx));
    assert!(remembered(cx).is_empty());
}
