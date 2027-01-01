// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! How wide the levels' columns are (#2623): each as wide as its own longest name needs, no wider
//! than the width the levels share (the one a divider sets), so a deep path leaves the current
//! folder more room and more of the levels fit beside it.
//!
//! - Measured as the List view measures its columns: a few of the longest names, and the names with
//!   tags after them ([`column_cell`]). Once per listing; a level still being listed has the shared
//!   width.
//! - A column doesn't follow every change of its folder: a longer name that comes in widens it, one
//!   that goes leaves it as it is until the next folder is gone to.
//! - The current folder is measured too, so going into one of its folders, which makes it a level,
//!   draws its column at the right width at once.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use arke_core::Entry;
use arke_core::path::JoinName as _;
use gpui::{App, FontWeight, Pixels, SharedString, Window, px};

use super::super::details::text_width;
use super::super::flow::column_cell;
use super::super::groups::ListOf;
use super::super::tagging::tags_stamp;
use super::super::view::tag_marks::row_tags_width;
use super::super::{Explorer, layout};
use super::{ParentColumn, ParentLevel, name_width, parent_row_chrome};
use crate::theme;

/// What a folder's names need of a column.
#[derive(Default)]
pub(super) struct Needs {
    /// The width: the column's border, margins and icon included. `None`: not measured yet.
    width: Option<Pixels>,
    /// The list measured last.
    list: Option<ListOf>,
    /// Measured more than once: names have come and gone since the first time.
    changed: bool,
}

impl Needs {
    pub(super) const fn width(&self) -> Option<Pixels> {
        self.width
    }

    /// The names need at least `width`.
    pub(super) fn at_least(&mut self, width: Pixels) {
        self.width = Some(self.width.map_or(width, |now| now.max(width)));
    }

    /// Another folder is gone to: measured afresh, narrower too, if its names changed meanwhile.
    pub(super) fn settle(&mut self) {
        if self.changed {
            *self = Self::default();
        }
    }

    /// `list`, the folder's, takes `measure`; not measured again while it stays the same list.
    fn follow(&mut self, list: &Arc<Vec<Entry>>, measure: impl FnOnce() -> Pixels) {
        if self.list.as_ref().is_some_and(|l| l.is(list)) {
            return;
        }
        self.changed = self.list.is_some();
        self.list = Some(ListOf::new(list));
        self.at_least(measure());
    }
}

/// What the widths are worked out for, besides the names: all are measured again once it changes.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct NeedsKey {
    /// Names with or without their extensions.
    extensions: bool,
    font: SharedString,
    /// The names' text size.
    text: Pixels,
    /// What a row takes besides its name.
    chrome: Pixels,
    /// What the tags drawn after the names come from.
    tags: u64,
}

impl Explorer {
    /// Measures the levels listed since the last frame, and the current folder for when it becomes
    /// a level.
    pub(super) fn measure_levels(&mut self, window: &Window, cx: &App) {
        let key = NeedsKey {
            extensions: self.display.show_extensions,
            font: theme::ui_font_at(FontWeight::NORMAL).family,
            text: theme::fs_14(),
            chrome: parent_row_chrome(self.icon_slot()),
            tags: tags_stamp(cx),
        };
        if self.column_view.needs_key.as_ref() != Some(&key) {
            self.column_view.needs_key = Some(key);
            self.column_view.here_needs = None;
            for column in &mut self.column_view.levels {
                column.needs = Needs::default();
            }
        }

        if let Some(model) = self.model.as_ref()
            && model.complete
            && !model.entries.is_empty()
        {
            let (_, mut needs) = self
                .column_view
                .here_needs
                .take()
                .filter(|(dir, _)| *dir == model.path)
                .unwrap_or_else(|| (model.path.clone(), Needs::default()));
            needs.follow(&model.entries, || {
                self.names_need(&model.path, &model.entries, window, cx)
            });
            self.column_view.here_needs = Some((model.path.clone(), needs));
        }

        for level in 0..self.column_view.levels.len() {
            let mut needs = std::mem::take(&mut self.column_view.levels[level].needs);
            let column = &self.column_view.levels[level];
            match (&column.level, &column.listing) {
                (ParentLevel::Folder(dir), Some(listing))
                    if listing.model.complete && !listing.model.entries.is_empty() =>
                {
                    let entries = &listing.model.entries;
                    needs.follow(entries, || self.names_need(dir, entries, window, cx));
                }
                // A few names, drawn anyway while the column is on screen.
                (ParentLevel::Drives, _) if self.column_view.is_shown(level) => {
                    for name in self.level_shown_names(level) {
                        needs.at_least(name_needs(window, &name, self.icon_slot()));
                    }
                }
                _ => {}
            }
            self.column_view.levels[level].needs = needs;
        }
    }

    /// What the names of `entries`, the folder `dir`'s, need of a level's column.
    fn names_need(&self, dir: &Path, entries: &[Entry], window: &Window, cx: &App) -> Pixels {
        let tags = Self::folder_tags(dir, false, cx);
        let tag_text = |text: &str| text_width(window, text, theme::fs_11(), FontWeight::NORMAL);
        column_cell(
            entries,
            parent_row_chrome(self.icon_slot()) + air(),
            (layout::level_min(), Pixels::MAX),
            |entry| name_width(window, &self.level_shown_name(entry, dir)),
            &|entry: &Entry| {
                tags.as_ref().map_or(Pixels::ZERO, |here| {
                    row_tags_width(&here.of(&entry.name), here.names, tag_text)
                })
            },
        )
        .ceil()
    }

    /// The name a known folder at `path` (Downloads, wherever the user put it) is shown by
    /// (#1820).
    pub(super) fn known_label(&self, entry: &Entry, path: &Path) -> Option<&str> {
        (entry.is_dir_like() && entry.shown.is_none())
            .then(|| self.known.name_of(path))
            .flatten()
    }

    /// `entry`'s name as the column of the level on `dir` shows it.
    fn level_shown_name(&self, entry: &Entry, dir: &Path) -> SharedString {
        match self.known_label(entry, &dir.join_name(&*entry.name)) {
            Some(label) => SharedString::from(label.to_owned()),
            None => self.shown_name_in(entry, Some(dir)),
        }
    }

    /// How wide each level's column is drawn, in whole device pixels, the topmost first; without
    /// any level, the blank column in the parent's place.
    pub(super) fn level_widths(&self, window: &Window) -> Vec<Pixels> {
        let cap = self.parent_column_drawn();
        let renaming = self.renaming.as_ref().and_then(|r| r.level.as_ref());
        let width = |column: &ParentColumn| {
            let mut width = column.needs.width()?;
            // Room for the box to type a longer name in.
            if matches!(&column.level, ParentLevel::Folder(dir) if Some(dir) == renaming) {
                width = width.max(layout::view_column_min());
            }
            Some(width.min(cap))
        };
        let mut widths: Vec<Pixels> = self
            .column_view
            .levels
            .iter()
            .map(|column| window.pixel_snap(width(column).unwrap_or(cap)))
            .collect();
        if widths.is_empty() {
            widths.push(window.pixel_snap(cap));
        }
        widths
    }
}

/// What a level's row named `name`, its icon in `slot`, needs of its column.
pub(super) fn name_needs(window: &Window, name: &str, slot: gpui::Size<Pixels>) -> Pixels {
    (parent_row_chrome(slot) + name_width(window, name) + air()).ceil()
}

/// A little air so subpixel rounding never truncates the widest name.
pub(super) fn air() -> Pixels {
    theme::s_4()
}

/// Where the columns `widths` wide start, and the last one ends.
pub(super) fn edges(widths: &[Pixels]) -> Vec<Pixels> {
    let mut edge = px(0.);
    let mut edges = vec![edge];
    for width in widths {
        edge += *width;
        edges.push(edge);
    }
    edges
}

/// The folder last shown and what its names need of a column.
pub(super) type HereNeeds = Option<(PathBuf, Needs)>;

#[cfg(test)]
mod tests {
    use super::*;

    /// A name that comes in widens the column, one that goes leaves it until the next folder.
    #[test]
    fn a_column_only_widens_while_its_folder_changes() {
        let lists: Vec<Arc<Vec<Entry>>> = (0..3).map(|_| Arc::new(Vec::new())).collect();
        let mut needs = Needs::default();
        needs.follow(&lists[0], || px(120.));
        needs.follow(&lists[0], || panic!("measured once"));
        assert_eq!(needs.width(), Some(px(120.)));
        needs.settle();
        assert_eq!(needs.width(), Some(px(120.)), "nothing changed in it");
        needs.follow(&lists[1], || px(200.));
        needs.follow(&lists[2], || px(100.));
        assert_eq!(needs.width(), Some(px(200.)));
        needs.settle();
        assert_eq!(needs.width(), None);
        needs.follow(&lists[2], || px(100.));
        assert_eq!(needs.width(), Some(px(100.)));
    }

    #[test]
    fn the_columns_stand_side_by_side() {
        assert_eq!(edges(&[px(100.), px(240.)]), [px(0.), px(100.), px(340.)]);
        assert_eq!(edges(&[]), [px(0.)]);
    }
}
