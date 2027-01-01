// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! Whose eyes the index was built with ([`Sight`]), and the folders it has without what is in
//! them because the user may not list them. Kept with the saved index, so one built with others'
//! (by a service from before it looked at permissions, or by Arke run as administrator) is built
//! again, and a size counted from it says when it isn't all.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use super::Shared;
use super::left_out::{save_names, saved_names};
use crate::journal::Sight;

/// What an index was built with.
#[derive(Debug, Default)]
pub(super) struct SeenWith {
    sight: Sight,
    /// Folders the user may not list, from the listing it was built from and the changes since.
    withheld: HashSet<PathBuf>,
    /// They changed since they were saved.
    unsaved: bool,
}

impl Shared {
    /// Whose eyes the journal looks with now.
    pub(super) fn journal_sight(&self) -> Sight {
        self.opts
            .journal
            .as_ref()
            .map_or(Sight::Unlimited, |journal| journal.sight())
    }

    /// Whether the index was built with other eyes than the journal looks with now. Never for a
    /// service that doesn't say: it would be built again at every start.
    pub(super) fn sight_changed(&self) -> bool {
        let now = self.journal_sight();
        now != Sight::Unlimited && now != self.seen.lock().sight
    }

    /// Notes what a build just saw with `sight`, before it is saved.
    pub(super) fn note_seen(&self, sight: Sight, withheld: Vec<PathBuf>) {
        *self.seen.lock() = SeenWith {
            sight,
            withheld: withheld.into_iter().collect(),
            unsaved: true,
        };
    }

    /// Takes over what the index just loaded from `cache` was built with.
    pub(super) fn recall_seen(&self, index: &crate::index::Index, cache: &Path) {
        let sight = index
            .extension(crate::index::extension_tags::SIGHT)
            .map_or(Sight::Unlimited, sight_of);
        *self.seen.lock() = SeenWith {
            sight,
            withheld: saved_names(&withheld_path(cache))
                .into_iter()
                .map(PathBuf::from)
                .collect(),
            unsaved: false,
        };
    }

    /// The saved file's extension that says whose eyes it was built with
    /// ([`crate::index::extension_tags::SIGHT`]).
    pub(super) fn sight_extension(&self) -> Vec<u8> {
        let sight = self.seen.lock().sight;
        vec![match sight {
            Sight::Unlimited => 0,
            Sight::User => 1,
            Sight::Administrator => 2,
        }]
    }

    /// The user may not list `folder` (any more), or may (again).
    pub(super) fn withhold(&self, folder: &Path, withheld: bool) {
        let mut seen = self.seen.lock();
        seen.unsaved |= if withheld {
            seen.withheld.insert(folder.to_path_buf())
        } else {
            seen.withheld.remove(folder)
        };
    }

    /// Whether the index has `folder` without what is in it ([`Self::withhold`]).
    pub(super) fn is_withheld(&self, folder: &Path) -> bool {
        self.seen.lock().withheld.contains(folder)
    }

    /// Looks again at the folders a saved index is without, in the background: the user may have
    /// been let in without a change to the folders, as a member of another group.
    pub(super) fn look_at_withheld(self: &std::sync::Arc<Self>) {
        let folders: Vec<PathBuf> = self.seen.lock().withheld.iter().cloned().collect();
        if !folders.is_empty() && self.journal_sight() != Sight::Unlimited {
            self.enqueue(folders.into_iter().map(|folder| (folder, false)));
        }
    }

    /// A folder was renamed or moved: those withheld in it are where it is now.
    pub(super) fn withheld_moved(&self, from: &Path, to: &Path) {
        let mut seen = self.seen.lock();
        let moved: Vec<PathBuf> = seen
            .withheld
            .iter()
            .filter(|folder| folder.starts_with(from))
            .cloned()
            .collect();
        for old in moved {
            if let Ok(rest) = old.strip_prefix(from) {
                // Joining nothing would end it with a separator.
                let new = if rest.as_os_str().is_empty() {
                    to.to_path_buf()
                } else {
                    to.join(rest)
                };
                seen.withheld.insert(new);
                seen.unsaved = true;
            }
            seen.withheld.remove(&old);
        }
    }

    /// Saves the folders withheld beside the index if they changed.
    pub(super) fn save_withheld(&self) {
        let Some(cache) = &self.opts.cache else {
            return;
        };
        let folders: Vec<PathBuf> = {
            let mut seen = self.seen.lock();
            if !std::mem::take(&mut seen.unsaved) {
                return;
            }
            seen.withheld.iter().cloned().collect()
        };
        save_names(&withheld_path(cache), &folders);
    }

    /// The folders in `dir` (or `dir` itself) that the user may not list, so a count of it from
    /// the index isn't all. Doesn't ask the disk about them ([`Self::still_withheld`]).
    pub(super) fn withheld_in(&self, dir: &Path) -> Vec<PathBuf> {
        let seen = self.seen.lock();
        if seen.withheld.is_empty() {
            return Vec::new();
        }
        let dir = crate::path::key(dir);
        seen.withheld
            .iter()
            .filter(|folder| crate::path::key_within(&crate::path::key(folder), &dir))
            .cloned()
            .collect()
    }

    /// Whether one of `folders` can't be listed now. Stops at the first.
    pub(super) fn still_withheld<'a>(
        &self,
        folders: impl IntoIterator<Item = &'a PathBuf>,
    ) -> bool {
        folders.into_iter().any(|folder| {
            self.fs
                .read_dir(folder)
                .is_err_and(|err| err.kind() == std::io::ErrorKind::PermissionDenied)
        })
    }
}

/// Reads [`Shared::sight_extension`]; anything a later version may write is another sight than
/// any here, and the index is built again.
fn sight_of(bytes: &[u8]) -> Sight {
    match bytes {
        [1] => Sight::User,
        [2] => Sight::Administrator,
        _ => Sight::Unlimited,
    }
}

/// The folders the saved index has without their contents, a path per line (`index.bin` ->
/// `index.withheld`); no file when there are none.
pub(super) fn withheld_path(cache: &Path) -> PathBuf {
    cache.with_extension("withheld")
}
