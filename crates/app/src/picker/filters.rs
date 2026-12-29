// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! The types of files a program takes, as it lists them.

use arke_core::filetype::{FileKind, kind_for_extension};
use arke_core::wildcard::NameFilter;

/// One type a program lists: "Images", `*.png` and `*.jpg`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Filter {
    pub(crate) name: String,
    /// Patterns of names. A letter may be written in both cases, `*.[pP][nN][gG]`.
    pub(crate) patterns: Vec<String>,
    /// MIME types; `image/*` is every type of images.
    pub(crate) mime: Vec<String>,
}

/// A [`Filter`] as the picker uses it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Type {
    pub(super) name: String,
    /// The files it takes; `None`: every file.
    pub(super) only: Option<NameFilter>,
    /// The one extension its files have, without the dot. `None` where they have several, or it
    /// can't be told.
    pub(super) extension: Option<String>,
    /// All its files are pictures.
    pub(super) pictures: bool,
}

impl Type {
    /// Looks up what `filter` takes. `named` gives the patterns of a
    /// MIME type ([`crate::shell::Shell::type_globs`]). Background thread: it may read a file.
    pub(super) fn of(filter: &Filter, named: impl Fn(&str) -> Vec<String>) -> Self {
        let mut globs = filter.patterns.clone();
        let mut known = true;
        for mime in &filter.mime {
            let named = named(mime);
            // A type nobody can name the files of: hiding what may be one is worse than showing
            // what isn't.
            known &= !named.is_empty();
            globs.extend(named);
        }
        let extensions: Vec<Option<String>> = globs.iter().map(|g| extension_of(g)).collect();
        // What the system says of a MIME type is no wish of the program's.
        let extension = match extensions.as_slice() {
            [Some(first), rest @ ..] if filter.mime.is_empty() => {
                (rest.iter().all(|ext| ext.as_ref() == Some(first))).then(|| first.clone())
            }
            _ => None,
        };
        Self {
            name: filter.name.clone(),
            only: known.then(|| NameFilter::new(&globs)).flatten(),
            extension,
            pictures: all_pictures(filter),
        }
    }
}

/// Whether `filter` takes pictures and nothing else. A MIME type says so itself: the names its
/// files may have include some Arke doesn't know (`*.jpe`).
fn all_pictures(filter: &Filter) -> bool {
    let named = |glob: &String| {
        let extension = extension_of(glob);
        let last = extension.as_deref().and_then(|ext| ext.rsplit('.').next());
        last.is_some_and(|ext| kind_for_extension(ext) == FileKind::Image)
    };
    !(filter.patterns.is_empty() && filter.mime.is_empty())
        && filter.patterns.iter().all(named)
        && filter.mime.iter().all(|mime| mime.starts_with("image/"))
}

/// The extension of the files `glob` takes, in lowercase: `*.tar.gz` and `*.[tT][xX][tT]` have
/// one, `*.*`, `*.jp?g` and `read*` don't.
fn extension_of(glob: &str) -> Option<String> {
    let rest = glob.strip_prefix("*.")?;
    let mut out = String::new();
    let mut chars = rest.chars();
    while let Some(c) = chars.next() {
        match c {
            '*' | '?' => return None,
            // One letter in both cases.
            '[' => {
                let set: Vec<char> = chars.by_ref().take_while(|&c| c != ']').collect();
                let lower = |c: char| c.to_lowercase().next();
                let first = lower(*set.first()?)?;
                if set.len() > 2 || set.iter().any(|&c| lower(c) != Some(first)) {
                    return None;
                }
                out.push(first);
            }
            c => out.extend(c.to_lowercase()),
        }
    }
    (!out.is_empty()).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(mime: &str) -> Vec<String> {
        match mime {
            "image/*" => vec!["*.png".into(), "*.jpg".into()],
            "application/pdf" => vec!["*.pdf".into()],
            _ => Vec::new(),
        }
    }

    fn of(patterns: &[&str], mime: &[&str]) -> Type {
        let list = |list: &[&str]| list.iter().map(|s| (*s).to_owned()).collect();
        let filter = Filter {
            name: String::new(),
            patterns: list(patterns),
            mime: list(mime),
        };
        Type::of(&filter, named)
    }

    #[test]
    fn a_type_has_an_extension_when_there_is_one() {
        assert_eq!(extension_of("*.[tT][xX][tT]").as_deref(), Some("txt"));
        assert_eq!(extension_of("*.tar.gz").as_deref(), Some("tar.gz"));
        for none in ["*.*", "*", "*.jp?g", "read*", "*.[ch]", "*."] {
            assert_eq!(extension_of(none), None, "{none}");
        }
        assert_eq!(
            of(&["*.txt", "*.TXT"], &[]).extension.as_deref(),
            Some("txt")
        );
        assert_eq!(of(&["*.txt", "*.md"], &[]).extension, None);
        assert_eq!(
            of(&[], &["application/pdf"]).extension,
            None,
            "only a MIME type"
        );
    }

    #[test]
    fn a_type_nobody_knows_hides_nothing() {
        let takes = |t: &Type, name: &str| t.only.as_ref().is_none_or(|only| only.is_match(name));
        let images = of(&[], &["image/*"]);
        assert!(takes(&images, "a.PNG") && !takes(&images, "a.txt"));
        assert!(images.pictures);
        assert!(!of(&["*.png", "*.txt"], &[]).pictures);
        // What GTK sends.
        assert!(of(&["*.[pP][nN][gG]"], &["image/jpeg"]).pictures);
        assert!(!of(&[], &[]).pictures);
        let unknown = of(&["*.png"], &["application/x-what"]);
        assert!(takes(&unknown, "a.txt"));
        assert!(!unknown.pictures);
    }
}
