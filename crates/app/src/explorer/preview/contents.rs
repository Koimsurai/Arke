// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! What is in a previewed folder or archive, as a list of which only the rows on screen are
//! built, so all of it is shown however much there is. A folder is listed whole at once. An
//! archive is listed from its start, and read on as the list is scrolled (`more.rs`).

use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

use arke_core::Entry;
use arke_core::archive::{ArchiveItem, ArchiveListing, one_line};
use arke_core::filetype::FileKind;
use arke_core::format::{format_count, format_size};
use gpui::{
    AnyElement, Entity, Pixels, ScrollHandle, SharedString, UniformListScrollHandle, div, point,
    prelude::*,
};

use super::super::view::shells::item_list;
use super::super::{entry_icon, kind_icon, path_icon};
use super::more::More;
use super::pane::{PreviewEvent, PreviewPane};
use crate::theme;

/// An archive on screen, as far as it was listed.
pub(crate) struct ArchiveView {
    pub(crate) listing: Arc<ArchiveListing>,
    more: Rc<More>,
}

impl ArchiveView {
    pub(super) const fn new(listing: Arc<ArchiveListing>, more: Rc<More>) -> Self {
        Self { listing, more }
    }

    pub(super) const fn more(&self) -> &Rc<More> {
        &self.more
    }

    /// More of the archive is listed. The items that come in are sorted in among the ones there
    /// are, so each of `scrolls` (with the scale of its rows) goes to where the item at its top is
    /// now.
    pub(super) fn extend(&mut self, listing: ArchiveListing, scrolls: [(&ScrollHandle, f32); 2]) {
        for (scroll, scale) in scrolls {
            let (at, row) = (scroll.offset(), row_h(scale));
            if at.y >= Pixels::ZERO {
                continue;
            }
            let top = (-at.y / row) as usize;
            let same = |old: &ArchiveItem| {
                let mut items = listing.items.iter();
                items.position(|item| item.path == old.path && item.is_dir == old.is_dir)
            };
            if let Some(now) = self.listing.items.get(top).and_then(same) {
                let further = row * (now as f32 - top as f32);
                scroll.correct_offset(point(at.x, at.y - further));
            }
        }
        let on = goes_on(&listing);
        let old = std::mem::replace(&mut self.listing, Arc::new(listing));
        self.more.let_go(old);
        self.more.came(on);
    }

    /// Says how much of it isn't listed.
    fn left_out(&self) -> Option<String> {
        let listing = &self.listing;
        if !goes_on(listing) {
            return None;
        }
        let more = (listing.files + listing.dirs).saturating_sub(listing.items.len());
        Some(if listing.complete {
            t!("preview.more_items", count = format_count(more)).into_owned()
        } else {
            t!("preview.more_unknown").into_owned()
        })
    }
}

impl Drop for ArchiveView {
    fn drop(&mut self) {
        self.more.let_go(std::mem::take(&mut self.listing));
    }
}

/// Whether the archive has items past the ones in `listing`.
pub(super) const fn goes_on(listing: &ArchiveListing) -> bool {
    !listing.complete || listing.items.len() < listing.files + listing.dirs
}

/// Height of a row, `scale` times the pane's.
fn row_h(scale: f32) -> Pixels {
    (theme::s_24() + theme::s_4()) * scale
}

/// `rows` rows, of which `make` makes the ones on screen. `zoom` is Quick Look's text scale
/// (`None` in the pane, which keeps the text size around it).
fn list(
    id: &'static str,
    rows: usize,
    zoom: Option<f32>,
    scroll: &ScrollHandle,
    make: impl Fn(usize) -> AnyElement + 'static,
) -> gpui::Div {
    let handle = UniformListScrollHandle::new();
    handle.0.borrow_mut().base_handle = scroll.clone();
    let rows = item_list(id, rows, &handle, move |range, _, _| {
        range.map(&make).collect()
    });
    div()
        .relative()
        .size_full()
        .flex()
        .flex_col()
        .when_some(zoom, |d, zoom| d.text_size(theme::fs_14() * zoom))
        .child(rows)
}

/// A row of either list.
fn row(scale: f32) -> gpui::Div {
    div()
        .h(row_h(scale))
        .w_full()
        .px(theme::s_8())
        .flex()
        .flex_none()
        .items_center()
        .gap(theme::s_8())
}

/// Folder contents. With `pane` the entries are clickable: enter that folder and select the
/// clicked item.
pub(super) fn folder_list(
    dir: &Path,
    entries: &Arc<Vec<Entry>>,
    zoom: Option<f32>,
    scroll: &ScrollHandle,
    pane: Option<Entity<PreviewPane>>,
) -> AnyElement {
    let scale = zoom.unwrap_or(1.);
    if entries.is_empty() {
        return div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .text_size(theme::fs_12())
            .text_color(theme::text_subtle())
            .child(t!("list.empty").into_owned())
            .into_any_element();
    }
    let (dir, shown) = (dir.to_path_buf(), Arc::clone(entries));
    let make = move |ix: usize| {
        let entry = &shown[ix];
        let row = row(scale)
            .id(("preview-row", ix))
            .debug_selector(|| format!("preview-row-{ix}"))
            .rounded(theme::r_8())
            .when(entry.dimmed(), |d| d.text_color(theme::text_subtle()))
            .child(entry_icon(entry, theme::icon() * scale))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(SharedString::from(Arc::clone(&entry.name))),
            );
        let Some(pane) = pane.clone() else {
            return row.into_any_element();
        };
        let (dir, name) = (dir.clone(), Arc::clone(&entry.name));
        row.cursor_pointer()
            .hover(|s| s.bg(theme::wash()))
            .on_click(move |_, _, cx| {
                let (dir, name) = (dir.clone(), Arc::clone(&name));
                pane.update(cx, |_, cx| {
                    cx.emit(PreviewEvent::EnterSelecting { dir, name });
                });
            })
            .into_any_element()
    };
    list("preview-folder", entries.len(), zoom, scroll, make).into_any_element()
}

/// Archive contents: dimmed parent folder, name, size; and below them how many more there are.
pub(super) fn archive_list(
    view: &ArchiveView,
    zoom: Option<f32>,
    scroll: &ScrollHandle,
) -> AnyElement {
    let scale = zoom.unwrap_or(1.);
    let listing = Arc::clone(&view.listing);
    let left_out = view.left_out().map(SharedString::from);
    let rows = listing.items.len() + usize::from(left_out.is_some());
    let make = move |ix: usize| match (listing.items.get(ix), &left_out) {
        (Some(item), _) => archive_row(item, scale).into_any_element(),
        (None, note) => row(scale)
            .text_size(theme::fs_12() * scale)
            .text_color(theme::text_subtle())
            .children(note.clone())
            .into_any_element(),
    };
    list("preview-archive", rows, zoom, scroll, make)
        .children(view.more.at_end(scroll, (true, false)))
        .into_any_element()
}

fn archive_row(item: &ArchiveItem, scale: f32) -> gpui::Div {
    // Names are drawn on one line: a line feed in one would overlap the next row (#1955).
    let (dir, name) = match item.path.rsplit_once('/') {
        Some((dir, name)) => (
            Some(format!("{}/", one_line(dir))),
            one_line(name).into_owned(),
        ),
        None => (None, one_line(&item.path).into_owned()),
    };
    let side = theme::icon() * scale;
    let icon = if item.is_dir {
        kind_icon(FileKind::Folder, side)
    } else {
        path_icon(Path::new(&name), side)
    };
    row(scale)
        .child(icon)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .overflow_hidden()
                .whitespace_nowrap()
                .children(dir.map(|d| {
                    div()
                        .flex_shrink(1.)
                        .min_w_0()
                        .text_ellipsis_start()
                        .overflow_hidden()
                        .text_color(theme::text_subtle())
                        .child(d)
                }))
                .child(div().flex_none().child(name)),
        )
        .when(!item.is_dir, |d| {
            d.child(
                div()
                    .flex_none()
                    .text_size(theme::fs_12() * scale)
                    .text_color(theme::text_subtle())
                    .child(format_size(item.size)),
            )
        })
}
