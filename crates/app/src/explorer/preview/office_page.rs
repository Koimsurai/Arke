// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! A Word document, and the slides of a presentation, laid flat into the rows of a [`Page`], so
//! they are drawn, scrolled, selected and copied as a Markdown document is.

use arke_core::markdown::{Inline, Run, Style};
use arke_core::office::{Block, Document, Slide, Span};

use super::document::{Content, Flat, Gap, Look, Page, Part, RowAt, SlideRow, WrapKind};

impl Page {
    pub(super) fn of_word(document: Document) -> Self {
        let mut flat = Flat::default();
        for (ix, block) in document.blocks.into_iter().enumerate() {
            flat.gap = (ix > 0).then_some((0, Gap::Word));
            flat.word_block(block);
        }
        flat.into_page(Look::Word)
    }

    pub(super) fn of_slides(slides: Vec<Slide>) -> Self {
        let mut flat = Flat::default();
        for (ix, slide) in slides.into_iter().enumerate() {
            flat.gap = (ix > 0).then_some((0, Gap::Slide));
            let titled = !slide.title.is_empty();
            let (depths, lines): (Vec<_>, Vec<_>) = slide.lines.into_iter().unzip();
            let title = titled.then_some(slide.title);
            let texts = title.into_iter().chain(lines);
            flat.slide(SlideRow {
                ix,
                texts: texts
                    .map(|text| Some(Part::whole_text(plain(text))))
                    .collect(),
                titled,
                depths,
            });
        }
        flat.into_page(Look::Slides)
    }
}

impl Flat {
    fn word_block(&mut self, block: Block) {
        match block {
            Block::Heading { level, spans } => self.heading(level, inline(spans), None),
            Block::Paragraph(spans) if spans.is_empty() => self.push(None, Content::Blank),
            Block::Paragraph(spans) => self.paragraph(inline(spans), None),
            Block::ListItem { depth, spans } => {
                let item = self.wrap(WrapKind::Point(depth), None);
                self.paragraph(inline(spans), Some(&item));
            }
            Block::Table(rows) => {
                let cols = rows.iter().map(Vec::len).max().unwrap_or(0).max(1);
                let last = rows.len().saturating_sub(1);
                let aligns = Vec::new().into();
                for (ix, row) in rows.into_iter().enumerate() {
                    let at = RowAt {
                        ix,
                        last,
                        cols,
                        headed: false,
                    };
                    let cells = row.into_iter().map(plain).collect();
                    self.table_row(&aligns, cells, at, None);
                }
            }
            Block::PageBreak => self.push(None, Content::Rule),
            Block::Image => self.push(None, Content::Picture),
        }
    }
}

fn plain(text: String) -> Inline {
    let run = Run {
        len: text.len(),
        style: Style::default(),
    };
    Inline {
        runs: if text.is_empty() {
            Vec::new()
        } else {
            vec![run]
        },
        text,
        ..Inline::default()
    }
}

fn inline(spans: Vec<Span>) -> Inline {
    let mut inline = Inline::default();
    for span in spans {
        inline.text.push_str(&span.text);
        inline.runs.push(Run {
            len: span.text.len(),
            style: Style {
                strong: span.bold,
                emph: span.italic,
                ..Style::default()
            },
        });
    }
    inline
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spans(text: &str) -> Vec<Span> {
        vec![Span {
            text: text.to_owned(),
            bold: false,
            italic: false,
        }]
    }

    fn cells(row: &[&str]) -> Vec<String> {
        row.iter().map(|&cell| cell.to_owned()).collect()
    }

    /// Each block of a Word document becomes a row, a table one for each of its rows; the pieces
    /// of text are numbered through them.
    #[test]
    fn a_word_document_becomes_rows() {
        let page = Page::of_word(Document {
            blocks: vec![
                Block::Heading {
                    level: 1,
                    spans: spans("Title"),
                },
                Block::Paragraph(Vec::new()),
                Block::ListItem {
                    depth: 2,
                    spans: spans("point"),
                },
                Block::Table(vec![cells(&["a", "b"]), cells(&["c"])]),
                Block::PageBreak,
                Block::Image,
                Block::Paragraph(spans("end")),
            ],
            truncated: false,
        });
        let pieces: Vec<usize> = page.rows.iter().map(|row| row.piece).collect();
        assert_eq!(pieces, [0, 1, 1, 2, 4, 5, 5, 5]);
        let tables: Vec<(usize, usize, bool, bool)> = page
            .rows
            .iter()
            .filter_map(|row| match &row.content {
                Content::Cells(cells) => {
                    Some((cells.cells.len(), cells.cols, cells.ends.0, cells.ends.1))
                }
                _ => None,
            })
            .collect();
        assert_eq!(tables, [(2, 2, true, false), (1, 2, false, true)]);
        // The rows of a table have no room between them.
        let gaps: Vec<bool> = page.rows.iter().map(|row| row.gap.is_some()).collect();
        assert_eq!(gaps, [false, true, true, true, false, true, true, true]);
    }

    /// A slide is one row: its title, if it has one, and its lines are its pieces.
    #[test]
    fn a_slide_is_a_row() {
        let page = Page::of_slides(vec![
            Slide {
                title: "Plan".to_owned(),
                lines: vec![(0, "one".to_owned()), (1, "two".to_owned())],
            },
            Slide::default(),
            Slide {
                title: String::new(),
                lines: vec![(0, "three".to_owned())],
            },
        ]);
        let pieces: Vec<(usize, usize)> = page
            .rows
            .iter()
            .map(|row| (row.piece, row.pieces()))
            .collect();
        assert_eq!(pieces, [(0, 3), (3, 0), (3, 1)]);
    }
}
