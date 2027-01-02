// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! Every other row of Details shaded (#1395), as painted: in a folder, in its groups, in search
//! results and in the Recycle Bin; not in the views without columns.

use gpui::{Background, Modifiers, Rgba, point, px};

use super::kit::{bounds, change_and_settle, refresh};
use super::*;
use crate::explorer::{FocusSearch, ViewMode};
use crate::settings::SettingsStore;
use crate::theme;

/// What is painted as row `ix`'s highlight, if anything can be seen of it.
fn fill(cx: &mut VisualTestContext, ix: usize) -> Option<Background> {
    let wash = bounds(cx, &format!("row-wash-{ix}"));
    let (scale, quads) = cx.update(|window, _| (window.scale_factor(), window.painted_quads()));
    let wash = wash.scale(scale);
    // Quad bounds are snapped to device pixels.
    let near = |a: gpui::ScaledPixels, b: gpui::ScaledPixels| (a.0 - b.0).abs() <= 1.5;
    quads
        .into_iter()
        .filter(|quad| {
            near(quad.bounds.origin.x, wash.origin.x)
                && near(quad.bounds.origin.y, wash.origin.y)
                && near(quad.bounds.size.width, wash.size.width)
                && near(quad.bounds.size.height, wash.size.height)
        })
        .map(|quad| quad.background)
        .find(|background| !background.is_transparent())
}

/// Which of the first `count` rows are shaded.
fn shaded(cx: &mut VisualTestContext, count: usize) -> Vec<usize> {
    let stripe = Some(Background::from(theme::row_stripe()));
    (0..count).filter(|ix| fill(cx, *ix) == stripe).collect()
}

/// A folder in Details, with the pointer away from its rows.
fn open<'a>(
    cx: &'a mut TestAppContext,
    names: &[&str],
) -> (Entity<Explorer>, &'a mut VisualTestContext) {
    let fs = FakeFs::new();
    fs.insert_dir(r"C:\s", names.iter().map(|name| file(name, 1)).collect());
    let (ws, cx) = setup_workspace_with(cx, fs, Arc::default(), r"C:\s");
    let view = ws.update(cx, |ws, _| ws.active_view().clone());
    wait_until(cx, &view, "load", loaded(r"C:\s"));
    cx.simulate_resize(gpui::size(px(1400.), px(800.)));
    refresh(cx);
    (view, cx)
}

/// Off by default; on, the second row, the fourth and so on. The row under the pointer and the
/// selected ones stand out from both kinds.
#[gpui::test]
fn every_other_row_is_shaded(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &["a", "b", "c", "d", "e"]);
    assert_eq!(shaded(cx, 5), Vec::<usize>::new(), "off");
    change_and_settle(cx, |s| s.stripe_rows = true);
    assert_eq!(shaded(cx, 5), [1, 3]);
    assert_eq!(fill(cx, 0), None);

    let is = |cx: &mut VisualTestContext, ix: usize, color: Rgba| {
        assert_eq!(fill(cx, ix), Some(Background::from(color)), "row {ix}");
    };
    for ix in [0, 1] {
        let at = bounds(cx, &format!("row-{ix}")).center();
        cx.simulate_mouse_move(at, None, Modifiers::none());
        refresh(cx);
        is(cx, ix, theme::wash_on_stripes());
        cx.simulate_click(at, Modifiers::none());
        cx.simulate_mouse_move(point(px(1.), px(1.)), None, Modifiers::none());
        refresh(cx);
        is(cx, ix, theme::list_selection_on_stripes(true));
    }
    assert_eq!(shaded(cx, 5), [3], "row 1 is selected");

    // The views whose rows are the name alone have none.
    for mode in [ViewMode::List, ViewMode::Columns] {
        view.update(cx, |v, cx| v.pick_view_mode(mode, cx));
        super::kit::settle(cx);
        assert_eq!(shaded(cx, 5), Vec::<usize>::new(), "{mode:?}");
    }
}

/// Each group counts from its own first row, so the row under a heading is never shaded and the
/// heading stands clear.
#[gpui::test]
fn each_group_starts_with_a_plain_row(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &["a1", "a2", "a3", "b1", "b2", "c1", "c2"]);
    change_and_settle(cx, |s| {
        s.stripe_rows = true;
        s.group_rows = true;
    });
    wait_until(cx, &view, "grouped", |v| v.groups().is_some());
    refresh(cx);
    assert_eq!(shaded(cx, 7), [1, 4, 6]);
}

/// The view options have the switch in Details, and it is the setting; the views whose rows are
/// never shaded don't.
#[gpui::test]
fn the_view_options_shade_the_rows(cx: &mut TestAppContext) {
    use super::kit::drawn;
    let (view, cx) = open(cx, &["a", "b", "c", "d"]);
    click_drawn(cx, "view-options");
    refresh(cx);
    click_drawn(cx, "vo-stripe-rows");
    refresh(cx);
    assert!(cx.update(|_, cx| SettingsStore::global(cx).read(cx).settings.stripe_rows));
    assert_eq!(shaded(cx, 4), [1, 3], "at once, under the open panel");
    view.update(cx, |v, cx| v.pick_view_mode(ViewMode::List, cx));
    refresh(cx);
    assert!(drawn(cx, "vo-show-hidden") && !drawn(cx, "vo-stripe-rows"));
}

#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn search_results_are_shaded_too(cx: &mut TestAppContext) {
    let (view, cx) = open(cx, &["x1", "x2", "x3", "x4", "other"]);
    change_and_settle(cx, |s| s.stripe_rows = true);
    cx.dispatch_action(FocusSearch);
    cx.simulate_input("'x");
    wait_until(cx, &view, "search results", |v| final_hits(v).len() == 4);
    refresh(cx);
    let first = view.update(cx, |v, _| v.search.cursor);
    let rows: Vec<usize> = [1, 3].into_iter().filter(|ix| first != Some(*ix)).collect();
    assert_eq!(shaded(cx, 4), rows);
}

#[gpui::test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn the_recycle_bin_is_shaded_too(cx: &mut TestAppContext) {
    let shell = Arc::new(FakeShell::default());
    let (_ws, cx) = open_recycle_page(cx, &shell, &["a.txt", "b.txt", "c.txt", "d.txt"]);
    wait_screen(cx, "the bin's rows", |cx| {
        cx.debug_bounds("row-wash-3").is_some()
    });
    change_and_settle(cx, |s| s.stripe_rows = true);
    assert_eq!(shaded(cx, 4), [1, 3]);
}
