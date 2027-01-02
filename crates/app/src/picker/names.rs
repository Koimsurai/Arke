// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! The name a file is saved under: its extension, and one that isn't taken.

use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};

use arke_core::Fs;
use arke_core::path::{
    JoinName as _, NameError, split_hidden_extension, unique_file_name, unique_name,
};

/// The extension of `name` without its dot: letters or digits, and not only digits, so the end
/// of "Report 1.2" and of "Dr. Who" is none.
fn extension(name: &str) -> Option<&str> {
    let ext = split_hidden_extension(name).1.strip_prefix('.')?;
    let real = ext.chars().all(char::is_alphanumeric) && ext.chars().any(char::is_alphabetic);
    real.then_some(ext)
}

/// `name` ends with the extension `ext`, which may have a dot of its own (`tar.gz`).
fn has(name: &str, ext: &str) -> bool {
    let at = name.len().checked_sub(ext.len() + 1).filter(|&at| at > 0);
    at.and_then(|at| name.get(at..))
        .is_some_and(|end| end.starts_with('.') && end[1..].eq_ignore_ascii_case(ext))
}

/// How much of `name` is selected to be typed over: all but its extension, `ext` where the type
/// has one.
pub(super) fn stem_len(name: &str, ext: Option<&str>) -> usize {
    match ext.filter(|ext| has(name, ext)) {
        Some(ext) => name.len() - ext.len() - 1,
        None => extension(name).map_or(name.len(), |ext| name.len() - ext.len() - 1),
    }
}

/// `name` with the extension `ext` if it has none.
pub(super) fn completed(name: &str, ext: Option<&str>) -> String {
    match ext {
        Some(ext) if extension(name).is_none() && !has(name, ext) => format!("{name}.{ext}"),
        _ => name.to_owned(),
    }
}

/// `name` once the type changed from one with the extension `from` to one with `to`.
pub(super) fn retyped(name: &str, from: Option<&str>, to: Option<&str>) -> String {
    match to {
        Some(to) if !name.is_empty() && !has(name, to) => {
            format!("{}.{to}", &name[..stem_len(name, from)])
        }
        _ => name.to_owned(),
    }
}

/// The longest name the file systems of Linux and macOS take, in bytes.
const LONGEST: usize = 255;

/// Why no file can have the name `name`. Off Windows a name may hold nearly anything, and the
/// program may have asked for one Windows would refuse ("10:30.txt").
pub(super) fn refused(name: &str) -> Option<NameError> {
    if cfg!(windows) {
        return arke_core::path::validate_file_name(name).err();
    }
    if name.trim().is_empty() {
        Some(NameError::Empty)
    } else if name.contains(['/', '\0']) || matches!(name, "." | "..") {
        Some(NameError::BadChars)
    } else if name.len() > LONGEST {
        Some(NameError::TooLong)
    } else {
        None
    }
}

/// Where in `folder` a file called each of `names` goes without meeting one that is there, or one
/// before it: "name (2)" where the name is taken. Reads the folder: background thread.
pub(super) fn free(fs: &dyn Fs, folder: &Path, names: &[PathBuf]) -> io::Result<Vec<PathBuf>> {
    let mut taken = HashSet::new();
    for entry in fs.read_dir(folder)? {
        taken.insert(entry?.name.to_lowercase());
    }
    let out = names.iter().map(|name| {
        let shown = name.to_string_lossy();
        if taken.insert(shown.to_lowercase()) {
            // As the program wrote it, bytes that aren't text and all.
            return folder.join_name(name);
        }
        let used = |name: &str| taken.contains(name);
        let free = match extension(&shown) {
            Some(ext) => unique_file_name(&shown[..shown.len() - ext.len() - 1], ext, used),
            None => unique_name(&shown, used),
        };
        taken.insert(free.to_lowercase());
        folder.join_name(free)
    });
    Ok(out.collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_extension_is_what_the_type_says() {
        assert_eq!(completed("notes", Some("txt")), "notes.txt");
        assert_eq!(completed("notes.md", Some("txt")), "notes.md");
        assert_eq!(completed("v1.2", Some("txt")), "v1.2.txt", "no extension");
        assert_eq!(completed("a.tar.gz", Some("tar.gz")), "a.tar.gz");
        assert_eq!(completed("notes", None), "notes");

        assert_eq!(retyped("notes.txt", Some("txt"), Some("pdf")), "notes.pdf");
        assert_eq!(retyped("a.tar.gz", Some("tar.gz"), Some("zip")), "a.zip");
        assert_eq!(retyped("notes", None, Some("pdf")), "notes.pdf");
        assert_eq!(retyped("notes.txt", Some("txt"), None), "notes.txt");
        assert_eq!(retyped("Notes.PDF", None, Some("pdf")), "Notes.PDF");
        assert_eq!(retyped("", None, Some("pdf")), "");

        assert_eq!(stem_len("notes.txt", None), 5);
        assert_eq!(stem_len("a.tar.gz", Some("tar.gz")), 1);
        assert_eq!(stem_len(".gitignore", None), 10);
    }

    #[test]
    #[cfg_attr(windows, ignore = "the names of the other systems")]
    fn a_name_is_refused_when_no_file_can_have_it() {
        assert!(refused("10:30?.txt").is_none());
        for bad in ["", "  ", "a/b", ".", ".."] {
            assert!(refused(bad).is_some(), "{bad:?}");
        }
        assert!(refused(&"字".repeat(86)).is_some(), "258 bytes");
    }

    #[test]
    fn a_taken_name_gets_a_number() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["a.txt", "a (2).txt", "Plain"] {
            std::fs::write(dir.path().join(name), "").unwrap();
        }
        let names = ["a.txt", "b.txt", "B.txt", "plain"].map(PathBuf::from);
        let free = free(&arke_core::RealFs, dir.path(), &names).unwrap();
        let free: Vec<_> = (free.iter())
            .map(|p| p.file_name().unwrap().to_str().unwrap())
            .collect();
        assert_eq!(free, ["a (3).txt", "b.txt", "B (2).txt", "plain (2)"]);
    }
}
