// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! The names a rename gives, shown from the moment it is sent: a list has them only when its
//! folder's watcher tells of them, and showed the old ones again until then (#3148). A rename
//! that fails or is cancelled takes its names back.
//!
//! Only what is drawn: the list's entries keep the names they were listed by.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use arke_core::path::JoinName as _;
use arke_core::{Delta, Entry};
use gpui::SharedString;

use crate::explorer::Explorer;
use crate::explorer::view::cells::shown_name;
use crate::shell::FileOp;

/// The new names no list has yet, by the path each item had.
#[derive(Default)]
pub(crate) struct NewNames(HashMap<PathBuf, NewName>);

struct NewName {
    name: String,
    /// The rename is done; only the list is still to follow.
    done: bool,
}

/// What `op` renames: each item's path and its new name.
fn renames(op: &FileOp) -> Vec<(&Path, &str)> {
    match op {
        FileOp::Rename { path, new_name } => vec![(path, new_name)],
        FileOp::RenameMany { items } => items
            .iter()
            .map(|(path, name)| (path.as_path(), name.as_str()))
            .collect(),
        _ => Vec::new(),
    }
}

impl NewNames {
    /// `op` was sent. Items that swap names keep the old ones until the list says otherwise: files
    /// alike in everything but their names leave it as it was, with nothing to tell of.
    pub(super) fn sent(&mut self, op: &FileOp) {
        if let FileOp::RenameMany { items } = op
            && arke_core::rename_order::steps(items).is_some_and(|steps| !steps.aside.is_empty())
        {
            return;
        }
        for (path, name) in renames(op) {
            let name = NewName {
                name: name.to_owned(),
                done: false,
            };
            self.0.insert(path.to_path_buf(), name);
        }
    }

    /// `op` ended. `wait`: it is done and a list will tell of the names; otherwise they go.
    pub(super) fn ended(&mut self, op: &FileOp, wait: bool) {
        for (path, _) in renames(op) {
            if !wait {
                self.0.remove(path);
            } else if let Some(new) = self.0.get_mut(path) {
                new.done = true;
            }
        }
    }

    /// The list of `folder` is about to follow `delta`: the names it tells of are the list's now,
    /// and so is an old name that is there again after the rename.
    pub(in crate::explorer) fn heard(&mut self, folder: &Path, delta: &Delta) {
        if self.0.is_empty() {
            return;
        }
        let gone: HashSet<&str> = delta.removed.iter().map(|name| &**name).collect();
        let here: HashSet<&str> = delta.upserts.iter().map(|entry| &*entry.name).collect();
        self.0.retain(|path, new| {
            let old = path.file_name().and_then(|name| name.to_str());
            let told = old.is_some_and(|old| gone.contains(old) || new.done && here.contains(old))
                || here.contains(new.name.as_str());
            !told || path.parent() != Some(folder)
        });
    }

    /// `folder` was listed afresh, so with the names of the renames done.
    pub(in crate::explorer) fn listed(&mut self, folder: &Path) {
        self.0
            .retain(|path, new| !new.done || path.parent() != Some(folder));
    }
}

impl Explorer {
    /// `entry` as it is called once its rename is done, if it is being renamed. `level`: it is in
    /// the column of that folder, not in the list.
    fn as_renamed(&self, entry: &Entry, level: Option<&Path>) -> Option<Entry> {
        // Nearly always: nothing is looked up for the rows then.
        if self.new_names.0.is_empty() {
            return None;
        }
        let root = match level {
            Some(dir) => dir,
            None if self.search.mode => &self.search.results.as_ref()?.root,
            None => self.current_path()?,
        };
        let new = self.new_names.0.get(&root.join_name(&*entry.name))?;
        let parent = arke_core::tree::parent(&entry.name);
        Some(entry.renamed(&arke_core::tree::join(parent, &new.name)))
    }

    /// The name an item is shown by: the one it is being given, a folder's localized name (#370),
    /// otherwise its own (without the extension unless extensions are shown). `level`: see
    /// [`Self::as_renamed`].
    pub(in crate::explorer) fn shown_name_in(
        &self,
        entry: &Entry,
        level: Option<&Path>,
    ) -> SharedString {
        let show_ext = self.display.show_extensions;
        if let Some(renamed) = self.as_renamed(entry, level) {
            return shown_name(&renamed, show_ext);
        }
        match &entry.shown {
            Some(shown) => SharedString::from(shown.to_string()),
            None => shown_name(entry, show_ext),
        }
    }

    /// Whether `entry` of the list is selected: also by the name it is being given, which a
    /// rename selects ahead.
    pub(crate) fn row_selected(&self, entry: &Entry) -> bool {
        self.selection.contains(&entry.name)
            || self
                .as_renamed(entry, None)
                .is_some_and(|renamed| self.selection.contains(&renamed.name))
    }

    /// Whether `entry`, item `ix` of the folder's list or of a search's results, is drawn selected.
    pub(in crate::explorer) fn drawn_selected(&self, ix: usize, entry: &Entry) -> bool {
        if self.search.mode {
            self.item_selected(ix)
        } else {
            self.row_selected(entry)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use arke_core::EntryKind;

    fn delta(removed: &[&str], upserts: &[&str]) -> Delta {
        let entry = |name: &&str| Entry::new(*name, EntryKind::File, 1, None, 0);
        Delta {
            removed: removed.iter().map(|name| (*name).into()).collect(),
            upserts: upserts.iter().map(entry).collect(),
        }
    }

    /// A new name goes when its folder's list has it: not with another folder's changes, nor with
    /// other changes of its own.
    #[test]
    fn a_new_name_stays_until_the_list_has_it() {
        let folder = Path::new("r");
        let op = FileOp::Rename {
            path: folder.join("a.txt"),
            new_name: "b.txt".into(),
        };
        let left = |then: &dyn Fn(&mut NewNames)| {
            let mut names = NewNames::default();
            names.sent(&op);
            then(&mut names);
            names.0.len()
        };
        let renamed = delta(&["a.txt"], &["b.txt"]);
        assert_eq!(left(&|n| n.heard(folder, &renamed)), 0);
        assert_eq!(left(&|n| n.heard(Path::new("other"), &renamed)), 1);
        assert_eq!(left(&|n| n.heard(folder, &delta(&["c"], &["d"]))), 1);
        // The file written to just before it is renamed.
        let written = delta(&[], &["a.txt"]);
        assert_eq!(left(&|n| n.heard(folder, &written)), 1);
        // One of the old name made after it.
        let again = |n: &mut NewNames| {
            n.ended(&op, true);
            n.heard(folder, &written);
        };
        assert_eq!(left(&again), 0);
        // Listed afresh: only once the rename is done.
        assert_eq!(left(&|n| n.listed(folder)), 1);
        let listed = |n: &mut NewNames| {
            n.ended(&op, true);
            n.listed(folder);
        };
        assert_eq!(left(&listed), 0);
        assert_eq!(left(&|n| n.ended(&op, false)), 0);
    }
}
