// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! A rename of several items in which one takes the name another has now, and its undo: carried
//! out in an order in which no name is taken ([`arke_core::rename_order`]). For every kind of
//! place alike, as each renames one item after another. An archive is left out: it is written
//! once with all its new names.
//!
//! Items that take each other's names in a ring go by a passing name in between. Whatever goes
//! wrong, none is left under it: what was renamed goes back, and what failed is reported.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use arke_core::archive_path::in_archive;
use arke_core::path::{JoinName as _, key};
use arke_core::rename_order::{Steps, steps};

use super::undo::{renamed_back, renames_undone};
use crate::shell::{FileOp, OpOutcome, PutBack, ShellError, Undo};

type Outcome = Result<OpOutcome, ShellError>;

/// Runs `op` with `run`, in order where it is a rename that needs one.
pub(super) fn run_in_order(
    op: &FileOp,
    mut run: impl FnMut(&FileOp) -> (Outcome, Option<Undo>),
) -> (Outcome, Option<Undo>) {
    let FileOp::RenameMany { items } = op else {
        return run(op);
    };
    let Some(order) = order(items) else {
        return run(op);
    };
    let mut rename = |items: &[(PathBuf, String)]| {
        let (result, undo) = run(&FileOp::RenameMany {
            items: items.to_vec(),
        });
        let went = match &undo {
            Some(undo) => renames_undone(undo)
                .into_iter()
                .map(|(now, before)| (before, now))
                .collect(),
            None => renamed_back(pairs(items), &result),
        };
        (result, went)
    };
    let (result, went) = go(&order, &mut rename);
    (result, undo_of(went))
}

/// Undoes `undo` with `run`, in order where what it renames back needs one.
pub(super) fn undo_in_order(undo: &Undo, mut run: impl FnMut(&Undo) -> Outcome) -> Outcome {
    let back = renames_undone(undo);
    let named = |(now, before): &(PathBuf, PathBuf)| {
        let name = before.file_name()?.to_string_lossy().into_owned();
        Some((now.clone(), name))
    };
    let items: Vec<(PathBuf, String)> = back.iter().filter_map(named).collect();
    // One that comes back from another folder is no rename: such an undo has no names to swap.
    let order = (items.len() == undo.len()).then(|| order(&items)).flatten();
    let Some(order) = order else {
        return run(undo);
    };
    let mut rename = |items: &[(PathBuf, String)]| {
        let back = Undo::PutBack(
            items
                .iter()
                .filter_map(|(now, name)| {
                    Some(PutBack {
                        now: now.to_string_lossy().into_owned(),
                        parent: now.parent()?.to_path_buf(),
                        name: name.clone(),
                    })
                })
                .collect(),
        );
        let result = run(&back);
        let went = renamed_back(pairs(items), &result);
        (result, went)
    };
    go(&order, &mut rename).0
}

fn order(items: &[(PathBuf, String)]) -> Option<Steps> {
    if items.iter().any(|(path, _)| in_archive(path)) {
        return None;
    }
    steps(items)
}

/// Each of `items` with where it is going.
fn pairs(items: &[(PathBuf, String)]) -> Vec<(PathBuf, PathBuf)> {
    items
        .iter()
        .map(|(path, name)| (path.clone(), path.with_name(name)))
        .collect()
}

fn undo_of(went: Vec<(PathBuf, PathBuf)>) -> Option<Undo> {
    let back: Vec<PutBack> = went
        .into_iter()
        .filter_map(|(before, now)| {
            Some(PutBack {
                now: now.to_string_lossy().into_owned(),
                parent: before.parent()?.to_path_buf(),
                name: before.file_name()?.to_string_lossy().into_owned(),
            })
        })
        .collect();
    (!back.is_empty()).then_some(Undo::PutBack(back))
}

/// Renames, one after another; also which of them went through: where each was and where it is.
type Rename<'a> = dyn FnMut(&[(PathBuf, String)]) -> (Outcome, Vec<(PathBuf, PathBuf)>) + 'a;

/// Carries `order` out. What it returns knows nothing of passing names: every item is told by
/// where it was at first.
fn go(order: &Steps, rename: &mut Rename<'_>) -> (Outcome, Vec<(PathBuf, PathBuf)>) {
    // Where each item under a passing name was, by that name.
    let origin: HashMap<String, PathBuf> = order
        .aside
        .iter()
        .map(|(path, passing)| (key(&path.with_name(passing)), path.clone()))
        .collect();
    let first = |path: &Path| origin.get(&key(path)).cloned();
    if !order.aside.is_empty() {
        let (result, went) = rename(&order.aside);
        if !matches!(result, Ok(OpOutcome::Done)) {
            put_back(went, rename);
            return (result, Vec::new());
        }
    }
    let (result, went) = rename(&order.rest);
    let stuck: Vec<(PathBuf, PathBuf)> = order
        .rest
        .iter()
        .filter(|(path, _)| !went.iter().any(|(from, _)| key(from) == key(path)))
        .filter_map(|(path, _)| Some((first(path)?, path.clone())))
        .collect();
    let mut went: Vec<(PathBuf, PathBuf)> = went
        .into_iter()
        .map(|(from, now)| (first(&from).unwrap_or(from), now))
        .collect();
    if !stuck.is_empty() {
        went.extend(stuck);
        put_back(std::mem::take(&mut went), rename);
    }
    let result = result.map_err(|error| match error {
        ShellError::Items { mut failed } => {
            for failure in &mut failed {
                if let Some(first) = first(&failure.path) {
                    failure.path = first;
                }
            }
            ShellError::Items { failed }
        }
        other => other,
    });
    (result, went)
}

/// Gives items back the names they had: each where it was, and where it is.
fn put_back(went: Vec<(PathBuf, PathBuf)>, rename: &mut Rename<'_>) {
    let back: Vec<(PathBuf, String)> = went
        .into_iter()
        .filter_map(|(before, now)| Some((now, before.file_name()?.to_string_lossy().into_owned())))
        .collect();
    if back.is_empty() {
        return;
    }
    let order = steps(&back).unwrap_or(Steps {
        aside: Vec::new(),
        rest: back,
    });
    for part in [&order.aside, &order.rest] {
        if part.is_empty() {
            continue;
        }
        if let (Err(error), _) = rename(part) {
            log::warn!("rename: not everything got its old name back: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use arke_core::failure::FailReason;

    use super::*;
    use crate::shell::ItemFailure;

    /// A folder that renames one item after another and refuses a name that is taken, by name:
    /// what is in each file. `locked` can't be renamed.
    struct Folder {
        files: BTreeMap<String, String>,
        locked: Vec<&'static str>,
    }

    impl Folder {
        fn new(names: &[&str]) -> Self {
            Self {
                files: names
                    .iter()
                    .map(|name| ((*name).to_owned(), (*name).to_owned()))
                    .collect(),
                locked: Vec::new(),
            }
        }

        fn rename(&mut self, items: &[(PathBuf, String)]) -> (Outcome, Option<Undo>) {
            let mut failed = Vec::new();
            let mut went = Vec::new();
            for (path, to) in items {
                let from = path.file_name().unwrap().to_str().unwrap();
                let held = self.files.get(from).cloned().expect("it is there");
                if self.files.contains_key(to) || self.locked.contains(&held.as_str()) {
                    let why = FailReason::NameTaken;
                    failed.push(ItemFailure::new(path.clone(), why, String::new()));
                    continue;
                }
                self.files.remove(from);
                self.files.insert(to.clone(), held);
                went.push((path.clone(), path.with_name(to)));
            }
            let result = if failed.is_empty() {
                Ok(OpOutcome::Done)
            } else {
                Err(ShellError::Items { failed })
            };
            (result, undo_of(went))
        }

        fn run(&mut self, pairs: &[(&str, &str)]) -> (Outcome, Option<Undo>) {
            let items = pairs
                .iter()
                .map(|(from, to)| (Path::new("folder").join(from), (*to).to_owned()))
                .collect();
            run_in_order(&FileOp::RenameMany { items }, |op| {
                let FileOp::RenameMany { items } = op else {
                    panic!("a rename");
                };
                self.rename(items)
            })
        }

        fn undo(&mut self, undo: &Undo) -> Outcome {
            undo_in_order(undo, |undo| {
                let Undo::PutBack(items) = undo else {
                    panic!("a rename's undo");
                };
                let items: Vec<(PathBuf, String)> = items
                    .iter()
                    .map(|item| (PathBuf::from(&item.now), item.name.clone()))
                    .collect();
                self.rename(&items).0
            })
        }

        /// Every item has the name it had at first.
        fn is_as_it_was(&self) -> bool {
            self.files.iter().all(|(name, held)| name == held)
        }
    }

    #[test]
    fn names_that_move_on_and_their_undo() {
        for pairs in [
            &[("1", "2"), ("2", "3"), ("3", "4")][..],
            &[("2", "1"), ("3", "2"), ("4", "3")],
            &[("a", "b"), ("b", "a"), ("c", "d")],
            &[("a", "b"), ("b", "c"), ("c", "a"), ("1", "2"), ("2", "1")],
            &[("a", "x"), ("b", "y")],
        ] {
            let names: Vec<&str> = pairs.iter().map(|(from, _)| *from).collect();
            let mut folder = Folder::new(&names);
            let (result, undo) = folder.run(pairs);
            assert!(matches!(result, Ok(OpOutcome::Done)), "{result:?}");
            for (from, to) in pairs {
                assert_eq!(folder.files[*to], *from);
            }
            let undo = undo.expect("it can be undone");
            assert_eq!(undo.len(), pairs.len(), "one step each, no passing names");
            let result = folder.undo(&undo);
            assert!(matches!(result, Ok(OpOutcome::Done)), "{result:?}");
            assert!(folder.is_as_it_was(), "{:?}", folder.files);
        }
    }

    /// One of a ring can't be renamed: all of them have their old names, and the failure names an
    /// item the user knows.
    #[test]
    fn nothing_is_left_under_a_passing_name() {
        for locked in ["a", "b", "c"] {
            let mut folder = Folder::new(&["a", "b", "c", "z"]);
            folder.locked = vec![locked];
            let (result, undo) = folder.run(&[("a", "b"), ("b", "c"), ("c", "a"), ("z", "y")]);
            let Err(ShellError::Items { failed }) = result else {
                panic!("{locked} is locked: {result:?}");
            };
            for failure in &failed {
                let name = failure.path.file_name().unwrap().to_str().unwrap();
                assert!(["a", "b", "c"].contains(&name), "{name}");
            }
            assert!(undo.is_none());
            assert!(folder.is_as_it_was(), "{locked}: {:?}", folder.files);
        }
    }

    /// Without a ring, what could be renamed is, and can be undone.
    #[test]
    fn the_others_go_on_when_one_is_locked() {
        let mut folder = Folder::new(&["1", "2", "3"]);
        folder.locked = vec!["2"];
        let (result, undo) = folder.run(&[("1", "2"), ("2", "3"), ("3", "4")]);
        assert!(matches!(result, Err(ShellError::Items { failed }) if failed.len() == 2));
        assert_eq!(folder.files["4"], "3");
        folder.locked.clear();
        let result = folder.undo(&undo.expect("one was renamed"));
        assert!(matches!(result, Ok(OpOutcome::Done)), "{result:?}");
        assert!(folder.is_as_it_was());
    }
}
