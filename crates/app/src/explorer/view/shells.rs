// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! What every list of items is built from: the list that only makes the lines on screen, its
//! scrollbar, and what a row and a tile are before anything is put in them. A folder, search
//! results and the Recycle Bin differ in what their items say, not in how an item looks picked,
//! pointed at or focused, so that is only here.

use std::ops::Range;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Div, ElementId, IntoElement, Pixels, Size, Stateful, UniformList,
    UniformListScrollHandle, Window, div, prelude::*, size, uniform_list,
};

use super::super::checks::item_group;
use super::super::layout;
use crate::media::Thumbs;
use crate::scrollbar::ScrollbarDrag;
use crate::settings::Density;
use crate::theme;

/// A list of `lines` equally tall lines, of which `make` makes those on screen.
pub(crate) fn item_list(
    id: impl Into<ElementId>,
    lines: usize,
    scroll: &UniformListScrollHandle,
    make: impl Fn(Range<usize>, &mut Window, &mut App) -> Vec<AnyElement> + 'static,
) -> UniformList {
    let mut list = uniform_list(id, lines, make).track_scroll(scroll).flex_1();
    // Scrolls only along the axis of the gesture: a sideways swipe on a touchpad is back or
    // forward (#70), and without this GPUI turns it into a scroll down a list that only scrolls
    // vertically.
    list.style().restrict_scroll_to_axis = Some(true);
    list
}

/// `list` with an overlay scrollbar (drawn only when content exceeds one page).
pub(crate) fn scrolled(
    list: impl IntoElement,
    handle: &UniformListScrollHandle,
    drag: &ScrollbarDrag,
) -> Div {
    div()
        .relative()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .min_w_0()
        .child(list)
        .child(crate::scrollbar::scrollbar(
            handle.0.borrow().base_handle.clone(),
            Rc::clone(drag),
        ))
}

/// How tall a list's rows are. Split panes are half width, so outside compact density their rows
/// are tighter than the density's.
pub(crate) fn row_height(density: Density, split: bool) -> Pixels {
    match density {
        Density::Compact => theme::h_row_compact(),
        _ if split => theme::h_row_tight(),
        Density::Standard => theme::h_row(),
        Density::Comfortable => theme::h_row_comfortable(),
    }
}

/// How much of a row's height its thumbnail takes: the rest keeps it clear of the next row's.
const THUMBNAIL_SHARE: f32 = 0.85;
/// The shape of a row's place for a thumbnail, width by height: a camera's and most screens', so
/// the pictures there are the most of fill it.
const THUMBNAIL_SHAPE: f32 = 4. / 3.;

/// The place a row `row` high has for its icon: as big as the icon or, with `thumbnails` in the
/// rows (#1376), as big as the row has room for. Every row has the same, so the names line up.
pub(crate) fn icon_slot(row: Pixels, thumbnails: bool) -> Size<Pixels> {
    if !thumbnails {
        return size(theme::icon(), theme::icon());
    }
    let height = (row * THUMBNAIL_SHARE).round().max(theme::icon());
    size((height * THUMBNAIL_SHAPE).round(), height)
}

/// The thumbnails for rows with such a `slot`, on a display scaled by `scale`.
pub(crate) fn slot_thumbs(slot: Size<Pixels>, scale: f32) -> Thumbs {
    Thumbs::rows(arke_core::thumbs::source_size(f32::from(slot.width), scale))
}

/// `icon`, which is no bigger than an icon, in the middle of its row's `slot`.
pub(crate) fn in_icon_slot(slot: Size<Pixels>, icon: impl IntoElement) -> Div {
    div()
        .w(slot.width)
        .flex_none()
        .flex()
        .justify_center()
        .child(icon)
}

/// The items a page after the ones at `drawn` of a list of `len`, then those a page before,
/// nearest first: their pictures are loaded next, so scrolling either way finds them.
pub(crate) fn pages_beside(drawn: &Range<usize>, len: usize) -> impl Iterator<Item = usize> {
    let ahead = drawn.end..(drawn.end + drawn.len()).min(len);
    let back = drawn.start.saturating_sub(drawn.len())..drawn.start;
    ahead.chain(back.rev())
}

/// Whether the item the cursor is on has its ring: not when it is all that is selected (`chosen`
/// items are), which its selection background says already.
pub(crate) const fn has_ring(at_cursor: bool, selected: bool, chosen: usize) -> bool {
    at_cursor && !(selected && chosen <= 1)
}

/// `row`, the list's row `ix`, over its `wash` ([`super::cells::row_wash`]): what is put in it
/// lies side by side in the middle of its height.
pub(crate) fn row_shell(row: Stateful<Div>, ix: usize, height: Pixels, wash: Div) -> Stateful<Div> {
    row.group(item_group(ix))
        .relative()
        .h(height)
        .flex()
        .items_center()
        .gap(layout::col_gap())
        .child(wash)
}

/// `tile`, the list's tile `ix`, with the selection background, cursor ring and hover wash drawn
/// on the tile itself: what is put in it lies one under the other.
pub(crate) fn tile_shell(
    tile: Stateful<Div>,
    ix: usize,
    (width, height): (Pixels, Pixels),
    selected: bool,
    ring: bool,
    focused: bool,
) -> Stateful<Div> {
    tile.group(item_group(ix))
        .relative()
        .w(width)
        .h(height)
        .flex_none()
        .flex()
        .flex_col()
        .items_center()
        .pt(theme::s_4())
        .px(theme::s_4())
        .gap(theme::s_4())
        .rounded(theme::r_8())
        .border_1()
        .border_color(if ring && focused {
            theme::signal_line()
        } else {
            theme::clear()
        })
        .when(selected, |d| d.bg(theme::list_selection(focused)))
        .when(!selected, |d| d.hover(|s| s.bg(theme::wash())))
}

/// Where a tile has its icon or picture, `side` wide.
pub(crate) fn tile_visual(ix: usize, side: Pixels) -> Div {
    div()
        .debug_selector(move || format!("tile-visual-{ix}"))
        .relative()
        .size(side)
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
}

/// Where a tile has its name: in the middle, on two lines at most.
pub(crate) fn tile_name() -> Div {
    div()
        .w_full()
        .text_center()
        .line_clamp(2)
        // Two lines can't fit (long name with no break points): ellipsize the second line
        // rather than clipping the sides.
        .text_ellipsis()
        .text_size(theme::fs_12())
}

/// A line of `tiles`, the first `left` from the list's edge and `gap` between two of them
/// ([`super::list::grid_columns`]).
pub(crate) fn tile_line(left: Pixels, gap: Pixels, tiles: Vec<AnyElement>) -> AnyElement {
    div()
        .flex()
        .pl(left)
        .gap(gap)
        .children(tiles)
        .into_any_element()
}
