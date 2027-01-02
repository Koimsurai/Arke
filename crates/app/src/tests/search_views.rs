// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! GPUI tests for the views of search results (#1211, `explorer/on_screen.rs`): results show in
//! every view a folder has but Columns, work there as a folder's items do, and come in the view
//! the last search was left in. The shelf's tab keeps its own (#3240).

use arke_core::path::JoinName as _;
use arke_core::search::FIRST_HITS;
use gpui::{Modifiers, MouseButton, point, px};

use super::*;
use crate::explorer::{HoverList as _, IconSize, ViewMode};
use crate::shelf::ShelfStore;

/// By name: `a\fjord_x.png`, `b\deep\lake_x.png`, `b\moor_x.png`, `notes_x.txt`.
const HITS: [&str; 4] = [
    r"a\fjord_x.png",
    r"b\deep\lake_x.png",
    r"b\moor_x.png",
    "notes_x.txt",
];

/// The views results have, with the keys that pick them.
const VIEWS: [(&str, ViewMode); 7] = [
    ("ctrl-shift-1", ViewMode::Icons),
    ("ctrl-shift-2", ViewMode::Icons),
    ("ctrl-shift-3", ViewMode::Icons),
    ("ctrl-shift-4", ViewMode::Icons),
    ("ctrl-shift-5", ViewMode::List),
    ("ctrl-shift-6", ViewMode::Details),
    ("ctrl-shift-9", ViewMode::Photos),
];

/// Pictures of three shapes and a text in three folders below `C:\s`.
fn pictures() -> Arc<FakeFs> {
    let fs = FakeFs::new();
    let picture = |folder: &str, name: &str, (w, h): (u32, u32)| {
        let bytes = png_bytes(w, h);
        let entry = file(name, bytes.len() as u64);
        fs.set_content(format!(r"{folder}\{name}"), bytes);
        entry
    };
    let fjord = picture(r"C:\s\a", "fjord_x.png", (400, 200));
    let moor = picture(r"C:\s\b", "moor_x.png", (300, 300));
    let lake = picture(r"C:\s\b\deep", "lake_x.png", (200, 400));
    fs.insert_dir(
        r"C:\s",
        vec![dir("a"), dir("b"), file("notes_x.txt", 1), file("z.txt", 1)],
    );
    fs.insert_dir(r"C:\s\a", vec![fjord]);
    fs.insert_dir(r"C:\s\b", vec![dir("deep"), moor]);
    fs.insert_dir(r"C:\s\b\deep", vec![lake]);
    fs
}

/// Searches the folder shown for the four [`HITS`], in name order. The quote: only names with
/// exactly this, so there is no "Similar results" row.
fn find(view: &Entity<Explorer>, cx: &mut VisualTestContext) {
    cx.dispatch_action(FocusSearch);
    cx.simulate_input("'_x");
    wait_until(cx, view, "search results", |v| final_hits(v).len() == 4);
    view.update(cx, |v, cx| {
        v.click_search_header(arke_core::SearchColumn::Name, cx);
    });
    wait_until(cx, view, "them by name", |v| final_hits(v) == HITS);
    // From the box into the list.
    cx.simulate_keystrokes("down");
    kit::draw(cx);
}

fn searched<'a>(
    cx: &'a mut TestAppContext,
    shell: &Arc<FakeShell>,
) -> (Entity<Explorer>, &'a mut VisualTestContext) {
    let (view, cx) = setup(cx, pictures(), Arc::clone(shell), r"C:\s");
    wait_until(cx, &view, "load", loaded(r"C:\s"));
    find(&view, cx);
    (view, cx)
}

fn shown(view: &Entity<Explorer>, cx: &mut VisualTestContext) -> (ViewMode, IconSize) {
    view.update(cx, |v, _| (v.shown_view(), v.shown_icon_size()))
}

/// The hits selected, in the order listed.
fn picked(view: &Entity<Explorer>, cx: &mut VisualTestContext) -> Vec<String> {
    view.update(cx, |v, _| {
        let hits = v.selected_hits();
        hits.iter().map(|(_, hit)| hit.rel.to_string()).collect()
    })
}

/// What stands for hit `ix`, `name`, in `mode`: pictures on the wall have no name.
fn item(mode: ViewMode, ix: usize, name: &str) -> String {
    match mode {
        ViewMode::Photos => format!("photo-{ix}"),
        ViewMode::Details => format!("name:{}", arke_core::tree::leaf(name)),
        _ => format!("name:{name}"),
    }
}

/// Every hit is drawn in every view, a click selects it, and the folder below stays as it was.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn results_show_in_every_view(cx: &mut TestAppContext) {
    let (view, cx) = searched(cx, &Arc::default());
    assert_eq!(shown(&view, cx).0, ViewMode::Details, "the first time");
    for (keys, mode) in VIEWS {
        cx.simulate_keystrokes(keys);
        kit::settle(cx);
        assert_eq!(shown(&view, cx).0, mode, "{keys}");
        let located = kit::drawn(cx, r"location:a\fjord_x.png");
        assert_eq!(located, mode == ViewMode::Details, "{keys}: its columns");
        for (ix, name) in HITS.iter().enumerate() {
            let at = kit::bounds(cx, &item(mode, ix, name)).center();
            cx.simulate_click(at, Modifiers::none());
            assert_eq!(picked(&view, cx), [*name], "{keys}");
        }
    }
    // There are no levels to show in columns.
    cx.dispatch_action(crate::explorer::ViewColumns);
    assert_eq!(shown(&view, cx).0, ViewMode::Photos);
    assert_eq!(view.update(cx, |v, _| v.view_mode), ViewMode::Details);
}

/// The next search comes in the view and the size the last one was left in, in another folder
/// too, and the folders keep theirs.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn the_next_search_opens_in_the_last_ones_view(cx: &mut TestAppContext) {
    let (view, cx) = searched(cx, &Arc::default());
    cx.simulate_keystrokes("ctrl-shift-1");
    let huge = shown(&view, cx);
    assert_eq!(huge.0, ViewMode::Icons);
    leave(&view, cx);
    assert_eq!(shown(&view, cx).0, ViewMode::Details, "the folder's own");

    cx.simulate_keystrokes("ctrl-shift-5");
    assert_eq!(shown(&view, cx).0, ViewMode::List);
    find(&view, cx);
    assert_eq!(shown(&view, cx), huge, "not the folder's");
    leave(&view, cx);
    assert_eq!(shown(&view, cx).0, ViewMode::List);

    view.update(cx, |v, cx| {
        v.navigate(PathBuf::from(r"C:\s\b"), NavKind::New, cx);
    });
    wait_until(cx, &view, "another folder", loaded(r"C:\s\b"));
    assert_eq!(shown(&view, cx).0, ViewMode::Details);
    cx.dispatch_action(FocusSearch);
    cx.simulate_input("'_x");
    wait_until(cx, &view, "its results", |v| final_hits(v).len() == 2);
    assert_eq!(shown(&view, cx), huge);
}

/// Out of the results, back to the folder's items.
fn leave(view: &Entity<Explorer>, cx: &mut VisualTestContext) {
    cx.simulate_keystrokes("escape");
    if kit::searching(cx, view) {
        cx.simulate_keystrokes("escape");
    }
    assert!(!kit::searching(cx, view));
    kit::draw(cx);
}

/// Icons are gone through with all four arrows, and a rectangle selects those it touches.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn keys_and_rectangles_select_results_shown_as_icons(cx: &mut TestAppContext) {
    let (view, cx) = searched(cx, &Arc::default());
    cx.simulate_keystrokes("ctrl-shift-2");
    kit::settle(cx);
    cx.simulate_keystrokes("home right");
    assert_eq!(picked(&view, cx), [HITS[1]]);
    cx.simulate_keystrokes("shift-right");
    assert_eq!(picked(&view, cx), [HITS[1], HITS[2]]);
    cx.simulate_keystrokes("left");
    assert_eq!(picked(&view, cx), [HITS[1]]);

    let area = view.update(cx, |v, _| v.list_bounds_for_test());
    let last = kit::bounds(cx, "tile-3");
    let from = point(last.right() - px(1.), area.bottom() - px(10.));
    assert!(from.y > last.bottom(), "room below the icons");
    let to = kit::bounds(cx, "tile-2").center();
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::none());
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    assert_eq!(picked(&view, cx), [HITS[2], HITS[3]]);
}

/// Pictures found in other folders show themselves, as icons and on the wall, where each has its
/// own shape.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn pictures_found_show_themselves(cx: &mut TestAppContext) {
    let (view, cx) = searched(cx, &Arc::default());
    let found = |cx: &mut VisualTestContext| {
        let media = loaded_media(&view, cx);
        HITS[..3].iter().all(|hit| {
            let path = PathBuf::from(r"C:\s").join_name(hit);
            media.iter().any(|(of, _)| *of == path)
        })
    };
    cx.simulate_keystrokes("ctrl-shift-2");
    kit::draw_until(cx, "a picture on each icon", found);

    cx.simulate_keystrokes("ctrl-shift-9");
    kit::draw_until(cx, "every shape", |cx| {
        view.update(cx, |v, _| v.photo_headers_known_for_test() == 3)
    });
    kit::draw(cx);
    let cells = view.update(cx, |v, _| v.photo_cells_for_test());
    let shapes: Vec<f32> = cells.expect("laid out").1[..3]
        .iter()
        .map(|cell| cell.w / cell.h)
        .collect();
    for (shape, want) in shapes.iter().zip([2., 0.5, 1.]) {
        assert!((shape - want).abs() < 0.02, "{shapes:?}");
    }
}

/// F2 under an icon renames the file in its own folder.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn a_result_is_renamed_under_its_icon(cx: &mut TestAppContext) {
    let shell = Arc::new(FakeShell::default());
    let (view, cx) = searched(cx, &shell);
    for (keys, next) in [
        ("ctrl-shift-2", "right"),
        ("ctrl-shift-5", "down"),
        ("ctrl-shift-9", "right"),
    ] {
        cx.simulate_keystrokes(keys);
        kit::settle(cx);
        cx.simulate_keystrokes(&format!("home {next} f2"));
        assert_eq!(renaming(&view, cx).as_deref(), Some(HITS[1]), "{keys}");
        cx.simulate_keystrokes("escape");
        assert_eq!(renaming(&view, cx), None, "{keys}");
    }
    cx.simulate_keystrokes("f2");
    cx.simulate_input("pond_x");
    cx.simulate_keystrokes("enter");
    wait_until(cx, &view, "the rename", |_| !shell.ops().is_empty());
    let want = FileOp::Rename {
        path: PathBuf::from(r"C:\s\b\deep\lake_x.png"),
        new_name: "pond_x.png".into(),
    };
    assert_eq!(shell.ops(), [want]);
}

/// The list goes on at its end in the views that aren't rows, too.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn more_results_come_at_the_end_of_every_view(cx: &mut TestAppContext) {
    let many = FIRST_HITS * 2;
    let fs = FakeFs::new();
    fs.insert_dir(r"C:\s", vec![dir("many")]);
    fs.insert_many(r"C:\s\many", many);
    let (view, cx) = setup(cx, fs, Arc::default(), r"C:\s");
    wait_until(cx, &view, "load", loaded(r"C:\s"));
    for keys in ["ctrl-shift-2", "ctrl-shift-5", "ctrl-shift-9"] {
        cx.dispatch_action(FocusSearch);
        cx.simulate_input("file_");
        wait_until(cx, &view, "every match counted", |v| {
            let results = v.search.results.as_ref();
            results.is_some_and(|r| !r.searching && r.matched as usize == many)
        });
        cx.simulate_keystrokes(keys);
        kit::settle(cx);
        let listed = view.update(cx, |v, _| final_hits(v).len());
        assert_eq!(listed, FIRST_HITS, "{keys}: nothing asked for at the top");
        let area = view.update(cx, |v, _| v.list_bounds_for_test());
        kit::wheel_to_end(cx, area.center());
        wait_until(cx, &view, "the list goes on", |v| {
            final_hits(v).len() == many
        });
        leave(&view, cx);
    }
}

/// The menu of the empty space: results are sorted there by what their headers sort by, or left
/// by relevance.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn the_menu_sorts_results(cx: &mut TestAppContext) {
    use arke_core::SearchColumn as By;
    let (view, cx) = searched(cx, &Arc::default());
    let sort = |cx: &mut VisualTestContext| {
        view.update(cx, |v, _| {
            v.search.sort.map(|sort| (sort.column, sort.ascending))
        })
    };
    right_click(&view, cx, None);
    let labels = menu_labels(&view, cx).expect("a menu");
    let sort_by = format!("{} ›", t!("settings.sort_by"));
    assert!(labels.contains(&sort_by), "{labels:?}");
    menu_customize::highlight(cx, &t!("settings.sort_by"));
    cx.simulate_keystrokes("right");
    let offered = menu_customize::labels_at(&view, cx, 1);
    let relevance = t!("menu.sort_relevance").into_owned();
    assert!(offered.contains(&relevance), "{offered:?}");
    assert!(offered.contains(&t!("col.location").into_owned()));
    cx.simulate_keystrokes("escape escape");

    let mut pick = |command| {
        right_click(&view, cx, None);
        run_command(&view, cx, command);
        sort(cx)
    };
    let by_size = pick(MenuCommand::SortResults(Some(By::Size)));
    let (column, ascending) = by_size.expect("sorted");
    assert_eq!(column, By::Size);
    let turned = pick(MenuCommand::SortDirection(!ascending));
    assert_eq!(turned, Some((By::Size, !ascending)));
    assert_eq!(pick(MenuCommand::SortResults(None)), None);
}

/// Without a Location column, a screen reader is told a result's folder with its name, and the
/// tip says it.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn where_a_result_is_is_told_in_every_view(cx: &mut TestAppContext) {
    let (view, cx) = searched(cx, &Arc::default());
    screen::connect(cx);
    for (keys, mode) in VIEWS {
        cx.simulate_keystrokes(keys);
        kit::settle(cx);
        let read = screen::Screen::read(cx).labels("ListBoxOption");
        let fjord = read.iter().find(|label| label.contains("fjord_x.png"));
        let fjord = fjord.unwrap_or_else(|| panic!("{keys}: {read:?}"));
        assert!(fjord.starts_with("fjord_x.png, a"), "{keys}: {fjord}");
        if mode == ViewMode::Details {
            continue;
        }
        let at = kit::bounds(cx, &item(mode, 0, HITS[0])).center();
        cx.simulate_mouse_move(at, None::<MouseButton>, Modifiers::none());
        kit::settle(cx);
        cx.executor().advance_clock(Duration::from_secs(1));
        kit::settle(cx);
        let tip = view.update(cx, |v, _| v.hover_info_lines());
        let tip = tip.unwrap_or_else(|| panic!("{keys}: a tip"));
        assert!(tip.iter().any(|line| line == r"C:\s\a"), "{keys}: {tip:?}");
        let away = view
            .update(cx, |v, _| v.list_bounds_for_test())
            .bottom_right();
        cx.simulate_mouse_move(away - point(px(20.), px(5.)), None, Modifiers::none());
        kit::settle(cx);
    }
}

/// #3240: the shelf's tab shows its items in the view picked there, and remembers it apart from
/// the searches'.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn the_tab_of_the_shelf_has_a_view_of_its_own(cx: &mut TestAppContext) {
    let (ws, cx) = setup_workspace(cx, pictures(), r"C:\s");
    let folder = ws.update(cx, |ws, _| ws.active_view().clone());
    wait_until(cx, &folder, "load", loaded(r"C:\s"));
    let paths = [r"C:\s\a\fjord_x.png", r"C:\s\b\moor_x.png"];
    cx.update(|_, cx| {
        let items = paths.map(|path| (PathBuf::from(path), false));
        ShelfStore::global(cx).update(cx, |shelf, cx| shelf.add(items.to_vec(), cx));
    });
    click_drawn(cx, "shelf-row");
    let open = |cx: &mut VisualTestContext| {
        kit::settle(cx);
        click_drawn(cx, "shelf-open-tab");
        let tab = ws.update(cx, |ws, _| ws.active_view().clone());
        wait_until(cx, &tab, "the shelf's items", |v| final_hits(v) == paths);
        kit::settle(cx);
        tab
    };
    let tab = open(cx);
    assert_eq!(shown(&tab, cx).0, ViewMode::Details);
    click_drawn(cx, "name:moor_x.png");
    cx.simulate_keystrokes("ctrl-shift-2");
    kit::settle(cx);
    assert_eq!(shown(&tab, cx).0, ViewMode::Icons);
    assert!(kit::drawn(cx, "tile-1"));

    cx.simulate_keystrokes("ctrl-w");
    cx.run_until_parked();
    find(&folder, cx);
    assert_eq!(shown(&folder, cx).0, ViewMode::Details, "a search's own");
    let again = open(cx);
    assert_eq!(shown(&again, cx).0, ViewMode::Icons);
}
