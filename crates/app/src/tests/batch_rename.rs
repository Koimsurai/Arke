// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! GPUI tests: the page several items are renamed on (#506, `explorer/batch_rename.rs`), as it is
//! used with the keyboard and the pointer. What the names come to is tested in `rules.rs`, and in
//! what order they are given in `ops/in_order.rs`.

use gpui::px;

use super::kit::{draw_until, press};
use super::rename::listed;
use super::screen::{self, Screen};
use super::*;

const R: &str = r"C:\r";

/// A file with a date, which the fake shell tells as 20 December 2026.
fn dated(name: &str) -> Entry {
    Entry::new(name, EntryKind::File, 1, Some(SystemTime::UNIX_EPOCH), 0)
}

/// `C:\r` with the files `names`, all selected, and a screen reader that reads the page.
fn open<'a>(
    cx: &'a mut TestAppContext,
    names: &[&str],
) -> (
    Entity<Explorer>,
    &'a mut VisualTestContext,
    Arc<FakeFs>,
    Arc<FakeShell>,
) {
    let fs = FakeFs::new();
    fs.insert_dir(R, names.iter().map(|name| dated(name)).collect());
    let shell = Arc::new(FakeShell::default());
    *shell.clock.lock() = Some([2026, 12, 20, 9, 30, 0]);
    apply_to_fake_fs(&fs, &shell);
    let (view, cx) = setup(cx, Arc::clone(&fs), Arc::clone(&shell), R);
    wait_until(cx, &view, "load", loaded(R));
    wait_watcher(&fs, Path::new(R));
    cx.simulate_resize(gpui::size(px(1200.), px(800.)));
    screen::connect(cx);
    cx.simulate_keystrokes("ctrl-a");
    (view, cx, fs, shell)
}

/// [`open`] with the page opened by its key.
fn page<'a>(
    cx: &'a mut TestAppContext,
    names: &[&str],
) -> (
    Entity<Explorer>,
    &'a mut VisualTestContext,
    Arc<FakeFs>,
    Arc<FakeShell>,
) {
    let (view, cx, fs, shell) = open(cx, names);
    cx.simulate_keystrokes("ctrl-m");
    assert!(is_open(&view, cx));
    (view, cx, fs, shell)
}

fn is_open(view: &Entity<Explorer>, cx: &mut VisualTestContext) -> bool {
    view.update(cx, |v, _| v.renaming_many())
}

/// What is read of each item: its name, and what becomes of it.
fn rows(cx: &mut VisualTestContext) -> Vec<String> {
    Screen::read(cx).labels("ListBoxOption")
}

fn focused(cx: &mut VisualTestContext) -> String {
    let screen = Screen::read(cx);
    let node = screen.focused().expect("something has the keyboard");
    format!("{} {}", node.role(), node.label())
}

/// The folder once the renaming is done.
fn after(view: &Entity<Explorer>, cx: &mut VisualTestContext, fs: &Arc<FakeFs>) -> Vec<String> {
    wait_until(cx, view, "renamed", |v| v.running.count() == 0);
    let mut names = listed(fs, R);
    names.sort();
    names
}

/// The page opens on the folder's name and numbers, and Enter renames with that.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn enter_renames_after_the_folder(cx: &mut TestAppContext) {
    let (view, cx, fs, shell) = page(cx, &["a.txt", "b.jpg"]);
    assert_eq!(rows(cx), ["a.txt, r 001.txt", "b.jpg, r 002.jpg"]);
    assert_eq!(
        focused(cx),
        format!("TextInput {}", t!("rename_many.name")),
        "the name is typed at once"
    );
    cx.simulate_input("Trip");
    assert_eq!(rows(cx), ["a.txt, Trip 001.txt", "b.jpg, Trip 002.jpg"]);
    cx.simulate_keystrokes("enter");
    assert!(!is_open(&view, cx));
    assert_eq!(after(&view, cx, &fs), ["Trip 001.txt", "Trip 002.jpg"]);
    assert_eq!(shell.ops().len(), 1, "one operation, undone in one go");
}

/// One item has nothing to be numbered or matched with: it is renamed where it is.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn one_item_is_renamed_in_the_list(cx: &mut TestAppContext) {
    let (view, cx, _, _) = open(cx, &["a.txt", "b.txt"]);
    cx.simulate_keystrokes("home ctrl-m");
    assert!(!is_open(&view, cx));
    assert!(view.update(cx, |v, _| v.renaming.is_some()));
}

/// Enter in what to look for goes on to what takes its place; a name taken gets a number.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn text_is_replaced(cx: &mut TestAppContext) {
    let (view, cx, fs, shell) = page(cx, &["a1.txt", "a2.txt", "b.txt"]);
    click_drawn(cx, "rename-mode-1");
    assert_eq!(focused(cx), format!("TextInput {}", t!("rename_many.find")));
    cx.simulate_input("1");
    cx.simulate_keystrokes("enter");
    assert!(shell.ops().is_empty(), "nothing is renamed yet");
    assert_eq!(focused(cx), format!("TextInput {}", t!("rename_many.to")));
    cx.simulate_input("2");
    let same = t!("rename_many.same");
    let numbered = t!("rename_many.numbered");
    assert_eq!(
        rows(cx),
        [
            format!("a1.txt, a2 (2).txt, {numbered}"),
            format!("a2.txt, {same}"),
            format!("b.txt, {same}"),
        ]
    );
    let said = format!(
        "{} · {}",
        tn!("rename_many.left", 2),
        tn!("rename_many.were_numbered", 1)
    );
    Screen::read(cx).named(&said);
    cx.simulate_keystrokes("enter");
    assert_eq!(after(&view, cx, &fs), ["a2 (2).txt", "a2.txt", "b.txt"]);
}

/// Escape and Back go to the list with nothing renamed and the same items selected.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn escape_and_back_leave_the_page(cx: &mut TestAppContext) {
    let (view, cx, _, shell) = open(cx, &["a.txt", "b.txt"]);
    assert!(!view.update(cx, |v, _| v.can_go(true)));
    for leave in ["escape", "alt-left"] {
        cx.simulate_keystrokes("ctrl-m");
        assert!(is_open(&view, cx));
        assert!(view.update(cx, |v, _| v.can_go(true)), "back is the list");
        cx.simulate_keystrokes(leave);
        assert!(!is_open(&view, cx), "{leave}");
        assert_eq!(view.update(cx, |v, _| v.selected_count()), 2, "{leave}");
    }
    assert!(shell.ops().is_empty());
}

/// The list isn't there to be seen: its keys do nothing to it.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn the_keys_of_the_list_do_nothing_on_the_page(cx: &mut TestAppContext) {
    let (view, cx, _, shell) = page(cx, &["a.txt", "b.txt"]);
    // On the buttons, where the keys are no text box's.
    cx.simulate_keystrokes("shift-tab");
    cx.simulate_keystrokes("delete shift-delete ctrl-c ctrl-x ctrl-v ctrl-z ctrl-shift-n");
    assert!(is_open(&view, cx));
    assert!(shell.ops().is_empty());
    assert!(view.update(cx, |v, _| v.confirm_title().is_none()));
}

/// A new name can be typed by hand, and Down goes on to the next; the rest stays as the boxes say.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn a_new_name_is_typed_by_hand(cx: &mut TestAppContext) {
    let (view, cx, fs, _) = page(cx, &["a.txt", "b.txt", "c.txt"]);
    click_drawn(cx, "rename-new-0");
    cx.simulate_input("cover");
    assert_eq!(rows(cx)[0], "a.txt, cover.txt");
    cx.simulate_keystrokes("down");
    cx.simulate_input("back");
    assert_eq!(
        rows(cx),
        ["a.txt, cover.txt", "b.txt, back.txt", "c.txt, r 003.txt"]
    );
    cx.simulate_keystrokes("enter");
    assert_eq!(
        after(&view, cx, &fs),
        ["back.txt", "cover.txt", "r 003.txt"]
    );
}

/// The date goes into the name by the keyboard alone, and the same can be done again to other
/// items from the renames used last.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn what_was_used_is_used_again(cx: &mut TestAppContext) {
    let (view, cx, fs, _) = page(cx, &["a.txt", "b.txt"]);
    assert!(
        cx.debug_bounds("rename-used").is_none(),
        "nothing used before"
    );
    cx.simulate_input("Trip");
    // Along the box to its "+", then the date the file was changed.
    cx.simulate_keystrokes("home tab");
    press(cx, "enter");
    let menu = Screen::read(cx).labels("MenuItem");
    assert!(
        menu.contains(&format!("{}, 2026-12-20", t!("col.modified"))),
        "{menu:?}"
    );
    cx.simulate_keystrokes("down enter");
    assert_eq!(
        rows(cx),
        [
            "a.txt, 2026-12-20 Trip 001.txt",
            "b.txt, 2026-12-20 Trip 002.txt"
        ]
    );
    cx.simulate_keystrokes("enter");
    assert_eq!(
        after(&view, cx, &fs),
        ["2026-12-20 Trip 001.txt", "2026-12-20 Trip 002.txt"]
    );

    fs.insert_dir(r"C:\s", vec![dated("x.txt"), dated("y.txt")]);
    view.update(cx, |v, cx| {
        v.navigate(PathBuf::from(r"C:\s"), arke_core::NavKind::New, cx);
    });
    wait_until(cx, &view, "load", loaded(r"C:\s"));
    cx.simulate_keystrokes("ctrl-a ctrl-m");
    draw_until(cx, "the renames used last", |cx| {
        cx.debug_bounds("rename-used").is_some()
    });
    click_drawn(cx, "rename-used");
    click_drawn(cx, "rename-choice-0");
    assert_eq!(
        focused(cx),
        format!("Button {}", tn!("rename_many.go", 2)),
        "Enter renames"
    );
    assert_eq!(rows(cx)[1], "y.txt, 2026-12-20 Trip 002.txt");
}

/// Lines pasted into the name box are a name each.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn pasted_lines_are_names(cx: &mut TestAppContext) {
    let (_, cx, _, _) = page(cx, &["a.txt", "b.txt", "c.txt"]);
    cx.write_to_clipboard(gpui::ClipboardItem::new_string("one\r\ntwo\r\n".into()));
    cx.simulate_keystrokes("ctrl-v");
    let same = t!("rename_many.same");
    assert_eq!(
        rows(cx),
        [
            "a.txt, one.txt".to_owned(),
            "b.txt, two.txt".to_owned(),
            format!("c.txt, {same}"),
        ]
    );
    // Typing is a name for all of them again.
    cx.simulate_input("x");
    assert_eq!(
        rows(cx)[2],
        "c.txt, x (3).txt, ".to_owned() + &t!("rename_many.numbered")
    );
}

/// Part of a name selected with the pointer is what to look for, and the keyboard goes on to what
/// takes its place; some of the extension is all of it.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn part_of_a_name_is_picked_with_the_pointer(cx: &mut TestAppContext) {
    let (_, cx, _, _) = page(cx, &["draft one.bak", "draft two.bak"]);
    click_drawn(cx, "rename-mode-1");
    let name = super::kit::bounds(cx, "rename-old-0");
    let y = name.center().y;
    let drag = |cx: &mut VisualTestContext, from: gpui::Pixels, to: gpui::Pixels| {
        let none = gpui::Modifiers::none();
        cx.simulate_mouse_down(gpui::point(from, y), gpui::MouseButton::Left, none);
        cx.simulate_mouse_move(gpui::point(to, y), gpui::MouseButton::Left, none);
        cx.simulate_mouse_up(gpui::point(to, y), gpui::MouseButton::Left, none);
        cx.run_until_parked();
    };
    drag(cx, name.left() + px(1.), name.right() + px(20.));
    assert_eq!(focused(cx), format!("TextInput {}", t!("rename_many.to")));
    cx.simulate_input("x");
    let same = t!("rename_many.same");
    assert_eq!(
        rows(cx),
        [
            "draft one.bak, x".to_owned(),
            format!("draft two.bak, {same}"),
        ],
        "the whole name was selected"
    );
    drag(cx, name.right() - px(12.), name.right() + px(20.));
    cx.simulate_input(".txt");
    assert_eq!(
        rows(cx),
        [
            "draft one.bak, draft one.txt",
            "draft two.bak, draft two.txt"
        ]
    );
}

/// What a photo has no day for says so, and keeps its name.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn a_file_without_the_day_taken_is_left_alone(cx: &mut TestAppContext) {
    let (view, cx, _, shell) = page(cx, &["a.txt", "b.txt"]);
    click_drawn(cx, "rename-insert-0");
    click_drawn(cx, "rename-choice-0");
    let none = t!("rename_many.no_taken");
    assert_eq!(
        rows(cx),
        [format!("a.txt, {none}"), format!("b.txt, {none}")]
    );
    cx.simulate_keystrokes("enter");
    assert!(is_open(&view, cx), "there is nothing to rename");
    assert!(shell.ops().is_empty());
}

/// The case of letters: the arrows pick the way, and a closed dropdown steps with them.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn the_case_of_letters_is_changed_by_keyboard(cx: &mut TestAppContext) {
    let (view, cx, fs, _) = page(cx, &["A b.TXT", "c.txt"]);
    click_drawn(cx, "rename-mode-3");
    assert_eq!(
        rows(cx)[0],
        "A b.TXT, a b.TXT",
        "small letters to begin with"
    );
    cx.simulate_keystrokes("tab down down");
    assert_eq!(rows(cx), ["A b.TXT, A B.TXT", "c.txt, C.txt"]);
    // The extension's: its list, open.
    cx.simulate_keystrokes("tab enter down enter");
    assert_eq!(rows(cx), ["A b.TXT, A B.txt", "c.txt, C.txt"]);
    let go = tn!("rename_many.go", 2).into_owned();
    screen::click(cx, &go);
    assert_eq!(after(&view, cx, &fs), ["A B.txt", "C.txt"]);
}

/// The menu of several items has the page; one item's doesn't.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn the_menu_of_several_items_opens_it(cx: &mut TestAppContext) {
    let (view, cx, _, _) = open(cx, &["a.txt", "b.txt"]);
    let label = t!("menu.batch_rename").into_owned();
    right_click(&view, cx, Some(0));
    assert!(menu_labels(&view, cx).unwrap().contains(&label));
    run_command(&view, cx, MenuCommand::BatchRename);
    assert!(is_open(&view, cx));
    cx.simulate_keystrokes("escape home");
    right_click(&view, cx, Some(0));
    assert!(!menu_labels(&view, cx).unwrap().contains(&label));
}

/// Another folder, or a search, isn't what the page is about.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn going_elsewhere_closes_the_page(cx: &mut TestAppContext) {
    let (view, cx, fs, _) = page(cx, &["a.txt", "b.txt"]);
    fs.insert_dir(r"C:\s", vec![file("x.txt", 1)]);
    view.update(cx, |v, cx| {
        v.navigate(PathBuf::from(r"C:\s"), arke_core::NavKind::New, cx);
    });
    wait_until(cx, &view, "load", loaded(r"C:\s"));
    cx.run_until_parked();
    assert!(!is_open(&view, cx));
    cx.simulate_keystrokes("alt-left");
    wait_until(cx, &view, "back", loaded(R));
    cx.simulate_keystrokes("ctrl-a ctrl-m");
    assert!(is_open(&view, cx));
    cx.simulate_keystrokes("ctrl-f");
    assert!(!is_open(&view, cx), "to search is to leave it");
}
