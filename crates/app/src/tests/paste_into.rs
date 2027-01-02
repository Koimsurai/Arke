// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! Ctrl+Shift+V, which pastes into the folder selected, and the Paste button next to a
//! selection's buttons (#3098).

use super::kit::{bounds, click_and_settle, drawn, settle};
use super::*;
use crate::explorer::ViewMode;

const HERE: &str = r"C:\a";
const SOURCE: &str = r"C:\from\x.txt";

/// A folder with two folders and a file, and [`SOURCE`] copied.
fn open(
    cx: &mut TestAppContext,
) -> (
    Arc<FakeShell>,
    Entity<Workspace>,
    Entity<Explorer>,
    &mut VisualTestContext,
) {
    let fs = FakeFs::new();
    fs.insert_dir(HERE, vec![dir("one"), dir("two"), file("a.txt", 1)]);
    fs.insert_dir(r"C:\a\one", vec![]);
    fs.insert_dir(r"C:\a\two", vec![]);
    fs.insert_dir(r"C:\from", vec![file("x.txt", 1)]);
    let shell = Arc::new(FakeShell::default());
    let (ws, cx) = setup_workspace_with(cx, fs, Arc::clone(&shell) as _, HERE);
    let view = ws.update(cx, |ws, _| ws.active_view().clone());
    wait_until(cx, &view, "load", loaded(HERE));
    cx.simulate_resize(gpui::size(gpui::px(2000.), gpui::px(700.)));
    copy(&shell, SOURCE);
    settle(cx);
    (shell, ws, view, cx)
}

fn copy(shell: &FakeShell, path: &str) {
    let files = ClipboardFiles {
        paths: vec![PathBuf::from(path)],
        cut: false,
    };
    *shell.clipboard.lock() = Some((files, 1));
}

/// Selects the items called `names`, and those only.
fn select(cx: &mut VisualTestContext, view: &Entity<Explorer>, names: &[&str]) {
    view.update(cx, |v, cx| {
        v.selection.clear();
        v.selection
            .select_names(names.iter().map(|name| Arc::from(*name)));
        cx.notify();
    });
    settle(cx);
    assert_eq!(view.update(cx, |v, _| v.selection.len()), names.len());
}

/// Where what was copied went with Ctrl+Shift+V; `None` when nothing ran.
fn pasted_to(
    shell: &FakeShell,
    view: &Entity<Explorer>,
    cx: &mut VisualTestContext,
) -> Option<PathBuf> {
    let before = shell.ops().len();
    cx.simulate_keystrokes("ctrl-shift-v");
    cx.run_until_parked();
    wait_until(cx, view, "the paste is over", |v| v.running.count() == 0);
    match shell.ops().get(before..)? {
        [] => None,
        [FileOp::Copy { dest, .. }] => Some(dest.clone()),
        other => panic!("{other:?}"),
    }
}

/// In every view: into the folder selected, into the folder shown with nothing selected, and with
/// a file or two folders selected nowhere, saying so.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn ctrl_shift_v_pastes_into_the_selected_folder(cx: &mut TestAppContext) {
    let (shell, _ws, view, cx) = open(cx);
    let said = |cx: &mut VisualTestContext| view.update(cx, |v, _| v.notice.text.take());
    for mode in [
        ViewMode::Details,
        ViewMode::List,
        ViewMode::Icons,
        ViewMode::Columns,
        ViewMode::Photos,
    ] {
        view.update(cx, |v, cx| v.pick_view_mode(mode, cx));
        select(cx, &view, &["two"]);
        let to = pasted_to(&shell, &view, cx);
        assert_eq!(to, Some(PathBuf::from(r"C:\a\two")), "{mode:?}");
        select(cx, &view, &[]);
        let to = pasted_to(&shell, &view, cx);
        assert_eq!(to, Some(PathBuf::from(HERE)), "{mode:?}");
        said(cx);
        for wrong in [&["a.txt"][..], &["one", "two"]] {
            select(cx, &view, wrong);
            assert_eq!(pasted_to(&shell, &view, cx), None, "{mode:?}: {wrong:?}");
            let text = t!("ops.paste_into_one").into_owned();
            assert_eq!(said(cx), Some(text), "{mode:?}: {wrong:?}");
        }
    }
}

/// Copied and pasted at once, the folder is still selected: it can't go into itself, so it goes
/// into the folder shown, whether the copy is on the clipboard yet or not.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn a_copied_folder_still_selected_is_pasted_beside_itself(cx: &mut TestAppContext) {
    let (shell, _ws, view, cx) = open(cx);
    select(cx, &view, &["one"]);
    cx.simulate_keystrokes("ctrl-c");
    let to = pasted_to(&shell, &view, cx);
    wait_shell_in(cx, "pasted", || !shell.ops().is_empty());
    let expected = [FileOp::Copy {
        sources: vec![PathBuf::from(r"C:\a\one")],
        dest: PathBuf::from(HERE),
    }];
    assert_eq!(shell.ops(), expected, "{to:?}");
    // Another folder takes it.
    select(cx, &view, &["two"]);
    let to = pasted_to(&shell, &view, cx);
    assert_eq!(to, Some(PathBuf::from(r"C:\a\two")));
}

/// The Paste button stays with a selection while files are on the clipboard, before the
/// selection's buttons, which don't move for it; it pastes into the folder shown.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn a_selection_keeps_the_paste_button(cx: &mut TestAppContext) {
    let (shell, _ws, view, cx) = open(cx);
    for names in [&["one"][..], &["one", "a.txt"]] {
        *shell.clipboard.lock() = None;
        select(cx, &view, names);
        assert!(!drawn(cx, "paste"), "nothing to paste");
        let copy_button = bounds(cx, "sel-copy");
        *shell.data_clipboard.lock() = Some(crate::shell::ClipboardData::Text("text".into()));
        settle(cx);
        assert!(!drawn(cx, "paste"), "text is no file");
        copy(&shell, SOURCE);
        settle(cx);
        assert!(bounds(cx, "paste").right() <= bounds(cx, "new-folder").left());
        assert_eq!(bounds(cx, "sel-copy"), copy_button, "the others stay");
    }
    click_and_settle(cx, "paste");
    wait_shell_in(cx, "pasted", || !shell.ops().is_empty());
    let expected = [FileOp::Copy {
        sources: vec![PathBuf::from(SOURCE)],
        dest: PathBuf::from(HERE),
    }];
    assert_eq!(shell.ops(), expected);
}

/// With no room it goes into "⋯" right after New folder, and the menu "⋯" opens has both, Paste
/// into the folder shown whatever is selected.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn the_paste_button_folds_into_the_menu(cx: &mut TestAppContext) {
    let (shell, _ws, view, cx) = open(cx);
    let mut narrow = false;
    for width in (400..=2000_u16).rev().step_by(10) {
        cx.simulate_resize(gpui::size(gpui::px(f32::from(width)), gpui::px(700.)));
        settle(cx);
        select(cx, &view, &["one"]);
        let (paste, new_folder) = (drawn(cx, "paste"), drawn(cx, "new-folder"));
        assert!(paste || !new_folder, "{width} px: New folder goes first");
        if !paste {
            assert!(drawn(cx, "sel-open"), "{width} px: before the selection's");
            narrow = true;
            break;
        }
    }
    assert!(narrow, "some width folds it");
    click_and_settle(cx, "sel-more");
    let labels = menu_labels(&view, cx).expect("the selection's menu");
    for label in [t!("ctx.paste"), t!("ctx.new_folder")] {
        assert!(labels.iter().any(|l| *l == label), "{label}: {labels:?}");
    }
    run_command(&view, cx, MenuCommand::Paste);
    wait_shell_in(cx, "pasted", || !shell.ops().is_empty());
    assert!(
        matches!(shell.ops().as_slice(), [FileOp::Copy { dest, .. }] if dest == Path::new(HERE)),
        "{:?}",
        shell.ops()
    );
}
