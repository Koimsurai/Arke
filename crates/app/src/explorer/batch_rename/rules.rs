// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! What the boxes of the rename page make of each item's name. Pure: the page gives the items
//! and draws what comes back.
//!
//! The extension stays out of it, as it does when one file is renamed, unless the user means it:
//! "Replace text" looks at the whole name when what is looked for has a dot in it (".bak"), and
//! what is added at the end goes after the extension when it is one (".bak"). A dot alone means
//! the dots of the name, never the one before the extension (#2887).

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::ops::Range;
use std::path::Path;
use std::sync::Arc;

use arke_core::path::{NameError, validate_file_name};
use regex::{Captures, Regex, RegexBuilder};
use serde::{Deserialize, Serialize};

/// The ways to rename, as the page's switch has them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Mode {
    /// A new name, with a number.
    #[default]
    Name,
    /// Text in the name for other text.
    Replace,
    /// Text before the name and after it.
    Add,
    Case,
}

impl Mode {
    pub(super) const ALL: [Self; 4] = [Self::Name, Self::Replace, Self::Add, Self::Case];
}

/// Something of each item's own, put into a box as one character that is drawn as its label.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Insert {
    /// The day a picture was taken.
    Taken,
    /// The day the item was changed last.
    Modified,
    /// The name of the folder it is in.
    Folder,
    /// Its name now.
    Original,
}

impl Insert {
    pub(super) const ALL: [Self; 4] = [Self::Taken, Self::Modified, Self::Folder, Self::Original];

    /// The character that stands for it: from the last private use plane, which no font and no
    /// file name has anything in.
    pub(super) const fn mark(self) -> char {
        match self {
            Self::Taken => '\u{10_A001}',
            Self::Modified => '\u{10_A002}',
            Self::Folder => '\u{10_A003}',
            Self::Original => '\u{10_A004}',
        }
    }

    pub(super) fn of(mark: char) -> Option<Self> {
        Self::ALL.into_iter().find(|insert| insert.mark() == mark)
    }

    /// Whether there is one in `text`.
    pub(super) fn is_in(text: &str) -> bool {
        text.chars().any(|c| Self::of(c).is_some())
    }
}

/// The case letters are given.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Letters {
    #[default]
    Keep,
    Lower,
    Upper,
    /// Every word begins with a capital, the rest is small.
    Words,
}

impl Letters {
    fn give(self, text: &str) -> String {
        match self {
            Self::Keep => text.to_owned(),
            Self::Lower => text.to_lowercase(),
            Self::Upper => text.to_uppercase(),
            Self::Words => {
                let mut out = String::with_capacity(text.len());
                let mut inside = false;
                for c in text.chars() {
                    if inside {
                        out.extend(c.to_lowercase());
                    } else {
                        out.extend(c.to_uppercase());
                    }
                    // "don't" is one word.
                    inside = c.is_alphanumeric() || (inside && matches!(c, '\'' | '\u{2019}'));
                }
                out
            }
        }
    }
}

/// What the page is set to. The boxes' text has [`Insert::mark`]s in it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Rules {
    pub(super) mode: Mode,
    pub(super) name: String,
    /// Where the numbers begin; as many digits as written. Nothing: no numbers.
    pub(super) number: String,
    pub(super) find: String,
    pub(super) match_case: bool,
    pub(super) regex: bool,
    pub(super) to: String,
    pub(super) before: String,
    pub(super) after: String,
    pub(super) stem: Letters,
    pub(super) ext: Letters,
}

/// The day a picture was taken, as far as it is known.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) enum Taken {
    /// Not looked up yet.
    #[default]
    Unread,
    /// The item doesn't say.
    No,
    Day(Arc<str>),
}

/// An item to rename, and what can be put in its name.
#[derive(Clone, Debug, Default)]
pub(super) struct Item {
    pub(super) name: Arc<str>,
    pub(super) is_dir: bool,
    pub(super) folder: Arc<str>,
    pub(super) modified: Option<Arc<str>>,
    pub(super) taken: Taken,
}

/// `name` and its extension with the dot, which a folder doesn't have.
pub(super) fn split(name: &str, is_dir: bool) -> (&str, &str) {
    let ext = (!is_dir)
        .then(|| Path::new(name).extension())
        .flatten()
        .map_or(0, |ext| ext.len() + 1);
    name.split_at(name.len() - ext)
}

/// Why something can't be put in a name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Lacks {
    /// It has none.
    None(Insert),
    /// It is still being read.
    Unread(Insert),
}

impl Item {
    /// What `insert` is for this item.
    pub(super) fn value(&self, insert: Insert) -> Result<&str, Lacks> {
        let none = Lacks::None(insert);
        match insert {
            Insert::Taken => match &self.taken {
                Taken::Day(day) => Ok(day),
                Taken::No => Err(none),
                Taken::Unread => Err(Lacks::Unread(insert)),
            },
            Insert::Modified => self.modified.as_deref().ok_or(none),
            Insert::Folder => Some(&*self.folder)
                .filter(|name| !name.is_empty())
                .ok_or(none),
            Insert::Original => Ok(split(&self.name, self.is_dir).0),
        }
    }

    /// `pattern` with this item's own in it.
    fn fill(&self, pattern: &str) -> Result<String, Lacks> {
        let mut out = String::with_capacity(pattern.len());
        for c in pattern.chars() {
            match Insert::of(c) {
                Some(insert) => out.push_str(self.value(insert)?),
                None => out.push(c),
            }
        }
        Ok(out)
    }
}

/// How a part of a new name is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Look {
    /// It is new.
    Changed,
    /// The extension the item had.
    Extension,
}

/// What becomes of an item.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Outcome {
    /// It gets another name.
    Renamed,
    /// It has that name already, or is left alone.
    Same,
    Lacks(Lacks),
    /// No item can be called that.
    Invalid(NameError),
}

/// An item's new name, and what the page shows of how it came about.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Made {
    /// The whole name; the one it has unless it is [`Outcome::Renamed`] (or would be, but
    /// can't).
    pub(super) name: String,
    pub(super) looks: Vec<(Range<usize>, Look)>,
    /// What was found in the name it has.
    pub(super) found: Vec<Range<usize>>,
    pub(super) outcome: Outcome,
    /// Its name was taken, and it got a number.
    pub(super) numbered: bool,
}

impl Made {
    pub(super) fn left(item: &Item, outcome: Outcome) -> Self {
        Self {
            name: item.name.to_string(),
            looks: Vec::new(),
            found: Vec::new(),
            outcome,
            numbered: false,
        }
    }

    /// Whether the item gets the name.
    pub(super) fn renames(&self) -> bool {
        self.outcome == Outcome::Renamed
    }

    /// The name was taken: `name` is this one with a number in it.
    pub(super) fn give_number(&mut self, name: String, is_dir: bool) {
        let by = name.len().saturating_sub(self.name.len());
        // Where `ops/batch_names.rs` puts it: before the last dot of a file.
        let at = match self.name.rfind('.') {
            Some(dot) if !is_dir && dot > 0 => dot,
            _ => self.name.len(),
        };
        for (range, _) in &mut self.looks {
            if range.start >= at {
                range.start += by;
                range.end += by;
            } else if range.end > at {
                range.end += by;
            }
        }
        self.looks.push((at..at + by, Look::Changed));
        self.looks.sort_by_key(|(range, _)| range.start);
        self.name = name;
        self.numbered = true;
    }
}

/// A name being put together from its parts.
#[derive(Default)]
struct Build {
    name: String,
    looks: Vec<(Range<usize>, Look)>,
}

impl Build {
    fn push(&mut self, text: &str, look: Option<Look>) {
        let start = self.name.len();
        self.name.push_str(text);
        if let Some(look) = look
            && !text.is_empty()
        {
            self.looks.push((start..self.name.len(), look));
        }
    }

    fn kept(&mut self, text: &str) {
        self.push(text, None);
    }

    fn changed(&mut self, text: &str) {
        self.push(text, Some(Look::Changed));
    }

    /// The item's own extension.
    fn ext(&mut self, text: &str) {
        self.push(text, Some(Look::Extension));
    }

    /// What `item` is called then.
    fn made(self, item: &Item) -> Made {
        // Nothing is left of the name but an extension: more than was asked for.
        let empty = split(&self.name, item.is_dir).0.trim().is_empty()
            || (!item.is_dir && self.name.starts_with('.') && !item.name.starts_with('.'));
        if empty || self.name == *item.name {
            return Made::left(item, Outcome::Same);
        }
        let outcome = match validate_file_name(&self.name) {
            Ok(()) => Outcome::Renamed,
            Err(why) => Outcome::Invalid(why),
        };
        Made {
            name: self.name,
            looks: self.looks,
            found: Vec::new(),
            outcome,
            numbered: false,
        }
    }
}

/// Names given by hand, or pasted, by the items' places: without the extension, which stays.
pub(super) type ByHand = BTreeMap<usize, String>;

/// What is looked for isn't a regular expression (yet).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct BadPattern;

impl Rules {
    /// What each of `items` is called, before names that clash are numbered.
    pub(super) fn names(&self, items: &[Item], by_hand: &ByHand) -> Result<Vec<Made>, BadPattern> {
        let find = match self.mode {
            Mode::Replace => Find::new(self)?,
            _ => None,
        };
        let count = Count::from(&self.number);
        // Counted by the items that get a number, so that one left out leaves no gap.
        let mut nth = 0;
        Ok(items
            .iter()
            .enumerate()
            .map(|(ix, item)| {
                if let Some(stem) = by_hand.get(&ix) {
                    nth += 1;
                    return by_hand_name(item, stem);
                }
                let made = match self.mode {
                    Mode::Name => self.named(item, count.as_ref().map(|count| count.at(nth))),
                    Mode::Replace => find.as_ref().map_or_else(
                        || Ok(Made::left(item, Outcome::Same)),
                        |find| find.replaced(item, &self.to),
                    ),
                    Mode::Add => self.added(item),
                    Mode::Case => Ok(self.cased(item)),
                };
                if !matches!(made, Err(Lacks::None(_))) {
                    nth += 1;
                }
                made.unwrap_or_else(|lacks| Made::left(item, Outcome::Lacks(lacks)))
            })
            .collect())
    }

    /// Whether anything in it is each item's own.
    pub(super) fn has_inserts(&self) -> bool {
        self.boxes().iter().any(|text| Insert::is_in(text))
    }

    /// Whether the names have the day a picture was taken in them, which has to be read.
    pub(super) fn needs_taken(&self) -> bool {
        self.boxes()
            .iter()
            .any(|text| text.contains(Insert::Taken.mark()))
    }

    /// The boxes of this mode that take [`Insert`]s.
    fn boxes(&self) -> [&str; 2] {
        match self.mode {
            Mode::Name => [&self.name, ""],
            Mode::Replace => [&self.to, ""],
            Mode::Add => [&self.before, &self.after],
            Mode::Case => [""; 2],
        }
    }

    fn named(&self, item: &Item, number: Option<String>) -> Result<Made, Lacks> {
        let mut stem = item.fill(self.name.trim_start())?;
        let ext = split(&item.name, item.is_dir).1;
        match number {
            Some(number) => {
                // "Trip 001", but "IMG_001".
                let joined = stem
                    .ends_with(|c: char| c.is_whitespace() || matches!(c, '_' | '-' | '(' | '#'));
                if !stem.is_empty() && !joined {
                    stem.push(' ');
                }
                stem.push_str(&number);
            }
            None => stem.truncate(stem.trim_end().len()),
        }
        let mut build = Build::default();
        build.kept(&stem);
        build.ext(ext);
        Ok(build.made(item))
    }

    fn added(&self, item: &Item) -> Result<Made, Lacks> {
        let (stem, ext) = split(&item.name, item.is_dir);
        let before = item.fill(self.before.trim_start())?;
        let after = item.fill(&self.after)?;
        // An extension: ".bak".
        let last = after
            .strip_prefix('.')
            .is_some_and(|rest| !rest.trim().is_empty());
        let mut build = Build::default();
        build.changed(&before);
        build.kept(stem);
        if last {
            build.ext(ext);
            build.changed(&after);
        } else {
            build.changed(&after);
            build.ext(ext);
        }
        Ok(build.made(item))
    }

    fn cased(&self, item: &Item) -> Made {
        let (stem, ext) = split(&item.name, item.is_dir);
        let mut build = Build::default();
        build.kept(&self.stem.give(stem));
        let new = self.ext.give(ext);
        if new == ext {
            build.ext(ext);
        } else {
            build.changed(&new);
        }
        build.made(item)
    }
}

fn by_hand_name(item: &Item, stem: &str) -> Made {
    let ext = split(&item.name, item.is_dir).1;
    let mut build = Build::default();
    build.kept(stem.trim());
    build.ext(ext);
    build.made(item)
}

/// A pasted `line` as the name of `item`, without the extension it has when it is the item's.
pub(super) fn pasted_stem<'a>(line: &'a str, item: &Item) -> &'a str {
    let line = line.trim();
    let ext = split(&item.name, item.is_dir).1;
    let at = line.len().saturating_sub(ext.len());
    match line.get(at..) {
        Some(end) if at > 0 && !ext.is_empty() && end.eq_ignore_ascii_case(ext) => &line[..at],
        _ => line,
    }
}

/// The numbers "Number from" asks for: "001" goes on with "002", "A9" with "A10".
struct Count<'a> {
    before: &'a str,
    from: u64,
    width: usize,
    after: &'a str,
}

impl<'a> Count<'a> {
    fn from(text: &'a str) -> Option<Self> {
        let text = text.trim();
        let end = text.rfind(|c: char| c.is_ascii_digit())? + 1;
        let start = text[..end]
            .rfind(|c: char| !c.is_ascii_digit())
            .map_or(0, |at| {
                at + text[at..].chars().next().map_or(1, char::len_utf8)
            });
        Some(Self {
            before: &text[..start],
            from: text[start..end].parse().ok()?,
            width: end - start,
            after: &text[end..],
        })
    }

    fn at(&self, nth: u64) -> String {
        let number = self.from.saturating_add(nth);
        format!(
            "{}{number:0width$}{}",
            self.before,
            self.after,
            width = self.width
        )
    }
}

/// What "Replace text" looks for.
struct Find {
    pattern: Regex,
    /// In the whole name, extension and all: it has a dot in it.
    whole: bool,
    regex: bool,
}

impl Find {
    /// `None` when nothing is looked for.
    fn new(rules: &Rules) -> Result<Option<Self>, BadPattern> {
        if rules.find.is_empty() {
            return Ok(None);
        }
        let pattern: Cow<'_, str> = if rules.regex {
            Cow::Borrowed(&rules.find)
        } else {
            Cow::Owned(regex::escape(&rules.find))
        };
        let whole = if rules.regex {
            rules.find.contains(r"\.") || rules.find.contains("[.]")
        } else {
            rules.find.contains('.')
        };
        let pattern = RegexBuilder::new(&pattern)
            .case_insensitive(!rules.match_case)
            .build()
            .map_err(|_why| BadPattern)?;
        Ok(Some(Self {
            pattern,
            whole,
            regex: rules.regex,
        }))
    }

    /// `item` with what is found in its name replaced by `to`.
    fn replaced(&self, item: &Item, to: &str) -> Result<Made, Lacks> {
        let (stem, ext) = split(&item.name, item.is_dir);
        let looked: &str = if self.whole { &item.name } else { stem };
        let dot = stem.len();
        let mut build = Build::default();
        let mut found = Vec::new();
        let mut at = 0;
        // What stays of the name, its extension apart.
        let keep = |build: &mut Build, range: Range<usize>| {
            let mid = range.end.min(dot).max(range.start);
            build.kept(&looked[range.start..mid]);
            build.ext(&looked[mid..range.end]);
        };
        for caps in self.pattern.captures_iter(looked) {
            let range = caps.get_match().range();
            // The dot before the extension and nothing of the extension.
            if range.contains(&dot) && range.end == dot + 1 {
                continue;
            }
            keep(&mut build, at..range.start);
            build.changed(&self.filled(item, to, &caps)?);
            at = range.end;
            if !range.is_empty() {
                found.push(range);
            }
        }
        keep(&mut build, at..looked.len());
        if !self.whole {
            build.ext(ext);
        }
        let mut made = build.made(item);
        made.found = found;
        Ok(made)
    }

    /// What goes in the place of a match: `$1` is a part of it in a regular expression.
    fn filled(&self, item: &Item, to: &str, caps: &Captures<'_>) -> Result<String, Lacks> {
        if !self.regex {
            return item.fill(to);
        }
        let mut out = String::new();
        let mut rest = to;
        while let Some((at, mark, insert)) = rest
            .char_indices()
            .find_map(|(at, c)| Some((at, c, Insert::of(c)?)))
        {
            caps.expand(&rest[..at], &mut out);
            out.push_str(item.value(insert)?);
            rest = &rest[at + mark.len_utf8()..];
        }
        caps.expand(rest, &mut out);
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(name: &str) -> Item {
        Item {
            name: name.trim_end_matches('/').into(),
            is_dir: name.ends_with('/'),
            folder: "Trip".into(),
            modified: Some("2026-12-27".into()),
            taken: Taken::No,
        }
    }

    fn made(rules: &Rules, names: &[&str]) -> Vec<Made> {
        let items: Vec<Item> = names.iter().copied().map(item).collect();
        rules.names(&items, &ByHand::new()).unwrap()
    }

    fn names(rules: &Rules, names: &[&str]) -> Vec<String> {
        made(rules, names)
            .into_iter()
            .map(|made| made.name)
            .collect()
    }

    fn name(name: &str, number: &str) -> Rules {
        Rules {
            name: name.into(),
            number: number.into(),
            ..Rules::default()
        }
    }

    fn replace(find: &str, to: &str) -> Rules {
        Rules {
            mode: Mode::Replace,
            find: find.into(),
            to: to.into(),
            ..Rules::default()
        }
    }

    fn add(before: &str, after: &str) -> Rules {
        Rules {
            mode: Mode::Add,
            before: before.into(),
            after: after.into(),
            ..Rules::default()
        }
    }

    /// `made`'s name with its parts marked: `[new]` and `{extension}`.
    fn drawn(made: &Made) -> String {
        let mut out = String::new();
        let mut at = 0;
        for (range, look) in &made.looks {
            out.push_str(&made.name[at..range.start]);
            let text = &made.name[range.clone()];
            let (open, close) = match look {
                Look::Changed => ('[', ']'),
                Look::Extension => ('{', '}'),
            };
            out.push(open);
            out.push_str(text);
            out.push(close);
            at = range.end;
        }
        out + &made.name[at..]
    }

    #[test]
    fn a_new_name_is_numbered_as_written() {
        let files = ["a.jpg", "b.JPG", "c/", "v1.2/"];
        assert_eq!(
            names(&name("Trip", "001"), &files),
            ["Trip 001.jpg", "Trip 002.JPG", "Trip 003", "Trip 004"]
        );
        assert_eq!(
            names(&name("IMG_", "9"), &files[..2]),
            ["IMG_9.jpg", "IMG_10.JPG"]
        );
        assert_eq!(
            names(&name("Trip", "A09b"), &files[..2]),
            ["Trip A09b.jpg", "Trip A10b.JPG"]
        );
        assert_eq!(names(&name("", "001"), &files[..1]), ["001.jpg"]);
        // No numbers, and nothing at all.
        assert_eq!(names(&name("Trip ", ""), &files[..1]), ["Trip.jpg"]);
        assert_eq!(names(&name("Trip", "abc"), &files[..1]), ["Trip.jpg"]);
        let none = made(&name("", ""), &files[..1]);
        assert_eq!(
            (none[0].name.as_str(), &none[0].outcome),
            ("a.jpg", &Outcome::Same)
        );
    }

    #[test]
    fn text_is_replaced_in_the_name_and_not_in_its_extension() {
        let got = made(
            &replace("draft", "final"),
            &["plan_Draft.docx", "cover.draft", "x.png"],
        );
        assert_eq!(drawn(&got[0]), "plan_[final]{.docx}");
        assert_eq!(got[0].found, std::slice::from_ref(&(5..10)));
        assert_eq!(got[1].outcome, Outcome::Same);
        assert_eq!(got[2].outcome, Outcome::Same);
        let strict = Rules {
            match_case: true,
            ..replace("draft", "final")
        };
        assert_eq!(
            made(&strict, &["plan_Draft.docx"])[0].outcome,
            Outcome::Same
        );
        // Taken out, and signs that mean something in a regular expression.
        assert_eq!(names(&replace("_(1)", ""), &["a_(1).txt"]), ["a.txt"]);
        assert_eq!(names(&replace("a", "$1"), &["cat.txt"]), ["c$1t.txt"]);
        // Nothing would be left of it.
        assert_eq!(
            made(&replace("cat", ""), &["cat.txt"])[0].outcome,
            Outcome::Same
        );
    }

    /// #2887: a dot means the extension only when something of the extension is meant.
    #[test]
    fn an_extension_is_changed_by_its_dot() {
        let got = made(&replace(".bak", ".txt"), &["a.bak", "b.bak.zip", "c.bak/"]);
        assert_eq!(drawn(&got[0]), "a[.txt]");
        assert_eq!(drawn(&got[1]), "b[.txt]{.zip}");
        assert_eq!(drawn(&got[2]), "c[.txt]");
        assert_eq!(names(&replace(".bak", ""), &["a.txt.bak"]), ["a.txt"]);
        assert_eq!(
            names(&replace(".", " "), &["My.Show.S01.mkv"]),
            ["My Show S01.mkv"]
        );
        assert_eq!(names(&replace("1.", "2"), &["v1.1.txt"]), ["v21.txt"]);
        // Added: the last of it all, and otherwise before the extension.
        let bak = made(&add("", ".bak"), &["a.txt", "b/"]);
        assert_eq!(drawn(&bak[0]), "a{.txt}[.bak]");
        assert_eq!(drawn(&bak[1]), "b[.bak]");
        assert_eq!(names(&add("", "."), &["a.txt"]), ["a..txt"]);
    }

    #[test]
    fn a_regular_expression_uses_its_groups() {
        let rules = |find: &str, to: &str| Rules {
            regex: true,
            ..replace(find, to)
        };
        assert_eq!(
            names(&rules(r"(\d+)-(\d+)", "$2-$1"), &["x 12-34.txt"]),
            ["x 34-12.txt"]
        );
        assert_eq!(names(&rules("^", "a "), &["x.txt"]), ["a x.txt"]);
        assert_eq!(
            names(&rules(r"\.jpe?g$", ".jpg"), &["a.jpeg", "b.png"]),
            ["a.jpg", "b.png"]
        );
        let folder = format!("${{1}}{}", Insert::Folder.mark());
        assert_eq!(names(&rules("(b)", &folder), &["abc.txt"]), ["abTripc.txt"]);
        let half = rules("(", "x").names(&[item("a")], &ByHand::new());
        assert_eq!(half, Err(BadPattern));
    }

    #[test]
    fn text_is_added_and_letters_change() {
        let got = made(&add("2026 ", "_v2"), &["plan.docx"]);
        assert_eq!(drawn(&got[0]), "[2026 ]plan[_v2]{.docx}");
        let case = |stem, ext| Rules {
            mode: Mode::Case,
            stem,
            ext,
            ..Rules::default()
        };
        let files = ["DON'T stop-NOW.JPG"];
        assert_eq!(
            names(&case(Letters::Lower, Letters::Keep), &files),
            ["don't stop-now.JPG"]
        );
        assert_eq!(
            names(&case(Letters::Words, Letters::Lower), &files),
            ["Don't Stop-Now.jpg"]
        );
        assert_eq!(
            names(&case(Letters::Keep, Letters::Upper), &["a.txt"]),
            ["a.TXT"]
        );
        assert_eq!(
            names(&case(Letters::Upper, Letters::Lower), &["V1.a/"]),
            ["V1.A"]
        );
    }

    #[test]
    fn what_is_put_in_is_each_items_own() {
        let taken = Insert::Taken.mark();
        let mut items = ["a.jpg", "b.txt", "c.jpg"].map(item);
        items[0].taken = Taken::Day("2026-12-20".into());
        items[2].taken = Taken::Unread;
        let rules = name(&format!("{taken} Trip"), "1");
        assert!(rules.has_inserts() && rules.needs_taken());
        let got = rules.names(&items, &ByHand::new()).unwrap();
        assert_eq!(got[0].name, "2026-12-20 Trip 1.jpg");
        assert_eq!(got[1].outcome, Outcome::Lacks(Lacks::None(Insert::Taken)));
        assert_eq!(got[2].outcome, Outcome::Lacks(Lacks::Unread(Insert::Taken)));
        // The one without a date leaves no gap.
        items[2].taken = Taken::Day("2026-12-21".into());
        let got = rules.names(&items, &ByHand::new()).unwrap();
        assert_eq!(got[2].name, "2026-12-21 Trip 2.jpg");

        let marks: String = [Insert::Original, Insert::Folder, Insert::Modified]
            .map(Insert::mark)
            .into_iter()
            .collect();
        assert_eq!(
            names(&name(&marks, ""), &["a.jpg"]),
            ["aTrip2026-12-27.jpg"]
        );
        let before = add(&format!("{taken} "), "");
        assert!(before.needs_taken());
        // Only what is replaced needs one.
        let got = made(&replace("a", &taken.to_string()), &["a.jpg", "b.jpg"]);
        assert_eq!(got[0].outcome, Outcome::Lacks(Lacks::None(Insert::Taken)));
        assert_eq!(got[1].outcome, Outcome::Same);
    }

    #[test]
    fn names_given_by_hand_come_first() {
        let items = ["a.jpg", "b.jpg", "c.jpg"].map(item);
        let by_hand = ByHand::from([(1, "Sunset ".to_owned())]);
        let got = name("Trip", "1").names(&items, &by_hand).unwrap();
        let got: Vec<&str> = got.iter().map(|made| made.name.as_str()).collect();
        assert_eq!(got, ["Trip 1.jpg", "Sunset.jpg", "Trip 3.jpg"]);
        assert_eq!(pasted_stem(" Sunset.JPG", &items[0]), "Sunset");
        assert_eq!(pasted_stem("Sunset.png", &items[0]), "Sunset.png");
        assert_eq!(pasted_stem(".jpg", &items[0]), ".jpg");
    }

    #[test]
    fn a_number_goes_where_the_name_is_split() {
        let mut got = made(&replace("draft", "final"), &["plan_draft.docx"]).remove(0);
        got.give_number("plan_final (2).docx".into(), false);
        assert_eq!(drawn(&got), "plan_[final][ (2)]{.docx}");
        let mut got = made(&add("x", ""), &["v1.2/"]).remove(0);
        got.give_number("xv1.2 (2)".into(), true);
        assert_eq!(drawn(&got), "[x]v1.2[ (2)]");
    }

    #[test]
    fn a_name_no_item_can_have_is_told() {
        let got = made(&add("a/", ""), &["b.txt"]);
        assert_eq!(got[0].outcome, Outcome::Invalid(NameError::BadChars));
        assert!(!got[0].renames());
    }
}
