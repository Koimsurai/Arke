// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! Where a path is: on this PC's file system, on a server or phone, or inside an archive.
//!
//! Paths of all three kinds travel through Arke as `PathBuf`s, and only the first kind is one to
//! the system. So code that takes a path apart, reads it itself or hands it to someone else
//! (Windows' shell, another program, the search index, the integration API) asks here first:
//!
//! - [`off_disk`]: "is this something other than a path on this PC's file system?" What the
//!   system must never see, and what is only done with files that are there.
//! - [`site_of`]: which of them it is, where each is handled in its own way. Matching on
//!   [`Site`] leaves none out.
//! - [`crate::remote::is_remote`]: "is it on a server or a phone?", only where that is the
//!   question: signing in, the connection, what a download costs. Its "no" does not mean "on the
//!   disk". A source check in the app (`source_checks.rs`) lists every use with its reason.

use std::path::{Path, PathBuf};

use crate::archive_path::{ArchivePath, in_archive};
use crate::remote::RemoteUrl;

/// Where a path is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Site {
    /// On this PC's file system, shares and mapped drives included. Relative paths too.
    Disk,
    /// On a server Arke connects to itself, or on a phone.
    Server(RemoteUrl),
    /// Inside an archive file.
    Archive(ArchivePath),
    /// Nowhere: it starts like one of the other two but can't be read as one (`sftp://`, the
    /// "parent" of an archive's root). Not a path on the disk either.
    Unknown,
}

/// Whether `path` isn't one on this PC's file system ([`Site::Disk`]): on a server, on a phone,
/// inside an archive, or written like one of these.
///
/// Asked for every row in some places, so a path on the disk is told by its first two bytes
/// (`C:`, `\\`, `/`), without allocating.
pub fn off_disk(path: &Path) -> bool {
    match path.as_os_str().as_encoded_bytes() {
        [b'/' | b'\\', ..] | [_, b':', ..] => false,
        _ => in_archive(path) || crate::remote::is_remote(path),
    }
}

/// Where `path` is. As cheap as [`off_disk`] for one on the disk; any other is read in full.
pub fn site_of(path: &Path) -> Site {
    if !off_disk(path) {
        return Site::Disk;
    }
    if in_archive(path) {
        return ArchivePath::from_path(path).map_or(Site::Unknown, Site::Archive);
    }
    RemoteUrl::from_path(path).map_or(Site::Unknown, Site::Server)
}

/// `path` in the one spelling of its kind, for comparing it: `Path::join` adds the system's
/// separator to a URL. One on the disk comes back as Windows writes it: with `\` for `/`, and with
/// the one after its drive. Every path from outside (another program, the command line, what was
/// saved) goes through here before it is used.
pub fn canonical(path: PathBuf) -> PathBuf {
    match site_of(&path) {
        Site::Server(url) => url.to_path(),
        Site::Archive(place) => place.to_path(),
        Site::Disk => crate::path::rooted(crate::path::backslashed(path)),
        Site::Unknown => path,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the system may be given is told from everything that only travels as a path.
    #[test]
    fn only_paths_on_the_disk_are_on_the_disk() {
        for disk in [
            r"C:\Users\me",
            "c:/users",
            "C:",
            r"\\nas\share\pack.zip",
            "//nas/share",
            r"\\?\C:\x",
            "/home/me/sftp:/x",
            "relative/archive:/x",
            "archive",
            "archive:/x",
            "",
        ] {
            assert!(!off_disk(Path::new(disk)), "{disk}");
            assert_eq!(site_of(Path::new(disk)), Site::Disk, "{disk}");
        }
        for elsewhere in [
            "sftp://u@h/x",
            r"sftp:\\h\x",
            "HTTPS://h",
            "mtp://phone/DCIM",
            "archive://C:/docs/pack.zip!/a.txt",
            r"archive:\\C:\docs\pack.zip!\a.txt",
            "Archive:///home/pack.zip!",
            // Not readable as what they look like, but no paths on the disk for that.
            "sftp://",
            "archive://",
            "archive://C:/docs",
        ] {
            assert!(off_disk(Path::new(elsewhere)), "{elsewhere}");
            assert_ne!(site_of(Path::new(elsewhere)), Site::Disk, "{elsewhere}");
        }
        for nowhere in ["sftp://", "archive://", "archive://C:/docs"] {
            assert_eq!(site_of(Path::new(nowhere)), Site::Unknown, "{nowhere}");
        }
    }

    /// Joined with the system's separator, places off the disk come back in one spelling.
    #[test]
    fn every_kind_has_one_spelling() {
        let file = if cfg!(windows) {
            "archive://C:/docs/pack.zip!"
        } else {
            "archive:///docs/pack.zip!"
        };
        for root in [file, "sftp://u@h/docs"] {
            let joined = Path::new(root).join("a b").join("c.txt");
            assert_eq!(
                canonical(joined).to_str(),
                Some(format!("{root}/a b/c.txt").as_str())
            );
        }
        for same in [r"C:\docs\..\x", "sftp://", "relative"] {
            assert_eq!(canonical(PathBuf::from(same)).to_str(), Some(same));
        }
    }

    /// #3314: a path on a drive without the `\` after it leads from the drive's root.
    #[test]
    #[cfg_attr(not(windows), ignore = "Windows drive letters")]
    fn a_path_on_a_drive_starts_at_its_root() {
        for (given, place) in [
            ("F:", r"F:\"),
            ("F:agent", r"F:\agent"),
            (r"f:agent\sub", r"f:\agent\sub"),
            (r"F:\agent", r"F:\agent"),
            ("F:/agent", r"F:\agent"),
            (r"\\?\F:\agent", r"\\?\F:\agent"),
        ] {
            assert_eq!(
                canonical(PathBuf::from(given)).to_str(),
                Some(place),
                "{given}"
            );
        }
    }

    /// #3485: the shell and the file operations refuse a path with `/` in it, which other programs
    /// write. Elsewhere than on a disk `/` is the separator.
    #[test]
    #[cfg_attr(not(windows), ignore = "written with Windows paths")]
    fn a_path_on_the_disk_is_written_with_backslashes() {
        for (given, place) in [
            ("D:/a b/c.txt", r"D:\a b\c.txt"),
            (r"D:\a/b\c", r"D:\a\b\c"),
            ("D:/", r"D:\"),
            ("D:a/b", r"D:\a\b"),
            ("//nas/share/a", r"\\nas\share\a"),
            ("sub/a", r"sub\a"),
            (r"\\?\D:\a/b", r"\\?\D:\a\b"),
            ("sftp://u@h/a/b", "sftp://u@h/a/b"),
            ("archive://C:/a/p.zip!/b", "archive://C:/a/p.zip!/b"),
        ] {
            assert_eq!(
                canonical(PathBuf::from(given)).to_str(),
                Some(place),
                "{given}"
            );
        }
    }
}
