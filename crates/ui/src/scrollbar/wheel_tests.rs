// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! A notch of the mouse wheel glides (#826, `App::set_smooth_wheel`): how it moves, what ends it,
//! and what doesn't glide.

use std::rc::Rc;
use std::time::Duration;

use gpui::{
    InteractiveElement as _, IntoElement as _, Modifiers, MouseButton, ParentElement as _, Pixels,
    Point, ScrollDelta, ScrollEvent, ScrollHandle, ScrollSource, StatefulInteractiveElement as _,
    Styled as _, TestAppContext, VisualTestContext, Window, div, point, px,
};

use super::{ScrollbarDrag, nested, scrollbar};
use crate::components::testing::{open, redraw};

/// How long the page is, and how much of it is seen.
const LONG: f32 = 5000.;
const SEEN: f32 = 400.;
/// A frame of a 60 Hz screen.
const FRAME: Duration = Duration::from_micros(16_667);

/// A page that scrolls with an area in it that does too, over its first 100 pixels.
struct Page {
    outer: ScrollHandle,
    inner: ScrollHandle,
}

impl Page {
    fn open(cx: &mut TestAppContext) -> (Self, &mut VisualTestContext) {
        let (outer, inner) = (ScrollHandle::new(), ScrollHandle::new());
        let (page, area) = (outer.clone(), inner.clone());
        let (bar, inner_bar) = (ScrollbarDrag::default(), ScrollbarDrag::default());
        let cx = open(cx, move || {
            let area = nested(
                div()
                    .id("inner")
                    .h(px(100.))
                    .overflow_y_scroll()
                    .track_scroll(&area)
                    .child(div().h(px(300.))),
                &area,
                Rc::clone(&inner_bar),
            );
            let content = div()
                .id("outer")
                .size_full()
                .overflow_y_scroll()
                .track_scroll(&page)
                .child(area)
                .child(div().h(px(LONG - 100.)));
            div()
                .relative()
                .w(px(300.))
                .h(px(SEEN))
                .child(content)
                .child(scrollbar(page.clone(), Rc::clone(&bar)))
                .into_any_element()
        });
        cx.update(|_, cx| cx.set_smooth_wheel(true));
        (Self { outer, inner }, cx)
    }

    /// How far down the page is scrolled.
    fn at(&self) -> f32 {
        f32::from(-self.outer.offset().y)
    }

    /// Where the page is after each frame until none is asked for, a frame `apart` from the next.
    fn glide(&self, cx: &mut VisualTestContext, apart: Duration) -> Vec<f32> {
        let mut passed = Vec::new();
        while frame(cx, apart) {
            passed.push(self.at());
            assert!(passed.len() < 200, "never still: {passed:?}");
        }
        assert!(!self.outer.is_gliding());
        passed
    }
}

/// Lets `after` pass and draws the next frame; whether one was asked for.
fn frame(cx: &mut VisualTestContext, after: Duration) -> bool {
    cx.executor().advance_clock(after);
    let asked = cx.update(Window::simulate_next_frame) > 0;
    cx.run_until_parked();
    asked
}

/// Over the page, below the area in it.
fn below() -> Point<Pixels> {
    point(px(100.), px(300.))
}

fn turn(
    cx: &mut VisualTestContext,
    position: Point<Pixels>,
    delta: ScrollDelta,
    from: ScrollSource,
) {
    cx.simulate_event(ScrollEvent {
        position,
        delta,
        source: from,
        ..ScrollEvent::default()
    });
    cx.run_until_parked();
}

/// `notches` of the wheel down over the page at once, three lines each.
fn notch(cx: &mut VisualTestContext, notches: f32) {
    let lines = ScrollDelta::Lines(point(0., -3. * notches));
    turn(cx, below(), lines, ScrollSource::Wheel);
}

/// How far a notch scrolls: where it jumps to without gliding.
fn one_notch(page: &Page, cx: &mut VisualTestContext) -> f32 {
    cx.update(|_, cx| cx.set_smooth_wheel(false));
    notch(cx, 1.);
    let one = page.at();
    assert!(one > 20., "{one}");
    assert!(!frame(cx, FRAME), "a jump asks for no frames");
    page.outer.set_offset(Point::default());
    redraw(cx);
    cx.update(|_, cx| cx.set_smooth_wheel(true));
    one
}

#[gpui::test]
fn a_notch_glides_to_where_it_would_jump(cx: &mut TestAppContext) {
    let (page, cx) = Page::open(cx);
    let one = one_notch(&page, cx);
    notch(cx, 1.);
    let passed = page.glide(cx, FRAME);
    assert_eq!(passed.last(), Some(&one), "{passed:?}");
    assert!(passed[0] > one * 0.2, "seen in the first frame: {passed:?}");
    assert!(passed.windows(2).all(|two| two[0] <= two[1]), "{passed:?}");
    assert!(
        passed.len() < 13,
        "over within a fifth of a second: {passed:?}"
    );
    assert!(!frame(cx, FRAME), "still, it asks for no more frames");

    // A frame right after the notch shows it too: it is no later to be seen than a jump.
    notch(cx, 1.);
    frame(cx, Duration::ZERO);
    assert!(page.at() > one * 1.2, "{} of {one}", page.at());
}

#[gpui::test]
fn a_faster_screen_only_draws_it_more_often(cx: &mut TestAppContext) {
    let (page, cx) = Page::open(cx);
    let mut after = |frames: u32| {
        notch(cx, 10.);
        for _ in 0..frames {
            frame(cx, Duration::from_millis(48) / frames);
        }
        let at = page.at();
        page.glide(cx, FRAME);
        page.outer.set_offset(Point::default());
        redraw(cx);
        at
    };
    let (slow, fast) = (after(3), after(12));
    assert!((slow - fast).abs() <= 1., "{slow} and {fast}");
}

#[gpui::test]
fn notches_in_a_row_add_up(cx: &mut TestAppContext) {
    let (page, cx) = Page::open(cx);
    let one = one_notch(&page, cx);
    let mut steps = Vec::new();
    for _ in 0..5 {
        notch(cx, 1.);
        let before = page.at();
        frame(cx, FRAME);
        steps.push(page.at() - before);
    }
    assert!(steps[4] > steps[0], "faster and faster: {steps:?}");
    let passed = page.glide(cx, FRAME);
    assert_eq!(passed.last(), Some(&(one * 5.)), "{passed:?}");
    assert!(
        passed.iter().all(|at| *at <= one * 5.),
        "never past the end"
    );
}

#[gpui::test]
fn the_other_way_it_turns_from_where_it_is_seen(cx: &mut TestAppContext) {
    let (page, cx) = Page::open(cx);
    let one = one_notch(&page, cx);
    notch(cx, 10.);
    frame(cx, FRAME);
    frame(cx, FRAME);
    let seen = page.at();
    notch(cx, -1.);
    let passed = page.glide(cx, FRAME);
    assert!(passed[0] < seen, "at once: {seen} then {passed:?}");
    assert_eq!(passed.last(), Some(&(seen - one)));
}

#[gpui::test]
fn it_ends_at_the_end_of_the_page(cx: &mut TestAppContext) {
    let (page, cx) = Page::open(cx);
    notch(cx, 1000.);
    assert_eq!(page.glide(cx, FRAME).last(), Some(&(LONG - SEEN)));
    notch(cx, 1.);
    assert!(!frame(cx, FRAME), "at the end there is nothing to draw");
    // Back at once, not after what the wheel turned past the end.
    notch(cx, -1.);
    frame(cx, FRAME);
    assert!(page.at() < LONG - SEEN);
}

#[gpui::test]
fn touchpads_and_smooth_wheels_scroll_at_once(cx: &mut TestAppContext) {
    let (page, cx) = Page::open(cx);
    let moved = point(px(0.), px(-37.));
    turn(
        cx,
        below(),
        ScrollDelta::Pixels(moved),
        ScrollSource::Pointer,
    );
    assert_eq!(page.at(), 37.);
    turn(cx, below(), ScrollDelta::Pixels(moved), ScrollSource::Touch);
    assert_eq!(page.at(), 74.);
    assert!(!frame(cx, FRAME));
    // One that comes while the wheel glides takes over from where it is.
    notch(cx, 10.);
    frame(cx, FRAME);
    let seen = page.at();
    turn(
        cx,
        below(),
        ScrollDelta::Pixels(moved),
        ScrollSource::Pointer,
    );
    assert_eq!(page.at(), seen + 37.);
    page.glide(cx, FRAME);
    assert_eq!(page.at(), seen + 37.);

    assert_eq!(ScrollSource::of_notches(0., -1.), ScrollSource::Wheel);
    assert_eq!(ScrollSource::of_notches(2., 0.), ScrollSource::Wheel);
    assert_eq!(ScrollSource::of_notches(0., 0.25), ScrollSource::Pointer);
}

#[gpui::test]
fn the_scrollbar_ends_it(cx: &mut TestAppContext) {
    let (page, cx) = Page::open(cx);
    notch(cx, 10.);
    frame(cx, FRAME);
    let seen = page.at();
    // On the track, below the thumb: a page on.
    let track = point(px(297.), px(SEEN - 10.));
    cx.simulate_mouse_down(track, MouseButton::Left, Modifiers::none());
    assert_eq!(page.at(), seen + SEEN, "at once");
    page.glide(cx, FRAME);
    assert_eq!(page.at(), seen + SEEN, "and it stays there");
}

/// Something above what is on screen changes its length: that stays put, and the wheel goes on.
#[gpui::test]
fn it_goes_on_from_where_the_page_is_moved_to(cx: &mut TestAppContext) {
    let (page, cx) = Page::open(cx);
    let one = one_notch(&page, cx);
    notch(cx, 5.);
    frame(cx, FRAME);
    let offset = page.outer.offset();
    page.outer
        .correct_offset(point(offset.x, offset.y - px(200.)));
    assert!(page.outer.is_gliding());
    page.glide(cx, FRAME);
    assert_eq!(page.at(), one * 5. + 200.);
}

/// An area in the page scrolls first; the page moves once that is at its end.
#[gpui::test]
fn the_inner_area_scrolls_first(cx: &mut TestAppContext) {
    let (page, cx) = Page::open(cx);
    let over = point(px(100.), px(50.));
    let down = ScrollDelta::Lines(point(0., -3.));
    let mut notches = 0;
    while page.inner.offset().y > -page.inner.max_offset().y {
        turn(cx, over, down, ScrollSource::Wheel);
        frame(cx, FRAME);
        assert_eq!(page.at(), 0., "the page waits");
        notches += 1;
        assert!(notches < 50, "the area never gets to its end");
    }
    page.glide(cx, FRAME);
    assert_eq!(page.at(), 0.);
    turn(cx, over, down, ScrollSource::Wheel);
    page.glide(cx, FRAME);
    assert!(page.at() > 0., "then the page moves");
}
