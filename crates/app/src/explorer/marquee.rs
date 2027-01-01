// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! Marquee selection: drag from empty list space (below or right of the rows, gaps in the grid) to
//! select everything inside the box, in a folder's list or in search results. With Ctrl the
//! selection from before the drag is kept and the box flips what it reaches, selecting unselected
//! items and unselecting selected ones (#1950); dragging past the edge auto-scrolls.
//! Pressing on an item still starts a file drag, like Explorer. In the Details view, the column
//! view's current column and the List view the blank space of a row that isn't selected counts as
//! empty space, as in File Explorer (#917): only its icon and the text of its cells drag the item.
//! A selected row drags from anywhere on it (#973). The List view scrolls sideways, so a box
//! dragged past its left or right edge scrolls it that way.
//!
//! A finger moving the way the list scrolls scrolls it. Any other way it is a press there, as in
//! File Explorer (#2409): on a selected item it drags what is selected, anywhere else, an item
//! that isn't selected included, it draws a marquee.
//!
//! The box itself is the same over every list of items ([`drawn`]); here is what a tab's list
//! tells it. The start point is kept in content coordinates (window minus scroll) so the box grows
//! while scrolling. Drag events are registered with the window during paint so they arrive outside
//! the list.

use std::sync::Arc;

use gpui::{
    Axis, Bounds, Context, MouseButton, MouseDownEvent, Pixels, Point, Window, point, prelude::*,
    px,
};

use super::{Explorer, ViewMode, layout};
use crate::prefs::Col;
use crate::press_guard::is_double_click;
use crate::theme;

mod drawn;

pub(crate) use drawn::{
    Ground, ListBounds, Marquee, MarqueeList, Tiles, beside_text, drawn_height, lines_between,
    lines_on_screen, select_hits,
};

impl MarqueeList for Explorer {
    type Row = usize;

    fn marquee(&self) -> Option<&Marquee<usize>> {
        self.marquee.as_ref()
    }

    fn marquee_mut(&mut self) -> &mut Option<Marquee<usize>> {
        &mut self.marquee
    }

    fn list_bounds(&self) -> &ListBounds {
        &self.list_bounds
    }

    fn ground(&self) -> Ground {
        Ground {
            bounds: self.list_bounds.get(),
            rows: self.marquee_origin(),
            scroll: self.list_scroll().0.borrow().base_handle.clone(),
            strip: self.strip_back(),
            sideways: self.flow_active(),
        }
    }

    fn select_in_area(&mut self, area: Bounds<Pixels>, base: Vec<Arc<str>>, toggle: bool) {
        let Some(rows) = self.list_rows() else {
            return;
        };
        let len = rows.len();
        let hits = if self.photos_active() {
            self.photo_marquee(area)
        } else if self.flow_active() {
            self.flow_marquee(area, len)
        } else if self.grid_active() {
            self.marquee_tiles(area, len)
        } else {
            // Rows include headers when grouped, and "Similar results": map to items without them.
            self.marquee_rows(area, len, |row| self.item_at_row(row))
        };
        if !hits.is_empty() {
            self.similar.unfocus();
        }
        let mut cursor = self.current_cursor();
        select_hits(self.chosen_mut(), &rows, &mut cursor, &hits, base, toggle);
        self.set_current_cursor(cursor);
    }

    fn drew_from_row(&mut self) {
        self.press.after_marquee = true;
        self.press.on_release = None;
        self.press.rename = None;
    }

    fn takes_finger(&self, start: Point<Pixels>, axis: Axis, cx: &Context<Self>) -> bool {
        // The levels above the column view's current column have no marquee.
        let above = self.columns_active() && start.x < self.marquee_origin().x;
        self.marquee_allowed()
            && !above
            && super::tagging::carried(cx).is_none()
            && !self.finger_scrolls(axis)
    }
}

impl Explorer {
    fn scroll_offset(&self) -> Point<Pixels> {
        self.list_scroll().0.borrow().base_handle.offset()
    }

    /// Marquee works in the plain list or grid, in search results and in the column view's
    /// current column.
    fn marquee_allowed(&self) -> bool {
        self.model.is_some() && self.renaming.is_none()
    }

    /// Where the rows start: the list's corner, and in the column view the current column's (right
    /// of the levels', under its top padding).
    fn marquee_origin(&self) -> Point<Pixels> {
        let origin = self.list_bounds.get().origin;
        if self.columns_active() {
            origin + point(self.current_column_left(), theme::s_4())
        } else {
            origin
        }
    }

    /// A button drawn over the list's empty space (Retry on the error page, the buttons of an empty
    /// state): its press is its own, not one on empty space. It starts no marquee and, with
    /// "double-click empty space to go up" on, a quick second press on it is not a double click
    /// there (#1675).
    pub(super) fn own_press(
        button: gpui::Stateful<gpui::Div>,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        button.on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _: &MouseDownEvent, _, _| this.press.row = true),
        )
    }

    /// Left press on the list. Items handle their own presses; empty space starts a marquee.
    pub(super) fn on_list_left_down(&mut self, event: &MouseDownEvent, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.press.row) || !self.marquee_allowed() {
            return;
        }
        // While a tag is stuck on items, a press beside them is a miss.
        if super::tagging::carried(cx).is_some() {
            return;
        }
        // Presses in the levels above are not the current column's: no marquee, nothing cleared.
        if self.columns_active() && event.position.x < self.marquee_origin().x {
            return;
        }
        let additive = event.modifiers.control;
        if self.press_beside_items(additive) {
            self.set_current_cursor(None);
        }
        let base = self.selected_names();
        self.start_marquee(event.position, base, additive, None);
        cx.notify();
    }

    /// A press of either button on empty space clears the selection, like Explorer, unless it is
    /// to be added to. Whether it did: before there are results nothing is the user's choice yet.
    pub(super) fn press_beside_items(&mut self, additive: bool) -> bool {
        if self.search.mode {
            let Some(rows) = self.list_rows() else {
                return false;
            };
            self.adopt_implicit(&rows);
        } else {
            self.drop_level_pick();
        }
        if additive {
            return false;
        }
        self.chosen_mut().clear();
        true
    }

    /// A left press on item `ix`'s row (`on_name`: on its name). When it lands on the row's blank
    /// space, returns the selection a marquee drawn from there starts from, as one from empty
    /// space does: the selection before the press with Ctrl, nothing without. The press has
    /// already selected the row then, as a click does; the box replaces that. `None`: the press
    /// is on the item (its icon or a text) or the item was selected already, and may drag it.
    /// A finger that swiped (#2409) draws one from anywhere on an item that isn't selected.
    pub(super) fn blank_press_base(
        &self,
        ix: usize,
        on_name: bool,
        event: &MouseDownEvent,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<Vec<Arc<str>>> {
        let blank = || {
            crate::touch_hold::swiped(cx)
                || self.press_on_blank(ix, on_name, event.position, window)
        };
        if self.item_selected(ix)
            || is_double_click(event.click_count)
            || !self.marquee_allowed()
            || !blank()
        {
            return None;
        }
        Some(if event.modifiers.control {
            self.selected_names()
        } else {
            Vec::new()
        })
    }

    /// Whether item `ix`'s row drags its item: not while a marquee started from its blank space.
    pub(super) fn row_drags(&self, ix: usize) -> bool {
        self.marquee.as_ref().is_none_or(|m| !m.is_from(&ix))
    }

    /// Whether a left press at `position` on item `ix`'s row lands on the row's blank space rather
    /// than on the item's icon or the text of one of its cells, in the Details view or the column
    /// view's current column (`on_name`: it landed on the name, whose own handler tells). Measured
    /// only now, at the press, and only the cell under the pointer: drawing the rows costs
    /// nothing more. A text cut off with an ellipsis covers its cell.
    fn press_on_blank(
        &self,
        ix: usize,
        on_name: bool,
        position: Point<Pixels>,
        window: &Window,
    ) -> bool {
        let columns = self.columns_active();
        // Results in Details are carried off by any part of their row.
        let details = self.view_mode == ViewMode::Details && !self.search.mode;
        let flow = self.list_flow.laid().filter(|_| self.flow_active());
        if on_name || !(columns || details || flow.is_some()) {
            return false;
        }
        let Some(rows) = self.list_rows() else {
            return false;
        };
        let Some(entry) = rows.get(ix) else {
            return false;
        };
        // Rows start after the list's left inset, moved by its sideways scroll; their content
        // after the row's padding, which is blank. In the List view each column's rows start
        // their own cell; the gap between two columns is blank.
        let in_list = position.x - self.marquee_origin().x - self.scroll_offset().x;
        let row_x = match flow {
            Some(flow) => match flow.in_cell(in_list) {
                Some(x) => x,
                None => return true,
            },
            None => in_list - theme::list_inset(),
        };
        let x = row_x - layout::row_pad_l();
        if x < px(0.) {
            return true;
        }
        // Before the name: the checkbox and the tree's chevron take their own presses; the
        // tree's indent and a file's empty chevron slot are blank. The icon and the gap after it,
        // up to the name, are the item's.
        let depth = self.tree_active().then(|| self.tree_row(ix).depth);
        let lead = self.name_lead(depth);
        if x < lead {
            return x < lead - layout::col_gap() - self.icon_slot().width;
        }
        // Past the lead the Name column is blank but for the name, which told already. The
        // column view's rows have nothing else to drag by (the folder arrow is a sign, not text).
        let Some(cols) = self.measured.cols.filter(|_| details) else {
            return true;
        };
        let text_w = |text: &str, size: Pixels| {
            super::details::text_width(window, text, size, gpui::FontWeight::NORMAL)
        };
        let cells = self
            .detail_columns()
            .map(|col| (col, self.col_width(col), col == Col::Size));
        beside_text(x - cols.name, layout::col_gap(), cells, |col| {
            self.cell_text_width(col, entry, &text_w)
        })
    }

    /// Tiles the box (`area`, list content coordinates) reaches into, of `len` items.
    fn marquee_tiles(&self, mut area: Bounds<Pixels>, len: usize) -> Vec<usize> {
        // The first line starts under the grid's top padding.
        area.origin.y -= theme::s_4();
        let tile = self.tile();
        let groups = self.grid_groups();
        let tiles = Tiles {
            across: self.measured.grid_cols,
            left: self.measured.grid_left,
            width: tile.w,
            gap: self.measured.grid_gap,
            line: self.laid_out_line_height(),
        };
        let Some(groups) = groups else {
            return tiles.hits(area, len);
        };
        // Grouped grid works per cell: find the cell rows that overlap the box.
        let slots = lines_between(area.top(), area.bottom(), tiles.line);
        if slots.is_empty() {
            return Vec::new();
        }
        let columns = tiles.columns(area.left(), area.right());
        groups
            .rows_in_slots(slots.start, slots.end - 1)
            .flat_map(|range| {
                let hit = columns.clone().map(move |column| range.start + column);
                hit.filter(move |ix| range.contains(ix))
            })
            .collect()
    }

    /// The height of a row as the list shown really draws it ([`drawn_height`]): what turns a
    /// place in the list into a row, and back.
    pub(super) fn laid_out_row_height(&self) -> Pixels {
        self.laid_out_item_height(self.row_height())
    }

    /// The same for what the list scrolls by: a row, and among icons a line of tiles, or a slot
    /// of the grouped grid.
    pub(super) fn laid_out_line_height(&self) -> Pixels {
        self.laid_out_item_height(self.line_height())
    }

    /// [`Self::laid_out_line_height`] as asked for, before the list rounds it.
    pub(super) fn line_height(&self) -> Pixels {
        if !self.grid_active() {
            return self.row_height();
        }
        let tile = self.tile().h;
        if self.grid_groups().is_some() {
            super::groups::slot_height(tile)
        } else {
            tile
        }
    }

    fn laid_out_item_height(&self, computed: Pixels) -> Pixels {
        drawn_height(self.list_scroll(), self.measured.laid_items, computed)
    }

    /// Items whose rows the box (`area`, list content coordinates) reaches into, of `len` items.
    /// `item` maps a list row to its item: `None` for a group header or "Similar results".
    pub(super) fn marquee_rows(
        &self,
        area: Bounds<Pixels>,
        len: usize,
        item: impl Fn(usize) -> Option<usize>,
    ) -> Vec<usize> {
        // Rows start after the list's left inset and end with the last column (in the column
        // view they span the list); the box has to reach into them.
        let left = theme::list_inset();
        let overlaps = area.right() >= left
            && self
                .measured
                .cols
                .is_none_or(|c| area.left() <= left + c.row);
        if !overlaps {
            return Vec::new();
        }
        lines_between(area.top(), area.bottom(), self.laid_out_row_height())
            .filter_map(item)
            .take_while(|&ix| ix < len)
            .collect()
    }

    /// Tests: list bounds (set after the first paint).
    #[cfg(test)]
    pub(crate) fn list_bounds_for_test(&self) -> Bounds<Pixels> {
        self.list_bounds.get()
    }

    /// Tests: the space left of the grid's first column.
    #[cfg(test)]
    pub(crate) const fn grid_left_for_test(&self) -> Pixels {
        self.measured.grid_left
    }

    /// Tests: a marquee selection has started (pressed on empty space).
    #[cfg(test)]
    pub(crate) const fn marquee_started_for_test(&self) -> bool {
        self.marquee.is_some()
    }

    /// Tests: current list scroll offset.
    #[cfg(test)]
    pub(crate) fn list_scroll_for_test(&self) -> Point<Pixels> {
        self.scroll.0.borrow().base_handle.offset()
    }

    /// Tests: how far the list can scroll each way.
    #[cfg(test)]
    pub(crate) fn list_scroll_max_for_test(&self) -> Point<Pixels> {
        self.scroll.0.borrow().base_handle.max_offset()
    }

    /// Tests: the sideways scroll the header was drawn at (`None`: no header).
    #[cfg(test)]
    pub(crate) fn header_offset_for_test(&self) -> Option<Pixels> {
        self.measured.header_x.get()
    }

    /// Tests: scrolls the list as the wheel would (`top` pixels down from the start).
    #[cfg(test)]
    pub(crate) fn set_list_scroll_for_test(&self, top: Pixels) {
        let state = self.scroll.0.borrow();
        state
            .base_handle
            .set_offset(gpui::point(Pixels::ZERO, -top));
    }
}
