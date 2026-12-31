// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! Selecting in search results (#413) and opening a hit's folder from its Location (#398).
//!
//! The results use the file list's own [`Selection`], keyed by each hit's path below the search
//! root (`rel`, unique where names repeat across folders). What the presses, the keys and the
//! marquee do to it is what they do in a folder (`on_screen.rs`), and the actions (menu, clipboard,
//! drag, delete, shelf) take [`Explorer::selected_hits`].
//!
//! Until the user selects something, the hit under the cursor counts as selected, as the first
//! hit always did while results come in; the first gesture makes that the real selection.
//!
//! Nothing here runs per frame: rows only look their hit up in the selection. The hits as
//! entries `Selection` takes are made once per set of hits, when a gesture first needs them.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use arke_core::path::JoinName as _;
use arke_core::{Entry, NavKind, SearchHit, SearchResults, Selection};
use gpui::{Context, Pixels, point, px};

use super::Explorer;
use super::groups::GridGroups;
use super::similar::{hit_at_row, row_of_hit};

/// Most tabs one "Open file location in new tab" opens (#487, #695).
pub(crate) const MAX_LOCATION_TABS: usize = 8;

/// The hits, and the same hits as entries named by `rel` (what `Selection` takes).
type HitKeys = (Arc<Vec<Arc<SearchHit>>>, Arc<Vec<Entry>>);

/// The hit as an entry named by its path below the search root, as a row of an expanded folder is
/// named by its path from the folder shown. Reference counts only.
pub(super) fn rel_entry(hit: &SearchHit) -> Entry {
    let mut entry = hit.entry.clone();
    entry.name = Arc::clone(&hit.rel);
    entry
}

/// Why results come to the screen ([`Explorer::show_search_results`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Fresh {
    /// They are a query's the user made, or its walk goes on: the cursor keeps its row.
    Query,
    /// The query on screen asked again because something changed on disk: nothing moves but what
    /// changed. The cursor and the row at the top stay on their hits, and results that are the
    /// same leave the ones on screen alone.
    Changed,
}

/// Where the results were scrolled to ([`Explorer::search_top`]).
struct SearchTop {
    /// The hit at the top.
    hit: usize,
    rows: LaidOut,
    top: Pixels,
    row_h: Pixels,
}

/// The rows the results were laid out in.
enum LaidOut {
    /// A hit to a row, with "Similar results" among them where this says.
    Rows(Option<usize>),
    /// This many tiles to a row.
    Tiles(usize),
    /// Tiles with "Similar results" among them.
    Slots(Rc<GridGroups>),
}

impl LaidOut {
    fn row_of(&self, ix: usize) -> usize {
        match self {
            Self::Rows(similar) => row_of_hit(ix, *similar),
            Self::Tiles(across) => ix / across,
            Self::Slots(slots) => slots.slot_of(ix),
        }
    }

    /// The first hit in `row`. "Similar results" is no hit: the one under it.
    fn first_from(&self, row: usize) -> usize {
        match self {
            Self::Rows(similar) => hit_at_row(row, *similar).unwrap_or(row),
            Self::Tiles(across) => row * across,
            Self::Slots(slots) => slots
                .rows_in_slots(row, usize::MAX)
                .next()
                .map_or(0, |hits| hits.start),
        }
    }
}

/// Where the hits that were shown are among the ones shown now.
struct Moves(Vec<Option<usize>>);

impl Moves {
    fn new(before: &[Arc<SearchHit>], now: &[Arc<SearchHit>]) -> Self {
        let at: HashMap<&str, usize> = now
            .iter()
            .enumerate()
            .map(|(ix, hit)| (&*hit.rel, ix))
            .collect();
        Self(
            before
                .iter()
                .map(|hit| at.get(&*hit.rel).copied())
                .collect(),
        )
    }

    /// Where hit `ix` is now.
    fn now(&self, ix: usize) -> Option<usize> {
        self.0.get(ix).copied().flatten()
    }

    /// The first hit from `ix` on that is still there: where it was, and where it is.
    fn next_there(&self, ix: usize) -> Option<(usize, usize)> {
        (ix..self.0.len()).find_map(|old| Some((old, self.now(old)?)))
    }
}

/// Puts the hits of `shown` in place of the equal ones in `results`, so what didn't change is the
/// same hit still. Returns whether the ones shown are the first of the results in their order: the
/// list only goes on, however long it is, and what is shown is all there is to look at.
fn keep_same_hits(shown: &[Arc<SearchHit>], results: &mut SearchResults) -> bool {
    let same = |a: &Entry, b: &Entry| {
        a.name == b.name
            && a.kind == b.kind
            && a.size == b.size
            && a.modified == b.modified
            && a.attributes == b.attributes
    };
    let goes_on = shown.len() <= results.hits.len()
        && shown
            .iter()
            .zip(results.hits.iter())
            .all(|(old, hit)| Arc::ptr_eq(old, hit) || old.rel == hit.rel);
    if goes_on {
        for (old, hit) in shown.iter().zip(Arc::make_mut(&mut results.hits)) {
            if same(&old.entry, &hit.entry) {
                *hit = Arc::clone(old);
            }
        }
        return true;
    }
    let known: HashMap<&str, &Arc<SearchHit>> = shown.iter().map(|hit| (&*hit.rel, hit)).collect();
    results.hits = Arc::new(
        results
            .hits
            .iter()
            .map(|hit| {
                let old = known.get(&*hit.rel).copied();
                Arc::clone(
                    old.filter(|old| same(&old.entry, &hit.entry))
                        .unwrap_or(hit),
                )
            })
            .collect(),
    );
    false
}

/// Selection state of the search results (see the module docs).
#[derive(Default)]
pub(crate) struct SearchPick {
    /// The selected hits, by `rel`.
    pub(crate) selection: Selection,
    /// The user chose the selection. Until then the hit under the cursor counts as selected.
    pub(crate) picked: bool,
    /// The hits `keys` was made from, and the hits as entries named by `rel`.
    keys: RefCell<Option<HitKeys>>,
    /// The last press landed on this hit's Location (set by the cell, read by the row's
    /// handler, which runs after it).
    location_pressed: Option<usize>,
    /// Single-click mode: the press on this hit's Location opens the folder on release.
    location_click: Option<usize>,
}

impl Explorer {
    /// The hits as entries named by `rel`, which `Selection`'s index arguments refer to. Made
    /// again only when the hits changed (Arc clones: a few ms for 100k hits).
    pub(super) fn search_keys(&self) -> Option<Arc<Vec<Entry>>> {
        let hits = &self.search.results.as_ref()?.hits;
        let mut made = self.search_pick.keys.borrow_mut();
        if let Some((of, keys)) = &*made
            && Arc::ptr_eq(of, hits)
        {
            return Some(Arc::clone(keys));
        }
        let keys: Arc<Vec<Entry>> = Arc::new(hits.iter().map(|hit| rel_entry(hit)).collect());
        *made = Some((Arc::clone(hits), Arc::clone(&keys)));
        drop(made);
        Some(keys)
    }

    /// A new query, or no results: nothing chosen yet, and nothing renamed.
    pub(super) fn reset_search_pick(&mut self) {
        self.search_pick = SearchPick::default();
        self.search.renamed.clear();
    }

    /// Whether hit `ix` is selected.
    pub(crate) fn hit_selected(&self, ix: usize, hit: &SearchHit) -> bool {
        if self.search_pick.picked {
            self.search_pick.selection.contains(&hit.rel)
        } else {
            self.search.cursor == Some(ix)
        }
    }

    /// The selected hits in list order, with their full paths.
    pub(crate) fn selected_hits(&self) -> Vec<(PathBuf, Arc<SearchHit>)> {
        let Some(results) = self.search.results.as_ref() else {
            return Vec::new();
        };
        let at = |hit: &Arc<SearchHit>| (results.root.join_name(&*hit.rel), Arc::clone(hit));
        if !self.search_pick.picked {
            return self
                .search_hit(self.search.cursor)
                .map(|h| at(&h))
                .into_iter()
                .collect();
        }
        if self.search_pick.selection.is_empty() {
            return Vec::new();
        }
        results
            .hits
            .iter()
            .filter(|hit| self.search_pick.selection.contains(&hit.rel))
            .map(at)
            .collect()
    }

    /// The first gesture in results makes the hit under the cursor the real selection, so Ctrl and
    /// Shift start from it. `keys`: the hits' ([`Self::search_keys`]).
    pub(super) fn adopt_implicit(&mut self, keys: &[Entry]) {
        if !self.search.mode || self.search_pick.picked {
            return;
        }
        self.search_pick.picked = true;
        self.search_pick.selection = Selection::default();
        if let Some(ix) = self.search.cursor {
            self.search_pick.selection.select_only(keys, ix);
        }
    }

    /// Fresh results on screen, less what was deleted or moved away and in the order the header
    /// chose; `why` says what stays where it is. A selection the user made keeps the hits that are
    /// still there. Returns whether anything is shown otherwise than before.
    pub(super) fn show_search_results(&mut self, results: SearchResults, why: Fresh) -> bool {
        let mut results = self.with_renamed(self.without_gone(results));
        // The hits shown until now, when these are the same query's. Not when these are the first of
        // more in another order: that is another list, of which the top is wanted.
        let before = self
            .search
            .results
            .as_ref()
            .filter(|shown| {
                why == Fresh::Changed
                    && !(results.more && shown.listing.sort != results.listing.sort)
            })
            .map(|shown| Arc::clone(&shown.hits));
        let mut goes_on = false;
        if let Some(shown) = &before {
            goes_on = keep_same_hits(shown, &mut results);
            if self.already_lists(&results) {
                return self.search.results.as_mut().is_some_and(|shown| {
                    let counts = |r: &SearchResults| (r.matched, r.more);
                    let recounted = counts(shown) != counts(&results);
                    shown.listing = results.listing;
                    (shown.matched, shown.more) = counts(&results);
                    recounted
                });
            }
        }
        let arranged = self.arrange_results(results);
        // Arranged here, they are in another order than they came in.
        let goes_on = goes_on && self.search.relevance.is_none();
        let changed = before.is_some();
        let top = before
            .as_ref()
            .filter(|_| !goes_on)
            .and_then(|_| self.search_top());
        let results = arranged;
        let len = results.hits.len();
        let moves = before
            .filter(|_| !goes_on)
            .map(|shown| Moves::new(&shown, &results.hits));
        self.search.cursor = match (self.search.cursor, &moves) {
            _ if len == 0 => None,
            // On its hit, or on the one now in its place.
            (Some(ix), Some(moves)) => Some(moves.next_there(ix).map_or(len - 1, |(_, now)| now)),
            (Some(ix), None) => Some(ix.min(len - 1)),
            // On "Similar results" (just opened): it stays there.
            (None, _) if self.similar_focused() => None,
            // The user took the selection away: a change elsewhere doesn't bring one.
            (None, _) if changed && self.search_pick.picked => None,
            // Nothing is picked out of the whole shelf, as in a folder just opened.
            (None, _) if self.shows_shelf() && self.nothing_to_search() => None,
            (None, _) => Some(0),
        };
        self.search.results = Some(results);
        if let Some(moves) = moves {
            self.press_follows(&moves);
            if let Some(top) = top {
                self.keep_search_top(&top, &moves);
            }
        }
        self.sync_search_pick();
        true
    }

    /// Whether `results`, as they came and with the hits shown now in place of their equals
    /// ([`keep_same_hits`]), are what is listed.
    fn already_lists(&self, results: &SearchResults) -> bool {
        let in_order = results.listing.sort == self.search.sort;
        self.search.results.as_ref().is_some_and(|shown| {
            let relevance = self.search.relevance.as_ref().filter(|_| !in_order);
            let hits = relevance.unwrap_or(&shown.hits);
            shown.similar == results.similar
                && hits.len() == results.hits.len()
                && hits
                    .iter()
                    .zip(results.hits.iter())
                    .all(|(a, b)| Arc::ptr_eq(a, b))
        })
    }

    /// What a press left for its release goes on to its hit's new place.
    fn press_follows(&mut self, moves: &Moves) {
        self.press.on_release = self
            .press
            .on_release
            .take()
            .and_then(|(ix, what)| Some((moves.now(ix)?, what)));
        let pick = &mut self.search_pick;
        pick.location_pressed = pick.location_pressed.and_then(|ix| moves.now(ix));
        pick.location_click = pick.location_click.and_then(|ix| moves.now(ix));
    }

    /// Where the results are scrolled to; `None` at the very top, which stays the top. In the views
    /// that go down in rows: the photo wall holds on to its pictures itself (`photos.rs`), and the
    /// List view, which goes sideways, stays where it is.
    fn search_top(&self) -> Option<SearchTop> {
        if self.photos_active() || self.flow_active() {
            return None;
        }
        let row_h = self.laid_out_line_height();
        let top = -self.search.scroll.0.borrow().base_handle.offset().y;
        if row_h <= px(0.) || top <= px(0.) {
            return None;
        }
        // Not negative, and a row count.
        let row = (top / row_h).floor() as usize;
        let rows = if !self.grid_active() {
            LaidOut::Rows(self.similar_row().map(|(at, _)| at))
        } else if let Some(slots) = self.grid_groups() {
            LaidOut::Slots(slots)
        } else {
            LaidOut::Tiles(self.measured.grid_cols.max(1))
        };
        Some(SearchTop {
            hit: rows.first_from(row),
            rows,
            top,
            row_h,
        })
    }

    /// Scrolls so the hit that was at the top (or the next one still there) is where it was.
    fn keep_search_top(&self, was: &SearchTop, moves: &Moves) {
        let Some((old, now)) = moves.next_there(was.hit) else {
            return;
        };
        let by = self.row_at(now) as f32 - was.rows.row_of(old) as f32;
        let top = (was.top + was.row_h * by).max(px(0.));
        let state = self.search.scroll.0.borrow();
        let x = state.base_handle.offset().x;
        // The list clamps it to the end of the content when it paints.
        state.base_handle.correct_offset(point(x, -top));
    }

    /// The hits changed: hits that left the results leave the selection, and the cursor follows
    /// its hit. When the cursor's hit left (deleted, moved) and nothing selected is left, the hit
    /// now in its place is selected, as after a delete in a folder.
    pub(super) fn sync_search_pick(&mut self) {
        if !self.search_pick.picked {
            return;
        }
        // Nothing was: nothing left.
        if self.search_pick.selection.is_empty() && self.search.cursor.is_none() {
            return;
        }
        let Some(keys) = self.search_keys() else {
            self.reset_search_pick();
            return;
        };
        self.search_pick.selection.retain_existing(&keys);
        // On "Similar results" there is no hit under the cursor.
        if self.similar_focused() {
            return;
        }
        let selection = &mut self.search_pick.selection;
        if let Some(ix) = selection.cursor_index(&keys, self.search.cursor) {
            self.search.cursor = Some(ix);
            return;
        }
        let Some(last) = keys.len().checked_sub(1) else {
            self.search.cursor = None;
            return;
        };
        let ix = self.search.cursor.unwrap_or(0).min(last);
        if selection.is_empty() {
            selection.select_only(&keys, ix);
        } else {
            selection.set_cursor_name(Some(Arc::clone(&keys[ix].name)));
        }
        self.search.cursor = Some(ix);
    }

    // ───────────────────────── Location (#398) ─────────────────────────

    /// Records a press on hit `ix`'s Location; the row's own press handler runs next.
    pub(super) const fn on_location_pressed(&mut self, ix: usize) {
        self.search_pick.location_pressed = Some(ix);
    }

    /// The row's press: whether it landed on hit `ix`'s Location. Remembered for the release in
    /// single-click mode.
    pub(super) fn take_location_press(&mut self, ix: usize) -> bool {
        let on = self.search_pick.location_pressed.take() == Some(ix) && self.search.mode;
        self.search_pick.location_click = on.then_some(ix);
        on
    }

    /// Single-click mode, released on hit `ix`: whether the press was on its Location.
    pub(super) fn take_location_click(&mut self, ix: usize) -> bool {
        self.search_pick.location_click.take() == Some(ix) && self.search.mode
    }

    // ───────────────────────── Open file location (#487, #695) ─────────────────────────

    /// The folders the selected hits are in, in the order of the selection's first hit in each,
    /// with the names of the selected hits in that folder. One pass: a selection of 100k hits is
    /// grouped as fast as it is read.
    pub(crate) fn selected_hit_folders(&self) -> Vec<(PathBuf, Vec<Arc<str>>)> {
        let mut folders: Vec<(PathBuf, Vec<Arc<str>>)> = Vec::new();
        let mut at: HashMap<PathBuf, usize> = HashMap::new();
        for (path, hit) in self.selected_hits() {
            let Some(parent) = path.parent() else {
                continue;
            };
            let name = Arc::clone(&hit.entry.name);
            if let Some(&ix) = at.get(parent) {
                folders[ix].1.push(name);
            } else {
                at.insert(parent.to_path_buf(), folders.len());
                folders.push((parent.to_path_buf(), vec![name]));
            }
        }
        folders
    }

    /// "Open file location" on the selected hit: its folder here, with it selected (the menu
    /// offers it for one hit; with several, the first one's folder).
    pub(super) fn open_selected_hit_location(&mut self, cx: &mut Context<Self>) {
        if let Some((dir, names)) = self.selected_hit_folders().into_iter().next() {
            self.navigate_selecting_all(dir, NavKind::New, names, cx);
        }
    }

    /// "Open file location in new tab": one tab per folder the selected hits are in, the first
    /// folder's in front. Past [`MAX_LOCATION_TABS`] folders the rest are left out, so a select-all
    /// over a whole drive doesn't open hundreds of tabs.
    pub(super) fn open_selected_hit_locations_in_tabs(&mut self, cx: &mut Context<Self>) {
        let mut folders = self.selected_hit_folders();
        folders.truncate(MAX_LOCATION_TABS);
        if !folders.is_empty() {
            cx.emit(super::ExplorerEvent::OpenLocations { folders });
        }
    }

    /// Goes to hit `ix`'s folder and selects it there (Shift+Enter, a double-click on its
    /// Location).
    pub(super) fn open_hit_location(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(hit) = self.search_hit(Some(ix)) else {
            return;
        };
        let Some(root) = self.search.results.as_ref().map(|r| r.root.clone()) else {
            return;
        };
        let path = root.join_name(&*hit.rel);
        if let Some(parent) = path.parent() {
            self.navigate_selecting(
                parent.to_path_buf(),
                NavKind::New,
                Some(Arc::clone(&hit.entry.name)),
                cx,
            );
        }
    }
}
