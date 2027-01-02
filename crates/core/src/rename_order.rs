// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! The order in which several items are renamed when one takes the name another has now: "001" to
//! "002" and "002" to "003". Whatever carries out renames does them one after another and refuses a
//! name that is taken, so the item that has the name goes first. Items that take each other's names
//! in a ring ("a" to "b" and "b" to "a") have no first one: one of them goes by a name of its own
//! for the moment.

use std::collections::HashMap;
use std::path::PathBuf;

use crate::path::{JoinName as _, key};

/// Renames in an order in which every name is free when it is taken: first `aside`, then `rest`.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Steps {
    /// Items that make way under a passing name, each with that name. Usually none.
    pub aside: Vec<(PathBuf, String)>,
    /// All the renames, those of `aside` from their passing names.
    pub rest: Vec<(PathBuf, String)>,
}

/// The order for `renames` (each an item and its new name, no two alike), or `None` when any will
/// do: no item takes a name another has now.
pub fn steps(renames: &[(PathBuf, String)]) -> Option<Steps> {
    let at: HashMap<String, usize> = renames
        .iter()
        .enumerate()
        .map(|(ix, (path, _))| (key(path), ix))
        .collect();
    // The item each has to wait for: the one that has its new name now.
    let waits: Vec<Option<usize>> = renames
        .iter()
        .enumerate()
        .map(|(ix, (path, name))| {
            let other = at.get(&key(&path.with_name(name))).copied();
            other.filter(|other| *other != ix)
        })
        .collect();
    if waits.iter().all(Option::is_none) {
        return None;
    }
    let mut steps = Steps::default();
    let mut from: Vec<PathBuf> = renames.iter().map(|(path, _)| path.clone()).collect();
    // On the way now, or done.
    let mut seen = vec![false; renames.len()];
    let mut done = vec![false; renames.len()];
    for first in 0..renames.len() {
        let mut way = Vec::new();
        let mut next = Some(first);
        while let Some(ix) = next.filter(|ix| !seen[*ix]) {
            seen[ix] = true;
            way.push(ix);
            next = waits[ix];
        }
        // Back at one on the way: a ring. It makes way, and gets its name last of the ring.
        if let Some(ring) = next.filter(|ix| !done[*ix]) {
            let passing = passing_name(steps.aside.len());
            let path = &mut from[ring];
            steps.aside.push((path.clone(), passing.clone()));
            *path = path.with_name(&passing);
        }
        for ix in way.into_iter().rev() {
            done[ix] = true;
            steps.rest.push((from[ix].clone(), renames[ix].1.clone()));
        }
    }
    Some(steps)
}

/// A name nothing has: this process's own, and hidden from nobody, as an item keeps it when the
/// machine stops in that moment.
fn passing_name(ix: usize) -> String {
    format!("~arke-{}-{}.tmp", std::process::id(), ix + 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::path::Path;

    fn renames(pairs: &[(&str, &str)]) -> Vec<(PathBuf, String)> {
        pairs
            .iter()
            .map(|(from, to)| (Path::new("folder").join(from), (*to).to_owned()))
            .collect()
    }

    /// Carries the steps out one after another on a folder that refuses a name that is taken, and
    /// checks that every item (told by its old name) ends under its new one.
    fn check(pairs: &[(&str, &str)]) -> Steps {
        let steps = steps(&renames(pairs)).expect("an order is needed");
        let mut folder: BTreeMap<String, String> = pairs
            .iter()
            .map(|(from, _)| (from.to_lowercase(), (*from).to_owned()))
            .collect();
        for (path, to) in steps.aside.iter().chain(&steps.rest) {
            let from = path.file_name().unwrap().to_str().unwrap().to_lowercase();
            let item = folder.remove(&from).expect("it is there");
            let taken = folder.insert(to.to_lowercase(), item);
            assert_eq!(taken, None, "{to} is taken when {from} gets it");
        }
        for (from, to) in pairs {
            assert_eq!(folder[&to.to_lowercase()], *from);
        }
        steps
    }

    #[test]
    fn any_order_will_do_when_no_name_is_taken() {
        assert_eq!(steps(&[]), None);
        assert_eq!(steps(&renames(&[("a", "x"), ("b", "y")])), None);
        // Its own name in another case.
        assert_eq!(steps(&renames(&[("a", "A"), ("b", "y")])), None);
        // The same name in another folder.
        let other = (Path::new("other").join("b"), "a".to_owned());
        assert_eq!(steps(&[renames(&[("a", "x")]).remove(0), other]), None);
    }

    #[test]
    fn numbers_moved_on_by_one_start_at_the_end() {
        let steps = check(&[("001", "002"), ("002", "003"), ("003", "004"), ("x", "y")]);
        assert!(steps.aside.is_empty());
        let order: Vec<&str> = steps.rest.iter().map(|(_, to)| to.as_str()).collect();
        assert_eq!(order, ["004", "003", "002", "y"]);
        // Down by one: in the order given.
        let steps = check(&[("2", "1"), ("3", "2"), ("4", "3")]);
        let order: Vec<&str> = steps.rest.iter().map(|(_, to)| to.as_str()).collect();
        assert_eq!(order, ["1", "2", "3"]);
    }

    #[test]
    fn items_that_swap_names_go_by_a_passing_one() {
        assert_eq!(check(&[("a", "b"), ("b", "a")]).aside.len(), 1);
        // Elsewhere "b" and "B" are two names.
        if cfg!(windows) {
            assert_eq!(check(&[("a", "B"), ("b", "C"), ("C", "a")]).aside.len(), 1);
        }
        // Two rings, and one that waits for a ring.
        let steps = check(&[("a", "b"), ("b", "a"), ("1", "2"), ("2", "1"), ("z", "q")]);
        assert_eq!(steps.aside.len(), 2);
        assert_ne!(steps.aside[0].1, steps.aside[1].1);
    }
}
