// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! The text of a PDF's pages in the preview: selected with the mouse and copied like any other
//! text (`select.rs`, #2450), in the side pane and in Quick Look.
//!
//! A page is a picture, so what is on it is asked for apart: pieces of text and where on the page
//! they are, as fractions of it, so they hold at every zoom. A page's text is read in the
//! background once it is needed, one page at a time: the pointer is over the page, or the
//! selection reaches it. A PDF only looked at costs nothing more than its pictures. A scan has no
//! text, and a file that may not be copied from gives none.
//!
//! Zoomed in, a drag that doesn't start on text moves the page (#2305).

use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::Arc;

use arke_core::pdf_text::TextPiece;
use gpui::{
    AnyElement, Bounds, Context, CursorStyle, Entity, HitboxBehavior, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, Point, ScrollHandle, SharedString, canvas, div, point,
    prelude::*, px, size,
};

use super::super::{AppEvent, spawn_thread};
use super::pane::{PreviewEvent, PreviewPane};
use super::select::{Spot, TextSelect, distance, part_of};
use super::{PdfView, PreviewBody};
use crate::shell::PdfWanted;
use crate::theme;

/// What is known of the text of the PDF on screen.
#[derive(Default)]
pub(crate) struct PageTexts {
    read: BTreeMap<u32, Arc<[TextPiece]>>,
    /// The page being read.
    reading: Option<u32>,
    /// None can be had from this file.
    refused: bool,
}

impl PageTexts {
    /// The text on `page`, once read.
    pub(super) fn of(&self, page: u32) -> Option<Arc<[TextPiece]>> {
        self.read.get(&page).cloned()
    }

    /// Whether the PDF, of `pages` pages, is known to have no text.
    pub(super) fn has_none(&self, pages: u32) -> bool {
        self.refused
            || (self.read.len() >= pages as usize && self.read.values().all(|text| text.is_empty()))
    }
}

/// A page as placed in the last frame.
pub(super) struct Sheet {
    pub(super) page: u32,
    pub(super) bounds: Bounds<Pixels>,
    /// `None` until it is read.
    pub(super) text: Option<Arc<[TextPiece]>>,
}

impl Sheet {
    fn x(&self, fraction: f32) -> Pixels {
        self.bounds.left() + self.bounds.size.width * fraction
    }

    /// Where `piece` is on screen.
    fn place(&self, piece: &TextPiece) -> Bounds<Pixels> {
        let [left, top, right, bottom] = piece.bounds;
        let y = |fraction: f32| self.bounds.top() + self.bounds.size.height * fraction;
        Bounds::from_corners(point(self.x(left), y(top)), point(self.x(right), y(bottom)))
    }

    /// The byte of `piece` at `at`: the start of the character whose middle is past it. Text that
    /// doesn't run from left to right has only its start and its end.
    fn offset_in(&self, piece: &TextPiece, at: Point<Pixels>) -> usize {
        let bounds = self.place(piece);
        if piece.starts.is_empty() {
            let before = if bounds.size.width >= bounds.size.height {
                at.x < bounds.center().x
            } else {
                at.y < bounds.center().y
            };
            return if before { 0 } else { piece.text.len() };
        }
        let ends = piece.starts.iter().skip(1).chain([&piece.bounds[2]]);
        piece
            .text
            .char_indices()
            .zip(piece.starts.iter().zip(ends))
            .find(|(_, (start, end))| at.x < self.x(f32::midpoint(**start, **end)))
            .map_or(piece.text.len(), |((byte, _), _)| byte)
    }

    /// The part of `piece` between the bytes `part` of its text.
    fn place_part(&self, piece: &TextPiece, part: &Range<usize>) -> Bounds<Pixels> {
        let mut bounds = self.place(piece);
        let edge = |byte: usize| {
            let ix = piece.text.get(..byte)?.chars().count();
            Some(self.x(*piece.starts.get(ix)?))
        };
        let right = edge(part.end).unwrap_or_else(|| bounds.right());
        if let Some(left) = edge(part.start) {
            bounds.origin.x = left;
        }
        bounds.size.width = (right - bounds.origin.x).max(px(0.));
        bounds
    }
}

/// The part of piece `ix` of page `page` between two spots, unless there is none of it.
fn selected_part(
    selected: (Spot, Spot),
    page: u32,
    ix: usize,
    piece: &TextPiece,
) -> Option<Range<usize>> {
    let part = part_of(selected, (page, ix), &piece.text)?;
    if part.is_empty() {
        None
    } else if piece.starts.is_empty() {
        // Where its characters are isn't known: all of it is marked, so all of it is meant.
        Some(0..piece.text.len())
    } else {
        Some(part)
    }
}

/// How far `at` is from a line of text at `bounds`: lines before what is beside them. A line
/// reaches a little over and under its letters, so between two close lines the pointer is still
/// on one of them.
fn away(bounds: Bounds<Pixels>, at: Point<Pixels>) -> (Pixels, Pixels) {
    let reach = bounds.size.height / 4.;
    let line = Bounds::new(
        point(bounds.left(), bounds.top() - reach),
        size(bounds.size.width, bounds.size.height + reach * 2.),
    );
    distance(line, at)
}

/// The spot at `at`, in the piece there or the nearest one; and that piece's text.
pub(super) fn spot_at(sheets: &[Sheet], at: Point<Pixels>) -> Option<(Spot, SharedString)> {
    let (sheet, piece, spot) = sheets
        .iter()
        .flat_map(|sheet| {
            let pieces = sheet.text.iter().flat_map(|text| text.iter().enumerate());
            pieces.map(move |(ix, piece)| (sheet, ix, piece))
        })
        .min_by_key(|(sheet, _, piece)| {
            let bounds = sheet.place(piece);
            // Lines that reach over each other: the one whose middle is nearer.
            (away(bounds, at), (at.y - bounds.center().y).abs())
        })
        .map(|(sheet, ix, piece)| {
            let spot = Spot {
                page: sheet.page,
                piece: ix,
                offset: 0,
            };
            (sheet, piece, spot)
        })?;
    let offset = sheet.offset_in(piece, at);
    Some((
        Spot { offset, ..spot },
        SharedString::from(piece.text.clone()),
    ))
}

/// Whether `at` is on a line of text, or right beside one.
pub(super) fn on_text(sheets: &[Sheet], at: Point<Pixels>) -> bool {
    let Some(sheet) = sheets.iter().find(|sheet| sheet.bounds.contains(&at)) else {
        return false;
    };
    sheet.text.iter().flat_map(|text| text.iter()).any(|piece| {
        let bounds = sheet.place(piece);
        let (lines, beside) = away(bounds, at);
        lines == px(0.) && beside <= bounds.size.height / 2.
    })
}

/// The selected text of `page` goes on `out`: what goes on on a line after a tab, a line of its
/// own after a line break, as the text before it did.
fn add_text(out: &mut String, text: &[TextPiece], page: u32, selected: (Spot, Spot)) {
    for (ix, piece) in text.iter().enumerate() {
        let Some(part) = selected_part(selected, page, ix, piece) else {
            continue;
        };
        if !out.is_empty() {
            out.push_str(if piece.same_line { "\t" } else { "\r\n" });
        }
        out.push_str(piece.text.get(part).unwrap_or_default());
    }
}

/// Over a page's picture, as large as it: says where the page is, so its text is found under the
/// pointer, and marks what is selected of it.
pub(super) fn text_layer(
    select: &TextSelect,
    page: u32,
    text: Option<Arc<[TextPiece]>>,
    preview: Entity<PreviewPane>,
) -> AnyElement {
    let (placed, marked) = (select.clone(), select.clone());
    let marks = text.clone();
    let layer = canvas(
        move |bounds, _, cx| {
            if text.is_none() && placed.wants_page(page) {
                preview.update(cx, |this, _| this.read_page_text(page));
            }
            placed.place_sheet(Sheet { page, bounds, text });
        },
        move |bounds, (), window, _| {
            let (Some(selected), Some(text)) = (marked.selected(), &marks) else {
                return;
            };
            let sheet = Sheet {
                page,
                bounds,
                text: None,
            };
            for (ix, piece) in text.iter().enumerate() {
                if let Some(part) = selected_part(selected, page, ix, piece) {
                    let bounds = sheet.place_part(piece, &part);
                    window.paint_quad(gpui::fill(bounds, theme::text_selection()));
                }
            }
        },
    );
    div()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .debug_selector(move || format!("pdf-text-{}", page + 1))
        .child(layer.size_full())
        .into_any_element()
}

/// The pages of a PDF on one surface, for [`PreviewPane::page_surface`].
pub(super) struct Surface {
    /// Quick Look's, not the side pane's.
    pub(super) look: bool,
    /// What the pages scroll in, if they do.
    pub(super) scroll: Option<ScrollHandle>,
    /// Zoomed in: a drag beside the text moves the page.
    pub(super) pans: bool,
}

impl PreviewPane {
    /// `body`, pages of a PDF, with their text selectable: as [`Self::selectable`], but what isn't
    /// text there is the page's.
    pub(super) fn page_surface(
        &self,
        body: AnyElement,
        surface: Surface,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Surface { look, scroll, pans } = surface;
        let select = self.text_select(look);
        let panning = self.previewer.page_pan.is_some();
        let follow = (select.held() || panning).then(|| {
            let scroll = scroll.clone();
            Self::follow_drag(
                move |pane, e, cx| pane.drag_page(look, e, scroll.as_ref(), cx),
                move |pane, cx| pane.let_page_go(look, cx),
                cx,
            )
        });
        let shape = select.clone();
        // Over the pages, so it has the last word on the pointer; it takes nothing from them.
        let pointer = canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |_, hitbox, window, _| {
                let over = shape.over_text(window.mouse_position());
                shape.set_over(over);
                let shown = if panning {
                    CursorStyle::ClosedHand
                } else if over || shape.held() {
                    CursorStyle::IBeam
                } else if pans {
                    CursorStyle::OpenHand
                } else {
                    return;
                };
                window.set_cursor_style(shown, &hitbox);
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();
        div()
            .relative()
            .size_full()
            .debug_selector(move || String::from(if look { "ql-paper" } else { "pane-paper" }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                    let select = this.text_select(look);
                    let extends = e.modifiers.shift && select.started();
                    if select.over_text(e.position) || extends {
                        select.note_press(e.position);
                        if select.press(e.position, e.click_count, e.modifiers.shift) {
                            cx.notify();
                        }
                    } else if pans {
                        this.previewer.page_pan = Some(e.position);
                        cx.notify();
                    }
                }),
            )
            // Followed from the press on, before the frame that adds the listeners above is drawn.
            .on_mouse_move(cx.listener(move |this, e: &MouseMoveEvent, _, cx| {
                this.drag_page(look, e, scroll.as_ref(), cx);
                this.point_at_page(look, e.position, cx);
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseUpEvent, _, cx| this.let_page_go(look, cx)),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                    let select = this.text_select(look);
                    let text = |sheet: &Sheet| sheet.text.as_ref().is_some_and(|t| !t.is_empty());
                    if select.selected().is_none() && select.on_sheet(e.position, text) != Some(true)
                    {
                        return;
                    }
                    select.note_press(e.position);
                    cx.emit(PreviewEvent::TextMenu {
                        position: e.position,
                    });
                }),
            )
            .child(body)
            .child(pointer)
            .children(follow)
            .into_any_element()
    }

    /// The pointer moved with the button down: the page goes with it, or the selection does.
    fn drag_page(
        &mut self,
        look: bool,
        event: &MouseMoveEvent,
        scroll: Option<&ScrollHandle>,
        cx: &mut Context<Self>,
    ) {
        let Some(last) = self.previewer.page_pan else {
            if self.text_select(look).held() {
                self.drag_text(look, event, scroll, cx);
            }
            return;
        };
        if event.pressed_button != Some(MouseButton::Left) {
            self.let_page_go(look, cx);
            return;
        }
        self.previewer.page_pan = Some(event.position);
        if let Some(scroll) = scroll {
            let (max, to) = (scroll.max_offset(), scroll.offset() + event.position - last);
            let to = point(to.x.clamp(-max.x, px(0.)), to.y.clamp(-max.y, px(0.)));
            if to != scroll.offset() {
                scroll.set_offset(to);
                cx.notify();
            }
        }
    }

    /// The button went up.
    fn let_page_go(&mut self, look: bool, cx: &mut Context<Self>) {
        self.text_select(look).release();
        if self.previewer.page_pan.take().is_some() {
            cx.notify();
        }
    }

    /// The pointer is at `at`: the text of the page there is wanted, and the pointer's shape
    /// follows.
    fn point_at_page(&mut self, look: bool, at: Point<Pixels>, cx: &mut Context<Self>) {
        let select = self.text_select(look);
        if select.over_text(at) != select.over() {
            cx.notify();
        }
        let unread = |sheet: &Sheet| sheet.text.is_none().then_some(sheet.page);
        if let Some(page) = select.on_sheet(at, unread).flatten() {
            self.read_page_text(page);
        }
    }

    /// Reads the text of `page` in the background, unless a page is being read: when that one is
    /// there, the page is drawn again and asks again.
    pub(super) fn read_page_text(&mut self, page: u32) {
        let generation = self.previewer.generation;
        let wanted = self
            .previewer
            .pdf_shown
            .as_ref()
            .map_or_default(crate::shell::PdfInView::wanted);
        let Some(path) = self.file_to_read() else {
            return;
        };
        let Some(PreviewBody::Pdf(view)) = self.preview.as_mut().map(|p| &mut p.body) else {
            return;
        };
        let texts = &mut view.text;
        if texts.refused || texts.reading.is_some() || texts.read.contains_key(&page) {
            return;
        }
        texts.reading = Some(page);
        let shell = Arc::clone(&self.services.shell);
        let tx = self.events_tx.clone();
        spawn_thread("pdf-text", move || {
            let text = shell.pdf_text(&path, page, &wanted);
            let _ = tx.send(AppEvent::PreviewPdfText {
                generation,
                page,
                text,
            });
        });
    }

    /// The text of a page was read, or can't be.
    pub(in crate::explorer) fn handle_page_text(
        &mut self,
        generation: u64,
        page: u32,
        text: Option<Vec<TextPiece>>,
        cx: &mut Context<Self>,
    ) {
        if generation != self.previewer.generation {
            return;
        }
        let Some(PreviewBody::Pdf(view)) = self.preview.as_mut().map(|p| &mut p.body) else {
            return;
        };
        view.text.reading = None;
        if let Some(text) = text {
            view.text.read.insert(page, text.into());
        } else {
            view.text.refused = true;
            self.reset_text_selection();
        }
        cx.notify();
    }

    /// What gives the text of `view` between two spots: the pages not read yet are read then, so
    /// it runs in the background. `None` from it when there is none.
    pub(super) fn pages_copy_job(
        &self,
        view: &PdfView,
        from: Spot,
        to: Spot,
    ) -> Option<impl FnOnce() -> Option<String> + Send + use<>> {
        let path = self.file_to_read()?;
        let shell = Arc::clone(&self.services.shell);
        let known = view.text.read.clone();
        let last = to.page.min(view.render.pages.saturating_sub(1));
        Some(move || {
            let mut out = String::new();
            for page in from.page..=last {
                let text = match known.get(&page) {
                    Some(text) => Arc::clone(text),
                    // Copied also when another item is on screen by now.
                    None => shell.pdf_text(&path, page, &PdfWanted::default())?.into(),
                };
                add_text(&mut out, &text, page, (from, to));
            }
            (!out.is_empty()).then_some(out)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A piece of a page 100 wide and tall, its characters each `wide`.
    fn piece(text: &str, left: f32, top: f32, wide: f32) -> TextPiece {
        let count = text.chars().count();
        TextPiece {
            text: text.to_owned(),
            bounds: [
                left / 100.,
                top / 100.,
                (left + wide * count as f32) / 100.,
                (top + 10.) / 100.,
            ],
            starts: (0..count)
                .map(|ix| (left + wide * ix as f32) / 100.)
                .collect(),
            same_line: false,
        }
    }

    fn sheet(page: u32, top: f32, text: Vec<TextPiece>) -> Sheet {
        Sheet {
            page,
            bounds: Bounds::new(point(px(0.), px(top)), size(px(100.), px(100.))),
            text: Some(text.into()),
        }
    }

    fn spot(page: u32, piece: usize, offset: usize) -> Spot {
        Spot {
            page,
            piece,
            offset,
        }
    }

    #[test]
    fn a_point_is_on_the_nearest_line_and_character() {
        let sheets = [
            sheet(
                0,
                0.,
                vec![piece("añb", 10., 10., 10.), piece("left", 60., 10., 5.)],
            ),
            sheet(1, 110., vec![piece("next", 10., 40., 10.)]),
        ];
        let at = |x: f32, y: f32| {
            let (spot, _) = spot_at(&sheets, point(px(x), px(y))).expect("a spot");
            (spot.page, spot.piece, spot.offset)
        };
        assert_eq!(at(12., 15.), (0, 0, 0));
        // Past the middle of the first letter; the second is two bytes long.
        assert_eq!(at(18., 15.), (0, 0, 1));
        assert_eq!(at(28., 15.), (0, 0, 3));
        // Beside the line, on either side of the gap, and above and below everything.
        assert_eq!(at(44., 15.), (0, 0, 4));
        assert_eq!(at(56., 15.), (0, 1, 0));
        assert_eq!(at(0., 0.), (0, 0, 0));
        assert_eq!(at(90., 400.), (1, 0, 4));

        let on = |x: f32, y: f32| on_text(&sheets, point(px(x), px(y)));
        assert!(on(12., 15.) && on(43., 15.) && on(12., 21.));
        assert!(!on(50., 15.) && !on(12., 40.) && !on(12., 105.));
    }

    #[test]
    fn what_is_marked_is_what_is_selected() {
        let sheet = sheet(0, 0., vec![piece("abcd", 10., 10., 10.)]);
        let abcd = piece("abcd", 10., 10., 10.);
        let part = sheet.place_part(&abcd, &(1..3));
        assert!((f32::from(part.left()) - 20.).abs() < 0.01);
        assert!((f32::from(part.right()) - 40.).abs() < 0.01);
        let all = sheet.place_part(&abcd, &(0..4));
        assert!((f32::from(all.right()) - 50.).abs() < 0.01);

        // Text whose characters aren't placed goes whole.
        let turned = TextPiece {
            starts: Vec::new(),
            ..abcd
        };
        let selected = (spot(0, 0, 1), spot(0, 0, 2));
        assert_eq!(selected_part(selected, 0, 0, &turned), Some(0..4));
    }

    #[test]
    fn copied_pages_keep_their_lines() {
        let mut out = String::new();
        let mut cell = piece("two", 50., 10., 5.);
        cell.same_line = true;
        let first = [
            piece("one", 10., 10., 5.),
            cell,
            piece("three", 10., 30., 5.),
        ];
        let selected = (spot(0, 0, 1), spot(1, 0, 2));
        add_text(&mut out, &first, 0, selected);
        add_text(&mut out, &[piece("four", 10., 10., 5.)], 1, selected);
        assert_eq!(out, "ne\ttwo\r\nthree\r\nfo");
    }

    #[test]
    fn a_scan_has_none_once_every_page_is_read() {
        let mut texts = PageTexts::default();
        texts.read.insert(0, Vec::new().into());
        assert!(!texts.has_none(2));
        texts.read.insert(1, Vec::new().into());
        assert!(texts.has_none(2));
    }
}
