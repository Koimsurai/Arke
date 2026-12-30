// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! The boxes ISO media files are made of (JPEG XL's container, HEIF and AVIF): a size and a name,
//! then the body. This tells where each of them is, without reading its body.

use std::io::{Read, Seek};

use crate::photo_header::read_at;

/// Where a box is in its file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct BoxAt {
    /// Its name.
    pub(crate) kind: [u8; 4],
    /// Where its body starts.
    pub(crate) body: u64,
    /// Where it ends, and the next one starts. A damaged one may say it ends past the file.
    pub(crate) end: u64,
}

/// The box at `at` of `r`, which is `len` bytes long; `None` when there is none, or a damaged one.
pub(crate) fn box_at<R: Read + Seek + ?Sized>(r: &mut R, at: u64, len: u64) -> Option<BoxAt> {
    let head = read_at(r, at, 16, len)?;
    let kind = *head.get(4..8)?.first_chunk::<4>()?;
    let (header_len, total) = match u32::from_be_bytes(*head.first_chunk::<4>()?) {
        // The box runs to the end of the file.
        0 => (8, len.checked_sub(at)?),
        1 => (
            16,
            u64::from_be_bytes(*head.get(8..16)?.first_chunk::<8>()?),
        ),
        n => (8, u64::from(n)),
    };
    let (body, end) = (at.checked_add(header_len)?, at.checked_add(total)?);
    (end >= body).then_some(BoxAt { kind, body, end })
}

/// Test fixture: a box named `name` around `body`.
#[cfg(any(test, feature = "test-support"))]
pub(crate) fn boxed(name: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut out = u32::try_from(body.len() + 8)
        .unwrap_or(0)
        .to_be_bytes()
        .to_vec();
    out.extend_from_slice(name);
    out.extend_from_slice(body);
    out
}
