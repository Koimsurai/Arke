// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! Selecting on the Recycle Bin's page, by the rules of a folder's list: the selection is the
//! same [`Selection`] and a press goes through the same [`press_selection`].
//!
//! A folder tells its items by name. The bin can hold one name many times, so here an item is told
//! by where it is in the bin ([`BinItem::now`]), which no other item has. Never by its row: more
//! items are sorted in while a big bin is read and a filter leaves some out, and a restore or a
//! permanent delete must reach the item that was pressed, whatever row it has by then.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::SystemTime;

use arke_core::selection::position;
use arke_core::{Entry, EntryKind, Selection};
use gpui::{ClickEvent, Context, MouseDownEvent, Pixels, Point, Window};

use super::RecycleBin;
use crate::explorer::{marquee_selection, press_selection, release_selection};
use crate::press_guard::is_double_click;
use crate::shell::RecycledItem;

/// An item as the page holds it: a [`RecycledItem`] whose place in the bin is shared with what
/// names the item by it.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct BinItem {
    /// Where it is in the bin: what restore and purge know it by, and the selection.
    pub(super) now: Arc<str>,
    /// Original name.
    pub(super) name: String,
    /// Original folder.
    pub(super) from: PathBuf,
    /// When it was deleted.
    pub(super) deleted: Option<SystemTime>,
    /// Size; for folders the total of their contents.
    pub(super) size: u64,
    /// Whether it is a folder.
    pub(super) is_dir: bool,
}

impl From<RecycledItem> for BinItem {
    fn from(item: RecycledItem) -> Self {
        Self {
            now: item.now.into(),
            name: item.name,
            from: item.from,
            deleted: item.deleted,
            size: item.size,
            is_dir: item.is_dir,
        }
    }
}

impl BinItem {
    /// The item, for what restores, deletes or carries it.
    pub(super) fn whole(&self) -> RecycledItem {
        RecycledItem {
            now: self.now.to_string(),
            name: self.name.clone(),
            from: self.from.clone(),
            deleted: self.deleted,
            size: self.size,
            is_dir: self.is_dir,
        }
    }
}

impl RecycleBin {
    /// The rows as the entries [`Selection`] takes, each named by where its item is in the bin.
    /// Made when first asked for after the rows changed, not for every batch of a listing.
    pub(super) fn keys(&mut self) -> Arc<Vec<Entry>> {
        if let Some(keys) = &self.keys {
            return Arc::clone(keys);
        }
        // Only the name of a key is ever read.
        let blank = Entry::new("", EntryKind::File, 0, None, 0);
        let keys: Vec<Entry> = self
            .shown_items()
            .filter_map(|ix| self.items.get(ix))
            .map(|item| {
                let mut key = blank.clone();
                key.name = Arc::clone(&item.now);
                key
            })
            .collect();
        let keys = Arc::new(keys);
        self.keys = Some(Arc::clone(&keys));
        keys
    }

    /// The rows are other ones now. What isn't among them leaves the selection, so Restore and
    /// Delete only ever act on rows that show, and the cursor goes along with its item.
    pub(super) fn rows_changed(&mut self) {
        self.keys = None;
        if self.selection.is_empty() && self.selection.cursor_name().is_none() {
            self.cursor = None;
            return;
        }
        let keys = self.keys();
        self.selection.retain_visible(&keys);
        self.cursor = self.selection.cursor_index(&keys, self.cursor);
    }

    /// Nothing is selected, and the cursor is on no row.
    pub(super) fn unselect(&mut self) {
        self.selection = Selection::default();
        self.cursor = None;
    }

    /// Selects only the item at `row`, with the cursor on it.
    pub(super) fn select_row(&mut self, row: usize) {
        let keys = self.keys();
        self.selection.select_only(&keys, row);
        self.cursor = Some(row);
    }

    /// The items selected, in the list's order.
    pub(super) fn chosen(&self) -> Vec<RecycledItem> {
        if self.selection.is_empty() {
            return Vec::new();
        }
        self.shown_items()
            .filter_map(|ix| self.items.get(ix))
            .filter(|item| self.selection.contains(&item.now))
            .map(BinItem::whole)
            .collect()
    }

    /// How large the items selected are together. Worked out once for a selection: the status
    /// asks at every frame.
    pub(super) fn chosen_size(&self) -> u64 {
        let of = (self.selection.revision(), self.revision);
        if let Some((known, size)) = self.chosen_size.get()
            && known == of
        {
            return size;
        }
        let size = self
            .items
            .iter()
            .filter(|item| self.selection.contains(&item.now))
            .map(|item| item.size)
            .sum();
        self.chosen_size.set(Some((of, size)));
        size
    }

    /// What a drag that starts on the item at `now` in the bin carries: the selection if the item
    /// is in it, else the item alone, as in the file list.
    pub(crate) fn drag_items(&self, now: &str) -> Vec<RecycledItem> {
        if self.selection.contains(now) {
            self.chosen()
        } else {
            let item = self.items.iter().find(|item| &*item.now == now);
            item.map(BinItem::whole).into_iter().collect()
        }
    }

    /// A left press on the item `now`, last drawn at `row`: selects as in a folder. On the blank
    /// space of a row that isn't selected it may draw a rectangle (#917, #1362); let go there, it
    /// is a click.
    pub(super) fn row_press(
        &mut self,
        now: &Arc<str>,
        row: usize,
        event: &MouseDownEvent,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.row_pressed = true;
        self.after_marquee = false;
        self.on_release = None;
        if self.ask.is_some() || self.menu.is_some() {
            return;
        }
        let keys = self.keys();
        let Some(row) = position(&keys, now, Some(row)) else {
            return;
        };
        let m = event.modifiers;
        // Decided before the press changes the selection, which a rectangle with Ctrl keeps.
        let blank = !self.selection.contains(now)
            && !is_double_click(event.click_count)
            && self.press_on_blank(row, event.position, window);
        let base = blank.then(|| self.marquee_base(m.control));
        self.on_release = press_selection(&mut self.selection, &keys, row, m, event.click_count)
            .map(|then| (Arc::clone(now), then));
        self.cursor = Some(row);
        if let Some(base) = base {
            self.start_marquee(event.position, base, m.control, Some(Arc::clone(now)));
        }
        self.notice = None;
        cx.notify();
    }

    /// The press on the item `now`, last drawn at `row`, was let go without a drag; or a screen
    /// reader clicked it, which no press comes before.
    pub(super) fn row_released(
        &mut self,
        now: &Arc<str>,
        row: usize,
        event: &ClickEvent,
        cx: &mut Context<Self>,
    ) {
        let pressed = matches!(event, ClickEvent::Mouse(_));
        if pressed && std::mem::take(&mut self.after_marquee) {
            return;
        }
        let keys = self.keys();
        let Some(row) = position(&keys, now, Some(row)) else {
            return;
        };
        if !pressed {
            self.select_row(row);
            self.notice = None;
        } else if let Some((_, then)) = self.on_release.take().filter(|(on, _)| on == now) {
            release_selection(&mut self.selection, &keys, row, then, event.click_count());
        }
        cx.notify();
    }

    /// The selection a rectangle starts from: the one before it with Ctrl, nothing without.
    pub(super) fn marquee_base(&self, keep: bool) -> Vec<Arc<str>> {
        if keep {
            self.selection.names().cloned().collect()
        } else {
            Vec::new()
        }
    }

    /// The rows `hits` are in the rectangle: selected with what was before it, or flipped with
    /// Ctrl, as in a folder (#1950).
    pub(super) fn select_in_marquee(&mut self, base: Vec<Arc<str>>, toggle: bool, hits: &[usize]) {
        let keys = self.keys();
        let named = |row: usize| keys.get(row).map(|key| Arc::clone(&key.name));
        let inside = hits.iter().filter_map(|&row| named(row));
        self.selection
            .select_names(marquee_selection(base, inside, toggle));
        if let Some(&last) = hits.last() {
            self.cursor = Some(last);
        }
        self.selection.set_cursor_name(self.cursor.and_then(named));
    }

    /// A right press at `at` on the item `now`, last drawn at `row`: its menu.
    pub(super) fn row_right_press(
        &mut self,
        now: &str,
        row: usize,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let keys = self.keys();
        if let Some(row) = position(&keys, now, Some(row)) {
            self.open_menu(row, at, cx);
        }
    }

    /// The menu opens on the item at `row`: one that isn't selected is then the only one, as in a
    /// folder.
    pub(super) fn select_for_menu(&mut self, row: usize) {
        let keys = self.keys();
        let selected = |key: &Entry| self.selection.contains(&key.name);
        if keys.get(row).is_some_and(selected) {
            self.selection.move_cursor(&keys, row);
            self.cursor = Some(row);
        } else {
            self.select_row(row);
        }
    }

    /// The row the keyboard's menu is for: the cursor's, or the first one selected.
    pub(super) fn menu_target(&mut self) -> Option<usize> {
        if self.cursor.is_some() || self.selection.is_empty() {
            return self.cursor;
        }
        let keys = self.keys();
        keys.iter()
            .position(|key| self.selection.contains(&key.name))
    }
}
