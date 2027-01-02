// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! Small thumbnails in the rows of a list (#1376): in Details, List, Columns, search results and
//! the Recycle Bin, once they are switched on.

use gpui::{Bounds, Pixels, px};

use super::kit::{bounds, change_and_settle, drawn, refresh, settle};
use super::*;
use crate::explorer::{FocusSearch, ViewMode};
use crate::settings::{Density, SettingsStore};
use crate::theme;

const DIR: &str = r"C:\pics1376";

/// A folder with a photo wider than high, files that have a thumbnail elsewhere but none here, one
/// that has none, and a folder.
fn open(cx: &mut TestAppContext) -> (Entity<Explorer>, &mut VisualTestContext) {
    let fs = FakeFs::new();
    fs.insert_dir(
        DIR,
        vec![
            dir("sub"),
            file("letter.docx", 100),
            file("notes.txt", 100),
            file("photo.png", 100),
            file("report.pdf", 100),
        ],
    );
    fs.insert_dir(format!(r"{DIR}\sub"), vec![]);
    fs.set_content(format!(r"{DIR}\photo.png"), png_bytes(400, 200));
    let (ws, cx) = setup_workspace_with(cx, fs, Arc::default(), DIR);
    let view = ws.update(cx, |ws, _| ws.active_view().clone());
    wait_until(cx, &view, "load", loaded(DIR));
    cx.simulate_resize(gpui::size(px(1400.), px(800.)));
    refresh(cx);
    (view, cx)
}

/// Draws until a row shows a thumbnail, and gives its place.
fn row_thumbnail(cx: &mut VisualTestContext) -> Bounds<Pixels> {
    wait_screen(cx, "a thumbnail in a row", |cx| {
        refresh(cx);
        drawn(cx, "row-thumbnail")
    });
    bounds(cx, "row-thumbnail")
}

/// The files whose thumbnail or other picture of their content was made.
fn pictured(view: &Entity<Explorer>, cx: &mut VisualTestContext) -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = loaded_media(view, cx)
        .into_iter()
        .filter(|(_, kind)| kind.is_picture())
        .map(|(path, _)| path)
        .collect();
    paths.dedup();
    paths
}

/// Where the names start in the rows, from the top.
fn names_start(cx: &mut VisualTestContext) -> Vec<Pixels> {
    ["sub", "letter.docx", "notes.txt", "photo.png", "report.pdf"]
        .map(|name| bounds(cx, &format!("name:{name}")).left())
        .to_vec()
}

/// Off, as it is at first, rows have their icons and ask for no thumbnail. On, the photo's is in
/// its row, which stays as high, and every name makes room for it alike; a PDF and a document keep
/// the icon of their type, and nobody reads them. "Show thumbnails" turns these off too.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn rows_show_thumbnails_when_switched_on(cx: &mut TestAppContext) {
    let (view, cx) = open(cx);
    let (before, row) = (names_start(cx), bounds(cx, "row-3"));
    assert!(before.iter().all(|left| *left == before[0]), "{before:?}");
    assert_eq!(pictured(&view, cx), Vec::<PathBuf>::new());

    change_and_settle(cx, |s| s.list_thumbnails = true);
    let thumbnail = row_thumbnail(cx);
    assert_eq!(bounds(cx, "row-3"), row, "as high, in the same place");
    assert!(thumbnail.top() > row.top() && thumbnail.bottom() < row.bottom());
    let wider = thumbnail.size.width - theme::icon();
    assert!(wider > px(0.));
    let moved: Vec<Pixels> = before.iter().map(|left| *left + wider).collect();
    assert_eq!(names_start(cx), moved);
    settle(cx);
    assert_eq!(pictured(&view, cx), [Path::new(DIR).join("photo.png")]);

    change_and_settle(cx, |s| s.show_thumbnails = false);
    assert!(!drawn(cx, "row-thumbnail"));
    assert_eq!(names_start(cx), before);
}

/// The roomier the list, the larger they are, and never as high as the row.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn thumbnails_grow_with_the_rows(cx: &mut TestAppContext) {
    let (_view, cx) = open(cx);
    change_and_settle(cx, |s| s.list_thumbnails = true);
    let mut last = theme::icon();
    for density in [Density::Compact, Density::Standard, Density::Comfortable] {
        change_and_settle(cx, |s| s.density = density);
        let (thumbnail, row) = (row_thumbnail(cx), bounds(cx, "row-3"));
        assert!(thumbnail.size.height < row.size.height, "{density:?}");
        assert!(thumbnail.size.height > last, "{density:?}");
        last = thumbnail.size.height;
    }
}

/// The other lists have them too: the List view, whose columns make room, the folder before the
/// one shown in Columns, and search results.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn every_list_shows_them(cx: &mut TestAppContext) {
    let (view, cx) = open(cx);
    for mode in [ViewMode::List, ViewMode::Columns] {
        view.update(cx, |v, cx| v.pick_view_mode(mode, cx));
        change_and_settle(cx, |s| s.list_thumbnails = false);
        assert!(!drawn(cx, "row-thumbnail"), "{mode:?}");
        // In its row: in Columns the one before it gets wider as well.
        let name = |cx: &mut VisualTestContext| {
            let name = bounds(cx, "name:photo.png");
            (name.left() - bounds(cx, "row-3").left(), name.size.width)
        };
        let (left, width) = name(cx);
        change_and_settle(cx, |s| s.list_thumbnails = true);
        let wider = row_thumbnail(cx).size.width - theme::icon();
        assert_eq!(name(cx).0, left + wider, "{mode:?}");
        assert!(name(cx).1 >= width, "{mode:?}: not cut off");
    }

    let sub = Path::new(DIR).join("sub");
    view.update(cx, |v, cx| v.navigate(sub.clone(), NavKind::New, cx));
    wait_until(cx, &view, "the folder in it", move |v| {
        v.current_path() == Some(sub.as_path())
    });
    let thumbnail = row_thumbnail(cx);
    let level = bounds(cx, "parent-column");
    assert!(thumbnail.left() > level.left() && thumbnail.right() < level.right());
    let name = bounds(cx, "name:photo.png");
    assert!(name.right() < level.right(), "the column is wide enough");

    view.update(cx, |v, cx| {
        v.pick_view_mode(ViewMode::Details, cx);
        v.navigate(PathBuf::from(DIR), NavKind::New, cx);
    });
    wait_until(cx, &view, "back", loaded(DIR));
    cx.dispatch_action(FocusSearch);
    cx.simulate_input("'photo");
    wait_until(cx, &view, "search results", |v| final_hits(v).len() == 1);
    row_thumbnail(cx);
}

/// A shortcut to a photo shows it with the arrow on its corner, as in the icons view; one to a PDF
/// keeps its icon.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn a_shortcut_shows_the_picture_it_leads_to(cx: &mut TestAppContext) {
    let desk = r"C:\desk1376";
    let fs = FakeFs::new();
    fs.insert_dir(desk, vec![file("pdf.lnk", 300), file("photo.lnk", 300)]);
    fs.insert_dir(
        r"C:\art1376",
        vec![file("photo.png", 100), file("report.pdf", 100)],
    );
    fs.set_content(r"C:\art1376\photo.png", png_bytes(200, 400));
    let shell = Arc::new(FakeShell::default());
    let leads = |link: &str, target: &str| {
        (
            Path::new(desk).join(link),
            Path::new(r"C:\art1376").join(target),
            false,
        )
    };
    shell.shortcuts.lock().extend([
        leads("pdf.lnk", "report.pdf"),
        leads("photo.lnk", "photo.png"),
    ]);
    let (ws, cx) = setup_workspace_with(cx, fs, shell, desk);
    let view = ws.update(cx, |ws, _| ws.active_view().clone());
    wait_until(cx, &view, "load", loaded(desk));
    for mode in [ViewMode::Details, ViewMode::Columns] {
        view.update(cx, |v, cx| v.pick_view_mode(mode, cx));
        change_and_settle(cx, |s| s.list_thumbnails = true);
        let place = row_thumbnail(cx);
        let arrow = bounds(cx, "link-arrow");
        // Half as wide as high, so the picture is in the middle of its place.
        let left = place.center().x - place.size.height / 4.;
        assert!(
            (arrow.left() - left).abs() < px(1.5),
            "{mode:?}: {arrow:?} {place:?}"
        );
        assert!((arrow.bottom() - place.bottom()).abs() < px(1.5));
        settle(cx);
        assert_eq!(pictured(&view, cx), [Path::new(r"C:\art1376\photo.png")]);
    }
}

/// The Recycle Bin's rows are the list's, its header included.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn the_recycle_bin_shows_them(cx: &mut TestAppContext) {
    let shell = Arc::new(FakeShell::default());
    let (_ws, cx) = open_recycle_page(cx, &shell, &["clip.mp4", "letter.docx"]);
    refresh(cx);
    let header = bounds(cx, "recycle-header-Name").left();
    assert!(!drawn(cx, "row-thumbnail"));
    change_and_settle(cx, |s| s.list_thumbnails = true);
    let wider = row_thumbnail(cx).size.width - theme::icon();
    assert_eq!(bounds(cx, "recycle-header-Name").left(), header + wider);
}

/// The view options have the switch in the views made of rows, while thumbnails are on at all, and
/// it is the setting.
#[gpui::test]
fn the_view_options_have_the_switch(cx: &mut TestAppContext) {
    let (view, cx) = open(cx);
    click_drawn(cx, "view-options");
    refresh(cx);
    click_drawn(cx, "vo-list-thumbnails");
    refresh(cx);
    assert!(cx.update(|_, cx| SettingsStore::global(cx).read(cx).settings.list_thumbnails));
    for (mode, offered) in [
        (ViewMode::List, true),
        (ViewMode::Columns, true),
        (ViewMode::Icons, false),
        (ViewMode::Photos, false),
        (ViewMode::Details, true),
    ] {
        view.update(cx, |v, cx| v.pick_view_mode(mode, cx));
        refresh(cx);
        assert!(drawn(cx, "vo-show-hidden"), "{mode:?}");
        assert_eq!(drawn(cx, "vo-list-thumbnails"), offered, "{mode:?}");
    }
    change_and_settle(cx, |s| s.show_thumbnails = false);
    assert!(drawn(cx, "vo-show-hidden") && !drawn(cx, "vo-list-thumbnails"));
}
