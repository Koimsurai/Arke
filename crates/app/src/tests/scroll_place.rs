// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! Going back to a folder shows its list where it was left (#3409), in every view.

use super::*;
use crate::explorer::ViewMode;
use gpui::{Bounds, Pixels, ScrollDelta, ScrollEvent, ScrollSource, point, px};

const ROOT: &str = r"C:\r";

fn sub(n: usize) -> String {
    format!("d{n:03}")
}

/// `C:\r` with 300 folders, each with two files.
fn folders_fs() -> Arc<FakeFs> {
    folders_listed((0..300).collect())
}

/// [`folders_fs`], whose folders are listed in this order.
fn folders_listed(order: Vec<usize>) -> Arc<FakeFs> {
    let fs = FakeFs::new();
    fs.insert_dir(ROOT, order.into_iter().map(|n| dir(&sub(n))).collect());
    for n in 0..300 {
        fs.insert_many(format!(r"{ROOT}\{}", sub(n)), 2);
    }
    fs
}

fn open(
    cx: &mut TestAppContext,
    fs: Arc<FakeFs>,
    mode: ViewMode,
) -> (Entity<Explorer>, &mut VisualTestContext) {
    let (view, cx) = setup(cx, fs, Arc::default(), ROOT);
    cx.simulate_resize(gpui::size(px(1000.), px(600.)));
    wait_until(cx, &view, "load", loaded(ROOT));
    view.update(cx, |v, cx| v.pick_view_mode(mode, cx));
    kit::settle(cx);
    (view, cx)
}

/// Scrolls `by` on, to somewhere inside a line.
fn scroll(cx: &mut VisualTestContext, view: &Entity<Explorer>, by: f32) {
    let list = view.update(cx, |v, _| v.list_bounds_for_test());
    cx.simulate_event(ScrollEvent {
        position: list.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-by))),
        source: ScrollSource::Pointer,
        ..ScrollEvent::default()
    });
    kit::settle(cx);
}

/// The folders wholly on screen, and where each one's name is (its tile on the photo wall).
fn on_screen(cx: &mut VisualTestContext, view: &Entity<Explorer>) -> Vec<(String, Bounds<Pixels>)> {
    let list = view.update(cx, |v, _| v.list_bounds_for_test());
    (0..300)
        .filter_map(|n| {
            let name = sub(n);
            let at = cx
                .debug_bounds(format!("name:{name}").leak())
                .or_else(|| cx.debug_bounds(format!("photo-{n}").leak()))?;
            let inside = at.top() >= list.top()
                && at.bottom() <= list.bottom()
                && at.left() >= list.left()
                && at.right() <= list.right();
            inside.then_some((name, at))
        })
        .collect()
}

fn go(cx: &mut VisualTestContext, view: &Entity<Explorer>, path: &str) {
    view.update(cx, |v, cx| {
        v.navigate(PathBuf::from(path), NavKind::New, cx);
    });
    wait_until(cx, view, path, loaded(path));
    kit::settle(cx);
}

fn back(cx: &mut VisualTestContext, view: &Entity<Explorer>, to: &str) {
    cx.simulate_keystrokes("alt-left");
    wait_until(cx, view, "back", loaded(to));
    kit::settle(cx);
}

/// Whether both are the same names at the same places, give or take the rounding to pixels.
#[track_caller]
fn assert_same_place(was: &[(String, Bounds<Pixels>)], now: &[(String, Bounds<Pixels>)]) {
    let names = |list: &[(String, Bounds<Pixels>)]| -> Vec<String> {
        list.iter().map(|(name, _)| name.clone()).collect()
    };
    assert_eq!(names(was), names(now));
    for ((name, was), (_, now)) in was.iter().zip(now) {
        let off = (was.origin - now.origin).map(|by| by.abs());
        assert!(
            off.x <= px(1.) && off.y <= px(1.),
            "{name} was at {:?}, is at {:?}",
            was.origin,
            now.origin
        );
    }
}

/// Opens a folder at the edge of the screen and comes back, then goes there again with Forward and
/// up: the list is where it was each time, with that folder selected.
fn comes_back(cx: &mut TestAppContext, mode: ViewMode) {
    let (view, cx) = open(cx, folders_fs(), mode);
    comes_back_in(&view, cx);
}

fn comes_back_in(view: &Entity<Explorer>, cx: &mut VisualTestContext) {
    scroll(cx, view, 1234.);
    let was = on_screen(cx, view);
    assert!(was.len() > 2, "{} folders on screen", was.len());
    let opened = was[0].0.as_str();
    assert_ne!(opened, "d000", "the list is scrolled");
    let inside = format!(r"{ROOT}\{opened}");

    go(cx, view, &inside);
    back(cx, view, ROOT);
    assert_same_place(&was, &on_screen(cx, view));
    assert_eq!(view.update(cx, |v, _| selected_names(v)), [opened]);

    cx.simulate_keystrokes("alt-right");
    wait_until(cx, view, "forward", loaded(&inside));
    kit::settle(cx);
    cx.simulate_keystrokes("alt-up");
    wait_until(cx, view, "up", loaded(ROOT));
    kit::settle(cx);
    assert_same_place(&was, &on_screen(cx, view));
    assert_eq!(view.update(cx, |v, _| selected_names(v)), [opened]);

    // In a window of another size since, the same line is at the top.
    go(cx, view, &inside);
    cx.simulate_resize(gpui::size(px(1000.), px(450.)));
    kit::settle(cx);
    back(cx, view, ROOT);
    let first = on_screen(cx, view)[0].0.clone();
    // The List view's columns are shorter now: what was cut off at the edge is in two of them.
    let refilled = view.update(cx, |v, _| v.view_mode) == ViewMode::List;
    assert!(
        first == opened
            || (refilled && *first < *opened && kit::drawn(cx, &format!("name:{opened}"))),
        "{first} is first, {opened} was"
    );
}

fn comes_back_in_groups(cx: &mut TestAppContext, mode: ViewMode) {
    let (view, cx) = open(cx, folders_fs(), mode);
    kit::change(cx, |st| {
        st.group_rows = true;
        st.group_by = Some(SortColumn::Type);
    });
    kit::settle(cx);
    assert!(view.update(cx, |v, _| v.group_choice().on));
    comes_back_in(&view, cx);
}

#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn back_returns_to_the_place_in_grouped_details(cx: &mut TestAppContext) {
    comes_back_in_groups(cx, ViewMode::Details);
}

#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn back_returns_to_the_place_among_grouped_icons(cx: &mut TestAppContext) {
    comes_back_in_groups(cx, ViewMode::Icons);
}

#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn back_returns_to_the_place_in_details(cx: &mut TestAppContext) {
    comes_back(cx, ViewMode::Details);
}

#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn back_returns_to_the_place_in_list(cx: &mut TestAppContext) {
    comes_back(cx, ViewMode::List);
}

#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn back_returns_to_the_place_among_icons(cx: &mut TestAppContext) {
    comes_back(cx, ViewMode::Icons);
}

#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn back_returns_to_the_place_on_the_photo_wall(cx: &mut TestAppContext) {
    comes_back(cx, ViewMode::Photos);
}

#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn back_returns_to_the_place_in_columns(cx: &mut TestAppContext) {
    comes_back(cx, ViewMode::Columns);
}

/// A folder left at its start comes back at its start, and one that this tab hasn't been in shows
/// the folder come from in the middle.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn only_a_folder_left_before_has_a_place(cx: &mut TestAppContext) {
    let inside = format!(r"{ROOT}\d150");
    let (view, cx) = setup(cx, folders_fs(), Arc::default(), &inside);
    cx.simulate_resize(gpui::size(px(1000.), px(600.)));
    wait_until(cx, &view, "load", loaded(&inside));
    cx.simulate_keystrokes("alt-up");
    wait_until(cx, &view, "up", loaded(ROOT));
    kit::settle(cx);
    let list = view.update(cx, |v, _| v.list_bounds_for_test());
    let middle = kit::bounds(cx, "name:d150").center().y - list.center().y;
    assert!(middle.abs() < px(40.), "{middle:?} off the middle");

    // Left at its start for a folder far down.
    scroll(cx, &view, -100_000.);
    go(cx, &view, &inside);
    back(cx, &view, ROOT);
    assert_eq!(on_screen(cx, &view)[0].0, "d000");
    // Up to it, that folder has to be in sight.
    cx.simulate_keystrokes("alt-right");
    wait_until(cx, &view, "forward", loaded(&inside));
    cx.simulate_keystrokes("alt-up");
    wait_until(cx, &view, "up again", loaded(ROOT));
    kit::settle(cx);
    assert!(kit::drawn(cx, "name:d150"));
    assert_eq!(view.update(cx, |v, _| selected_names(v)), ["d150"]);
}

/// What came or went above the place doesn't move it. With the item at the top gone, the folder
/// come from is in the middle.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn the_place_is_the_item_and_not_a_distance(cx: &mut TestAppContext) {
    let fs = folders_fs();
    let (view, cx) = open(cx, Arc::clone(&fs), ViewMode::Details);
    scroll(cx, &view, 2000.);
    let was = on_screen(cx, &view);
    let opened = was[4].0.clone();
    let remove = |gone: std::ops::RangeInclusive<usize>| {
        for n in gone {
            fs.remove(Path::new(ROOT), &sub(n));
        }
    };

    go(cx, &view, &format!(r"{ROOT}\{opened}"));
    remove(0..=9);
    back(cx, &view, ROOT);
    assert_same_place(&was, &on_screen(cx, &view));

    go(cx, &view, &format!(r"{ROOT}\{opened}"));
    // The row at the top may be cut off by the edge: the one before the first whole one.
    let first: usize = was[0].0[1..].parse().unwrap();
    remove(first - 1..=first);
    back(cx, &view, ROOT);
    let list = view.update(cx, |v, _| v.list_bounds_for_test());
    let middle = kit::bounds(cx, &format!("name:{opened}")).center().y - list.center().y;
    assert!(middle.abs() < px(40.), "{middle:?} off the middle");
}

/// "Open file location" shows the file in the middle, also in a folder left somewhere else.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn an_item_to_show_goes_to_the_middle(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, folders_fs(), ViewMode::Details);
    scroll(cx, &view, 1000.);
    let opened = on_screen(cx, &view)[0].0.clone();
    go(cx, &view, &format!(r"{ROOT}\{opened}"));
    view.update(cx, |v, cx| {
        v.navigate_selecting(PathBuf::from(ROOT), NavKind::New, Some("d200".into()), cx);
    });
    wait_until(cx, &view, "there", loaded(ROOT));
    kit::settle(cx);
    let list = view.update(cx, |v, _| v.list_bounds_for_test());
    let middle = kit::bounds(cx, "name:d200").center().y - list.center().y;
    assert!(middle.abs() < px(40.), "{middle:?} off the middle");
}

/// The same folder twice in the history has two places, also for several steps at once.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn every_step_of_the_history_has_its_own_place(cx: &mut TestAppContext) {
    let fs = folders_fs();
    fs.insert_dir(
        r"C:\other",
        (0..300).map(|n| dir(&format!("d{n:03}"))).collect(),
    );
    let (view, cx) = open(cx, fs, ViewMode::Details);
    scroll(cx, &view, 1500.);
    let first = on_screen(cx, &view);
    go(cx, &view, r"C:\other");
    assert_eq!(
        on_screen(cx, &view)[0].0,
        "d000",
        "opened, it starts at its top"
    );
    scroll(cx, &view, 3000.);
    let second = on_screen(cx, &view);
    // The first folder again, somewhere else in it.
    go(cx, &view, ROOT);
    scroll(cx, &view, 500.);
    let third = on_screen(cx, &view);
    go(cx, &view, r"C:\");

    back(cx, &view, ROOT);
    assert_same_place(&third, &on_screen(cx, &view));
    back(cx, &view, r"C:\other");
    assert_same_place(&second, &on_screen(cx, &view));
    back(cx, &view, ROOT);
    assert_same_place(&first, &on_screen(cx, &view));
    // Two steps forward at once.
    let two = NavKind::Jump {
        back: false,
        steps: 2,
    };
    view.update(cx, |v, cx| v.navigate(PathBuf::from(ROOT), two, cx));
    wait_until(cx, &view, "two forward", |v| {
        v.history.forward_entries().count() == 1 && loaded(ROOT)(v)
    });
    kit::settle(cx);
    assert_same_place(&third, &on_screen(cx, &view));
}

/// A folder listed in parts isn't shown before what was on screen is in, so its start never
/// shows; what comes in above later doesn't move it.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn a_folder_listed_in_parts_never_shows_its_start(cx: &mut TestAppContext) {
    // From the last one to the first.
    let fs = folders_listed((0..300).rev().collect());
    let (view, cx) = open(cx, Arc::clone(&fs), ViewMode::Details);
    scroll(cx, &view, 3000.);
    let was = on_screen(cx, &view);
    let inside = format!(r"{ROOT}\{}", was[0].0);
    go(cx, &view, &inside);

    let top: usize = was[0].0[1..].parse().unwrap();
    let parts = fs.list_in_parts(ROOT, 50);
    cx.simulate_keystrokes("alt-left");
    // Up to the middle of what was on screen: the folder come from stays.
    parts.open_to(300 - top - 5);
    std::thread::sleep(arke_core::service::SNAPSHOT_INTERVAL * 3);
    kit::settle(cx);
    let here = view.update(cx, |v, _| v.current_path().map(Path::to_path_buf));
    assert_eq!(here.as_deref(), Some(Path::new(&inside)));

    // Ten more than were on screen.
    parts.open_to(300 - top + 10);
    wait_until(cx, &view, "enough of it", |v| {
        v.current_path() == Some(Path::new(ROOT))
    });
    kit::draw(cx);
    assert!(view.update(cx, |v, _| !v.model.as_ref().unwrap().complete));
    assert_same_place(&was, &on_screen(cx, &view));
    drop(parts);
    wait_until(cx, &view, "all of it", loaded(ROOT));
    kit::draw(cx);
    assert_same_place(&was, &on_screen(cx, &view));
}

/// Scrolling while the rest of the folder comes in isn't undone when it is in.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn scrolling_ends_going_back_to_the_place(cx: &mut TestAppContext) {
    let fs = folders_fs();
    let (view, cx) = open(cx, Arc::clone(&fs), ViewMode::Details);
    scroll(cx, &view, 1000.);
    let opened = on_screen(cx, &view)[0].0.clone();
    go(cx, &view, &format!(r"{ROOT}\{opened}"));
    let parts = fs.list_in_parts(ROOT, 150);
    cx.simulate_keystrokes("alt-left");
    parts.open_to(200);
    wait_until(cx, &view, "enough of it", |v| {
        v.current_path() == Some(Path::new(ROOT))
    });
    kit::settle(cx);
    scroll(cx, &view, 600.);
    let scrolled = on_screen(cx, &view);
    drop(parts);
    wait_until(cx, &view, "all of it", loaded(ROOT));
    kit::settle(cx);
    assert_same_place(&scrolled, &on_screen(cx, &view));
}

/// Sorted by size, the folders take their places as their sizes come in: the list still ends up
/// where it was left.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn the_place_holds_while_sizes_come_in(cx: &mut TestAppContext) {
    use crate::explorer::FolderSize;
    let fs = FakeFs::new();
    fs.insert_dir(ROOT, (0..100).map(|n| dir(&sub(n))).collect());
    for n in 0..100 {
        let path = format!(r"{ROOT}\{}", sub(n));
        fs.insert_dir(&path, vec![file("x", (n as u64 + 1) * 1000)]);
        fs.set_delay(path, Duration::from_millis(5));
    }
    let (view, cx) = open(cx, Arc::clone(&fs), ViewMode::Details);
    view.update(cx, |v, cx| {
        v.set_sort(SortSpec::by(SortColumn::Size, false, false), cx);
    });
    let sized = |v: &Explorer| {
        names(v).first().map(String::as_str) == Some("d099")
            && (0..100).all(|n| {
                matches!(
                    v.folder_size(&sub(n)),
                    FolderSize::Known { fresh: true, .. }
                )
            })
    };
    wait_until(cx, &view, "sizes known", sized);
    kit::settle(cx);
    scroll(cx, &view, 700.);
    let was = on_screen(cx, &view);
    go(cx, &view, &format!(r"{ROOT}\{}", was[3].0));
    back(cx, &view, ROOT);
    wait_until(cx, &view, "sizes again", sized);
    kit::settle(cx);
    assert_same_place(&was, &on_screen(cx, &view));
}
