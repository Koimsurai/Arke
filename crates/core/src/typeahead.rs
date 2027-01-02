// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! Type-to-select in a list of names.
//!
//! What is typed goes to the next name that starts with it, as in File Explorer. Only when none
//! does, to the next one that has it further in (#1061): `opti` finds `17. Option Plan`.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::entry::Entry;

/// The name being typed.
#[derive(Debug, Default)]
pub struct TypeAhead {
    buffer: String,
    last_input: Option<Instant>,
    /// Pinyin spellings of names with Han characters, filled as the pinyin pass reaches them
    /// (#659) and dropped when a new name is typed. A name's spellings never change.
    spelled: HashMap<Arc<str>, Vec<Spelled>>,
}

/// Pause after which the next key starts a new name.
const TYPEAHEAD_TIMEOUT: Duration = Duration::from_millis(1000);

/// Where in a name the typed text has to be.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Start,
    Anywhere,
}

/// One way a name is spelled in pinyin, and where in it each character's reading starts: typed
/// text matches from there on, not from the middle of a syllable, which would find nearly any
/// Chinese name (`an` is in every `wenjian`).
#[derive(Debug)]
struct Spelled {
    text: String,
    starts: Vec<usize>,
}

impl Spelled {
    fn all(name: &str) -> Vec<Self> {
        crate::pinyin::spellings_with_origins(name)
            .into_iter()
            .map(|spelling| {
                let mut before = None;
                let starts = (spelling.text.char_indices().zip(&spelling.from))
                    .filter(|(_, from)| before.replace(**from) != Some(**from))
                    .map(|((at, _), _)| at)
                    .collect();
                Self {
                    text: spelling.text,
                    starts,
                }
            })
            .collect()
    }

    /// `typed` is ASCII.
    fn has(&self, typed: &str, part: Part) -> bool {
        let here = |at: usize| {
            self.text.as_bytes()[at..]
                .get(..typed.len())
                .is_some_and(|text| text.eq_ignore_ascii_case(typed.as_bytes()))
        };
        match part {
            Part::Start => here(0),
            Part::Anywhere => self.starts.iter().any(|&at| here(at)),
        }
    }
}

impl TypeAhead {
    /// Feeds a typed character and returns the index to select. `current` is the current selection.
    pub fn input(
        &mut self,
        text: &str,
        now: Instant,
        entries: &[Entry],
        current: Option<usize>,
    ) -> Option<usize> {
        if self
            .last_input
            .is_none_or(|t| now.duration_since(t) > TYPEAHEAD_TIMEOUT)
        {
            self.buffer.clear();
            self.spelled.clear();
        }
        self.last_input = Some(now);
        self.buffer.push_str(&text.to_lowercase());

        // Same character repeated: cycle through the items it finds.
        let mut chars = self.buffer.chars();
        let first = chars.next()?;
        let cycling = self.buffer.chars().count() > 1 && chars.all(|c| c == first);
        if cycling {
            let mut buf = [0u8; 4];
            let start = current.map_or(0, |c| c + 1);
            return self.find(entries, first.encode_utf8(&mut buf), start);
        }
        // Otherwise search from the current item, inclusive, so typing more letters stays put.
        let typed = std::mem::take(&mut self.buffer);
        let found = self.find(entries, &typed, current.unwrap_or(0));
        self.buffer = typed;
        found
    }

    /// First item from `start` (wrapping around) whose name starts with `typed`, or else has it
    /// somewhere; for each, the names as they are written come before their pinyin.
    fn find(&mut self, entries: &[Entry], typed: &str, start: usize) -> Option<usize> {
        [Part::Start, Part::Anywhere].into_iter().find_map(|part| {
            find_written(entries, typed, start, part)
                .or_else(|| self.find_spelled(entries, typed, start, part))
        })
    }

    /// First item from `start` (wrapping around) with a Chinese name whose pinyin, full or
    /// initials, has the typed text (`wd` or `wendang` for 文档, #659). Only tried when no name
    /// has it as written. Names without Han characters cost one ASCII check; the others are
    /// spelled once per typing and stop at the first match.
    fn find_spelled(
        &mut self,
        entries: &[Entry],
        typed: &str,
        start: usize,
        part: Part,
    ) -> Option<usize> {
        // Pinyin is ASCII letters (and digits kept from the name), so other text can't match.
        if !typed.is_ascii() {
            return None;
        }
        around(entries.len(), start).find(|&i| {
            let entry = &entries[i];
            let name = entry.shown_name();
            crate::pinyin::has_han(name)
                && self
                    .spelled
                    .entry(Arc::clone(&entry.name))
                    .or_insert_with(|| Spelled::all(name))
                    .iter()
                    .any(|s| s.has(typed, part))
        })
    }

    /// A type-ahead is in progress (last key still within the timeout), so space is part of
    /// the name rather than quick preview.
    pub fn is_typing(&self, now: Instant) -> bool {
        !self.buffer.is_empty()
            && self
                .last_input
                .is_some_and(|t| now.duration_since(t) <= TYPEAHEAD_TIMEOUT)
    }

    /// Forgets the typed name (e.g. after navigating).
    pub fn reset(&mut self) {
        self.buffer.clear();
        self.spelled.clear();
        self.last_input = None;
    }
}

/// The `n` items of a list once each, from `start` on and around its end.
fn around(n: usize, start: usize) -> impl Iterator<Item = usize> {
    let start = start.checked_rem(n).unwrap_or(0);
    (start..n).chain(0..start)
}

/// First item from `start` (wrapping around) whose lowercase name has `typed` in `part`.
fn find_written(entries: &[Entry], typed: &str, start: usize, part: Part) -> Option<usize> {
    around(entries.len(), start).find(|&i| {
        let name = entries[i].shown_key();
        match part {
            Part::Start => name.starts_with(typed),
            Part::Anywhere => name.contains(typed),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entry::EntryKind;

    fn list(names: &[&str]) -> Vec<Entry> {
        names
            .iter()
            .map(|n| Entry::new(*n, EntryKind::File, 0, None, 0))
            .collect()
    }

    #[test]
    fn prefix_and_cycle() {
        let e = list(&["alpha", "beta", "bravo", "charlie"]);
        let mut t = TypeAhead::default();
        let now = Instant::now();
        assert_eq!(t.input("b", now, &e, Some(0)), Some(1));
        assert_eq!(t.input("r", now, &e, Some(1)), Some(2));
        t.reset();
        assert_eq!(t.input("b", now, &e, Some(0)), Some(1));
        assert_eq!(t.input("b", now, &e, Some(1)), Some(2));
        assert_eq!(t.input("b", now, &e, Some(2)), Some(1));
        // Starts over after the timeout.
        let later = now + Duration::from_secs(2);
        assert_eq!(t.input("C", later, &e, Some(1)), Some(3));
    }

    fn type_all(
        t: &mut TypeAhead,
        e: &[Entry],
        text: &str,
        mut at: Option<usize>,
    ) -> Option<usize> {
        let now = Instant::now();
        for c in text.chars() {
            at = t.input(&c.to_string(), now, e, at);
        }
        at
    }

    /// #1061: numbered folders, of which one remembers a word.
    #[test]
    fn a_word_further_in_is_found_when_no_name_starts_so() {
        let e = list(&[
            "16. Reporting",
            "17. Option Plan",
            "18. Options",
            "Operations",
        ]);
        let mut t = TypeAhead::default();
        // Each key has the best there is: `o` and `op` start a name, `opt` doesn't.
        assert_eq!(type_all(&mut t, &e, "op", Some(0)), Some(3));
        assert_eq!(type_all(&mut t, &e, "ti", Some(3)), Some(1));
        // More of the same word stays on it.
        assert_eq!(type_all(&mut t, &e, "on", Some(1)), Some(1));
        assert_eq!(type_all(&mut t, &e, "s", Some(1)), Some(2));
        assert_eq!(type_all(&mut t, &e, "x", Some(2)), None);
    }

    #[test]
    fn a_repeated_letter_cycles_the_names_it_is_in() {
        let e = list(&["10 ab", "20 cb", "30 dd", "40 eb"]);
        let mut t = TypeAhead::default();
        assert_eq!(type_all(&mut t, &e, "b", Some(0)), Some(0));
        assert_eq!(type_all(&mut t, &e, "b", Some(0)), Some(1));
        assert_eq!(type_all(&mut t, &e, "b", Some(1)), Some(3));
        assert_eq!(type_all(&mut t, &e, "b", Some(3)), Some(0));
    }

    #[test]
    fn chinese_names_are_found_by_pinyin() {
        let e = list(&["alpha.txt", "文档", "照片"]);
        let mut t = TypeAhead::default();
        // Initials and full pinyin (#659).
        assert_eq!(type_all(&mut t, &e, "wd", Some(0)), Some(1));
        t.reset();
        assert_eq!(type_all(&mut t, &e, "wendang", Some(0)), Some(1));
        t.reset();
        assert_eq!(type_all(&mut t, &e, "zp", Some(0)), Some(2));
        t.reset();
        assert_eq!(type_all(&mut t, &e, "zhaopian", Some(0)), Some(2));
        t.reset();
        assert_eq!(type_all(&mut t, &e, "wx", Some(0)), None);
    }

    #[test]
    fn a_name_match_wins_over_pinyin() {
        let e = list(&["文档", "wd-notes.txt"]);
        let mut t = TypeAhead::default();
        assert_eq!(type_all(&mut t, &e, "wd", Some(0)), Some(1));
    }

    #[test]
    fn mixed_names_and_no_han_names() {
        let e = list(&["readme.md", "2024文档.txt"]);
        let mut t = TypeAhead::default();
        assert_eq!(type_all(&mut t, &e, "2024wd", Some(0)), Some(1));
        t.reset();
        // Nothing has Han characters: no match stays no match.
        let plain = list(&["alpha", "beta"]);
        assert_eq!(type_all(&mut t, &plain, "wd", Some(0)), None);
    }

    /// Pinyin further in starts with a character, never inside a syllable.
    #[test]
    fn pinyin_further_in_starts_at_a_character() {
        let e = list(&["alpha", "2024文件", "我的照片"]);
        for (typed, found) in [
            ("wj", Some(1)),
            ("wenjian", Some(1)),
            ("zp", Some(2)),
            ("zhaop", Some(2)),
            ("dezh", Some(2)),
            ("jian", Some(1)),
            // Inside `jian` and `pian`, and in no name as written.
            ("ian", None),
            ("an", None),
        ] {
            let mut t = TypeAhead::default();
            assert_eq!(type_all(&mut t, &e, typed, None), found, "{typed}");
        }
        // Where a name starts so, it comes first, spelled or not.
        let e = list(&["我的照片", "照片", "zp"]);
        let mut t = TypeAhead::default();
        assert_eq!(type_all(&mut t, &e[..2], "zp", None), Some(1));
        t.reset();
        assert_eq!(type_all(&mut t, &e, "zp", None), Some(2));
    }

    #[test]
    fn repeated_letter_cycles_pinyin_matches() {
        let e = list(&["文档", "文件", "照片"]);
        let mut t = TypeAhead::default();
        assert_eq!(type_all(&mut t, &e, "w", Some(2)), Some(0));
        assert_eq!(type_all(&mut t, &e, "w", Some(0)), Some(1));
        assert_eq!(type_all(&mut t, &e, "w", Some(1)), Some(0));
    }

    #[test]
    fn an_empty_list_has_nothing() {
        let mut t = TypeAhead::default();
        assert_eq!(type_all(&mut t, &[], "aa", None), None);
    }
}
