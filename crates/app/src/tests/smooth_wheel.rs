// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! A notch of the mouse wheel glides (#826) in every view of the file list, to where it would jump,
//! and the keys still go at once. How it moves is tested in `arke_ui`'s `scrollbar/wheel_tests.rs`.

use std::time::Duration;

use super::*;
use crate::explorer::ViewMode;
use gpui::{Pixels, Point, ScrollDelta, ScrollEvent, ScrollSource, point, px};

/// A folder of 600 files in `mode`, in a window 1000 by 600 px.
fn open(cx: &mut TestAppContext, mode: ViewMode) -> (Entity<Explorer>, &mut VisualTestContext) {
    let fs = FakeFs::new();
    let files = (0..600).map(|n| file(&format!("f{n:05}.txt"), 1)).collect();
    fs.insert_dir(r"C:\l", files);
    let (view, cx) = setup(cx, fs, Arc::default(), r"C:\l");
    wait_until(cx, &view, "load", loaded(r"C:\l"));
    cx.simulate_resize(gpui::size(px(1000.), px(600.)));
    view.update(cx, |v, cx| v.pick_view_mode(mode, cx));
    kit::settle(cx);
    (view, cx)
}

fn at(cx: &mut VisualTestContext, view: &Entity<Explorer>) -> Point<Pixels> {
    view.update(cx, |v, _| v.list_scroll_for_test())
}

/// One notch of the wheel down over the list.
fn notch(cx: &mut VisualTestContext, view: &Entity<Explorer>) {
    let list = view.update(cx, |v, _| v.list_bounds_for_test());
    cx.simulate_event(ScrollEvent {
        position: list.center(),
        delta: ScrollDelta::Lines(point(0., -3.)),
        source: ScrollSource::Wheel,
        ..ScrollEvent::default()
    });
    cx.run_until_parked();
}

/// Draws a frame of a 60 Hz screen; whether one was asked for.
fn frame(cx: &mut VisualTestContext) -> bool {
    cx.executor().advance_clock(Duration::from_millis(17));
    let asked = cx.update(gpui::Window::simulate_next_frame) > 0;
    cx.run_until_parked();
    asked
}

fn frames_to_rest(cx: &mut VisualTestContext) -> usize {
    let mut frames = 0;
    while frame(cx) {
        frames += 1;
        assert!(frames < 60, "the list comes to rest");
    }
    frames
}

fn glides(cx: &mut TestAppContext, mode: ViewMode) {
    let (view, cx) = open(cx, mode);
    let start = at(cx, &view);
    notch(cx, &view);
    let jumped = at(cx, &view);
    assert_ne!(jumped, start, "{mode:?} scrolls");
    cx.simulate_keystrokes("home");
    kit::settle(cx);
    assert_eq!(at(cx, &view), start);

    cx.update(|_, cx| cx.set_smooth_wheel(true));
    frames_to_rest(cx);
    notch(cx, &view);
    assert_eq!(
        at(cx, &view),
        start,
        "{mode:?} sets off with the next frame"
    );
    frame(cx);
    let first = at(cx, &view);
    assert!(first != start && first != jumped, "{mode:?}: {first:?}");
    let frames = frames_to_rest(cx);
    assert!((3..13).contains(&frames), "{mode:?} took {frames} frames");
    assert_eq!(at(cx, &view), jumped, "{mode:?} ends where it would jump");

    // A key goes at once, and the wheel doesn't take it back.
    for _ in 0..5 {
        notch(cx, &view);
    }
    frame(cx);
    cx.simulate_keystrokes("home");
    kit::settle(cx);
    assert_eq!(at(cx, &view), start, "{mode:?}");
    frames_to_rest(cx);
    assert_eq!(at(cx, &view), start, "{mode:?} stays there");
}

#[gpui::test]
fn the_wheel_glides_in_details(cx: &mut TestAppContext) {
    glides(cx, ViewMode::Details);
}

/// Sideways, as its columns run on.
#[gpui::test]
fn the_wheel_glides_in_the_list_view(cx: &mut TestAppContext) {
    glides(cx, ViewMode::List);
}

#[gpui::test]
fn the_wheel_glides_among_icons(cx: &mut TestAppContext) {
    glides(cx, ViewMode::Icons);
}

#[gpui::test]
fn the_wheel_glides_on_the_photo_wall(cx: &mut TestAppContext) {
    glides(cx, ViewMode::Photos);
}
