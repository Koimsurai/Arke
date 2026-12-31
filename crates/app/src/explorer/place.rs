// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! Where a list is scrolled to, told by the item at its top ([`ScrollAnchor`]), and going back to it.
//!
//! - Back, Forward and going up to a folder this tab came through show its list where it was left
//!   (#3409), in every view. Every step of the history keeps its own place ([`LeftAt`]), noted when
//!   the folder is asked to be left: what is on screen until the next one is listed may already be
//!   drawn in that one's view.
//! - The place is found again by name, so what came or went before it doesn't matter, nor that the
//!   list is now drawn in another view or size. When the item is gone, the folder we came from goes
//!   to the middle, as it does in a folder this tab hasn't been in.
//! - The list is put there before it is first drawn: it never shows its start first. A folder that
//!   is listed in parts isn't shown before the part with what was on screen is in
//!   ([`Explorer::holds_back`]), and while the order still changes (the rest coming in, folder
//!   sizes, the shapes of pictures) the list is put there again before each draw. Whatever else
//!   scrolls the list, or picks an item, ends that.
//! - The tree keeps its rows in place by the same anchors (`tree.rs`).

use std::sync::Arc;

use arke_core::{Entry, LeftAt, Location, NavKind, ScrollAnchor};
use gpui::{Pixels, Point, ScrollHandle, ScrollStrategy, Window, point, px};

use super::events::child_toward;
use super::groups::{ListOf, TILE_SLOTS};
use super::{Explorer, PendingNav};

/// How a view that lays its items out itself (List, Photos) scrolls to one.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Reach {
    /// Into view.
    By(ScrollStrategy),
    /// The top of the list goes this many of the item's lines past its start ([`ScrollAnchor`]).
    Past(f32),
}

/// A folder just opened whose list goes back to where it was left.
pub(super) struct Arriving {
    place: LeftAt,
    /// Going up: only while the folder we came from is on screen there. It is where that folder
    /// was opened from, unless the tab got into it another way since.
    shows_cursor: bool,
    /// Where the place is in the list it was last looked for in.
    found: Option<(ListOf, Found)>,
    /// The scroll the list was put at when last drawn. `None`: it wasn't yet.
    put: Option<Point<Pixels>>,
}

#[derive(Clone, Copy, Debug)]
enum Found {
    /// The list was at its start.
    Start,
    Item(usize, f32),
    /// Not in the list, or not to be gone to.
    No,
}

impl Arriving {
    pub(super) const fn new(place: LeftAt, shows_cursor: bool) -> Self {
        Self {
            place,
            shows_cursor,
            found: None,
            put: None,
        }
    }

    /// The list is drawn another way from here on: it is still to be put in its place there.
    pub(super) const fn anew(&mut self) {
        self.put = None;
    }

    /// Where the place is in `list`, whose item `cursor` is the folder we came from.
    fn find(&mut self, list: &Arc<Vec<Entry>>, cursor: Option<usize>) -> Found {
        if let Some((of, found)) = &self.found
            && of.is(list)
        {
            return *found;
        }
        let at = |name: &Arc<str>| list.iter().position(|e| e.name == *name);
        let top = match &self.place.top {
            None => Some((0, Found::Start)),
            Some(top) => at(&top.name).map(|ix| (ix, Found::Item(ix, top.past))),
        };
        let found = top.map_or(Found::No, |(first, found)| {
            let shown = !self.shows_cursor
                || cursor
                    .is_some_and(|c| first <= c && at(&self.place.last).is_some_and(|l| c <= l));
            if shown { found } else { Found::No }
        });
        self.found = Some((ListOf::new(list), found));
        found
    }
}

/// Whether the list `handle` scrolls is no longer at `put`, where it was put when last drawn.
/// Drawing it brings it back to its end when that is less far.
fn scrolled_since(handle: &ScrollHandle, put: Point<Pixels>) -> bool {
    // The offset comes back from the draw rounded.
    let same = |a: Pixels, b: Pixels| (a - b).abs() <= px(0.5);
    let (now, max) = (handle.offset(), handle.max_offset());
    let there =
        |now: Pixels, put: Pixels, max: Pixels| same(now, put) || (put < now && same(now, -max));
    handle.is_gliding() || !there(now.x, put.x, max.x) || !there(now.y, put.y, max.y)
}

impl Explorer {
    // ───────────────────────── Where the list is ─────────────────────────

    /// What of the folder's list is on screen, to go back to; `None` when the folder isn't what is
    /// on screen, or only some of it is listed (a filter).
    pub(super) fn left_at(&self) -> Option<LeftAt> {
        if self.page.is_some() || self.search.mode || self.is_filtering() || self.model.is_none() {
            return None;
        }
        let handle = self.scroll.0.borrow().base_handle.clone();
        // Left again before the list got to where it was going.
        if let Some(arriving) = &self.arriving
            && arriving.put.is_none_or(|put| !scrolled_since(&handle, put))
        {
            return Some(arriving.place.clone());
        }
        let list = self.view()?;
        let offset = handle.offset();
        let at_start = if self.flow_active() {
            offset.x >= px(0.)
        } else {
            offset.y >= px(0.)
        };
        let top = if at_start {
            None
        } else {
            Some(self.anchor_of(self.top_item()?)?)
        };
        let bottom = self.last_item_shown()?.min(list.len().checked_sub(1)?);
        Some(LeftAt {
            top,
            last: Arc::clone(&list.get(bottom)?.name),
        })
    }

    /// Item `ix` of the folder's list, and how far past it the list is scrolled.
    pub(super) fn anchor_of(&self, ix: usize) -> Option<ScrollAnchor> {
        let past = if let Some(laid) = self.photos_active().then(|| self.photo_laid()) {
            let laid = laid?;
            let cell = laid.wall.cells.get(ix)?;
            (self.photo_scroll_top() - cell.y) / cell.h
        } else if self.flow_active() {
            let flow = self.list_flow.laid()?;
            let col = flow.column_of(ix);
            (self.flow_scroll() - flow.column_left(col)) / flow.pitch(col)
        } else {
            (self.lines_scrolled()? - self.row_at(ix) as f32) / self.lines_of_an_item()
        };
        past.is_finite().then_some(ScrollAnchor {
            name: Arc::clone(&self.view()?.get(ix)?.name),
            past,
        })
    }

    /// The first item on screen in the folder's list. A header isn't one: the first under it.
    pub(super) fn top_item(&self) -> Option<usize> {
        if self.photos_active() {
            return self.photo_laid()?.wall.first_at(self.photo_scroll_top());
        }
        if self.flow_active() {
            let flow = self.list_flow.laid()?;
            return Some(flow.column_at(self.flow_scroll()) * flow.rows);
        }
        // Not negative, and a count of lines.
        self.first_item_from(self.lines_scrolled()?.floor().max(0.) as usize)
    }

    /// The last item on screen in the folder's list, or one after it when the list ends there.
    fn last_item_shown(&self) -> Option<usize> {
        let area = self.list_bounds.get().size;
        if self.photos_active() {
            let laid = self.photo_laid()?;
            let top = self.photo_scroll_top();
            let shown = laid.wall.visible(top, top + self.photo_view_height(&laid));
            return shown.last().copied();
        }
        if self.flow_active() {
            let flow = self.list_flow.laid()?;
            let col = flow.column_at(self.flow_scroll() + flow.view.width);
            return Some(((col + 1) * flow.rows).saturating_sub(1));
        }
        let line = self.laid_out_line_height();
        let end = self.lines_scrolled()? + area.height / line;
        // Not negative, and a count of lines.
        self.last_item_before((end.ceil().max(1.) as usize).min(self.list_lines()))
    }

    /// How many lines the folder's list, one that goes down in lines, is scrolled.
    fn lines_scrolled(&self) -> Option<f32> {
        let line = self.laid_out_line_height();
        let top = -self.scroll.0.borrow().base_handle.offset().y;
        (line > px(0.)).then(|| top / line)
    }

    /// How far the folder's list is scrolled in the List view.
    fn flow_scroll(&self) -> Pixels {
        -self.scroll.0.borrow().base_handle.offset().x
    }

    /// How many of the lines the list scrolls by an item is high.
    fn lines_of_an_item(&self) -> f32 {
        if self.grid_groups().is_some() {
            TILE_SLOTS as f32
        } else {
            1.
        }
    }

    /// The first item in line `line` of the list, or below it.
    pub(super) fn first_item_from(&self, line: usize) -> Option<usize> {
        if !self.grid_active() {
            return (line..self.list_lines()).find_map(|row| self.item_at_row(row));
        }
        match self.grid_groups() {
            Some(slots) => slots
                .rows_in_slots(line, usize::MAX)
                .next()
                .map(|items| items.start),
            None => Some(line * self.measured.grid_cols.max(1)),
        }
    }

    /// The last item in the lines before line `end`.
    fn last_item_before(&self, end: usize) -> Option<usize> {
        if !self.grid_active() {
            return (0..end).rev().find_map(|row| self.item_at_row(row));
        }
        match self.grid_groups() {
            Some(slots) => slots
                .rows_in_slots(0, end.saturating_sub(1))
                .last()
                .map(|items| items.end.saturating_sub(1)),
            None => (end * self.measured.grid_cols.max(1)).checked_sub(1),
        }
    }

    /// The lines of the list, one that goes down in lines.
    fn list_lines(&self) -> usize {
        let len = self.list_len();
        if !self.grid_active() {
            return self.display_len(len);
        }
        self.grid_groups().map_or_else(
            || len.div_ceil(self.measured.grid_cols.max(1)),
            |slots| slots.slots.len(),
        )
    }

    /// Where the list, one that goes down in lines of `line`, is scrolled so its top is `past`
    /// lines past item `ix`. (Drawing the list keeps it from going past its end.)
    pub(super) fn scroll_past(&self, ix: usize, past: f32, line: Pixels) -> Pixels {
        let lines = self.row_at(ix) as f32 + past * self.lines_of_an_item();
        (line * lines).max(px(0.))
    }

    // ───────────────────────── Going back to it ─────────────────────────

    /// Where the list of `path`, which `pending` opens, goes back to; `None` when it wasn't left on
    /// the way here, or is opened to show an item.
    pub(super) fn place_to_return(
        &self,
        pending: &PendingNav,
        path: &std::path::Path,
    ) -> Option<&LeftAt> {
        // Up asks for the folder it leaves by name, which it goes back to like the others.
        let came_from = self.came_up_from(path);
        let shows_item = pending.select.iter().any(|n| Some(n) != came_from.as_ref());
        // Opened anew (the sidebar, the path bar), a folder starts at its top.
        let opened = pending.kind == NavKind::New && came_from.is_none();
        if pending.fresh || shows_item || opened {
            return None;
        }
        let to = Location::Folder(path.to_path_buf());
        self.history.left_at(pending.kind, &to)
    }

    /// The item in `path` on the way to the folder shown: what going there from here selects. Not
    /// from a page (Home): the folder under it was not entered from. A click in a column of the
    /// column view leaves the folder clicked the one picked.
    pub(super) fn came_up_from(&self, path: &std::path::Path) -> Option<Arc<str>> {
        if self.page.is_some() || self.has_level_pick() {
            return None;
        }
        child_toward(path, self.current_path()?)
    }

    /// Whether `entries`, all of `path` that is listed yet, is too little to show: the list goes
    /// back to a place that isn't in, and would show its start and then jump. The folder on screen
    /// stays meanwhile, as while nothing is listed.
    pub(super) fn holds_back(
        &self,
        pending: &PendingNav,
        path: &std::path::Path,
        entries: &[Entry],
    ) -> bool {
        let Some(LeftAt {
            top: Some(top),
            last,
        }) = self.place_to_return(pending, path)
        else {
            return false;
        };
        let in_yet = |name: &Arc<str>| entries.iter().any(|e| e.name == *name);
        !in_yet(&top.name) || !in_yet(last)
    }

    /// Before the list is laid out: one that goes back to where it was left is put there. `window`
    /// tells how its lines are rounded, which they are laid out with.
    pub(super) fn arrive(&mut self, window: &Window) {
        let Some(mut arriving) = self.arriving.take() else {
            return;
        };
        let handle = self.scroll.0.borrow().base_handle.clone();
        let ours = |put| !scrolled_since(&handle, put) && !self.asked_elsewhere();
        if self.search.mode || self.is_filtering() || !arriving.put.is_none_or(ours) {
            return;
        }
        let Some(list) = self.view() else {
            self.arriving = Some(arriving);
            return;
        };
        let found = arriving.find(&list, self.cursor);
        if arriving.put.is_none() && !matches!(found, Found::No) {
            // The folder we came from may be listed later: it isn't scrolled to then.
            self.scroll_to_cursor = None;
        }
        match found {
            Found::No if self.wholly_listed() => {
                // The folder we came from is in the middle: it stays there while the order changes.
                if arriving.put.is_none() {
                    self.arrival_focus = self.selection.cursor_name().cloned();
                }
                return;
            }
            Found::No => {}
            Found::Start => self.put_at(None, &handle, window),
            Found::Item(ix, past) => self.put_at(Some((ix, past)), &handle, window),
        }
        self.arriving = Some(arriving);
    }

    /// Scrolls the list to `at` (an item, and how far past it), or its start.
    fn put_at(&self, at: Option<(usize, f32)>, handle: &ScrollHandle, window: &Window) {
        self.scroll.0.borrow_mut().deferred_scroll_to_item = None;
        let (ix, reach) = at.map_or((0, Reach::By(ScrollStrategy::Top)), |(ix, past)| {
            (ix, Reach::Past(past))
        });
        if self.photos_active() {
            self.photo_reach(ix, reach);
        } else if self.flow_active() {
            self.list_flow.reveal.set(Some((ix, reach)));
        } else {
            // As the list lays it out now; how it was drawn last may be of another folder's view.
            let line = window.pixel_snap(self.line_height());
            let top = at.map_or(px(0.), |(ix, past)| self.scroll_past(ix, past, line));
            handle.set_offset(point(handle.offset().x, -top));
        }
    }

    /// Something else asked for an item to be scrolled to since the list was put in its place.
    fn asked_elsewhere(&self) -> bool {
        self.scroll.0.borrow().deferred_scroll_to_item.is_some()
            || matches!(self.list_flow.reveal.get(), Some((_, Reach::By(_))))
            || self.photo_scroll_waits()
    }

    /// Once the list is laid out where [`Self::arrive`] put it: that is where it is from now on,
    /// unless its items may still change places.
    pub(super) fn arrived(&mut self) {
        // The pictures' shapes come in as they are read and drawn.
        let done = self.wholly_listed() && self.order_settled() && !self.photos_active();
        let handle = self.scroll.0.borrow().base_handle.clone();
        let Some(arriving) = &mut self.arriving else {
            return;
        };
        if matches!(&arriving.found, Some((_, Found::No)) | None) {
            return;
        }
        if done {
            self.arriving = None;
        } else {
            arriving.put = Some(handle.offset());
        }
    }

    /// The folder is listed, all of it as it is now.
    fn wholly_listed(&self) -> bool {
        !self.showing_cached && self.model.as_ref().is_some_and(|model| model.complete)
    }
}
