// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! A key that works in every program (#293): [`GlobalKey`], why it can fail ([`HotkeyError`]) and,
//! on Windows, registering one. The registration is dropped to give the key back.

pub(crate) use arke_platform::hotkey::{DOUBLE_CTRL, GlobalKey, HotkeyError};

/// Whether Ctrl pressed twice can be such a key here (#799).
pub(crate) const HAS_DOUBLE_CTRL: bool = cfg!(windows);

/// Registers `key`; each press sends `()` on `presses`, until what this returns is dropped.
#[cfg(windows)]
pub(crate) fn register(
    key: &GlobalKey,
    presses: flume::Sender<()>,
) -> Result<Box<dyn std::any::Any>, HotkeyError> {
    use super::windows::{double_ctrl::DoubleCtrl, hotkey};
    Ok(match key {
        GlobalKey::Chord(chord) => Box::new(hotkey::register(chord, presses)?),
        GlobalKey::DoubleCtrl => Box::new(DoubleCtrl::start(presses).map_err(HotkeyError::Failed)?),
    })
}
