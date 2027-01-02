// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! Explorer-style name wildcards: `*` matches any run of characters (including none), `?`
//! matches exactly one character. Matching is case-insensitive and covers the whole name.
//!
//! A pattern is compiled once per query into a token list, so matching a name allocates
//! nothing. `*.*` matches every name (as in File Explorer, even names without a dot).

/// Whether the text has a wildcard character.
pub fn has_wildcard(text: &str) -> bool {
    text.contains(['*', '?'])
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Tok {
    /// A literal character, lowercased.
    Lit(char),
    /// `?`.
    One,
    /// `*`.
    Star,
    /// `[...]`: one of these ranges, or none of them (`[!...]`). Only in [`Wildcard::shell`].
    Class {
        ranges: Vec<(char, char)>,
        negated: bool,
    },
}

/// Whether `c`, in either case, is in one of `ranges`.
fn in_ranges(ranges: &[(char, char)], c: char) -> bool {
    let upper = c.to_uppercase().next().unwrap_or(c);
    let has = |c: char| ranges.iter().any(|(from, to)| (*from..=*to).contains(&c));
    has(c) || has(fold(c)) || has(upper)
}

/// A compiled name pattern.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Wildcard {
    toks: Vec<Tok>,
}

fn fold(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

impl Wildcard {
    /// Compiles `pattern`.
    pub fn new(pattern: &str) -> Self {
        let pattern = if pattern == "*.*" { "*" } else { pattern };
        let mut toks: Vec<Tok> = Vec::with_capacity(pattern.len());
        for c in pattern.chars() {
            match c {
                // `**` is the same as `*`.
                '*' if toks.last() == Some(&Tok::Star) => {}
                '*' => toks.push(Tok::Star),
                '?' => toks.push(Tok::One),
                c => toks.push(Tok::Lit(fold(c))),
            }
        }
        Self { toks }
    }

    /// Compiles `pattern` as a shell's glob, where `[...]` is one of a set of characters and
    /// `[!...]` one that isn't in it: what other programs filter names with (`*.[pP][nN][gG]`).
    /// A `[` that isn't closed is itself.
    pub fn shell(pattern: &str) -> Self {
        let chars: Vec<char> = pattern.chars().collect();
        let mut toks: Vec<Tok> = Vec::with_capacity(chars.len());
        let mut at = 0;
        while let Some(&c) = chars.get(at) {
            at += 1;
            match c {
                '*' if toks.last() == Some(&Tok::Star) => {}
                '*' => toks.push(Tok::Star),
                '?' => toks.push(Tok::One),
                '[' => match class(chars.get(at..).unwrap_or_default()) {
                    Some((tok, taken)) => {
                        toks.push(tok);
                        at += taken;
                    }
                    None => toks.push(Tok::Lit('[')),
                },
                c => toks.push(Tok::Lit(fold(c))),
            }
        }
        Self { toks }
    }

    /// Matches `name` and nothing else, whatever characters it has.
    pub fn exact(name: &str) -> Self {
        Self {
            toks: name.chars().map(|c| Tok::Lit(fold(c))).collect(),
        }
    }

    /// Whether it matches every name.
    fn is_any(&self) -> bool {
        self.toks == [Tok::Star]
    }

    /// Whether the whole of `name` matches.
    pub fn is_match(&self, name: &str) -> bool {
        let toks = &self.toks;
        let (mut t, mut n) = (0, 0);
        // Last `*` seen: the token after it, and how far into `name` it has swallowed.
        let mut star: Option<(usize, usize)> = None;
        while let Some(c) = name.get(n..).and_then(|rest| rest.chars().next()) {
            let width = match toks.get(t) {
                Some(Tok::Star) => {
                    star = Some((t + 1, n));
                    t += 1;
                    continue;
                }
                Some(Tok::One) => Some(c.len_utf8()),
                Some(Tok::Lit(l)) if *l == fold(c) => Some(c.len_utf8()),
                Some(Tok::Class { ranges, negated }) if in_ranges(ranges, c) != *negated => {
                    Some(c.len_utf8())
                }
                _ => None,
            };
            if let Some(width) = width {
                t += 1;
                n += width;
            } else if let Some((after, from)) = star {
                // Let the last `*` swallow one more character and try again.
                let skip = name
                    .get(from..)
                    .and_then(|rest| rest.chars().next())
                    .map_or(1, char::len_utf8);
                star = Some((after, from + skip));
                t = after;
                n = from + skip;
            } else {
                return false;
            }
        }
        toks.get(t..)
            .is_some_and(|rest| rest.iter().all(|k| *k == Tok::Star))
    }
}

/// The set that starts right after a `[`, and how many characters it takes with its `]`. `None`
/// when it is never closed.
fn class(chars: &[char]) -> Option<(Tok, usize)> {
    let negated = matches!(chars.first(), Some('!' | '^'));
    let start = usize::from(negated);
    let mut ranges = Vec::new();
    let mut at = start;
    loop {
        let &c = chars.get(at)?;
        // A `]` right at the start is one of the set.
        if c == ']' && at > start {
            return Some((Tok::Class { ranges, negated }, at + 1));
        }
        match (chars.get(at + 1), chars.get(at + 2)) {
            (Some('-'), Some(&end)) if end != ']' => {
                ranges.push((c, end));
                at += 3;
            }
            _ => {
                ranges.push((c, c));
                at += 1;
            }
        }
    }
}

/// The names a list is limited to: those any of its patterns matches. What a program asking for a
/// file takes ("Images": `*.png`, `*.jpg`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NameFilter {
    patterns: Vec<Wildcard>,
}

impl NameFilter {
    /// The names that match one of the globs `patterns` ([`Wildcard::shell`]). `None` when that
    /// is every name: nothing to filter.
    pub fn new<S: AsRef<str>>(patterns: impl IntoIterator<Item = S>) -> Option<Self> {
        let patterns: Vec<_> = (patterns.into_iter())
            .map(|p| match p.as_ref() {
                // "All files" as Windows' programs write it.
                "*.*" => Wildcard::new("*"),
                p => Wildcard::shell(p),
            })
            .collect();
        (!patterns.is_empty() && !patterns.iter().any(Wildcard::is_any))
            .then_some(Self { patterns })
    }

    /// The same, and `name` too.
    #[must_use]
    pub fn and(mut self, name: &str) -> Self {
        self.patterns.push(Wildcard::exact(name));
        self
    }

    /// Whether a file called `name` is one of them.
    pub fn is_match(&self, name: &str) -> bool {
        self.patterns.iter().any(|p| p.is_match(name))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_sets_match_one_character_of_theirs() {
        let m = |pattern: &str, name: &str| Wildcard::shell(pattern).is_match(name);
        assert!(m("*.[pP][nN][gG]", "Photo.PnG"));
        assert!(!m("*.[pP][nN][gG]", "photo.jpg"));
        assert!(m("[a-c]1", "B1"));
        assert!(!m("[!a-c]1", "b1"));
        assert!(m("[!a-c]1", "d1"));
        assert!(m("[]x]", "]"));
        assert!(m("a[b", "a[b"), "never closed: itself");
        // As typed in a search, a bracket is a bracket.
        assert!(Wildcard::new("a[b]*").is_match("a[b]c"));
    }

    #[test]
    fn a_name_filter_takes_any_of_its_patterns() {
        let images = NameFilter::new(["*.png", "*.[jJ][pP][gG]"]).unwrap();
        assert!(images.is_match("a.PNG") && images.is_match("b.jpg"));
        assert!(!images.is_match("notes*.txt"));
        let with = images.and("notes*.txt");
        assert!(with.is_match("notes*.txt"));
        assert!(!with.is_match("notes1.txt"), "that name, not a pattern");
        for all in ["*", "*.*", "**"] {
            assert!(NameFilter::new(["*.png", all]).is_none(), "{all}");
        }
        assert!(NameFilter::new::<&str>([]).is_none());
    }

    fn m(pattern: &str, name: &str) -> bool {
        Wildcard::new(pattern).is_match(name)
    }

    #[test]
    fn star_dot_star_matches_everything() {
        assert!(m("*.*", "a.txt"));
        assert!(m("*.*", "README"));
        assert!(m("*.*", ".gitignore"));
        assert!(m("*", ""));
    }

    #[test]
    fn extension_and_prefix_patterns() {
        assert!(m("*.png", "Photo.PNG"));
        assert!(!m("*.png", "photo.png.bak"));
        assert!(!m("*.png", "png"));
        assert!(m("report*", "Report_2026.docx"));
        assert!(!m("report*", "my report"));
    }

    #[test]
    fn middle_star_and_question_mark() {
        assert!(m("a*b", "ab"));
        assert!(m("a*b", "axxbxb"));
        assert!(!m("a*b", "axxbx"));
        assert!(m("a?c", "abc"));
        assert!(!m("a?c", "ac"));
        assert!(!m("a?c", "abbc"));
        assert!(m("??.txt", "報告.txt"));
        assert!(m("*報告*", "2026報告.docx"));
        assert!(m("a**b", "a-b"));
        assert!(m("*a*a*", "banana"));
        assert!(!m("*a*a*c", "banana"));
    }

    #[test]
    fn detects_wildcards() {
        assert!(has_wildcard("a?") && has_wildcard("*") && !has_wildcard("abc"));
    }
}
