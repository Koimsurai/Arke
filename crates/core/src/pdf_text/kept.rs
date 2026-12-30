// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! One file's content kept for the next question about it.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use super::has_room;

/// What was made of the file asked about last; `None` in it: nothing could be.
pub(super) struct Kept<T>(Option<(Stamp, Option<T>)>);

/// What tells a file from another, and from itself once it was written again.
#[derive(PartialEq)]
struct Stamp {
    path: PathBuf,
    size: u64,
    modified: Option<SystemTime>,
}

impl<T> Kept<T> {
    /// With no file kept.
    pub(super) const fn new() -> Self {
        Self(None)
    }

    /// What `make` makes of the file at `path`, or made before.
    pub(super) fn of(&mut self, path: &Path, make: impl FnOnce(&Path) -> Option<T>) -> Option<&T> {
        let meta = std::fs::metadata(path).ok()?;
        let stamp = Stamp {
            path: path.to_path_buf(),
            size: meta.len(),
            modified: meta.modified().ok(),
        };
        if self.0.as_ref().is_none_or(|(kept, _)| *kept != stamp) {
            // The one before goes first: there may not be room for both.
            self.0 = None;
            self.0 = Some((stamp, make(path)));
        }
        self.0.as_ref()?.1.as_ref()
    }

    /// Lets the file go.
    pub(super) fn forget(&mut self) {
        self.0 = None;
    }
}

/// The file at `path`, unless it would take too much memory. Never a cloud placeholder: that would
/// download it.
pub(super) fn read_whole(path: &Path) -> Option<Vec<u8>> {
    debug_assert!(!crate::fs::is_ui_thread(), "a whole file is read");
    let size = std::fs::metadata(path).ok()?.len();
    if !has_room(size, crate::index::free_memory() as u64) {
        log::info!("no room to read {} ({size} bytes)", path.display());
        return None;
    }
    std::fs::read(path).ok()
}
