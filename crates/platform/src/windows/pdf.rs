// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! PDF pages for the preview pane and Quick Look, rendered by Windows itself (`Windows.Data.Pdf`,
//! built into Windows 10 and 11). No third-party PDF library: the page is rendered to a bitmap in
//! an in-memory stream. What encryption Windows can't read is taken off first, in memory, where a
//! file opens without a password. Background threads only, and Arke has it done in a process of its own:
//! some files end the process that draws them (over 2 GB on Windows 10).

use std::path::Path;

use arke_core::pdf_text::Unlocked;
use arke_core::thumbs::Thumbnail;
use parking_lot::Mutex;
use windows::Data::Pdf::{PdfDocument, PdfPageRenderOptions};
use windows::Storage::StorageFile;
use windows::Storage::Streams::{DataReader, DataWriter, InMemoryRandomAccessStream};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
use windows::core::{GUID, HSTRING};

use crate::types::PdfRender;

use crate::error::PlatformError;

/// Largest side rendered, whatever the caller asks for (a 4K Quick Look at 200 % stays sane).
const MAX_SIDE: u32 = 4096;

/// `BitmapEncoder.BmpEncoderId`: a page as it is, with nothing to compress and unpack again.
const BMP_ENCODER: GUID = GUID::from_u128(0x69be_8bb4_d66d_47c8_865a_ed15_8943_3782);

/// Pixel size that fits a `page_w` × `page_h` page (any unit) inside `max`, keeping its aspect
/// ratio. Never 0, never past [`MAX_SIDE`].
pub(crate) fn fit_page(page_w: f32, page_h: f32, max: (u32, u32)) -> (u32, u32) {
    let (mw, mh) = (
        max.0.clamp(1, MAX_SIDE) as f32,
        max.1.clamp(1, MAX_SIDE) as f32,
    );
    let (pw, ph) = (page_w.max(1.), page_h.max(1.));
    let scale = (mw / pw).min(mh / ph);
    let side = |v: f32| ((v * scale).round() as u32).clamp(1, MAX_SIDE);
    (side(pw), side(ph))
}

/// Renders one page. Opens the file through the Storage API, so it must be local content (the
/// caller skips cloud placeholders).
pub fn render_page(path: &Path, page: u32, max: (u32, u32)) -> Result<PdfRender, PlatformError> {
    // SAFETY: this background thread's own COM init; CoUninitialize only on success.
    let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let result = render(path, page, max);
    if com.is_ok() {
        // SAFETY: pairs with the successful CoInitializeEx above.
        unsafe { CoUninitialize() };
    }
    result
}

/// The last PDF Windows wouldn't open as it is, for the next page of it.
static UNLOCKED: Mutex<Unlocked> = Mutex::new(Unlocked::new());

/// Opens the PDF at `path`. One encrypted in a way Windows can't read, but that opens without a
/// password, is opened without its encryption (#2515).
fn open(path: &Path) -> Result<PdfDocument, PlatformError> {
    let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(path.as_os_str()))?.join()?;
    let refused = match PdfDocument::LoadFromFileAsync(&file)?.join() {
        Ok(document) => {
            UNLOCKED.lock().forget();
            return Ok(document);
        }
        Err(refused) => refused,
    };
    let stream = InMemoryRandomAccessStream::new()?;
    let writer = DataWriter::CreateDataWriter(&stream.GetOutputStreamAt(0)?)?;
    let mut unlocked = UNLOCKED.lock();
    let Some(bytes) = unlocked.bytes(path) else {
        return Err(refused.into());
    };
    writer.WriteBytes(bytes)?;
    drop(unlocked);
    writer.StoreAsync()?.join()?;
    Ok(PdfDocument::LoadFromStreamAsync(&stream)?.join()?)
}

fn render(path: &Path, page: u32, max: (u32, u32)) -> Result<PdfRender, PlatformError> {
    let document = open(path)?;
    let pages = document.PageCount()?;
    if pages == 0 {
        return Err(PlatformError::Unsupported);
    }
    let pdf_page = document.GetPage(page.min(pages - 1))?;
    // Size in device-independent pixels, already rotated
    let size = pdf_page.Size()?;
    let (width, height) = fit_page(size.Width, size.Height, max);
    let options = PdfPageRenderOptions::new()?;
    options.SetDestinationWidth(width)?;
    options.SetDestinationHeight(height)?;
    options.SetBitmapEncoderId(BMP_ENCODER)?;
    let stream = InMemoryRandomAccessStream::new()?;
    pdf_page
        .RenderWithOptionsToStreamAsync(&stream, &options)?
        .join()?;
    let _ = pdf_page.Close();
    let len = u32::try_from(stream.Size()?).map_err(|_too_big| PlatformError::Unsupported)?;
    let reader = DataReader::CreateDataReader(&stream.GetInputStreamAt(0)?)?;
    let loaded = reader.LoadAsync(len)?.join()?;
    let mut bmp = vec![0; loaded as usize];
    reader.ReadBytes(&mut bmp)?;
    let image = if let Some(image) = page_pixels(&bmp) {
        image
    } else {
        // Not how Windows writes them so far.
        let decoded = arke_core::thumbs::load_image(&bmp, image::ImageFormat::Bmp)
            .map_err(|e| PlatformError::Io(std::io::Error::other(e)))?
            .into_rgba8();
        Thumbnail {
            width: decoded.width(),
            height: decoded.height(),
            rgba: decoded.into_raw(),
        }
    };
    Ok(PdfRender { pages, image })
}

/// The pixels of a bitmap file of 32 bits a pixel, uncompressed, which a page comes as: opaque.
/// `None` for any other.
fn page_pixels(bmp: &[u8]) -> Option<Thumbnail> {
    let four = |at: usize| bmp.get(at..at + 4)?.first_chunk::<4>().copied();
    let two = |at: usize| bmp.get(at..at + 2)?.first_chunk::<2>().copied();
    let pixels = usize::try_from(u32::from_le_bytes(four(10)?)).ok()?;
    let width = u32::try_from(i32::from_le_bytes(four(18)?)).ok()?;
    let height = i32::from_le_bytes(four(22)?);
    let (bits, packing) = (u16::from_le_bytes(two(28)?), u32::from_le_bytes(four(30)?));
    if bmp.get(..2)? != b"BM" || width == 0 || height == 0 || bits != 32 || packing != 0 {
        return None;
    }
    let row = usize::try_from(width).ok()?.checked_mul(4)?;
    let rows = usize::try_from(height.unsigned_abs()).ok()?;
    let from = bmp.get(pixels..pixels.checked_add(row.checked_mul(rows)?)?)?;
    let mut rgba = Vec::with_capacity(from.len());
    let mut add = |row: &[u8]| {
        let (pixels, _) = row.as_chunks::<4>();
        rgba.extend(pixels.iter().flat_map(|&[b, g, r, _]| [r, g, b, u8::MAX]));
    };
    // The last row comes first, unless the height is negative.
    if height > 0 {
        from.rchunks_exact(row).for_each(&mut add);
    } else {
        from.chunks_exact(row).for_each(&mut add);
    }
    Some(Thumbnail {
        width,
        height: height.unsigned_abs(),
        rgba,
    })
}

/// Loads what pages are drawn with and keeps it loaded on this thread, so the first page doesn't
/// wait for that. For the process that draws them, on the thread that does.
pub fn stay_ready() {
    // SAFETY: COM for the rest of this thread's life; nothing pairs with it on purpose.
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let _ = PdfPageRenderOptions::new();
    let _ = InMemoryRandomAccessStream::new();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_fit_the_box() {
        // A4 portrait into a wide box: height-bound.
        assert_eq!(fit_page(595., 842., (1000, 500)), (353, 500));
        // Landscape into a tall box: width-bound.
        assert_eq!(fit_page(842., 595., (400, 1000)), (400, 283));
        // Degenerate input still gives a drawable size, capped at the max side.
        assert_eq!(fit_page(0., 0., (0, 0)), (1, 1));
        assert_eq!(fit_page(10., 20., (100_000, 100_000)), (2048, MAX_SIDE));
    }

    /// A bitmap of 2 x 2 pixels, `bits` each, its rows from the bottom unless `down`.
    fn bitmap(bits: u16, down: bool, pixels: &[u8]) -> Vec<u8> {
        let mut out = b"BM".to_vec();
        out.extend([0; 8]);
        out.extend(54_u32.to_le_bytes());
        out.extend(40_u32.to_le_bytes());
        out.extend(2_i32.to_le_bytes());
        out.extend((if down { -2_i32 } else { 2 }).to_le_bytes());
        out.extend(1_u16.to_le_bytes());
        out.extend(bits.to_le_bytes());
        out.extend([0; 24]);
        out.extend(pixels);
        out
    }

    #[test]
    fn a_page_is_read_from_its_bitmap() {
        let pixels = [[1, 2, 3, 0], [4, 5, 6, 0], [7, 8, 9, 0], [10, 11, 12, 0]];
        let flat = pixels.as_flattened();
        let up = page_pixels(&bitmap(32, false, flat)).unwrap();
        assert_eq!((up.width, up.height), (2, 2));
        assert_eq!(
            up.rgba,
            [9, 8, 7, 255, 12, 11, 10, 255, 3, 2, 1, 255, 6, 5, 4, 255]
        );
        let down = page_pixels(&bitmap(32, true, flat)).unwrap();
        assert_eq!(down.rgba[..4], [3, 2, 1, 255]);
        assert!(page_pixels(&bitmap(24, false, flat)).is_none());
        assert!(page_pixels(&bitmap(32, false, &flat[1..])).is_none(), "cut");
        assert!(page_pixels(b"BM").is_none());
    }

    /// A minimal two-page PDF with a correct cross-reference table.
    fn tiny_pdf() -> Vec<u8> {
        let objects = [
            "<< /Type /Catalog /Pages 2 0 R >>",
            "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 200] >>",
        ];
        let mut out = b"%PDF-1.4\n".to_vec();
        let mut offsets = Vec::new();
        for (ix, body) in objects.iter().enumerate() {
            offsets.push(out.len());
            out.extend_from_slice(format!("{} 0 obj\n{body}\nendobj\n", ix + 1).as_bytes());
        }
        let xref = out.len();
        out.extend_from_slice(
            format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes(),
        );
        for offset in offsets {
            out.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
        }
        out.extend_from_slice(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
                objects.len() + 1
            )
            .as_bytes(),
        );
        out
    }

    /// The real Windows renderer, on a file in the temp folder.
    #[test]
    fn renders_pages_with_windows() {
        let tmp_dir = tempfile::tempdir().unwrap();
        let dir = tmp_dir.path().to_path_buf();
        let path = dir.join("two pages.pdf");
        std::fs::write(&path, tiny_pdf()).unwrap();
        let first = render_page(&path, 0, (400, 400)).unwrap();
        assert_eq!(first.pages, 2);
        assert_eq!((first.image.width, first.image.height), (400, 200));
        assert_eq!(first.image.rgba.len(), 400 * 200 * 4);
        // Blank page: white
        assert_eq!(&first.image.rgba[..4], &[255, 255, 255, 255]);
        let second = render_page(&path, 1, (400, 400)).unwrap();
        assert_eq!((second.image.width, second.image.height), (200, 400));
        // Past the end: the last page
        let past = render_page(&path, 9, (400, 400)).unwrap();
        assert_eq!((past.image.width, past.image.height), (200, 400));
        // Not a PDF: an error, not a panic
        std::fs::write(dir.join("bad.pdf"), b"not a pdf").unwrap();
        assert!(render_page(&dir.join("bad.pdf"), 0, (100, 100)).is_err());
    }

    /// #2515: a PDF encrypted with AES-256 only to restrict copying shows its pages, as in any
    /// viewer. Windows itself refuses it.
    #[test]
    fn a_pdf_that_only_restricts_copying_is_drawn() {
        use arke_core::pdf_text::fixtures;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("locked.pdf");
        let pages: &[&[&str]] = &[&["one"], &["two"]];
        std::fs::write(&path, fixtures::locked_pdf(pages, false)).unwrap();
        for page in [0, 1] {
            let drawn = render_page(&path, page, (306, 396)).unwrap();
            assert_eq!(
                (drawn.pages, drawn.image.width, drawn.image.height),
                (2, 306, 396)
            );
            assert!(
                drawn.image.rgba.iter().any(|&v| v < 128),
                "its text is there"
            );
        }
        std::fs::write(&path, fixtures::protected_pdf(pages)).unwrap();
        assert!(render_page(&path, 0, (306, 396)).is_err(), "a password");
    }
}
