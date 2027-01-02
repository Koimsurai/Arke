// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! Sizes of selected folders worked out when asked (#991).
//!
//! Where the list doesn't work out folder sizes ("Calculate folder sizes" off, or a network
//! location), the selection's total in the status row counts files only. The row then says how
//! many selected folders it leaves out, with "Calculate" after it. A click walks just those
//! folders, one after the other (the list's own walk and cache, `sizes.rs`); their sizes show in
//! the Size column and join the total as they come. Nothing else is walked, and nothing is
//! asked for again until the user clicks.
//!
//! - A size the preview pane was asked for (`preview/folder_total.rs`) joins them, and the pane
//!   takes over the ones worked out here.
//! - Sorted by size, the list reorders by them once the last one asked for is in, as it does for
//!   the sizes it works out itself (#3230). A size the preview only found in the cache fills in
//!   where the row is: going from folder to folder doesn't move the rows.
//! - Leaving the folder, searching or F5 forgets them and stops the walk.
//! - A folder that couldn't be read isn't offered again in that folder.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use arke_core::path::JoinName as _;
use gpui::Context;

use super::sizes::{FolderSize, Total, TotalWalk};
use super::{AppEvent, Explorer};

/// The folder sizes asked for in the folder shown.
#[derive(Default)]
pub(super) struct AskedSizes {
    /// The folder they belong to.
    dir: Option<PathBuf>,
    /// By name: being worked out, known, or unreadable.
    sizes: HashMap<Arc<str>, Total>,
    /// Stops the walks when dropped.
    walks: Vec<TotalWalk>,
    /// Bumped whenever `sizes` changes (the selection's totals are kept until it does).
    rev: u64,
    /// `rev` when the last answer to a click came in: what a list sorted by size goes by. `None`
    /// while nothing was asked for.
    answered: Option<u64>,
}

impl AskedSizes {
    pub(super) const fn revision(&self) -> u64 {
        self.rev
    }

    /// The version of the sizes to sort the folder `here` by, if a click asked for any there.
    pub(super) fn answered(&self, here: &Path) -> Option<u64> {
        self.answered.filter(|_| self.dir.as_deref() == Some(here))
    }

    /// Some are still being worked out.
    pub(super) fn computing(&self) -> bool {
        self.sizes.values().any(|t| *t == Total::Calculating)
    }

    /// The ones known (name -> bytes), for sorting.
    pub(super) fn known(&self) -> HashMap<Arc<str>, u64> {
        self.sizes
            .iter()
            .filter_map(|(name, total)| match total {
                Total::Known(bytes) => Some((Arc::clone(name), *bytes)),
                Total::Calculating | Total::Unknown | Total::Ask => None,
            })
            .collect()
    }

    /// Forgets them and stops the walks.
    fn clear(&mut self) {
        self.walks.clear();
        self.dir = None;
        self.answered = None;
        if !self.sizes.is_empty() {
            self.sizes.clear();
            self.rev += 1;
        }
    }
}

impl Explorer {
    /// What was asked for of subfolder `name`, as the Size column shows it.
    pub(super) fn asked_size(&self, name: &str) -> FolderSize {
        let here = self.model.as_ref().map(|m| m.path.as_path());
        if self.asked_sizes.dir.is_none() || self.asked_sizes.dir.as_deref() != here {
            return FolderSize::Unknown;
        }
        match self.asked_sizes.sizes.get(name) {
            Some(Total::Known(bytes)) => FolderSize::Known {
                bytes: *bytes,
                fresh: true,
            },
            Some(Total::Calculating) => FolderSize::Computing,
            Some(Total::Unknown | Total::Ask) | None => FolderSize::Unknown,
        }
    }

    /// Whether the selection's total may offer to work out folder `name`: the list doesn't work
    /// out sizes here, and none was asked for (one that couldn't be read isn't offered again).
    pub(super) fn may_ask_size(&self, name: &str) -> bool {
        let Some(here) = self.model.as_ref().map(|m| m.path.as_path()) else {
            return false;
        };
        let asked = self.asked_sizes.dir.as_deref() == Some(here)
            && self.asked_sizes.sizes.contains_key(name);
        !self.search.mode && !self.folder_sizes.of(here) && !asked
    }

    /// "Calculate" in the status row: works out the sizes of the selected folders that have
    /// none, one after the other.
    pub(super) fn calculate_selected_sizes(&mut self, cx: &mut Context<Self>) {
        let Some(model) = self.model.as_ref() else {
            return;
        };
        let Some(list) = self.view() else {
            return;
        };
        let dir = model.path.clone();
        let names: Vec<Arc<str>> = list
            .iter()
            .filter(|e| e.is_dir_like() && self.selection.contains(&e.name))
            .filter(|e| self.may_ask_size(&e.name))
            .map(|e| Arc::clone(&e.name))
            .collect();
        if names.is_empty() {
            return;
        }
        if self.asked_sizes.dir.as_ref() != Some(&dir) {
            self.asked_sizes.clear();
            self.asked_sizes.dir = Some(dir.clone());
        }
        // A row of an expanded folder is named by its path from the folder shown.
        let paths: Vec<PathBuf> = names.iter().map(|n| dir.join_name(&**n)).collect();
        let by_path: HashMap<PathBuf, Arc<str>> =
            paths.iter().cloned().zip(names.iter().cloned()).collect();
        for name in names {
            self.asked_sizes.sizes.insert(name, Total::Calculating);
        }
        self.asked_sizes.rev += 1;
        let tx = self.events_tx.clone();
        let walk = TotalWalk::start_each(
            paths,
            Arc::clone(&self.services.fs),
            cx,
            move |path, bytes| {
                if let Some(name) = by_path.get(&path) {
                    let _ = tx.send(AppEvent::AskedFolderSize {
                        dir: dir.clone(),
                        name: Arc::clone(name),
                        bytes,
                    });
                }
            },
        );
        self.asked_sizes.walks.push(walk);
        cx.notify();
    }

    /// One of the asked folders is worked out (`None`: it couldn't be read).
    pub(super) fn handle_asked_size(
        &mut self,
        dir: &Path,
        name: Arc<str>,
        bytes: Option<u64>,
        cx: &mut Context<Self>,
    ) {
        if self.asked_sizes.dir.as_deref() != Some(dir) {
            return;
        }
        if let Some(bytes) = bytes {
            let path = dir.join_name(&*name);
            self.preview
                .update(cx, |p, cx| p.take_folder_total(&path, bytes, cx));
        }
        self.asked_sizes.sizes.insert(name, Total::found(bytes));
        self.asked_sizes.rev += 1;
        self.asked_sizes.answered = Some(self.asked_sizes.rev);
        if !self.asked_sizes.computing() {
            self.asked_sizes.walks.clear();
        }
        self.ensure_sorted(cx);
        cx.notify();
    }

    /// The preview pane knows the size of the folder at `path`: the list and the totals show it
    /// too, when it is one of the rows and the list doesn't work out sizes here. `asked`: a click
    /// there worked it out, and the pane didn't just find it or walk it by itself.
    pub(super) fn keep_asked_size(
        &mut self,
        path: &Path,
        bytes: u64,
        asked: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(dir) = self.model.as_ref().map(|m| m.path.clone()) else {
            return;
        };
        if self.search.mode || self.folder_sizes.of(&dir) || !path.starts_with(&dir) {
            return;
        }
        let name = self.view().and_then(|list| {
            list.iter()
                .find(|e| e.is_dir_like() && dir.join_name(&*e.name) == path)
                .map(|e| Arc::clone(&e.name))
        });
        let Some(name) = name else {
            return;
        };
        if self.asked_sizes.dir.as_ref() != Some(&dir) {
            self.asked_sizes.clear();
            self.asked_sizes.dir = Some(dir);
        }
        self.asked_sizes.sizes.insert(name, Total::Known(bytes));
        self.asked_sizes.rev += 1;
        if asked {
            self.asked_sizes.answered = Some(self.asked_sizes.rev);
            self.ensure_sorted(cx);
        }
        cx.notify();
    }

    /// F5: the asked sizes go, also from the cache, so neither the list nor the preview pane
    /// takes them up again without a new walk.
    pub(super) fn refresh_asked_sizes(&mut self, cx: &mut Context<Self>) {
        if let Some(dir) = self.asked_sizes.dir.take() {
            let folders = self
                .asked_sizes
                .sizes
                .keys()
                .map(|name| dir.join_name(&**name));
            super::sizes::outdate(folders, cx);
        }
        self.asked_sizes.clear();
        self.ensure_sorted(cx);
    }

    /// Before each render: leaving the folder, or searching, forgets the asked sizes.
    pub(super) fn sync_asked_sizes(&mut self, cx: &mut Context<Self>) {
        let here = self.model.as_ref().map(|m| m.path.as_path());
        if self.asked_sizes.dir.is_some()
            && (self.search.mode || self.asked_sizes.dir.as_deref() != here)
        {
            self.asked_sizes.clear();
            // Back from the search the folder shows no sizes: nor is it in their order.
            self.ensure_sorted(cx);
        }
    }
}
