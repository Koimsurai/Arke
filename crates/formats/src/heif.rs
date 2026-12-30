// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! The size of a HEIF picture (HEIC, AVIF; #3365), from the `meta` box at its start. Nothing is
//! decoded: the box lists the pictures in the file, which of them is the one to show, and what
//! each is like, its size and how far it is turned among that.
//!
//! The box is read in one go, up to a fixed length, and every length in it is checked against what
//! was read, so a broken file can't make this read or allocate much.

use std::io::{Cursor, Read, Seek};

use crate::boxes::{BoxAt, box_at};
use crate::photo_header::read_at;

/// Boxes walked through before giving up on finding the `meta` one, which comes right after the
/// first in every file seen.
const MAX_BOXES: usize = 32;
/// How much of the `meta` box is read: a picture of a hundred megapixels, cut into hundreds of
/// tiles that are each listed, takes about 20 KB.
const META_HEAD: u64 = 256 * 1024;

/// The size of the picture `r` holds (`len` bytes) as it is shown: cropped and turned as the file
/// says. `None` for a file without such a picture (a video has none), or a damaged one.
pub(crate) fn size<R: Read + Seek + ?Sized>(r: &mut R, len: u64) -> Option<(u32, u32)> {
    let mut at = 0;
    for _ in 0..MAX_BOXES {
        let found = box_at(r, at, len)?;
        if found.kind == *b"meta" {
            let body = read_at(r, found.body, META_HEAD.min(found.end - found.body), len)?;
            // After its version and flags.
            return shown_size(body.get(4..)?);
        }
        at = found.end;
    }
    None
}

/// The size of the picture to show, of those the `meta` box lists.
fn shown_size(meta: &[u8]) -> Option<(u32, u32)> {
    let mut pitm = Fields(child(meta, *b"pitm")?);
    let primary = if pitm.version()? == 0 {
        pitm.number(2)?
    } else {
        pitm.number(4)?
    };
    let iprp = child(meta, *b"iprp")?;
    let properties: Vec<_> = children(child(iprp, *b"ipco")?).collect();
    let mut size: Option<(u32, u32)> = None;
    // In the order the file gives them, which is the one they apply in.
    for index in children(iprp)
        .filter(|(kind, _)| kind == b"ipma")
        .find_map(|(_, body)| properties_of(body, primary))?
    {
        // They count from 1; 0 stands for none.
        let Some((kind, body)) = index.checked_sub(1).and_then(|ix| properties.get(ix)) else {
            continue;
        };
        match kind {
            b"ispe" => {
                let mut fields = Fields(body);
                fields.version()?;
                size = Some((fields.number(4)?, fields.number(4)?));
            }
            b"clap" => size = size.map(|size| cropped(size, body).unwrap_or(size)),
            // Quarter turns.
            b"irot" if body.first()? & 1 == 1 => size = size.map(|(w, h)| (h, w)),
            _ => {}
        }
    }
    size.filter(|(w, h)| *w > 0 && *h > 0)
}

/// The numbers of the properties an `ipma` box gives the picture `id`; `None` when it isn't in it.
fn properties_of(ipma: &[u8], id: u32) -> Option<Vec<usize>> {
    let mut fields = Fields(ipma);
    let flags = fields.number(4)?;
    let id_len = if flags >> 24 == 0 { 2 } else { 4 };
    let wide = flags & 1 == 1;
    for _ in 0..fields.number(4)? {
        let item = fields.number(id_len)?;
        let count = fields.number(1)?;
        let mut found = Vec::new();
        for _ in 0..count {
            // The top bit says whether a program has to know the property to show the picture.
            let index = if wide {
                fields.number(2)? & 0x7FFF
            } else {
                fields.number(1)? & 0x7F
            };
            found.push(usize::try_from(index).ok()?);
        }
        if item == id {
            return Some(found);
        }
    }
    None
}

/// What the `clap` box `body` leaves of a picture of `size`: its first four numbers are the width
/// and the height, as fractions. `None` when that isn't a part of the picture.
fn cropped(size: (u32, u32), body: &[u8]) -> Option<(u32, u32)> {
    let mut fields = Fields(body);
    let mut left_of = |whole: u32| {
        let (over, under) = (fields.number(4)?, fields.number(4)?);
        over.checked_div(under)
            .filter(|left| (1..=whole).contains(left))
    };
    Some((left_of(size.0)?, left_of(size.1)?))
}

/// The body of the first box named `name` among those `bytes` is made of.
fn child(bytes: &[u8], name: [u8; 4]) -> Option<&[u8]> {
    children(bytes)
        .find(|(kind, _)| *kind == name)
        .map(|(_, body)| body)
}

/// The boxes `bytes` is made of, up to one that doesn't fit.
fn children(bytes: &[u8]) -> impl Iterator<Item = ([u8; 4], &[u8])> {
    let mut at = 0;
    std::iter::from_fn(move || {
        let BoxAt { kind, body, end } = box_at(
            &mut Cursor::new(bytes),
            at,
            u64::try_from(bytes.len()).ok()?,
        )?;
        at = end;
        let inside = bytes.get(usize::try_from(body).ok()?..usize::try_from(end).ok()?)?;
        Some((kind, inside))
    })
}

/// Reads a box's fields one after another; `None` past its end.
struct Fields<'a>(&'a [u8]);

impl Fields<'_> {
    /// A number of `n` (at most 4) bytes, the highest first.
    fn number(&mut self, n: usize) -> Option<u32> {
        let (bytes, rest) = self.0.split_at_checked(n)?;
        self.0 = rest;
        Some(
            bytes
                .iter()
                .fold(0, |number, byte| (number << 8) | u32::from(*byte)),
        )
    }

    /// The version a box starts with, past its flags.
    fn version(&mut self) -> Option<u32> {
        Some(self.number(4)? >> 24)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::boxes::boxed;
    use crate::photo_header::fixtures::heif_head;

    fn size_of(bytes: &[u8]) -> Option<(u32, u32)> {
        size(&mut Cursor::new(bytes), bytes.len() as u64)
    }

    #[test]
    fn a_heif_picture_gives_its_size_as_shown() {
        assert_eq!(size_of(&heif_head(4000, 3000, 0)), Some((4000, 3000)));
        assert_eq!(size_of(&heif_head(4000, 3000, 1)), Some((3000, 4000)));
        assert_eq!(size_of(&heif_head(4000, 3000, 2)), Some((4000, 3000)));
        assert_eq!(size_of(&heif_head(4000, 3000, 3)), Some((3000, 4000)));
    }

    /// The boxes `ipco` and `ipma` hold, around the picture numbered `primary`.
    fn picture(primary: u8, ipco: &[Vec<u8>], ipma: &[u8]) -> Vec<u8> {
        let mut iprp = boxed(b"ipco", &ipco.concat());
        iprp.extend(boxed(b"ipma", ipma));
        let mut meta = vec![0; 4];
        meta.extend(boxed(b"pitm", &[0, 0, 0, 0, 0, primary]));
        meta.extend(boxed(b"iprp", &iprp));
        let mut out = boxed(b"ftyp", b"mif1\0\0\0\0");
        // Another box may come first.
        out.extend(boxed(b"free", &[0; 100]));
        out.extend(boxed(b"meta", &meta));
        out
    }

    fn ispe(width: u32, height: u32) -> Vec<u8> {
        let numbers = [0, width, height].map(u32::to_be_bytes);
        boxed(b"ispe", numbers.as_flattened())
    }

    /// The size is the shown picture's, not that of a thumbnail or a tile kept beside it, whose
    /// sizes come first.
    #[test]
    fn the_size_is_that_of_the_picture_to_show() {
        let sizes = [ispe(160, 120), ispe(512, 512), ispe(8000, 6000)];
        // Pictures 1 to 3 have one property each, named by the same number.
        let ipma = [
            0, 0, 0, 0, 0, 0, 0, 3, 0, 1, 1, 1, 0, 2, 1, 2, 0, 3, 1, 0x83,
        ];
        assert_eq!(size_of(&picture(3, &sizes, &ipma)), Some((8000, 6000)));
        assert_eq!(size_of(&picture(1, &sizes, &ipma)), Some((160, 120)));
        assert_eq!(size_of(&picture(4, &sizes, &ipma)), None);
    }

    /// Wide numbers: pictures counted in 32 bits, properties in 15.
    #[test]
    fn a_long_list_of_properties_is_read_too() {
        let ipma = [1, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 7, 1, 0x80, 1];
        assert_eq!(
            size_of(&picture(7, &[ispe(300, 200)], &ipma)),
            Some((300, 200))
        );
    }

    #[test]
    fn a_cropped_picture_gives_what_is_left_of_it() {
        let clap = |numbers: [u32; 8]| boxed(b"clap", numbers.map(u32::to_be_bytes).as_flattened());
        let ipma = [0, 0, 0, 0, 0, 0, 0, 1, 0, 1, 2, 1, 2];
        let part = clap([1918, 1, 2160, 2, 0, 1, 0, 1]);
        assert_eq!(
            size_of(&picture(1, &[ispe(1920, 1088), part], &ipma)),
            Some((1918, 1080))
        );
        for wrong in [[9999, 1, 10, 1, 0, 1, 0, 1], [10, 0, 10, 1, 0, 1, 0, 1]] {
            assert_eq!(
                size_of(&picture(1, &[ispe(1920, 1088), clap(wrong)], &ipma)),
                Some((1920, 1088))
            );
        }
    }

    /// A file cut off anywhere before its end, or one with any byte of it wrong, never panics; one
    /// cut off has no size until all of the box is there.
    #[test]
    fn damaged_files_give_no_size() {
        let whole = heif_head(4000, 3000, 1);
        for cut in 0..whole.len() {
            let _ = size_of(&whole[..cut]);
        }
        assert_eq!(size_of(&whole[..whole.len() / 2]), None);
        for at in 0..whole.len() {
            for wrong in [0, 1, 0x7F, 0xFF] {
                let mut bytes = whole.clone();
                bytes[at] = wrong;
                let _ = size_of(&bytes);
            }
        }
        // A video: no pictures listed.
        let mut video = boxed(b"ftyp", b"isom\0\0\0\0");
        video.extend(boxed(b"moov", &[0; 32]));
        assert_eq!(size_of(&video), None);
        assert_eq!(size_of(&heif_head(0, 3000, 0)), None);
    }
}
