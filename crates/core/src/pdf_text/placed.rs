// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! Where a PDF page's text is, so a preview, which shows the page as a picture, can have it
//! selected (#2450).
//!
//! The walk that reads the text ([`super::Walker`]) hands each operator to a [`Placer`], which
//! follows the matrices, the spacing and the widths of the fonts besides. Characters that follow
//! each other on a line make a [`TextPiece`]. Text that doesn't run from left to right across the
//! page (turned, vertical, or placed backwards) is a piece too, selected as a whole.
//!
//! Without its own widths a font's characters are placed by those of the standard fonts, or as
//! half an em wide: the selection is then a little off, the text it copies isn't.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Instant, SystemTime};

use lopdf::content::Operation;
use lopdf::{Dictionary, Document, Object, ObjectId, Permissions};
use serde::{Deserialize, Serialize};

use super::{Face, Font, FontCache, PageText, TJ_SPACE, has_room, is_pdf, plain, read_page};

/// Characters placed on one page: no page has as many, but a form drawn over and over may.
const MAX_CHARS: usize = 1_000_000;
/// A gap wider than this (in ems) ends a piece: the next column of a table, say.
const PIECE_GAP: f32 = 2.0;
/// Characters whose baselines are further apart than this (in ems) are on different lines. A
/// superscript is on the line it stands over.
const LINE_SHIFT: f32 = 0.5;
/// Parents followed for what a page takes from them.
const MAX_PARENTS: usize = 64;

/// Characters in a row on a page, in fractions of the page as it is shown, from its top left.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TextPiece {
    /// What they say.
    pub text: String,
    /// Left, top, right and bottom.
    pub bounds: [f32; 4],
    /// Where each character starts, from left to right. Empty where they don't run that way: the
    /// piece is then selected whole.
    pub starts: Vec<f32>,
    /// It goes on on the line of the piece before.
    pub same_line: bool,
}

/// A PDF whose pages' text is asked for. The file isn't held open.
pub struct Pages {
    doc: Document,
    pages: Vec<ObjectId>,
}

impl Pages {
    /// Reads the PDF at `path`. `None` if it can't be read, needs a password, may not be copied
    /// from, or would take too much memory. Never on a cloud placeholder: that would download it.
    pub fn open(path: &Path) -> Option<Self> {
        debug_assert!(!crate::fs::is_ui_thread(), "a whole file is read");
        let size = std::fs::metadata(path).ok()?.len();
        if !has_room(size, crate::index::free_memory() as u64) {
            log::info!(
                "PDF text: no room to read {} ({size} bytes)",
                path.display()
            );
            return None;
        }
        let bytes = std::fs::read(path).ok()?;
        // A panic in the parser of an untrusted file costs that file's text only.
        std::panic::catch_unwind(|| Self::parse(&bytes)).ok()?
    }

    fn parse(bytes: &[u8]) -> Option<Self> {
        let doc = is_pdf(bytes).then(|| super::open(bytes))??;
        // Encrypted so that its text isn't copied: no viewer lets it be.
        let copyable =
            |state: &lopdf::EncryptionState| state.permissions().contains(Permissions::COPYABLE);
        if !doc.encryption_state.as_ref().is_none_or(copyable) {
            return None;
        }
        let pages = doc.get_pages().into_values().collect();
        Some(Self { doc, pages })
    }

    /// The text of page `page` (0-based) in the order it is written in the file, usually the one it
    /// is read in. Empty for a scan, and where it can't be read.
    pub fn text(&self, page: u32) -> Vec<TextPiece> {
        let read = || self.place(usize::try_from(page).ok()?);
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(read))
            .ok()
            .flatten()
            .unwrap_or_default()
    }

    fn place(&self, page: usize) -> Option<Vec<TextPiece>> {
        let page = *self.pages.get(page)?;
        let mut placer = Placer::new(&self.doc, page)?;
        let deadline = Instant::now() + crate::content::DOCUMENT_TIME;
        let mut stop = || Instant::now() >= deadline;
        let mut fonts = FontCache::default();
        // What was read up to a limit is still there to select.
        let read = read_page(&self.doc, page, &mut fonts, Some(&mut placer), &mut stop)?;
        if matches!(read, PageText::Stopped) {
            log::info!("PDF text: a page takes too long");
        }
        Some(placer.finish())
    }
}

/// Reads the text of one page after another, keeping the file parsed that was asked about last.
#[derive(Default)]
pub struct Reader(Option<(Stamp, Option<Pages>)>);

/// What tells a file from another, and from itself once it was written again.
#[derive(PartialEq)]
struct Stamp {
    path: PathBuf,
    size: u64,
    modified: Option<SystemTime>,
}

impl Reader {
    /// With no file kept.
    pub const fn new() -> Self {
        Self(None)
    }

    /// The text of page `page` (0-based) of the PDF at `path` ([`Pages::text`]); `None` where none
    /// can be had ([`Pages::open`]).
    pub fn text(&mut self, path: &Path, page: u32) -> Option<Vec<TextPiece>> {
        let meta = std::fs::metadata(path).ok()?;
        let stamp = Stamp {
            path: path.to_path_buf(),
            size: meta.len(),
            modified: meta.modified().ok(),
        };
        if self.0.as_ref().is_none_or(|(kept, _)| *kept != stamp) {
            // The one before goes first: there may not be room for both.
            self.0 = None;
            self.0 = Some((stamp, Pages::open(path)));
        }
        let (_, pages) = self.0.as_ref()?;
        Some(pages.as_ref()?.text(page))
    }

    /// Lets the file go.
    pub fn forget(&mut self) {
        self.0 = None;
    }
}

/// `[a b c d e f]`, as in the PDF specification: a point `(x, y)` goes to
/// `(a·x + c·y + e, b·x + d·y + f)`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Matrix([f32; 6]);

impl Matrix {
    const SAME: Self = Self([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);

    fn of(numbers: &[Object]) -> Option<Self> {
        let mut out = [0.0; 6];
        for (at, number) in out.iter_mut().zip(numbers.get(..6)?) {
            *at = number.as_float().ok()?;
        }
        Some(Self(out))
    }

    const fn moved(x: f32, y: f32) -> Self {
        Self([1.0, 0.0, 0.0, 1.0, x, y])
    }

    /// This one first, then `next`.
    fn then(self, next: Self) -> Self {
        let ([a, b, c, d, e, f], [na, nb, nc, nd, ne, nf]) = (self.0, next.0);
        Self([
            a.mul_add(na, b * nc),
            a.mul_add(nb, b * nd),
            c.mul_add(na, d * nc),
            c.mul_add(nb, d * nd),
            e.mul_add(na, f * nc) + ne,
            e.mul_add(nb, f * nd) + nf,
        ])
    }

    fn at(self, x: f32, y: f32) -> (f32, f32) {
        let [a, b, c, d, e, f] = self.0;
        (a.mul_add(x, c * y) + e, b.mul_add(x, d * y) + f)
    }
}

/// How a page's own coordinates become those of the page as shown, y down, and its size there.
fn page_space(doc: &Document, page: ObjectId) -> Option<(Matrix, (f32, f32))> {
    let rect = |key: &[u8]| {
        let numbers = inherited(doc, page, key)?.as_array().ok()?;
        let mut edges = [0.0; 4];
        for (at, number) in edges.iter_mut().zip(numbers.get(..4)?) {
            *at = doc.dereference(number).ok()?.1.as_float().ok()?;
        }
        let [x0, y0, x1, y1] = edges;
        Some([x0.min(x1), y0.min(y1), x0.max(x1), y0.max(y1)])
    };
    // Letter, where the file doesn't say.
    let media = rect(b"MediaBox").unwrap_or([0.0, 0.0, 612.0, 792.0]);
    let shown = rect(b"CropBox").map_or(media, |crop| {
        [
            crop[0].max(media[0]),
            crop[1].max(media[1]),
            crop[2].min(media[2]),
            crop[3].min(media[3]),
        ]
    });
    let [x0, y0, x1, y1] = shown;
    let (w, h) = (x1 - x0, y1 - y0);
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let turned = inherited(doc, page, b"Rotate").and_then(|o| o.as_i64().ok());
    Some(match turned.unwrap_or(0).rem_euclid(360) {
        90 => (Matrix([0.0, 1.0, 1.0, 0.0, -y0, -x0]), (h, w)),
        180 => (Matrix([-1.0, 0.0, 0.0, 1.0, x1, -y0]), (w, h)),
        270 => (Matrix([0.0, -1.0, -1.0, 0.0, y1, x1]), (h, w)),
        _ => (Matrix([1.0, 0.0, 0.0, -1.0, -x0, y1]), (w, h)),
    })
}

/// What `key` is for a page: its own, or that of the nearest parent with one.
fn inherited<'a>(doc: &'a Document, page: ObjectId, key: &[u8]) -> Option<&'a Object> {
    let mut at = doc.get_dictionary(page).ok()?;
    for _ in 0..MAX_PARENTS {
        if let Ok(value) = at.get_deref(key, doc) {
            return Some(value);
        }
        at = at
            .get_deref(b"Parent", doc)
            .and_then(Object::as_dict)
            .ok()?;
    }
    None
}

/// What `q` keeps and `Q` brings back.
#[derive(Clone)]
struct Graphics<'a> {
    /// To the page as shown.
    page: Matrix,
    face: Option<Rc<Face<'a>>>,
    size: f32,
    /// Added after each character, and after each space besides.
    spacing: (f32, f32),
    /// Across: 1 unless the text is stretched.
    stretch: f32,
    leading: f32,
    rise: f32,
}

/// Follows where text is set ([`Self::step`]), and makes pieces of it.
pub(super) struct Placer<'a> {
    now: Graphics<'a>,
    kept: Vec<Graphics<'a>>,
    /// The text matrix, and the one its line started with.
    text: Matrix,
    line: Matrix,
    /// The page as shown.
    size: (f32, f32),
    current: Option<Run>,
    pieces: Vec<TextPiece>,
    chars: usize,
}

/// What [`Placer::enter_form`] left, to come back to.
pub(super) struct Outside<'a> {
    now: Graphics<'a>,
    kept: Vec<Graphics<'a>>,
    text: Matrix,
    line: Matrix,
}

impl<'a> Placer<'a> {
    /// `None` for a page with no area.
    fn new(doc: &Document, page: ObjectId) -> Option<Self> {
        let (page, size) = page_space(doc, page)?;
        Some(Self {
            now: Graphics {
                page,
                face: None,
                size: 0.0,
                spacing: (0.0, 0.0),
                stretch: 1.0,
                leading: 0.0,
                rise: 0.0,
            },
            kept: Vec::new(),
            text: Matrix::SAME,
            line: Matrix::SAME,
            size,
            current: None,
            pieces: Vec::new(),
            chars: 0,
        })
    }

    /// More was placed than any page holds.
    pub(super) const fn full(&self) -> bool {
        self.chars >= MAX_CHARS
    }

    /// Follows one operator. `font` finds a font by its name.
    pub(super) fn step(
        &mut self,
        doc: &Document,
        op: &Operation,
        font: &dyn Fn(&[u8]) -> Option<Rc<Face<'a>>>,
    ) {
        let number = |i: usize| op.operands.get(i).and_then(|o| o.as_float().ok());
        let first = || number(0).unwrap_or(0.0);
        match op.operator.as_str() {
            "q" => self.kept.push(self.now.clone()),
            "Q" => {
                if let Some(kept) = self.kept.pop() {
                    self.now = kept;
                }
            }
            "cm" => {
                if let Some(matrix) = Matrix::of(&op.operands) {
                    self.now.page = matrix.then(self.now.page);
                }
            }
            "BT" => self.start_line(Matrix::SAME),
            "Tf" => {
                let name = op.operands.first().and_then(|o| o.as_name().ok());
                self.now.face = name.and_then(font);
                self.now.size = number(1).unwrap_or(self.now.size);
            }
            "Tc" => self.now.spacing.0 = first(),
            "Tw" => self.now.spacing.1 = first(),
            "Tz" => self.now.stretch = number(0).map_or(1.0, |percent| percent / 100.0),
            "TL" => self.now.leading = first(),
            "Ts" => self.now.rise = first(),
            "Td" => self.next_line(first(), number(1).unwrap_or(0.0)),
            "TD" => {
                let down = number(1).unwrap_or(0.0);
                self.now.leading = -down;
                self.next_line(first(), down);
            }
            "Tm" => {
                if let Some(matrix) = Matrix::of(&op.operands) {
                    self.start_line(matrix);
                }
            }
            "T*" => self.next_line(0.0, -self.now.leading),
            "Tj" => self.show(doc, &op.operands),
            "'" => {
                self.next_line(0.0, -self.now.leading);
                self.show(doc, &op.operands);
            }
            "\"" => {
                self.now.spacing = (number(1).unwrap_or(0.0), first());
                self.next_line(0.0, -self.now.leading);
                self.show(doc, op.operands.get(2..).unwrap_or_default());
            }
            "TJ" => {
                if let Some(Ok(items)) = op.operands.first().map(Object::as_array) {
                    self.show(doc, items);
                }
            }
            _ => {}
        }
    }

    /// A form's content follows: it has a matrix of its own, and starts with what is set here.
    pub(super) fn enter_form(&mut self, doc: &Document, form: &Dictionary) -> Outside<'a> {
        let outside = Outside {
            now: self.now.clone(),
            kept: std::mem::take(&mut self.kept),
            text: self.text,
            line: self.line,
        };
        let matrix = form.get_deref(b"Matrix", doc).and_then(Object::as_array);
        if let Some(matrix) = matrix.ok().and_then(|numbers| Matrix::of(numbers)) {
            self.now.page = matrix.then(self.now.page);
        }
        outside
    }

    pub(super) fn leave_form(&mut self, outside: Outside<'a>) {
        self.now = outside.now;
        self.kept = outside.kept;
        self.text = outside.text;
        self.line = outside.line;
    }

    const fn start_line(&mut self, at: Matrix) {
        self.line = at;
        self.text = at;
    }

    fn next_line(&mut self, x: f32, y: f32) {
        self.start_line(Matrix::moved(x, y).then(self.line));
    }

    /// Moves on along the text: across the page, or down it.
    fn advance(&mut self, by: f32, vertical: bool) {
        let step = if vertical {
            Matrix::moved(0.0, by)
        } else {
            Matrix::moved(by * self.now.stretch, 0.0)
        };
        self.text = step.then(self.text);
    }

    /// Places the strings among `items`, moved apart by the numbers between them.
    fn show(&mut self, doc: &Document, items: &[Object]) {
        let face = self.now.face.clone();
        let metrics = face
            .as_ref()
            .map(|face| face.widths.get_or_init(|| Widths::of(doc, face.dict)));
        let vertical = metrics.is_some_and(|m| m.vertical);
        let mut text = String::new();
        for item in items {
            let Object::String(bytes, _) = item else {
                if let Ok(gap) = item.as_float() {
                    self.advance(-gap / 1000.0 * self.now.size, vertical);
                }
                continue;
            };
            let mut rest = bytes.as_slice();
            while !rest.is_empty() && !self.full() {
                let length = match (&face, metrics) {
                    (Some(face), Some(metrics)) => face.reads.code_length(metrics, rest),
                    _ => 1,
                };
                let (one, after) = rest.split_at(length.clamp(1, rest.len()));
                rest = after;
                text.clear();
                match &face {
                    Some(face) => face.reads.decode(one, &mut text),
                    None => text.extend(one.iter().map(|b| plain(*b))),
                }
                // What a code without a meaning says is no use to anyone who copies it.
                text.retain(|c| c != char::REPLACEMENT_CHARACTER);
                let width = metrics.map_or(Widths::UNKNOWN, |m| m.width(super::code(one)));
                self.glyph(&text, width, metrics);
                let space = if one == b" " { self.now.spacing.1 } else { 0.0 };
                let by = if vertical { -1.0 } else { width };
                let by = by.mul_add(self.now.size, self.now.spacing.0) + space;
                self.advance(by, vertical);
            }
        }
    }

    /// Adds the character (or the few that one glyph stands for) `text`, `width` ems wide, to the
    /// line it is on.
    fn glyph(&mut self, text: &str, width: f32, metrics: Option<&Widths>) {
        self.chars += 1;
        if text.is_empty() {
            return;
        }
        let Graphics { size, stretch, .. } = self.now;
        let glyph = Matrix([size * stretch, 0.0, 0.0, size, 0.0, self.now.rise])
            .then(self.text)
            .then(self.now.page);
        let vertical = metrics.is_some_and(|m| m.vertical);
        let (above, below) = metrics.map_or(Widths::USUAL_HEIGHT, |m| m.height);
        // Text down the page hangs from the middle of its top edge.
        let ((left, right), (top, bottom), end) = if vertical {
            ((-width / 2.0, width / 2.0), (0.0, -1.0), (0.0, -1.0))
        } else {
            ((0.0, width), (above, below), (width, 0.0))
        };
        let corners = [(left, top), (right, top), (left, bottom), (right, bottom)]
            .map(|(x, y)| glyph.at(x, y));
        let [a, b, c, d, ..] = glyph.0;
        // Left to right, upright (slanted too), y counting down.
        let plain = !vertical && a > 0.0 && d < 0.0 && b.abs() < a * LEVEL;
        let glyph = Glyph {
            text,
            start: glyph.at(0.0, 0.0),
            end: glyph.at(end.0, end.1),
            em: c.hypot(d),
            plain,
            area: corners.into_iter().fold(NOWHERE, |[l, t, r, b], (x, y)| {
                [l.min(x), t.min(y), r.max(x), b.max(y)]
            }),
        };
        // Neither a number nor a size: nothing that could be shown.
        let finite = glyph.area.iter().all(|edge| edge.is_finite());
        if !finite || glyph.em <= 0.0 {
            return;
        }
        match self
            .current
            .as_mut()
            .map_or(Follows::Apart, |run| run.add(&glyph))
        {
            Follows::Joined => {}
            Follows::Apart => self.start_run(&glyph, false),
            Follows::SameLine => self.start_run(&glyph, true),
        }
    }

    fn start_run(&mut self, glyph: &Glyph<'_>, same_line: bool) {
        let run = Run::new(glyph, same_line);
        if let Some(done) = self.current.replace(run) {
            self.keep(done);
        }
    }

    /// Makes a piece of a finished run, unless there is nothing to see of it.
    fn keep(&mut self, mut run: Run) {
        let words = run.text.trim_end();
        let count = words.chars().count();
        run.text.truncate(words.len());
        if run.text.is_empty() {
            return;
        }
        if run.plain {
            // The spaces at the end went.
            if let Some(end) = run.edges.get(count) {
                run.area[2] = *end;
            }
            run.edges.truncate(count);
        } else {
            run.edges.clear();
        }
        let (w, h) = self.size;
        let [left, top, right, bottom] = run.area;
        if right <= 0.0 || bottom <= 0.0 || left >= w || top >= h {
            return;
        }
        // As finely as a screen shows it: the numbers go to another process as text.
        let part = |at: f32, whole: f32| ((at / whole).clamp(0.0, 1.0) * 1e5).round() / 1e5;
        let bounds = [part(left, w), part(top, h), part(right, w), part(bottom, h)];
        // Some programs write a line twice, a little apart, to make it bold.
        let near = |piece: &TextPiece| {
            let (across, down) = (run.em / w * LINE_SHIFT, run.em / h * LINE_SHIFT);
            (piece.bounds[0] - bounds[0]).abs() < across
                && (piece.bounds[1] - bounds[1]).abs() < down
        };
        if self
            .pieces
            .last()
            .is_some_and(|last| last.text == run.text && near(last))
        {
            return;
        }
        self.pieces.push(TextPiece {
            text: run.text,
            bounds,
            starts: run.edges.iter().map(|x| part(*x, w)).collect(),
            same_line: run.same_line && !self.pieces.is_empty(),
        });
    }

    fn finish(mut self) -> Vec<TextPiece> {
        if let Some(run) = self.current.take() {
            self.keep(run);
        }
        self.pieces
    }
}

/// How far a line may climb for its length and still count as level.
const LEVEL: f32 = 0.02;
/// Left, top, right and bottom before any point is in it.
const NOWHERE: [f32; 4] = [
    f32::INFINITY,
    f32::INFINITY,
    f32::NEG_INFINITY,
    f32::NEG_INFINITY,
];

/// One glyph on the page as shown.
struct Glyph<'t> {
    text: &'t str,
    /// On the baseline, where it starts and where the next one would.
    start: (f32, f32),
    end: (f32, f32),
    em: f32,
    /// It runs from left to right.
    plain: bool,
    area: [f32; 4],
}

/// How a glyph goes with the ones before it.
enum Follows {
    Joined,
    /// Further along on the same line.
    SameLine,
    Apart,
}

/// Glyphs that follow each other.
struct Run {
    text: String,
    /// Where each character starts, and where the last one ends.
    edges: Vec<f32>,
    area: [f32; 4],
    /// The last glyph's.
    start: (f32, f32),
    end: (f32, f32),
    em: f32,
    /// All of it runs from left to right.
    plain: bool,
    same_line: bool,
    /// The last glyph, and how many bytes of `text` it is.
    last: usize,
}

impl Run {
    fn new(glyph: &Glyph<'_>, same_line: bool) -> Self {
        let mut run = Self {
            text: String::new(),
            edges: vec![glyph.start.0],
            area: glyph.area,
            start: glyph.start,
            end: glyph.start,
            em: glyph.em,
            plain: glyph.plain,
            same_line,
            last: 0,
        };
        run.push(glyph);
        run
    }

    /// Adds `glyph` if it follows, forwards or (as Arabic and Hebrew may be written) backwards.
    fn add(&mut self, glyph: &Glyph<'_>) -> Follows {
        let along = |p: (f32, f32)| (p.0 - self.end.0, p.1 - self.end.1);
        let way = {
            let (x, y) = (glyph.end.0 - glyph.start.0, glyph.end.1 - glyph.start.1);
            let length = x.hypot(y);
            if length > 0.0 {
                (x / length, y / length)
            } else {
                (1.0, 0.0)
            }
        };
        let forward = |(x, y): (f32, f32)| x.mul_add(way.0, y * way.1);
        let aside = |(x, y): (f32, f32)| x.mul_add(way.1, -(y * way.0)).abs();
        let em = self.em.max(glyph.em);
        let from_end = along(glyph.start);
        if self.plain != glyph.plain && !self.backwards() || aside(from_end) > em * LINE_SHIFT {
            return Follows::Apart;
        }
        // Drawn once more in the same place, to make it bold.
        let again = (glyph.start.0 - self.start.0, glyph.start.1 - self.start.1);
        let width = forward((glyph.end.0 - glyph.start.0, glyph.end.1 - glyph.start.1));
        if self.text.ends_with(glyph.text)
            && self.last == glyph.text.len()
            && forward(again).abs() < width * LINE_SHIFT
        {
            return Follows::Joined;
        }
        let gap = forward(from_end) / em;
        // From the end of this one to the start of the last.
        let behind = forward((self.start.0 - glyph.end.0, self.start.1 - glyph.end.1)) / em;
        let near = |gap: f32| (-LINE_SHIFT..PIECE_GAP).contains(&gap);
        let backwards = !near(gap) && near(behind);
        if !near(gap) && !backwards {
            return if gap > 0.0 {
                Follows::SameLine
            } else {
                Follows::Apart
            };
        }
        let gap = if backwards { behind } else { gap };
        self.plain &= !backwards;
        if gap > TJ_SPACE / 1000.0
            && !self.text.ends_with(char::is_whitespace)
            && !glyph.text.starts_with(char::is_whitespace)
        {
            self.text.push(' ');
            self.edges.push(glyph.start.0.max(self.end.0));
        }
        self.push(glyph);
        Follows::Joined
    }

    /// It runs from right to left.
    fn backwards(&self) -> bool {
        !self.plain && self.end.0 > self.start.0
    }

    fn push(&mut self, glyph: &Glyph<'_>) {
        // Characters may be set over the end of the one before: the next starts where they meet.
        let least = self.edges.iter().rev().nth(1).copied();
        let from = least.map_or(glyph.start.0, |least| glyph.start.0.max(least));
        if let Some(last) = self.edges.last_mut() {
            *last = from;
        }
        // One glyph that says more than one character, as "ffi": they share its width.
        let count = glyph.text.chars().count();
        let to = glyph.end.0.max(from);
        for n in 1..=count {
            #[expect(
                clippy::cast_precision_loss,
                reason = "a few characters: far below what f32 holds"
            )]
            let part = n as f32 / count as f32;
            self.edges.push((to - from).mul_add(part, from));
        }
        self.text.push_str(glyph.text);
        self.last = glyph.text.len();
        let [l, t, r, b] = glyph.area;
        self.area = [
            self.area[0].min(l),
            self.area[1].min(t),
            self.area[2].max(r),
            self.area[3].max(b),
        ];
        self.start = glyph.start;
        self.end = glyph.end;
        self.em = self.em.max(glyph.em);
    }
}

/// How a font's codes are told apart.
#[derive(Clone, Copy)]
enum Codes {
    /// One byte each.
    One,
    /// Two bytes each.
    Two,
    /// One byte for ASCII, else two; Shift JIS has more single bytes.
    Mixed { shift_jis: bool },
}

impl Codes {
    fn length(self, bytes: &[u8]) -> usize {
        let first = bytes.first().copied().unwrap_or(0);
        match self {
            Self::One => 1,
            Self::Two => 2,
            Self::Mixed { shift_jis } => {
                let single = first < 0x80 || (shift_jis && (0xA0..0xE0).contains(&first));
                if single { 1 } else { 2 }
            }
        }
    }
}

impl Font<'_> {
    /// How many of `bytes` the first code is.
    fn code_length(&self, metrics: &Widths, bytes: &[u8]) -> usize {
        match self {
            Font::Codes { unicode, .. } if !unicode.spaces.is_empty() => unicode.length(bytes),
            Font::Bytes(_) | Font::Codes { .. } | Font::Encoded(_) => metrics.codes.length(bytes),
        }
    }
}

/// How wide and how high a font's characters are, in ems.
pub(super) struct Widths {
    codes: Codes,
    /// First and last code of a range, and the width of each in it; by the first.
    ranges: Vec<(u32, u32, f32)>,
    /// Of a code in none of them.
    other: f32,
    /// Of a standard font that has no widths in the file.
    standard: Option<&'static [u16; 95]>,
    /// Above and below the baseline.
    height: (f32, f32),
    /// Set down the page.
    vertical: bool,
}

impl Widths {
    const UNKNOWN: f32 = 0.5;
    const USUAL_HEIGHT: (f32, f32) = (0.8, -0.2);

    fn of(doc: &Document, font: &Dictionary) -> Self {
        let name = |dict: &Dictionary, key: &[u8]| {
            let name = dict.get_deref(key, doc).and_then(Object::as_name);
            name.map_or_default(|n| String::from_utf8_lossy(n).into_owned())
        };
        if name(font, b"Subtype") == "Type0" {
            return Self::composite(doc, font, &name(font, b"Encoding"));
        }
        let type3 = name(font, b"Subtype") == "Type3";
        // Its widths are in the units its glyphs are drawn in.
        let scale = if type3 {
            let matrix = font
                .get_deref(b"FontMatrix", doc)
                .and_then(Object::as_array);
            let matrix = matrix.ok().and_then(|numbers| Matrix::of(numbers));
            matrix.map_or(0.001, |m| m.0[0])
        } else {
            0.001
        };
        let descriptor = dict_in(doc, font, b"FontDescriptor");
        let first = font.get_deref(b"FirstChar", doc).and_then(Object::as_i64);
        let mut code = first.ok().and_then(|n| u32::try_from(n).ok()).unwrap_or(0);
        let mut ranges = Vec::new();
        if let Ok(widths) = font.get_deref(b"Widths", doc).and_then(Object::as_array) {
            for width in widths {
                if let Some(width) = number(doc, width) {
                    ranges.push((code, code, width * scale));
                }
                code = code.saturating_add(1);
            }
        }
        let base = name(font, b"BaseFont");
        let missing = descriptor.and_then(|d| number(doc, d.get(b"MissingWidth").ok()?));
        let standard = ranges.is_empty().then(|| standard_widths(&base)).flatten();
        let fixed = ranges.is_empty() && base.contains("Courier");
        Self {
            codes: Codes::One,
            other: if fixed {
                0.6
            } else {
                missing.map_or(Self::UNKNOWN, |w| w * scale)
            },
            ranges,
            standard,
            height: height(doc, descriptor),
            vertical: false,
        }
    }

    /// A Type0 font: its characters are those of the font under it.
    fn composite(doc: &Document, font: &Dictionary, encoding: &str) -> Self {
        let under = font
            .get_deref(b"DescendantFonts", doc)
            .and_then(Object::as_array)
            .ok()
            .and_then(|fonts| doc.dereference(fonts.first()?).ok()?.1.as_dict().ok());
        let mut ranges = Vec::new();
        let own = under.and_then(|f| f.get_deref(b"W", doc).and_then(Object::as_array).ok());
        let mut items = own.into_iter().flatten();
        // `first [w w …]`, or `first last w`.
        while let Some(first) = items.next().and_then(|n| number(doc, n)).and_then(whole) {
            let Some(next) = items.next().and_then(|o| doc.dereference(o).ok()) else {
                break;
            };
            if let Ok(widths) = next.1.as_array() {
                for (code, width) in (first..).zip(widths) {
                    ranges.extend(number(doc, width).map(|w| (code, code, w / 1000.0)));
                }
            } else {
                let last = next.1.as_float().ok().and_then(whole);
                let width = items.next().and_then(|n| number(doc, n));
                let (Some(last), Some(width)) = (last, width) else {
                    break;
                };
                ranges.push((first, last, width / 1000.0));
            }
        }
        ranges.sort_by_key(|range| range.0);
        // A named encoding other than Identity turns codes into characters of the font by a table
        // that isn't in the file: the widths can't be looked up then.
        let two = ["Identity", "UCS2", "UTF16"]
            .iter()
            .any(|n| encoding.contains(n));
        let codes = if two || encoding.is_empty() || matches!(encoding, "H" | "V") {
            Codes::Two
        } else {
            Codes::Mixed {
                shift_jis: encoding.contains("RKSJ"),
            }
        };
        if !encoding.is_empty() && !encoding.starts_with("Identity") {
            ranges.clear();
        }
        let usual = under.and_then(|f| number(doc, f.get(b"DW").ok()?));
        let descriptor = under.and_then(|f| dict_in(doc, f, b"FontDescriptor"));
        Self {
            codes,
            ranges,
            other: usual.map_or(1.0, |w| w / 1000.0),
            standard: None,
            height: height(doc, descriptor),
            vertical: encoding.ends_with("-V") || encoding == "V",
        }
    }

    fn width(&self, code: u32) -> f32 {
        if let Some(standard) = self.standard {
            let at = code.checked_sub(32).and_then(|n| usize::try_from(n).ok());
            let known = at.and_then(|n| standard.get(n));
            return known.map_or(self.other, |w| f32::from(*w) / 1000.0);
        }
        let after = self.ranges.partition_point(|range| range.0 <= code);
        let range = after.checked_sub(1).and_then(|ix| self.ranges.get(ix));
        match range {
            Some((_, last, width)) if code <= *last => *width,
            _ if matches!(self.codes, Codes::Mixed { .. }) && code < 0x80 => Self::UNKNOWN,
            _ => self.other,
        }
    }
}

fn dict_in<'a>(doc: &'a Document, dict: &'a Dictionary, key: &[u8]) -> Option<&'a Dictionary> {
    dict.get_deref(key, doc).and_then(Object::as_dict).ok()
}

fn number(doc: &Document, object: &Object) -> Option<f32> {
    doc.dereference(object).ok()?.1.as_float().ok()
}

/// The code a number in a list of widths is.
fn whole(number: f32) -> Option<u32> {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "in range: checked before"
    )]
    (0.0..=65_535.0).contains(&number).then_some(number as u32)
}

/// Above and below the baseline, as the font says where that makes sense: some say 0.
fn height(doc: &Document, descriptor: Option<&Dictionary>) -> (f32, f32) {
    let of = |key: &[u8]| Some(number(doc, descriptor?.get(key).ok()?)? / 1000.0);
    let (above, below) = Widths::USUAL_HEIGHT;
    match (of(b"Ascent"), of(b"Descent")) {
        (Some(a), Some(d)) if d <= 0.0 && (above..=above - below * 2.0).contains(&(a - d)) => {
            (a, d)
        }
        _ => (above, below),
    }
}

/// The widths of the characters from the space to `~` in the standard font `name` is, or is like.
fn standard_widths(name: &str) -> Option<&'static [u16; 95]> {
    // The bold ones are a little wider, which is near enough.
    if name.contains("Helvetica") || name.contains("Arial") {
        Some(&HELVETICA)
    } else if name.contains("Times") {
        Some(&TIMES)
    } else {
        None
    }
}

#[rustfmt::skip]
const HELVETICA: [u16; 95] = [
    278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278,
    556, 556, 556, 556, 556, 556, 556, 556, 556, 556, 278, 278, 584, 584, 584, 556,
    1015, 667, 667, 722, 722, 667, 611, 778, 722, 278, 500, 667, 556, 833, 722, 778,
    667, 778, 722, 667, 611, 722, 667, 944, 667, 667, 611, 278, 278, 278, 469, 556,
    333, 556, 556, 500, 556, 556, 278, 556, 556, 222, 222, 500, 222, 833, 556, 556,
    556, 556, 333, 500, 278, 556, 500, 722, 500, 500, 500, 334, 260, 334, 584,
];

#[rustfmt::skip]
const TIMES: [u16; 95] = [
    250, 333, 408, 500, 500, 833, 778, 180, 333, 333, 500, 564, 250, 333, 250, 278,
    500, 500, 500, 500, 500, 500, 500, 500, 500, 500, 278, 278, 564, 564, 564, 444,
    921, 722, 667, 667, 722, 611, 556, 722, 722, 333, 389, 722, 611, 889, 722, 722,
    556, 722, 667, 556, 611, 722, 722, 944, 722, 722, 611, 333, 278, 333, 469, 500,
    333, 444, 500, 444, 500, 444, 333, 500, 500, 278, 278, 500, 278, 778, 500, 500,
    500, 500, 333, 389, 278, 500, 500, 722, 500, 500, 444, 480, 200, 480, 541,
];

#[cfg(test)]
mod tests {
    use lopdf::{Stream, dictionary};

    use super::super::fixtures;
    use super::*;

    /// A page of 1000 × 1000 with `content`, whose font F1 has characters half an em wide (the
    /// space a quarter) and F2 sets text down the page; `page` is added to the page itself.
    fn placed(content: &str, page: &[(&str, Object)]) -> Vec<TextPiece> {
        let mut doc = Document::with_version("1.7");
        let widths: Vec<Object> = (32..127)
            .map(|code| if code == 32 { 250.into() } else { 500.into() })
            .collect();
        let f1 = doc.add_object(dictionary! {
            "Type" => "Font", "Subtype" => "TrueType", "BaseFont" => "Any",
            "Encoding" => "WinAnsiEncoding", "FirstChar" => 32, "Widths" => widths,
        });
        let under = doc.add_object(dictionary! {
            "Type" => "Font", "Subtype" => "CIDFontType2", "BaseFont" => "Any",
            "W" => vec![5.into(), vec![600.into(), 700.into()].into(), 9.into(), 20.into(), 300.into()],
        });
        let says = b"1 beginbfrange <0001> <00FF> <4E00> endbfrange".to_vec();
        let says = doc.add_object(Stream::new(dictionary! {}, says));
        let f2 = doc.add_object(dictionary! {
            "Type" => "Font", "Subtype" => "Type0", "BaseFont" => "Any", "Encoding" => "Identity-V",
            "DescendantFonts" => vec![under.into()], "ToUnicode" => says,
        });
        let f3 = doc.add_object(dictionary! {
            "Type" => "Font", "Subtype" => "Type0", "BaseFont" => "Any", "Encoding" => "Identity-H",
            "DescendantFonts" => vec![under.into()], "ToUnicode" => says,
        });
        let form = doc.add_object(Stream::new(
            dictionary! {
                "Type" => "XObject", "Subtype" => "Form", "BBox" => vec![0.into(), 0.into(), 9.into(), 9.into()],
                "Matrix" => vec![1.into(), 0.into(), 0.into(), 1.into(), 100.into(), 200.into()],
            },
            b"BT /F1 100 Tf (in) Tj ET".to_vec(),
        ));
        let content = doc.add_object(Stream::new(dictionary! {}, content.as_bytes().to_vec()));
        let pages = doc.new_object_id();
        let mut own = dictionary! {
            "Type" => "Page", "Parent" => pages, "Contents" => content,
            "Resources" => dictionary! {
                "Font" => dictionary! { "F1" => f1, "F2" => f2, "F3" => f3 },
                "XObject" => dictionary! { "X1" => form },
            },
        };
        for (key, value) in page {
            own.set(*key, value.clone());
        }
        let own = doc.add_object(own);
        doc.set_object(
            pages,
            dictionary! {
                "Type" => "Pages", "Kids" => vec![own.into()], "Count" => 1,
                "MediaBox" => vec![0.into(), 0.into(), 1000.into(), 1000.into()],
            },
        );
        let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages });
        doc.trailer.set("Root", catalog);
        let mut bytes = Vec::new();
        doc.save_to(&mut bytes).unwrap();
        Pages::parse(&bytes).unwrap().text(0)
    }

    /// Text and the thousandths of the page its box and its characters are at.
    fn told(pieces: &[TextPiece]) -> Vec<(String, [i32; 4], Vec<i32>)> {
        #[expect(clippy::cast_possible_truncation, reason = "0 to 1000")]
        let mil = |part: f32| (part * 1000.0).round() as i32;
        let tell = |p: &TextPiece| {
            let starts = p.starts.iter().map(|x| mil(*x)).collect();
            (p.text.clone(), p.bounds.map(mil), starts)
        };
        pieces.iter().map(tell).collect()
    }

    fn one(text: &str, bounds: [i32; 4], starts: &[i32]) -> Vec<(String, [i32; 4], Vec<i32>)> {
        vec![(text.to_owned(), bounds, starts.to_vec())]
    }

    #[test]
    fn characters_are_where_the_font_puts_them() {
        let got = placed("BT /F1 100 Tf 100 500 Td (a bc) Tj ET", &[]);
        let at = [100, 420, 275, 520];
        assert_eq!(told(&got), one("a bc", at, &[100, 150, 175, 225]));
        // Spacing, stretching and rise, under a matrix that makes it twice as large.
        let got = placed(
            "q 2 0 0 2 0 0 cm BT /F1 50 Tf 10 Tc 5 Tw 50 Tz 5 Ts 50 250 Td (a b) Tj ET Q",
            &[],
        );
        // An em is 100 high and 50 wide; 20 (and 10 after the space) are halved as well.
        let at = [100, 410, 188, 510];
        assert_eq!(told(&got), one("a b", at, &[100, 135, 163]));
    }

    #[test]
    fn a_page_turned_or_cropped_is_as_it_is_shown() {
        let content = "BT /F1 100 Tf 100 500 Td (ab) Tj ET";
        let crop: Vec<Object> = [100, 400, 300, 600].map(Into::into).to_vec();
        let got = placed(content, &[("CropBox", crop.into())]);
        assert_eq!(told(&got), one("ab", [0, 100, 500, 600], &[0, 250]));
        // Turned a quarter, upright text is on its side: the line is one.
        let got = placed(content, &[("Rotate", 90.into())]);
        assert_eq!(told(&got), one("ab", [480, 100, 580, 200], &[]));
        // Written on its side for a page that is turned: upright as shown.
        let turned = "BT /F1 100 Tf 0 1 -1 0 500 100 Tm (ab) Tj ET";
        let got = placed(turned, &[("Rotate", 90.into())]);
        assert_eq!(told(&got), one("ab", [100, 420, 200, 520], &[100, 150]));
        let got = placed(content, &[("Rotate", 180.into())]);
        assert_eq!(told(&got), one("ab", [800, 480, 900, 580], &[]));
        let got = placed(content, &[("Rotate", (-90).into())]);
        assert_eq!(told(&got), one("ab", [420, 800, 520, 900], &[]));
    }

    /// Words set apart only by where they are get a space; what is far along the line is a piece of
    /// its own that says so; another line is another piece.
    #[test]
    fn gaps_make_words_and_pieces() {
        let got = placed(
            "BT /F1 100 Tf 0 500 Td [(ab) -300 (c) -50 (d)] TJ 600 0 Td (far) Tj -600 -120 Td (next) Tj ET",
            &[],
        );
        let texts: Vec<_> = got.iter().map(|p| (p.text.as_str(), p.same_line)).collect();
        assert_eq!(texts, [("ab cd", false), ("far", true), ("next", false)]);
        let starts = told(&got)[0].2.clone();
        assert_eq!(starts, [0, 50, 100, 130, 185]);
    }

    /// A line written twice to make it bold is there once, by the line or by the character.
    #[test]
    fn text_drawn_twice_is_there_once() {
        let line = "BT /F1 100 Tf 100 500 Td (ab) Tj ET BT /F1 100 Tf 102 500 Td (ab) Tj ET";
        assert_eq!(told(&placed(line, &[])).len(), 1);
        let each =
            "BT /F1 100 Tf 100 500 Td (a) Tj -48 0 Td 48 0 Td 2 0 Td (a) Tj 48 0 Td (b) Tj ET";
        let got = placed(each, &[]);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].text, "ab");
        // Two of the same beside each other stay two.
        let got = placed("BT /F1 100 Tf 100 500 Td (ll) Tj ET", &[]);
        assert_eq!(got[0].text, "ll");
    }

    #[test]
    fn vertical_and_backward_text_is_one_piece() {
        let got = placed("BT /F2 100 Tf 500 900 Td <000100020003> Tj ET", &[]);
        assert_eq!(told(&got), one("一丁丂", [450, 100, 550, 400], &[]));
        let backwards = "BT /F1 100 Tf 500 500 Td (a) Tj ET BT /F1 100 Tf 450 500 Td (b) Tj ET \
                         BT /F1 100 Tf 370 500 Td (c) Tj ET";
        let got = placed(backwards, &[]);
        assert_eq!(told(&got), one("ab c", [370, 420, 550, 520], &[]));
    }

    #[test]
    fn composite_fonts_and_forms_are_placed() {
        // Codes 5 and 6 have widths of their own, 9 to 20 one for all, others the usual em.
        let got = placed(
            "BT /F3 100 Tf 0 500 Td <0005000600090001> Tj <0001> Tj ET",
            &[],
        );
        assert_eq!(told(&got)[0].2, [0, 60, 130, 160, 260]);
        let got = placed("q 1 0 0 1 50 0 cm /X1 Do Q BT /F1 100 Tf (out) Tj ET", &[]);
        let at: Vec<_> = told(&got)
            .into_iter()
            .map(|p| (p.0, p.1[0], p.1[3]))
            .collect();
        assert_eq!(
            at,
            [("in".to_owned(), 150, 820), ("out".to_owned(), 0, 1000)]
        );
    }

    /// The fixture's Helvetica has no widths in the file: the standard ones are known.
    #[test]
    fn standard_fonts_have_their_widths() {
        let pages = Pages::parse(&fixtures::pdf(&[&["Wi 中文"], &["two"]], true)).unwrap();
        let got = pages.text(0);
        assert_eq!(got[0].text, "Wi 中文");
        let x = |at: f32| (72.0 + 12.0 * at) / 612.0;
        for (start, at) in got[0].starts.iter().zip([0.0, 0.944, 1.166, 1.444, 2.444]) {
            assert!((start - x(at)).abs() < 1e-4, "{start} is not {}", x(at));
        }
        assert_eq!(pages.text(1)[0].text, "two");
        assert_eq!(pages.text(2), [], "past the end");
    }

    #[test]
    fn nothing_is_told_of_what_cant_be_read_or_seen() {
        assert!(Pages::parse(b"no pdf").is_none());
        assert!(Pages::parse(&fixtures::protected_pdf(&[&["secret"]])).is_none());
        let outside = "BT /F1 100 Tf 2000 500 Td (out) Tj ET BT /F1 100 Tf 0 500 Td (   ) Tj ET";
        assert_eq!(placed(outside, &[]), []);
        assert_eq!(placed("BT /F1 0 Tf (none) Tj ET", &[]), []);
    }

    /// The file kept is the one asked about last, as it is now.
    #[test]
    fn a_file_written_again_is_read_again() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.pdf");
        let mut reader = Reader::new();
        let mut first = |page| {
            let text = reader.text(&path, page)?;
            Some(text.first()?.text.clone())
        };
        assert_eq!(first(0), None, "no such file");
        std::fs::write(&path, fixtures::pdf(&[&["one"], &["two"]], false)).unwrap();
        assert_eq!(first(0).as_deref(), Some("one"));
        assert_eq!(first(1).as_deref(), Some("two"));
        std::fs::write(&path, fixtures::pdf(&[&["another"]], false)).unwrap();
        assert_eq!(first(0).as_deref(), Some("another"));
    }

    /// Encrypted without a password to open it: copied from only where the file allows that.
    #[test]
    fn a_file_that_forbids_copying_gives_no_text() {
        use lopdf::{EncryptionState, EncryptionVersion};
        let locked = |permissions| {
            let mut doc = Document::load_mem(&fixtures::pdf(&[&["text"]], false)).unwrap();
            let id = Object::string_literal("0123456789abcdef");
            doc.trailer.set("ID", vec![id.clone(), id]);
            let version = EncryptionVersion::V2 {
                document: &doc,
                owner_password: "owner",
                user_password: "",
                key_length: 128,
                permissions,
            };
            let state = EncryptionState::try_from(version).unwrap();
            doc.encrypt(&state).unwrap();
            let mut bytes = Vec::new();
            doc.save_to(&mut bytes).unwrap();
            Pages::parse(&bytes).map(|pages| pages.text(0).len())
        };
        assert_eq!(locked(Permissions::all()), Some(1));
        assert_eq!(locked(Permissions::all() - Permissions::COPYABLE), None);
    }
}
