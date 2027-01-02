// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! The mark Windows puts on a file that came from the internet (the `Zone.Identifier` stream):
//! what comes out of an archive with it gets one too, so a program or a document taken out of a
//! download is still asked about. As File Explorer gives it: the archive's zone, and the archive
//! as where it came from. Folders get none.
//!
//! The archive's own mark is read once for each pass over it. Without one nothing more is looked at
//! or written; with one, each file gets one more write, made before its date is set
//! ([`super::write_new_file`]), as writing the stream would change the date again.

use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use super::folders::Spot;

/// The stream of a file it is kept in.
const STREAM: &str = "Zone.Identifier";

/// The zones whose files Windows asks about: the internet, and sites the user doesn't trust.
const MARKED_ZONES: [u32; 2] = [3, 4];

/// What the files out of one archive get.
pub(super) struct Mark(Option<Vec<u8>>);

/// Nothing: the archive has no mark, or the files don't go to the disk.
pub(super) static NO_MARK: Mark = Mark(None);

impl Mark {
    /// The mark for what comes out of `archive`: none unless Windows marked it as from the
    /// internet or a site that isn't trusted.
    pub(super) fn of(archive: &Path) -> Self {
        let zone = zone_of(archive).filter(|zone| MARKED_ZONES.contains(zone));
        Self(zone.map(|zone| {
            let from = archive.display();
            format!("[ZoneTransfer]\r\nZoneId={zone}\r\nReferrerUrl={from}\r\n").into_bytes()
        }))
    }

    /// Puts it on the file at `spot`, which was just written; `path` is its path, for the log. A
    /// drive that can't keep it (FAT) keeps none on any file: that is no error.
    pub(super) fn put_on(&self, spot: &Spot<'_>, path: &Path) {
        self.put(spot, path, None);
    }

    /// [`Self::put_on`] a file whose date is set already (one tar.exe wrote): it keeps that date.
    #[cfg(windows)]
    pub(super) fn put_keeping_date(&self, spot: &Spot<'_>, path: &Path) {
        if self.0.is_some() {
            let modified = spot.open().and_then(|file| file.metadata()?.modified());
            self.put(spot, path, modified.ok());
        }
    }

    fn put(&self, spot: &Spot<'_>, path: &Path, modified: Option<SystemTime>) {
        let Some(mark) = &self.0 else {
            return;
        };
        let put = spot.stream(STREAM).and_then(|mut stream| {
            stream.write_all(mark)?;
            // The dates are the file's, whichever stream of it is open.
            modified.map_or(Ok(()), |modified| stream.set_modified(modified))
        });
        if let Err(error) = put {
            log::debug!("no mark of the web on {}: {error}", path.display());
        }
    }
}

/// The security zone the file at `file` came from (3 is the internet), if Windows marked it. Reads
/// the disk on Windows only.
pub fn zone_of(file: &Path) -> Option<u32> {
    if !cfg!(windows) {
        return None;
    }
    let mark = fs::read(stream(file)).ok()?;
    let text = String::from_utf8_lossy(&mark);
    text.lines()
        .find_map(|line| line.trim().strip_prefix("ZoneId=")?.trim().parse().ok())
}

/// Where the mark of the file at `path` is kept.
pub(crate) fn stream(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(":");
    name.push(STREAM);
    PathBuf::from(name)
}
