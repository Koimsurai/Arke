// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! What the installer wrote down about Arke: its entry in Settings > Apps.

use std::path::PathBuf;

use windows::Win32::System::Registry::{HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};

/// The entry (`AppId` in `installer/arke.iss`).
const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\{3593FF9D-559F-4CAF-98F5-21A310C846D4}_is1";

/// The folders the installer has Arke down as installed in: for this user, and for all users.
/// Both can be there. Only reads.
pub(crate) fn setup_folders() -> [Option<PathBuf>; 2] {
    let folder = |root: HKEY| super::read_reg_string(root, KEY, "InstallLocation");
    [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE].map(|root| folder(root).map(PathBuf::from))
}
