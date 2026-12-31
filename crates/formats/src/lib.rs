// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! arke-formats: the file formats Arke previews and reads text from. Office Open XML documents,
//! Markdown, EXIF orientation, text encodings and line indexing, syntax highlighting, and the
//! thumbnails design files carry.
//!
//! Each module parses bytes it is handed; none of them lists folders, watches files or knows about
//! the rest of Arke. arke-core re-exports them under their own names (`arke_core::office`, ...).

// Tests may unwrap / panic.
#![cfg_attr(
    test,
    expect(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        reason = "a failing test should stop right there"
    )
)]

mod boxes;
pub mod design;
pub mod epub;
pub mod exif;
mod heif;
pub mod highlight;
mod jxl;
pub mod markdown;
pub mod office;
pub mod photo_header;
pub mod raw;
pub mod text;
pub mod text_lines;

/// Whether there is room for `bytes` more of memory. Running out would end the program, so what
/// reads a whole file, or on into a large one, asks first.
pub fn can_hold(bytes: u64) -> bool {
    usize::try_from(bytes).is_ok_and(|bytes| Vec::<u8>::new().try_reserve_exact(bytes).is_ok())
}
