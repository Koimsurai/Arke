// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! Formats read by the system's own libarchive: RAR and the xz / bzip2 / zstd tars.
//!
//! Two ways in, best first:
//! 1. `archiveint.dll` (Windows 11 23H2 and later) or Linux's `libarchive.so`, loaded in-process
//!    ([`super::libarchive`]). Names come back in Unicode, so every name survives.
//! 2. Windows' `tar.exe` (Windows 10 1803 and later, Server 2019+; [`super::bsdtar`]). Its front end
//!    converts names to the ANSI code page: names that don't fit are skipped by `-x` and crash
//!    re-encoding, and older builds lack RAR5, xz and zstd. Used only when the DLL is missing.
//!
//! Either way the entries go through the same checks as zip and tar (safe paths, no overwrite,
//! links skipped).

use super::contents::Each;
use super::{
    ArchiveError, ArchiveKind, ArchiveListing, ExtractOptions, ExtractSummary, Places, Upto, Watch,
};
use std::path::Path;

/// Lists an archive with the system's libarchive.
pub(super) fn list(
    kind: ArchiveKind,
    path: &Path,
    upto: Upto<'_>,
    decode_legacy: &dyn Fn(&[u8]) -> String,
) -> Result<ArchiveListing, ArchiveError> {
    if let Some(api) = super::libarchive::api() {
        return super::libarchive::list(api, kind, path, upto, decode_legacy);
    }
    #[cfg(windows)]
    if let Some(tar) = super::bsdtar::tar_exe() {
        return super::bsdtar::list(&tar, kind, path, upto, decode_legacy);
    }
    Err(ArchiveError::SystemReaderMissing {
        format: kind.label(),
    })
}

/// Goes through the entries of an archive with the system's libarchive.
pub(super) fn scan(
    kind: ArchiveKind,
    path: &Path,
    watch: Watch<'_>,
    decode_legacy: &dyn Fn(&[u8]) -> String,
    each: Each<'_>,
) -> Result<(), ArchiveError> {
    if let Some(api) = super::libarchive::api() {
        return super::libarchive::scan(api, kind, path, watch, decode_legacy, each);
    }
    #[cfg(windows)]
    if let Some(tar) = super::bsdtar::tar_exe() {
        return super::bsdtar::scan(&tar, kind, path, watch, decode_legacy, each);
    }
    Err(ArchiveError::SystemReaderMissing {
        format: kind.label(),
    })
}

/// The size of every file of the set at `path`; `None` when it is the one file.
pub(super) fn size(kind: ArchiveKind, path: &Path) -> Option<u64> {
    (kind == ArchiveKind::Rar).then(|| super::libarchive::size(kind, path))
}

/// Takes entries out of an archive with the system's libarchive.
pub(super) fn extract(
    kind: ArchiveKind,
    archive: &Path,
    places: &Places<'_>,
    opts: &ExtractOptions<'_>,
) -> Result<ExtractSummary, ArchiveError> {
    if let Some(api) = super::libarchive::api() {
        return super::libarchive::extract(api, kind, archive, places, opts);
    }
    #[cfg(windows)]
    if let Some(tar) = super::bsdtar::tar_exe() {
        return super::bsdtar::extract(&tar, kind, archive, places, opts);
    }
    Err(ArchiveError::SystemReaderMissing {
        format: kind.label(),
    })
}

/// `%SystemRoot%\System32`, from the API rather than the environment, so a changed `SystemRoot`
/// or `PATH` can't point us at another `tar.exe` or DLL (Git for Windows puts GNU tar on `PATH`).
#[cfg(windows)]
pub(super) fn system_dir() -> Option<std::path::PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows::Win32::System::SystemInformation::GetSystemDirectoryW;
    let mut buf = vec![0u16; 512];
    // SAFETY: the buffer is valid for its whole length, which the wrapper passes as the size.
    let len = unsafe { GetSystemDirectoryW(Some(&mut buf)) } as usize;
    if len == 0 || len >= buf.len() {
        return None;
    }
    Some(std::ffi::OsString::from_wide(&buf[..len]).into())
}
