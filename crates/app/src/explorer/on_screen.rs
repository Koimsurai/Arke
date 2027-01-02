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
//!
//! Each has its own view too (#1211): the folder's is remembered for it (`folder_view.rs`), and
//! results come in the view the last search was left in, Details the first time. They have no
//! levels, so the Columns view isn't one of theirs. The shelf's tab, whose items are listed as
//! results are, remembers its view apart from the searches' (#3240).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use arke_core::path::JoinName as _;
use arke_core::{Entry, Selection};
use gpui::{Context, ScrollStrategy, UniformListScrollHandle};

use super::{Explorer, IconSize, ViewMode};
use crate::folder_views::{FolderViewStore, ListLook, LookOf};

impl Explorer {
    /// The rows, which the indexes of [`Selection`]'s functions refer to.
    pub(super) fn list_rows(&self) -> Option<Arc<Vec<Entry>>> {
        if self.search.mode {
            self.search_keys()
        } else {
            self.view()
        }
    }

    /// The folder the rows are named below: the one shown, or the one searched (empty for a
    /// search of the whole PC, whose rows are named by their whole paths).
    pub(super) fn list_root(&self) -> Option<&Path> {
        if self.search.mode {
            self.search.results.as_ref().map(|r| r.root.as_path())
        } else {
            self.current_path()
        }
    }

    /// The view the list is drawn in. `view_mode` is the folder's, also while results are in its
    /// place.
    pub(crate) fn shown_view(&self) -> ViewMode {
        if !self.search.mode {
            return self.view_mode;
        }
        match self.search.look.map(|look| look.view) {
            None | Some(ViewMode::Columns) => ViewMode::Details,
            Some(view) => view,
        }
    }

    /// How large the icons, or the pictures of the Photos view, of the list are drawn.
    pub(crate) fn shown_icon_size(&self) -> IconSize {
        if self.search.mode {
            let look = self.search.look.map(|look| look.icons);
            look.unwrap_or_else(|| self.default_icon_size())
        } else {
            self.icons.size
        }
    }

    /// Whose view the results' is.
    const fn look_of(&self) -> LookOf {
        if self.shows_shelf() {
            LookOf::Shelf
        } else {
            LookOf::Search
        }
    }

    /// Results are listed from here on: in the view the last ones were left in.
    pub(super) fn recall_look(&mut self, cx: &mut Context<Self>) {
        let of = self.look_of();
        self.search.look = FolderViewStore::global(cx).read(cx).look(of);
    }

    /// The user picked how the list is drawn: it is, and is remembered, for this folder or for
    /// the next search.
    pub(super) fn pick_look(&mut self, look: ListLook, cx: &mut Context<Self>) {
        if !self.search.mode {
            self.arriving = None;
            self.set_icon_size(look.icons);
            self.set_view_mode(look.view, cx);
            self.remember_folder_view(cx);
            cx.notify();
            return;
        }
        let was = self.shown_view();
        self.search.look = Some(look);
        self.list_view_changed(was, cx);
        let of = self.look_of();
        FolderViewStore::global(cx).update(cx, |store, cx| store.record_look(of, look, cx));
    }

    /// The list on screen, drawn as `was` before, is drawn in another view or at another size:
    /// the item under the cursor stays in sight.
    pub(super) fn list_view_changed(&mut self, was: ViewMode, cx: &mut Context<Self>) {
        let now = self.shown_view();
        // The List view scrolls sideways and the others down (Details only sideways when its
        // columns are wider than the pane): either starts from the list's corner in the other.
        if (now == ViewMode::List) != (was == ViewMode::List) {
            let handle = self.list_scroll().0.borrow().base_handle.clone();
            handle.set_offset(gpui::Point::default());
        }
        self.photos_view_changed();
        self.rename_view_changed(cx);
        self.icons.recenter |= now == ViewMode::Icons;
        // The folder's own view came in once it was on screen: its place is found again in that.
        if !self.search.mode
            && let Some(arriving) = &mut self.arriving
        {
            arriving.anew();
        }
        if let Some(ix) = self.current_cursor() {
            self.scroll_to_index(ix, ScrollStrategy::Center);
        } else if now != was {
            self.scroll_to_top();
        }
        cx.notify();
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
            self.arriving = None;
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
        if !self.search.mode {
            self.follow_current();
        }
        self.scroll_to_index(ix, ScrollStrategy::Nearest);
    }
}
