// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! PDFs encrypted only to restrict what may be done with them, for a renderer that can't open them
//! (#2515). Any viewer shows them without asking for a password. What they restrict stays so: the
//! copy made here is only drawn from, and [`super::Pages`] asks the file itself what may be copied.

use std::path::Path;

use lopdf::{Document, LoadOptions};
use memchr::memmem;

use super::kept::{Kept, read_whole};
use super::{MAX_STREAM, is_pdf};

/// The last such file, as it would be without its encryption. In memory only.
pub struct Unlocked(Kept<Vec<u8>>);

impl Default for Unlocked {
    fn default() -> Self {
        Self::new()
    }
}

impl Unlocked {
    /// With no file kept.
    pub const fn new() -> Self {
        Self(Kept::new())
    }

    /// The PDF at `path` without its encryption. `None` if it has none, needs a password, can't be
    /// read, or would take too much memory. Never on a cloud placeholder: that would download it.
    pub fn bytes(&mut self, path: &Path) -> Option<&[u8]> {
        let make = |path: &Path| {
            let bytes = read_whole(path)?;
            // A panic in the parser of an untrusted file costs that file's preview only.
            std::panic::catch_unwind(|| unlock(&bytes)).ok()?
        };
        self.0.of(path, make).map(Vec::as_slice)
    }

    /// Lets the file go.
    pub fn forget(&mut self) {
        self.0.forget();
    }
}

fn unlock(bytes: &[u8]) -> Option<Vec<u8>> {
    // The trailer that names it is never encrypted or compressed itself.
    if !is_pdf(bytes) || memmem::find(bytes, b"/Encrypt").is_none() {
        return None;
    }
    let options = LoadOptions {
        max_decompressed_size: Some(MAX_STREAM),
        ..LoadOptions::default()
    };
    let mut doc = Document::load_mem_with_options(bytes, options).ok()?;
    if !doc.was_encrypted() || doc.is_encrypted() {
        return None;
    }
    let mut out = Vec::with_capacity(bytes.len());
    doc.save_to(&mut out).ok()?;
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::super::fixtures;
    use super::*;

    /// A file that opens without a password comes out as a plain one with its pages; one that
    /// needs a password, or isn't encrypted, doesn't come out at all.
    #[test]
    fn only_a_file_without_a_password_is_unlocked() {
        let pages: &[&[&str]] = &[&["one"], &["two"]];
        for copyable in [true, false] {
            let plain = unlock(&fixtures::locked_pdf(pages, copyable)).expect("it opens");
            assert!(memmem::find(&plain, b"/Encrypt").is_none());
            let doc = Document::load_mem(&plain).unwrap();
            assert_eq!(doc.get_pages().len(), 2);
            assert!(!doc.was_encrypted());
            assert_eq!(doc.extract_text(&[2]).unwrap().trim(), "two");
        }
        assert!(unlock(&fixtures::pdf(pages, false)).is_none());
        assert!(unlock(&fixtures::protected_pdf(pages)).is_none());
        assert!(unlock(b"/Encrypt").is_none());
    }
}
