// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! The preview pane on a multi-page PDF: every page, scrolled through in the pane's frame.
//!
//! Pages sit in equal slots as wide as the frame (the first page's shape, no taller than the
//! frame), so a narrow pane reads like a document viewer. Only the slots in view are built
//! (`uniform_list`); those pages and one more on each side are rendered on background threads (at
//! most two at a time), for the slot's size in device pixels. Pages scrolled further away are freed
//! and leave the GPU atlas, so memory stays at a few frames' worth of pixels however long the PDF
//! is. Quick Look keeps its own page (`PdfView::page`); the page the pane opened with is drawn as
//! is instead of being rendered again.
//!
//! Zoomed (#1175), the slots grow with the page and are rendered at that size; a page wider than
//! the frame scrolls sideways, and a drag moves it. The text on the pages is selected as anywhere
//! (`page_text.rs`).

use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, Bounds, Context, ListHorizontalSizingBehavior, Pixels, Point, Size,
    UniformListScrollHandle, div, point, prelude::*, px, size, uniform_list,
};

use super::super::{AppEvent, spawn_thread};
use super::load::draw_pdf;
use super::page_text::{Surface, text_layer};
use super::pane::PreviewPane;
use super::zoom::{drawn_box, kept_under};
use super::{PdfPage, PdfView, PreviewBody};
use crate::theme;

/// Pages rendered and kept on each side of the ones in view.
const NEAR: u32 = 1;
/// Pages rendered at the same time.
const IN_FLIGHT: usize = 2;
/// Most pages kept whatever the layout (very wide pages fit many to a frame).
const MAX_KEPT: usize = 10;
/// Shortest slot, relative to its width, so banner-shaped pages don't put dozens in view.
const MIN_SLOT_RATIO: f32 = 0.25;
/// Space below each page.
fn gap() -> gpui::Pixels {
    theme::s_8()
}

/// The pane's pages of the PDF on screen.
#[derive(Default)]
pub(crate) struct PanePages {
    scroll: UniformListScrollHandle,
    /// Height to width of the slots, from the first page shown: fixed, so the list keeps its
    /// height when Quick Look turns pages
    aspect: Option<f32>,
    /// Box (device pixels) the slots were last laid out for
    target: (u32, u32),
    /// Rendered pages and the box each was rendered for (an older box stands in after a resize)
    kept: Vec<(u32, (u32, u32), PdfPage)>,
    /// Pages being rendered, with their box
    pending: Vec<(u32, (u32, u32))>,
    /// Pages that didn't render (not tried again)
    failed: Vec<u32>,
    /// Pages the last layout showed
    visible: Range<u32>,
    /// Pages worth keeping: those and the ones close by ([`Slots::near`])
    near: Range<u32>,
    /// How the pages were laid out last
    slots: Cell<Slots>,
}

/// How the pages are laid out: in equal slots one below the other.
#[derive(Clone, Copy, Default)]
struct Slots {
    frame: Size<Pixels>,
    /// Height to width of the first page.
    aspect: f32,
    zoom: f32,
    pages: u32,
}

impl Slots {
    /// The first page as shown: as large as the frame lets it be, times the zoom.
    fn page(&self) -> Size<Pixels> {
        let slot = slot_h(self.frame.width, self.frame.height, self.aspect);
        let fits = self.frame.width.min(slot / self.aspect);
        size(fits * self.zoom, slot * self.zoom)
    }

    /// A slot: as wide as the frame, or as the page where that is wider.
    fn area(&self) -> Size<Pixels> {
        let page = self.page();
        size(self.frame.width.max(page.width), page.height)
    }

    /// From one slot to the next.
    fn pitch(&self) -> Pixels {
        self.area().height + gap()
    }

    /// Room above the pages: a single one shorter than the frame sits in its middle.
    fn above(&self) -> Pixels {
        if self.pages == 1 {
            ((self.frame.height - self.area().height) / 2.).max(px(0.))
        } else {
            px(0.)
        }
    }

    /// Where page `page` is in what scrolls.
    fn place(&self, page: u32) -> Bounds<Pixels> {
        let (shown, area) = (self.page(), self.area());
        let origin = point(
            (area.width - shown.width) / 2.,
            self.above() + self.pitch() * page as f32,
        );
        Bounds::new(origin, shown)
    }

    /// The pages to have ready when `visible` are in view, scrolled `top` down: [`NEAR`] more on
    /// each side, unless they are further than a frame away, as zoomed in they can be, where each
    /// takes tens of megabytes.
    fn near(&self, visible: &Range<u32>, top: Pixels) -> Range<u32> {
        let frame = self.frame.height;
        let close = in_view(top - frame, frame * 3., self.pitch(), self.pages);
        let start = visible.start.saturating_sub(NEAR).max(close.start);
        let end = (visible.end + NEAR).min(close.end).max(visible.end);
        start.min(visible.start)..end
    }
}

impl PanePages {
    /// The pages are about to be zoomed to `zoom`: what they show at `at` in the frame (its
    /// middle when `None`) stays there.
    pub(super) fn zoom_around(&self, at: Option<Point<Pixels>>, zoom: f32) {
        let from = self.slots.get();
        let to = Slots { zoom, ..from };
        let at = at.unwrap_or_else(|| point(from.frame.width / 2., from.frame.height / 2.));
        let base = self.scroll.0.borrow().base_handle.clone();
        let offset = base.offset();
        let down = (at.y - offset.y) / from.pitch().max(px(1.));
        let page = (down.max(0.) as u32).min(from.pages.saturating_sub(1));
        let places = [from.place(page), to.place(page)];
        base.set_offset(kept_under(at, offset, places));
        // Turned again before it is drawn, the next step goes on from here.
        self.slots.set(to);
    }

    /// The best image of `page`: rendered for the current box, or for an older one meanwhile.
    fn image(&self, page: u32) -> Option<&PdfPage> {
        let mut found = self.kept.iter().filter(|(p, _, _)| *p == page);
        let first = found.next()?;
        Some(
            &std::iter::once(first)
                .chain(found)
                .find(|(_, target, _)| *target == self.target)
                .unwrap_or(first)
                .2,
        )
    }

    fn fresh(&self, page: u32) -> bool {
        self.kept
            .iter()
            .any(|(p, target, _)| *p == page && *target == self.target)
    }

    /// Frees every page. Deferred: this runs while a window draws (the preview changes during
    /// render), and `drop_image` skips the window being drawn.
    pub(super) fn release(self, cx: &mut App) {
        if self.kept.is_empty() {
            return;
        }
        cx.defer(move |cx| {
            for (_, _, page) in self.kept {
                crate::media::drop_image_later(page.image, cx);
            }
        });
    }

    /// Pages kept now (tests).
    #[cfg(test)]
    pub(crate) fn kept_pages(&self) -> Vec<u32> {
        let mut pages: Vec<u32> = self.kept.iter().map(|(p, _, _)| *p).collect();
        pages.sort_unstable();
        pages.dedup();
        pages
    }
}

/// A page rendered for the pane's list, on its way to the UI thread.
pub(crate) struct RenderedPage {
    generation: u64,
    page: u32,
    /// Box it was rendered for
    target: (u32, u32),
    /// `None`: it didn't render
    render: Option<PdfPage>,
}

/// Height to width of a rendered page.
fn aspect_of(page: &PdfPage) -> f32 {
    page.height as f32 / page.width.max(1) as f32
}

/// Height of a page slot `width` wide in a frame `frame_h` tall.
fn slot_h(width: Pixels, frame_h: Pixels, aspect: f32) -> Pixels {
    (width * aspect).max(width * MIN_SLOT_RATIO).min(frame_h)
}

/// The slots `item_h` apart that a frame `frame_h` tall shows when scrolled `top` down.
fn in_view(top: Pixels, frame_h: Pixels, item_h: Pixels, pages: u32) -> Range<u32> {
    let (top, frame_h, item_h) = (
        f32::from(top),
        f32::from(frame_h),
        f32::from(item_h).max(1.),
    );
    let start = ((top / item_h).floor().max(0.) as u32).min(pages);
    let end = (((top + frame_h) / item_h).ceil().max(0.) as u32).clamp(start, pages);
    start..end
}

/// Device pixels for a logical length.
fn device(v: Pixels, scale: f32) -> u32 {
    (f32::from(v) * scale).round().max(1.) as u32
}

/// An image rendered for a box close enough to `slot` to draw in it: inside it (give or take
/// rounding) and touching it on one side.
pub(super) fn fills(have: (u32, u32), slot: (u32, u32)) -> bool {
    let near = |a: u32, b: u32| a.abs_diff(b) * 10 <= b.max(1);
    let inside = |a: u32, b: u32| a <= b || near(a, b);
    inside(have.0, slot.0)
        && inside(have.1, slot.1)
        && (near(have.0, slot.0) || near(have.1, slot.1))
}

/// What tells of the pages at the bottom of the frame, as it looks over them.
fn afloat<E: Styled>(pill: E) -> E {
    pill.rounded(theme::R_FULL)
        .bg(theme::overlay())
        .shadow(theme::elev_float())
        .text_size(theme::fs_11())
        .text_color(theme::text_muted())
}

/// Until page `page` renders: a blank sheet of the slot's shape, pulsing like the other
/// placeholders (still once it failed, so nothing keeps drawing).
fn blank_sheet(page: u32, failed: bool) -> AnyElement {
    let sheet = div()
        .size_full()
        .rounded(theme::r_4())
        .border_1()
        .border_color(theme::line())
        .bg(theme::wash());
    if failed {
        return sheet.into_any_element();
    }
    let id = gpui::ElementId::NamedInteger("pane-pdf-wait".into(), u64::from(page));
    super::pane::pulsing(sheet, id)
}

impl PreviewPane {
    /// The pane's frame on a PDF: its page, or its pages scrolled through, with the page in the
    /// middle of the frame named at the bottom, and the zoom beside it while there is one.
    pub(super) fn pane_pdf(
        &self,
        view: &PdfView,
        frame: Size<Pixels>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let slots = Slots {
            frame,
            aspect: view.pane.aspect.unwrap_or_else(|| aspect_of(&view.render)),
            zoom: self.zoom_of(false),
            pages: view.render.pages,
        };
        view.pane.slots.set(slots);
        let (pages, label) = if slots.pages > 1 || slots.zoom > 1. {
            self.pane_pdf_pages(view, slots, cx)
        } else {
            let text = text_layer(
                &self.previewer.pane_select,
                view.page,
                view.text.of(view.page),
                cx.entity(),
            );
            let area = size(frame.width * slots.zoom, frame.height * slots.zoom);
            let page = Self::pdf_page_view(&view.render, area, false, text);
            let surface = Surface {
                look: false,
                scroll: None,
                pans: false,
            };
            (self.page_surface(page, surface, cx), None)
        };
        let label = label.map(|label| {
            let label = div().px(theme::s_8()).py(theme::s_2()).child(label);
            afloat(div()).child(label)
        });
        let chip = self
            .doc_zoom_chip(false, cx)
            .map(|chip| afloat(chip).occlude());
        div()
            .relative()
            .size_full()
            .child(pages)
            .child(Self::wheel_capture(false, cx))
            .child(
                div()
                    .absolute()
                    // Above the scrollbar a page wider than the frame has.
                    .bottom(if slots.zoom > 1. {
                        theme::s_16()
                    } else {
                        theme::s_8()
                    })
                    .left_0()
                    .right_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(theme::s_8())
                    .children(label)
                    .children(chip),
            )
            .into_any_element()
    }

    /// The pages of a PDF in the pane, scrolled through; and, with several, which is in the
    /// middle.
    fn pane_pdf_pages(
        &self,
        view: &PdfView,
        slots: Slots,
        cx: &mut Context<Self>,
    ) -> (AnyElement, Option<String>) {
        let (frame, pages) = (slots.frame, slots.pages);
        let base = view.pane.scroll.0.borrow().base_handle.clone();
        // From the scroll offset, not the range the list asks to build: it also builds the first
        // row on every frame to measure it, which would keep the first pages wanted.
        // The wheel can have put it past either end, which the list only takes back as it lays out.
        let end = slots.pitch() * pages as f32 - frame.height;
        let top = (-base.offset().y).min(end).max(px(0.));
        let visible = in_view(top, frame.height, slots.pitch(), pages);
        let near = slots.near(&visible, top);
        // The page in the middle; at the end the last one, which may never get there.
        let at_end = top > px(0.) && top + frame.height + px(1.) >= slots.pitch() * pages as f32;
        let middle = if at_end {
            pages.saturating_sub(1)
        } else {
            in_view(top + frame.height / 2., px(0.), slots.pitch(), pages).start
        };
        let wide = slots.area().width > frame.width;
        let list = uniform_list(
            "pane-pdf-pages",
            pages as usize,
            cx.processor(move |this, range: Range<usize>, _window, cx| {
                this.pane_pdf_rows(range, (visible.clone(), near.clone()), slots.area(), cx)
            }),
        )
        .when(wide, |list| {
            list.with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
        })
        .track_scroll(&view.pane.scroll)
        .size_full();
        let surface = Surface {
            look: false,
            scroll: Some(base.clone()),
            pans: slots.zoom > 1.,
        };
        let list = self.page_surface(list.into_any_element(), surface, cx);
        let pages_shown = div()
            .relative()
            .size_full()
            .pt(slots.above())
            .debug_selector(|| "pane-pdf-pages".into())
            .child(list)
            .child(crate::scrollbar::scrollbar(
                base.clone(),
                Rc::clone(&self.previewer.scrollbar),
            ))
            .when(wide, |d| {
                d.child(crate::scrollbar::hscrollbar(
                    base,
                    Rc::clone(&self.previewer.hscrollbar),
                ))
            })
            .into_any_element();
        let label = (pages > 1).then(|| {
            t!(
                "preview.page_of",
                page = arke_core::format::format_count(
                    middle.min(pages.saturating_sub(1)) as usize + 1
                ),
                pages = arke_core::format::format_count(pages as usize)
            )
            .into_owned()
        });
        (pages_shown, label)
    }

    /// The slots of `area` the list builds (`range`), asking for the pages in view (`visible`)
    /// and their neighbors (`near`).
    fn pane_pdf_rows(
        &mut self,
        range: Range<usize>,
        (visible, near): (Range<u32>, Range<u32>),
        area: Size<Pixels>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let scale = self.props.screen.1;
        let drawn = drawn_box(area, scale);
        let target = (device(drawn.width, scale), device(drawn.height, scale));
        let generation = self.previewer.generation;
        let ask = self.previewer.pdf_ask(target);
        let select = self.previewer.pane_select.clone();
        let this = cx.entity();
        let shell = Arc::clone(&self.services.shell);
        let tx = self.events_tx.clone();
        let Some(file) = self.file_to_read() else {
            return Vec::new();
        };
        let Some(PreviewBody::Pdf(view)) = self.preview.as_mut().map(|p| &mut p.body) else {
            return Vec::new();
        };
        // The page the pane opened with, when it was rendered for about this slot.
        let opened = (view.pending.is_none()
            && fills((view.render.width, view.render.height), target))
        .then_some(view.page);
        let first = view.render.clone();
        let list = &mut view.pane;
        list.aspect.get_or_insert_with(|| aspect_of(&first));
        list.target = target;
        let (start, end) = (visible.start, visible.end);
        list.visible = visible;
        list.near = near.clone();
        let keep = near;
        // The pages in view first, then the next one and the previous one.
        let wanted = (start..end)
            .chain(end..keep.end)
            .chain((keep.start..start).rev());
        for page in wanted {
            if list.pending.len() >= IN_FLIGHT {
                break;
            }
            if opened == Some(page)
                || list.fresh(page)
                || list.failed.contains(&page)
                || list.pending.iter().any(|(p, _)| *p == page)
            {
                continue;
            }
            list.pending.push((page, target));
            let (shell, tx, path) = (Arc::clone(&shell), tx.clone(), file.clone());
            let ask = ask.clone();
            spawn_thread("pdf-pane-page", move || {
                let render = draw_pdf(shell.as_ref(), &path, page, &ask)
                    .inspect_err(|e| {
                        log::info!("pdf page {page} of {} failed: {e}", path.display());
                    })
                    .ok();
                let _ = tx.send(AppEvent::PanePdfPage(RenderedPage {
                    generation,
                    page,
                    target,
                    render,
                }));
            });
        }
        let stray =
            list.kept.len() > MAX_KEPT || list.kept.iter().any(|(p, _, _)| !keep.contains(p));
        if stray {
            // Not now: `drop_image` skips the window being drawn, which would keep the pixels.
            let this = cx.entity();
            cx.defer(move |cx| this.update(cx, Self::evict_pane_pages));
        }
        let on_screen = view.page;
        let texts = &view.text;
        range
            .map(|ix| {
                let page = u32::try_from(ix).unwrap_or(u32::MAX);
                let image = if opened == Some(page) {
                    Some(&first)
                } else {
                    // The one it opened with stands in while it is drawn at another size.
                    list.image(page)
                        .or_else(|| (page == on_screen).then_some(&first))
                };
                let failed = list.failed.contains(&page);
                div()
                    .w(area.width)
                    .h(area.height + gap())
                    .pb(gap())
                    .debug_selector(move || format!("pane-pdf-page-{}", page + 1))
                    .child(if let Some(render) = image {
                        let text = text_layer(&select, page, texts.of(page), this.clone());
                        Self::pdf_page_view(render, area, false, text)
                    } else {
                        blank_sheet(page, failed)
                    })
                    .into_any_element()
            })
            .collect()
    }

    /// A page rendered for the pane's list.
    pub(crate) fn handle_pane_pdf_page(&mut self, rendered: RenderedPage, cx: &mut Context<Self>) {
        let RenderedPage {
            generation,
            page,
            target,
            render,
        } = rendered;
        // Another item (or nothing) by now: the pixels never reached the GPU, dropping is enough.
        if generation != self.previewer.generation {
            return;
        }
        let Some(PreviewBody::Pdf(view)) = self.preview.as_mut().map(|p| &mut p.body) else {
            return;
        };
        let list = &mut view.pane;
        list.pending.retain(|&(p, t)| (p, t) != (page, target));
        match render {
            None => list.failed.push(page),
            Some(render) if list.near.contains(&page) => {
                for (_, _, old) in list.kept.extract_if(.., |(p, _, _)| *p == page) {
                    crate::media::drop_image_later(old.image, cx);
                }
                list.kept.push((page, target, render));
            }
            // Scrolled away meanwhile.
            Some(_) => {}
        }
        cx.notify();
    }

    /// Frees the pages scrolled away from, and the farthest ones over [`MAX_KEPT`].
    fn evict_pane_pages(&mut self, cx: &mut Context<Self>) {
        let Some(PreviewBody::Pdf(view)) = self.preview.as_mut().map(|p| &mut p.body) else {
            return;
        };
        let list = &mut view.pane;
        let keep = list.near.clone();
        let mut gone: Vec<PdfPage> = list
            .kept
            .extract_if(.., |(p, _, _)| !keep.contains(p))
            .map(|(_, _, page)| page)
            .collect();
        if list.kept.len() > MAX_KEPT {
            let middle = i64::from(list.visible.start + list.visible.end) / 2;
            list.kept
                .sort_by_key(|(p, _, _)| (i64::from(*p) - middle).abs());
            gone.extend(list.kept.drain(MAX_KEPT..).map(|(_, _, page)| page));
        }
        for page in gone {
            crate::media::drop_image_later(page.image, cx);
        }
    }

    /// Pages the pane keeps rendered (tests).
    #[cfg(test)]
    pub(crate) fn pane_pdf_pages_for_test(&self) -> Option<Vec<u32>> {
        match self.preview.as_ref().map(|p| &p.body) {
            Some(PreviewBody::Pdf(view)) => Some(view.pane.kept_pages()),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slots_follow_the_page_but_stay_in_the_frame() {
        // Portrait A4 in a short frame: the frame's height.
        assert_eq!(
            slot_h(
                crate::theme::scaled_px(300.),
                crate::theme::scaled_px(390.),
                1.414
            ),
            crate::theme::scaled_px(390.)
        );
        // Landscape: the page's own height at the frame's width.
        assert_eq!(
            slot_h(
                crate::theme::scaled_px(300.),
                crate::theme::scaled_px(390.),
                0.5
            ),
            crate::theme::scaled_px(150.)
        );
        // A banner doesn't shrink to a sliver.
        assert_eq!(
            slot_h(
                crate::theme::scaled_px(300.),
                crate::theme::scaled_px(390.),
                0.01
            ),
            crate::theme::scaled_px(75.)
        );
    }

    #[test]
    fn pages_in_view_follow_the_scroll() {
        // Slots 100 apart in a 250 tall frame.
        assert_eq!(
            in_view(
                px(0.),
                crate::theme::scaled_px(250.),
                crate::theme::scaled_px(100.),
                10
            ),
            0..3
        );
        assert_eq!(
            in_view(
                crate::theme::scaled_px(150.),
                crate::theme::scaled_px(250.),
                crate::theme::scaled_px(100.),
                10
            ),
            1..4
        );
        assert_eq!(
            in_view(
                crate::theme::scaled_px(900.),
                crate::theme::scaled_px(250.),
                crate::theme::scaled_px(100.),
                10
            ),
            9..10
        );
        // Past the end (before the list clamps its offset), and an empty document.
        assert_eq!(
            in_view(
                crate::theme::scaled_px(5000.),
                crate::theme::scaled_px(250.),
                crate::theme::scaled_px(100.),
                10
            ),
            10..10
        );
        assert_eq!(
            in_view(
                px(0.),
                crate::theme::scaled_px(250.),
                crate::theme::scaled_px(100.),
                0
            ),
            0..0
        );
    }

    #[test]
    fn an_image_fills_a_slot_it_touches() {
        assert!(fills((300, 150), (300, 400)));
        assert!(fills((280, 400), (300, 400)));
        assert!(fills((302, 398), (300, 400)));
        // Too small on both sides, or too big.
        assert!(!fills((150, 200), (300, 400)));
        assert!(!fills((600, 400), (300, 400)));
    }
}
