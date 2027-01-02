// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! Reading on as a preview is scrolled. The first look at a long document, sheet, presentation or
//! archive reads only its start, so it shows at once however long it is. When the end of what is
//! shown comes near, the item is read again, further in ([`Reach`]), and what came in takes the
//! place of what is shown, which stays where it is on the screen.
//!
//! A text file isn't read this way but in blocks, wherever it is scrolled to (`text.rs`).

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use arke_core::office::Reach;
use gpui::{AnyElement, Context, Pixels, ScrollHandle, canvas, prelude::*};

use super::super::{AppEvent, spawn_thread};
use super::office::look_scale;
use super::pane::PreviewPane;
use super::{PreviewBody, PreviewData};

/// Reads the item as far in as asked; `None` when it can't be had. The flag says it isn't wanted
/// any more. Called on a background thread.
pub(super) type ReadOn = dyn Fn(Reach, &AtomicBool) -> Option<PreviewData> + Send + Sync;

/// What a preview reads on with.
pub(crate) struct More {
    read: Arc<ReadOn>,
    /// How far in the next read goes; `None` once there is no more to be had
    next: Cell<Option<Reach>>,
    reading: Cell<bool>,
    /// Whether what is shown is more than the first look
    read_on: Cell<bool>,
    asker: Asker,
    tx: flume::Sender<AppEvent>,
}

/// The preview that asked for more: what comes in for one that is gone is dropped.
#[derive(Clone)]
pub(crate) struct Asker {
    gone: Arc<AtomicBool>,
}

impl More {
    /// For a preview whose first look is in, and `goes_on` past it.
    pub(super) fn new(goes_on: bool, read: Arc<ReadOn>, tx: flume::Sender<AppEvent>) -> Self {
        Self {
            read,
            next: Cell::new(goes_on.then(|| Reach::FIRST.further()).flatten()),
            reading: Cell::new(false),
            read_on: Cell::new(false),
            asker: Asker {
                gone: Arc::default(),
            },
            tx,
        }
    }

    /// Whether what is shown is all there is to be had.
    pub(super) fn is_over(&self) -> bool {
        self.next.get().is_none()
    }

    /// Reads on, unless that is under way.
    pub(super) fn want(&self) {
        let Some(reach) = self.next.get() else {
            return;
        };
        if self.reading.replace(true) {
            return;
        }
        let read = Arc::clone(&self.read);
        let (asker, tx) = (self.asker.clone(), self.tx.clone());
        spawn_thread("preview-more", move || {
            let data = read(reach, &asker.gone);
            if !asker.gone.load(Ordering::Relaxed) {
                let _ = tx.send(AppEvent::PreviewMore { asker, data });
            }
        });
    }

    /// What was asked for came in; it `goes_on` when there is more past it.
    pub(super) fn came(&self, goes_on: bool) {
        self.reading.set(false);
        self.read_on.set(true);
        let next = self.next.get().filter(|_| goes_on);
        self.next.set(next.and_then(Reach::further));
    }

    /// Reads all of it, when what is shown isn't: for copying all of the text.
    pub(super) fn all(&self) -> Option<impl FnOnce() -> Option<PreviewData> + Send + use<>> {
        self.next.get()?;
        let read = Arc::clone(&self.read);
        Some(move || read(Reach::FURTHEST, &AtomicBool::new(false)))
    }

    /// Goes after the area that `scroll` scrolls: reads on once less than a screen is left below
    /// what is on screen, when there is more `down` there, or beside it, when there is `across`.
    pub(super) fn at_end(
        self: &Rc<Self>,
        scroll: &ScrollHandle,
        (down, across): (bool, bool),
    ) -> Option<AnyElement> {
        if self.is_over() {
            return None;
        }
        let (more, scroll) = (Rc::clone(self), scroll.clone());
        let near = |screen: Pixels, offset: Pixels, max: Pixels| max + offset <= screen;
        let watch = canvas(
            |_, _, _| {},
            move |_, (), _, _| {
                let (screen, at, max) =
                    (scroll.bounds().size, scroll.offset(), scroll.max_offset());
                if down && near(screen.height, at.y, max.y)
                    || across && near(screen.width, at.x, max.x)
                {
                    more.want();
                }
            },
        );
        Some(watch.absolute().into_any_element())
    }

    /// Lets go of `read`, what was read of the item. Once it was read on that may be a lot, which
    /// takes long to free: off the UI thread.
    pub(super) fn let_go(&self, read: impl Send + 'static) {
        if self.read_on.get() {
            spawn_thread("preview-free", move || drop(read));
        }
    }

    fn asked_by(&self, asker: &Asker) -> bool {
        Arc::ptr_eq(&self.asker.gone, &asker.gone)
    }
}

impl Drop for More {
    fn drop(&mut self) {
        self.asker.gone.store(true, Ordering::Relaxed);
    }
}

impl PreviewBody {
    /// What it reads on with, for a body that does.
    fn more(&self) -> Option<&More> {
        match self {
            Self::Markdown(view) | Self::Document(view) => Some(view.more()),
            Self::Slides(view) => Some(view.text.more()),
            Self::Workbook(view) => Some(view.more()),
            Self::Archive(view) => Some(view.more()),
            _ => None,
        }
    }
}

impl PreviewPane {
    /// Reads on with `read` in the item whose first look came in, when it `goes_on` past it.
    pub(super) fn more(&self, goes_on: bool, read: Arc<ReadOn>) -> Rc<More> {
        Rc::new(More::new(goes_on, read, self.events_tx.clone()))
    }

    /// More of the item on screen is in: `data` has it from its start. `None`: no more can be had.
    pub(in crate::explorer) fn handle_preview_more(
        &mut self,
        asker: &Asker,
        data: Option<PreviewData>,
        cx: &mut Context<Self>,
    ) {
        let (zoom, selected) = (self.doc_zoom(), self.last_selected());
        let Some(body) = self.preview.as_mut().map(|preview| &mut preview.body) else {
            return;
        };
        if !body.more().is_some_and(|more| more.asked_by(asker)) {
            return;
        }
        // Whether what is selected is still the same text.
        let mut kept = true;
        let scrolls = [
            (&self.previewer.scroll, 1.),
            (&self.previewer.look_scroll, zoom),
        ];
        match (&mut *body, data) {
            (
                PreviewBody::Markdown(view) | PreviewBody::Document(view),
                Some(PreviewData::Markdown(head) | PreviewData::Document(head)),
            ) => kept = view.extend(head, selected),
            (PreviewBody::Slides(view), Some(PreviewData::Slides { head, .. })) => {
                kept = view.text.extend(head, selected);
            }
            (PreviewBody::Workbook(view), Some(PreviewData::Workbook(grid))) => {
                let [pane, (look, zoom)] = scrolls;
                view.extend(grid, [pane, (look, look_scale(zoom))]);
            }
            (PreviewBody::Archive(view), Some(PreviewData::Archive(listing))) => {
                view.extend(listing, scrolls);
            }
            (body, _) => {
                if let Some(more) = body.more() {
                    more.came(false);
                }
            }
        }
        if !kept {
            self.reset_text_selection();
        }
        cx.notify();
    }
}
