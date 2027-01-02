// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! The hosts that draw the pages of previewed PDFs: Windows' PDF component ends the process it
//! runs in on some files (#3226). They are thumbnail hosts, except that:
//!
//! - Pixels come back as they are, in a frame ([`crate::host_pipe`]).
//! - A page takes as long as it needs while somebody looks at it, as a large drawing does. The
//!   time limit starts once nobody does.
//! - A host starts as a PDF is picked and stays while one is shown ([`keep_ready`]), so turning a
//!   page never waits for a process to start.
//!
//! They are apart from the thumbnails', which a folder full of PDFs keeps busy.
//!
//! One of them reads the text of the pages when it is wanted ([`text`]), and keeps the file parsed
//! for the next page of it. Pages are drawn by the others meanwhile.

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use arke_core::pdf_text::TextPiece;
use arke_core::thumbs::Thumbnail;
use parking_lot::Mutex;

use super::{HostError, Kind, PDF_MISSING, PDF_MISSING_WHY, State, exchange};
use crate::shell::{OsError, PdfRender, PdfWanted};

/// Hosts kept for the next page, as many as the pane asks for pages at a time, and the one that
/// reads the text. One more starts where all are busy, on pages nobody looks at any more as well.
const KEPT: usize = 3;

struct Hosts {
    /// Running, with nothing to do. One at work is taken out, so this is never locked for long.
    free: Vec<State>,
    /// See [`State::blocked_until`].
    blocked_until: Option<Instant>,
}

static HOSTS: Mutex<Hosts> = Mutex::new(Hosts {
    free: Vec::new(),
    blocked_until: None,
});

/// Previews that show a PDF now ([`Ready`]).
static SHOWN: AtomicUsize = AtomicUsize::new(0);

/// Why there is no page.
#[derive(Debug)]
pub(crate) enum PageError {
    /// No host can be started here.
    NoHost,
    /// Windows has no PDF component.
    Missing(OsError),
    /// It ended the host, or never answered.
    Failed,
    /// Windows won't open the file, and why.
    Unreadable(String),
}

impl Hosts {
    /// The free one at `at`, or one still to be started.
    fn take(&mut self, at: Option<usize>) -> State {
        at.map_or_else(
            || State {
                blocked_until: self.blocked_until,
                ..State::default()
            },
            |at| self.free.swap_remove(at),
        )
    }
}

/// A host with nothing to do, for a page: one that runs if there is any, and rather one that keeps
/// no file for its text.
fn take() -> State {
    let mut hosts = HOSTS.lock();
    let keeps_none = |state: &State| state.text_of.is_none();
    let at = hosts
        .free
        .iter()
        .rposition(keeps_none)
        .or_else(|| hosts.free.len().checked_sub(1));
    hosts.take(at)
}

/// A host for the text of the PDF at `path`: the one that has it, or one that isn't the last to
/// draw the next page.
fn take_for_text(path: &Path) -> State {
    let mut hosts = HOSTS.lock();
    let reads = |state: &State| state.text_of.is_some();
    let at = hosts
        .free
        .iter()
        .position(|state| state.text_of.as_deref() == Some(path))
        .or_else(|| hosts.free.iter().position(reads))
        .or_else(|| hosts.free.len().checked_sub(1).filter(|&last| last > 0));
    hosts.take(at)
}

/// Takes back a host that is done, if it still runs, having told it whether to stay.
fn give_back(mut state: State) {
    loop {
        let stay = SHOWN.load(Ordering::SeqCst) > 0;
        state.tell(stay);
        let mut hosts = HOSTS.lock();
        hosts.blocked_until = state.blocked_until;
        let kept = state.host.is_some() && hosts.free.len() < KEPT;
        // The last PDF may have gone just now, or one come.
        let settled = stay == (SHOWN.load(Ordering::SeqCst) > 0);
        if kept && settled {
            hosts.free.push(state);
            return;
        }
        drop(hosts);
        if !kept {
            return;
        }
    }
}

/// Tells the free hosts whether to stay, and starts one if a PDF is shown and there is none.
fn settle() {
    let mut free = std::mem::take(&mut HOSTS.lock().free);
    if free.is_empty() && SHOWN.load(Ordering::SeqCst) > 0 && !PDF_MISSING.load(Ordering::Relaxed) {
        let mut state = take();
        // One that can't start is noted there, and the page is drawn without.
        let _ = state.start();
        free.push(state);
    }
    free.into_iter().for_each(give_back);
}

/// A preview shows a PDF until this is dropped.
pub(crate) struct Ready(());

/// Has a host running, and those there are stay until the last of what this returns is dropped.
/// Another thread sees to it.
pub(crate) fn keep_ready() -> Ready {
    if SHOWN.fetch_add(1, Ordering::SeqCst) == 0 {
        crate::platform::spawn_thread("pdf-hosts", settle);
    }
    Ready(())
}

impl Drop for Ready {
    fn drop(&mut self) {
        if SHOWN.fetch_sub(1, Ordering::SeqCst) == 1 {
            crate::platform::spawn_thread("pdf-hosts", settle);
        }
    }
}

/// Page `page` (0-based; past the end, the last) of the PDF at `path`, fitted within `max`.
pub(crate) fn draw(
    path: &Path,
    page: u32,
    max: (u32, u32),
    wanted: &PdfWanted,
) -> Result<PdfRender, PageError> {
    let missing = || PageError::Missing(OsError::class_not_registered(PDF_MISSING_WHY));
    if PDF_MISSING.load(Ordering::Relaxed) {
        return Err(missing());
    }
    let mut state = take();
    let reply = exchange(&mut state, Kind::Page { page, max }, path, 0, wanted);
    give_back(state);
    let reply = reply
        .map_err(|HostError::Unavailable(_)| PageError::NoHost)?
        .ok_or(PageError::Failed)?;
    if reply.pdf_missing {
        return Err(missing());
    }
    let whole = reply.sheet.filter(|sheet| {
        let pixels = u64::from(sheet.width) * u64::from(sheet.height);
        pixels > 0 && reply.pixels.len() as u64 == pixels * 4
    });
    let Some(sheet) = whole else {
        let why = reply.why.unwrap_or_else(|| "no pixels came".to_owned());
        return Err(PageError::Unreadable(why));
    };
    Ok(PdfRender {
        pages: sheet.pages,
        image: Thumbnail {
            width: sheet.width,
            height: sheet.height,
            rgba: reply.pixels,
        },
    })
}

/// The text on page `page` (0-based) of the PDF at `path` and where it is; `Ok(None)` where none can
/// be had. `Err`: no host can be started here.
pub(crate) fn text(
    path: &Path,
    page: u32,
    wanted: &PdfWanted,
) -> Result<Option<Vec<TextPiece>>, HostError> {
    let mut state = take_for_text(path);
    state.text_of = Some(path.to_path_buf());
    let reply = exchange(&mut state, Kind::Text { page }, path, 0, wanted);
    give_back(state);
    Ok(reply?.and_then(|reply| reply.text))
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::time::Duration;

    use super::super::{IDLE, TIMEOUT, forget_pdf_missing, tests::SERIAL};
    use super::*;
    use crate::shell::PdfInView;

    fn page(name: &str, wanted: &PdfWanted) -> Result<PdfRender, PageError> {
        draw(
            &PathBuf::from(format!(r"C:\docs\{name}")),
            1,
            (40, 30),
            wanted,
        )
    }

    fn pids() -> Vec<u32> {
        let id = |state: &State| Some(state.host.as_ref()?.child.id());
        HOSTS.lock().free.iter().filter_map(id).collect()
    }

    fn until(what: &str, mut done: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !done() {
            assert!(Instant::now() < deadline, "{what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// The pixels come as the host made them. A file it can't read is told from one that ends the
    /// host, and neither costs the next.
    #[test]
    fn a_page_comes_from_another_process() {
        let _serial = SERIAL.lock();
        forget_pdf_missing();
        let shown = PdfInView::new(None);
        let got = page("a.pdf", &shown.wanted()).unwrap();
        assert_eq!((got.pages, got.image.width, got.image.height), (3, 40, 30));
        assert_eq!(got.image.rgba, vec![7; 40 * 30 * 4]);
        let refused = page("none.pdf", &shown.wanted());
        assert!(
            matches!(refused, Err(PageError::Unreadable(_))),
            "{refused:?}"
        );
        let ended = page("crash.pdf", &shown.wanted());
        assert!(matches!(ended, Err(PageError::Failed)), "{ended:?}");
        assert!(page("b.pdf", &shown.wanted()).is_ok());
    }

    /// The text of a page comes from a host of its own, the same one for the next page, and the host
    /// that draws the pages stays free for them.
    #[test]
    fn the_text_comes_from_a_host_that_keeps_the_file() {
        let _serial = SERIAL.lock();
        forget_pdf_missing();
        let ready = keep_ready();
        until("no host started", || !pids().is_empty());
        let draws = pids();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.pdf");
        std::fs::write(&path, SAMPLE).unwrap();
        let shown = PdfInView::new(None);
        let words = |page| {
            let pieces = text(&path, page, &shown.wanted()).unwrap()?;
            Some(pieces.into_iter().map(|p| p.text).collect::<Vec<_>>())
        };
        assert_eq!(words(0), Some(vec!["Hello there".to_owned()]));
        let with_text = pids();
        assert!(
            draws.iter().all(|pid| with_text.contains(pid)) && with_text.len() > draws.len(),
            "another host reads the text: {draws:?} {with_text:?}"
        );
        assert_eq!(words(7), Some(Vec::new()), "no such page");
        assert_eq!(pids().len(), with_text.len(), "the same one again");
        std::fs::write(&path, b"no PDF").unwrap();
        assert_eq!(words(0), None);
        drop(ready);
    }

    /// One page saying "Hello there".
    const SAMPLE: &[u8] = b"%PDF-1.4
1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj
2 0 obj<</Type/Pages/Kids[3 0 R]/Count 1>>endobj
3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 200]/Contents 4 0 R/Resources<</Font<</F1 5 0 R>>>>>>endobj
4 0 obj<</Length 47>>stream
BT /F1 12 Tf 20 100 Td (Hello there) Tj ET     \nendstream endobj
5 0 obj<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>endobj
trailer<</Root 1 0 R/Size 6>>
%%EOF";

    /// The host is there before the first page is asked for and outlives its idle time while a PDF
    /// is shown; after the last one it ends by itself.
    #[test]
    fn a_host_stays_while_a_pdf_is_shown() {
        let _serial = SERIAL.lock();
        forget_pdf_missing();
        let (first, second) = (keep_ready(), keep_ready());
        until("no host started", || !pids().is_empty());
        let pid = pids()[0];
        drop(first);
        std::thread::sleep(IDLE * 3);
        assert!(crate::platform::sys::process_alive(pid), "still shown");
        assert!(page("a.pdf", &PdfWanted::default()).is_ok());
        assert!(pids().contains(&pid), "and it drew the page");
        drop(second);
        until("the host didn't end", || {
            !crate::platform::sys::process_alive(pid)
        });
    }

    /// A page that takes long is waited for as long as it is looked at, and no longer than the
    /// time limit after that. Other pages come meanwhile.
    #[test]
    fn a_slow_page_is_waited_for_while_it_is_wanted() {
        let _serial = SERIAL.lock();
        forget_pdf_missing();
        let shown = PdfInView::new(None);
        let wanted = shown.wanted();
        let (done, ended) = flume::bounded(1);
        std::thread::spawn(move || {
            let _ = done.send(page("hang.pdf", &wanted).is_err());
        });
        assert!(
            ended.recv_timeout(TIMEOUT * 2).is_err(),
            "given up on while it was wanted"
        );
        assert!(page("a.pdf", &PdfWanted::default()).is_ok());
        drop(shown);
        assert_eq!(ended.recv_timeout(TIMEOUT * 3), Ok(true));
    }

    /// Found out here, it isn't asked of a host again.
    #[test]
    fn a_missing_component_is_told_apart() {
        let _serial = SERIAL.lock();
        forget_pdf_missing();
        let Err(PageError::Missing(error)) = page("nopdf.pdf", &PdfWanted::default()) else {
            panic!("the component is missing");
        };
        assert!(error.is_class_not_registered());
    }
}
