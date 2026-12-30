// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! The list on screen: the folder's items, or a search's results in their place.
//!
//! Each keeps its own selection, cursor and scrolling, so closing a search shows the folder's list
//! as it was left. What a press, a key, a check box or the marquee does to them is the same, so
//! it is written once (`selection.rs`, `marquee.rs`, `checks.rs`) and goes through here, which
//! alone says which of the two is meant.
//!
//! The rows are entries named as [`Selection`] has them: an item's name in a folder, a hit's path
//! below the search's root in results, where names repeat across folders.

use std::path::PathBuf;
use std::sync::Arc;

use arke_core::path::JoinName as _;
use arke_core::{Entry, Selection};
use gpui::{ScrollStrategy, UniformListScrollHandle};

use super::Explorer;

impl Explorer {
    /// The rows, which the indexes of [`Selection`]'s functions refer to.
    pub(super) fn list_rows(&mut self) -> Option<Arc<Vec<Entry>>> {
        if self.search.mode {
            self.search_keys()
        } else {
            self.view()
        }
    }

    /// How many rows there are.
    pub(super) fn list_len(&self) -> usize {
        if self.search.mode {
            self.search.results.as_ref().map_or(0, |r| r.hits.len())
        } else {
            self.view().map_or(0, |v| v.len())
        }
    }

    pub(super) const fn list_scroll(&self) -> &UniformListScrollHandle {
        if self.search.mode {
            &self.search.scroll
        } else {
            &self.scroll
        }
    }

    pub(super) const fn current_cursor(&self) -> Option<usize> {
        if self.search.mode {
            self.search.cursor
        } else {
            self.cursor
        }
    }

    pub(super) const fn set_current_cursor(&mut self, ix: Option<usize>) {
        if self.search.mode {
            self.search.cursor = ix;
        } else {
            self.cursor = ix;
        }
    }

    /// What the user selected. `None` in results nothing was selected in yet, where the hit under
    /// the cursor counts as selected ([`Self::item_selected`]).
    pub(super) const fn chosen(&self) -> Option<&Selection> {
        if !self.search.mode {
            Some(&self.selection)
        } else if self.search_pick.picked {
            Some(&self.search_pick.selection)
        } else {
            None
        }
    }

    /// The selection, to change: it is the user's from now on. What waited for every hit to be
    /// listed is no longer meant.
    pub(super) const fn chosen_mut(&mut self) -> &mut Selection {
        if self.search.mode {
            self.search.asked.then = None;
            self.search_pick.picked = true;
            &mut self.search_pick.selection
        } else {
            &mut self.selection
        }
    }

    /// Whether item `ix` is selected (`false` past the end).
    pub(super) fn item_selected(&self, ix: usize) -> bool {
        if self.search.mode {
            self.search_hit(Some(ix))
                .is_some_and(|hit| self.hit_selected(ix, &hit))
        } else {
            self.view()
                .is_some_and(|v| v.get(ix).is_some_and(|e| self.selection.contains(&e.name)))
        }
    }

    /// How many items are selected.
    pub(crate) fn selected_count(&self) -> usize {
        self.chosen().map_or_else(
            || usize::from(self.search_hit(self.search.cursor).is_some()),
            Selection::len,
        )
    }

    /// The names of the selected items, in no order.
    pub(super) fn selected_names(&self) -> Vec<Arc<str>> {
        self.chosen().map_or_else(
            || {
                let hit = self.search_hit(self.search.cursor);
                hit.map(|hit| Arc::clone(&hit.rel)).into_iter().collect()
            },
            |selection| selection.names().cloned().collect(),
        )
    }

    /// `each` of the selected items, by its full path, in the list's order (only the ones shown,
    /// while filtering). Results may be in different folders. In the column view it is the item of
    /// a level that was pressed last ([`Self::level_pick`]).
    pub(super) fn selected_items<T>(&self, each: impl Fn(PathBuf, &Entry) -> T) -> Vec<T> {
        if self.search.mode {
            let hits = self.selected_hits().into_iter();
            return hits.map(|(path, hit)| each(path, &hit.entry)).collect();
        }
        if let Some((model, picked)) = self.level_pick() {
            return vec![each(model.path.join_name(&*picked.name), picked)];
        }
        let (Some(model), Some(view)) = (self.model.as_ref(), self.view()) else {
            return Vec::new();
        };
        view.iter()
            .filter(|e| self.selection.contains(&e.name))
            .map(|e| each(model.path.join_name(&*e.name), e))
            .collect()
    }

    /// The user put the cursor on item `ix`, and `change` is what that does to the selection.
    pub(super) fn pick<T>(
        &mut self,
        ix: usize,
        change: impl FnOnce(&mut Selection, &[Entry]) -> T,
    ) -> Option<T> {
        let rows = self.list_rows()?;
        self.adopt_implicit(&rows);
        self.similar.unfocus();
        self.set_current_cursor(Some(ix));
        if !self.search.mode {
            // Where the folder was about to be scrolled to no longer matters.
            self.scroll_to_cursor = None;
        }
        Some(change(self.chosen_mut(), &rows))
    }

    /// Selects only item `ix`.
    pub(super) fn pick_only(&mut self, ix: usize) {
        self.pick(ix, |selection, rows| selection.select_only(rows, ix));
    }

    /// `change`, to the selection as a whole: the cursor stays where it is.
    pub(super) fn pick_all(&mut self, change: impl FnOnce(&mut Selection, &[Entry])) {
        if let Some(rows) = self.list_rows() {
            change(self.chosen_mut(), &rows);
            self.leave_out_collapsed();
        }
    }

    /// What is in collapsed sections of the folder's list isn't in a range or among everything.
    pub(super) fn leave_out_collapsed(&mut self) {
        if !self.search.mode {
            self.drop_hidden_selection();
        }
    }

    /// Scrolls to item `ix`, which the cursor went to.
    pub(super) fn show_item(&self, ix: usize) {
        if self.search.mode {
            let row = self.search_row_of(ix);
            self.search
                .scroll
                .scroll_to_item(row, ScrollStrategy::Nearest);
        } else {
            self.follow_current();
            self.scroll_to_index(ix, ScrollStrategy::Nearest);
        }
    }
}
