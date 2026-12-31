// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! Text search inside files (`content:` in the search box, see [`crate::index_query`]).
//!
//! - Only text-like files are read: known binary types are skipped by extension, and the first
//!   block is sniffed (NUL bytes in anything but UTF-16 mean binary).
//! - UTF-8, UTF-16 and the system's legacy encoding (Big5, GBK...), told apart as the preview does
//!   ([`crate::text`]), are decoded as a stream, block by block, so a large log is never loaded
//!   whole.
//! - Case-insensitive, line by line: the first matching line becomes the snippet. Each block is
//!   scanned whole for the text first ([`Prefilter`]) and only the lines around a hit are
//!   checked line by line, which decides the result.
//! - Documents are searched through their text: Word, Excel and PowerPoint files (Office Open
//!   XML, see [`crate::office::search_text`]) paragraph, cell and slide line by line, PDFs
//!   page by page (see [`crate::pdf_text`]). The old binary Office formats aren't read.
//! - Cloud placeholders are never opened (reading an online-only OneDrive file would download it).
//! - Every other file is read, however large. [`ContentReader`] leaves the big ones and the
//!   documents that take long until the rest are done, and counts those that can't be read.
//!
//! Callers run this on background threads; `cancel` is checked once per block, and while a
//! document's text is extracted.

use std::io::{self, Read};
use std::panic::AssertUnwindSafe;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use aho_corasick::AhoCorasick;
use memchr::memmem;

use crate::entry::{Entry, EntryKind};
use crate::filetype::{FileKind, kind_for_extension};
use crate::fs::Fs;
use crate::office::{OfficeKind, Searched, office_kind};
use crate::pdf_text::At;
use crate::text::{TextEncoding, bom_len, is_legacy, told_by_start};

mod reader;
pub use reader::{ContentReader, Outcome};

/// Time spent on one document's text before the next file has its turn; when only such documents
/// are left, on one page of it. A preview gives a page's text as long.
pub(crate) const DOCUMENT_TIME: Duration = Duration::from_secs(5);
/// Bytes read per step.
const BLOCK: usize = 64 * 1024;
/// Bytes sniffed for NUL to tell binary files.
const SNIFF: usize = 8 * 1024;
/// A line longer than this is checked in pieces (minified files have megabyte lines).
const MAX_LINE: usize = 64 * 1024;
/// Snippet length in characters.
const SNIPPET_CHARS: usize = 120;
/// Characters kept before the match when a long line is shortened.
const SNIPPET_LEAD: usize = 40;

/// A document whose text is extracted for a content search.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DocumentKind {
    Office(OfficeKind),
    Pdf,
}

fn document_kind(name: &str) -> Option<DocumentKind> {
    office_kind(name).map(DocumentKind::Office).or_else(|| {
        name.rsplit_once('.')
            .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("pdf"))
            .then_some(DocumentKind::Pdf)
    })
}

fn kind_of_document(path: &Path) -> Option<DocumentKind> {
    path.file_name()
        .and_then(|n| n.to_str())
        .and_then(document_kind)
}

/// Whether a listed file is worth opening for a content search: a regular local file that is
/// text-like (its extension isn't a known binary format) or a PDF or Office Open XML document.
pub fn worth_reading(entry: &Entry) -> bool {
    if entry.kind != EntryKind::File || entry.is_cloud_placeholder() || entry.size == 0 {
        return false;
    }
    if document_kind(&entry.name).is_some() {
        return true;
    }
    let ext = entry.extension();
    match kind_for_extension(ext) {
        // SVG is XML text.
        FileKind::Image => ext == "svg",
        FileKind::Video
        | FileKind::Audio
        | FileKind::Archive
        | FileKind::Executable
        | FileKind::Font
        | FileKind::DiskImage
        | FileKind::Pdf
        | FileKind::Document
        | FileKind::Spreadsheet
        | FileKind::Presentation => false,
        _ => true,
    }
}

type Decode = dyn Fn(&[u8]) -> String + Send + Sync;

/// The system's decoder of its legacy encoding, for text files that are neither UTF-8 nor UTF-16.
#[derive(Clone)]
pub struct LegacyText(Arc<Decode>);

impl LegacyText {
    /// Decodes with `decode`.
    pub fn new(decode: impl Fn(&[u8]) -> String + Send + Sync + 'static) -> Self {
        Self(Arc::new(decode))
    }

    /// `text` in this encoding. `None` when a character has no byte or two bytes that stand for
    /// it, or more than one such: looking for these bytes would miss it.
    fn encode(&self, text: &str) -> Option<Vec<u8>> {
        if text.is_ascii() {
            return Some(text.as_bytes().to_vec());
        }
        // Every byte and pair that can be a character, a line each. A first byte without its
        // second can take a line break for that: the other one is left.
        let singles = (0x80..=0xFF).map(|b| vec![b]);
        let pairs = (0x80..=0xFF).flat_map(|a| (SECOND_BYTES..=0xFF).map(move |b| vec![a, b]));
        let codes: Vec<Vec<u8>> = singles.chain(pairs).collect();
        let decoded = (self.0)(&codes.join(&b"\n\n"[..]));
        let characters: Vec<&str> = decoded.split('\n').filter(|c| !c.is_empty()).collect();
        if characters.len() != codes.len() {
            return None;
        }
        let mut bytes = Vec::new();
        for c in text.chars() {
            if c.is_ascii() {
                bytes.extend(u8::try_from(c));
                continue;
            }
            let mut buf = [0; 4];
            let c: &str = c.encode_utf8(&mut buf);
            let mut found = std::iter::zip(&characters, &codes).filter(|&(&text, _)| text == c);
            bytes.extend_from_slice(found.next()?.1);
            if found.next().is_some() {
                return None;
            }
        }
        Some(bytes)
    }
}

/// A system whose text is all UTF-8.
impl Default for LegacyText {
    fn default() -> Self {
        Self::new(|bytes| String::from_utf8_lossy(bytes).into_owned())
    }
}

impl std::fmt::Debug for LegacyText {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LegacyText").finish_non_exhaustive()
    }
}

/// Finds candidate positions in a whole block. It never misses a line that
/// [`ContentMatcher::match_line`] accepts, but may point into a line that it rejects (a hit
/// across a line break), so the line check stays the judge.
#[derive(Clone, Debug)]
enum Prefilter {
    /// Every line is a candidate.
    Unfiltered,
    /// ASCII case-insensitive (SIMD prefilters inside the automaton).
    Ascii(Box<AhoCorasick>),
    /// Exact bytes: the needle has no letter whose case could differ.
    Literal(Box<memmem::Finder<'static>>),
}

impl Prefilter {
    /// For a lowercase needle, whose bytes in the files are what `encode` makes of it.
    fn new(needle: &str, encode: impl FnOnce(&str) -> Option<Vec<u8>>) -> Self {
        if !needle.is_ascii() && !needle.chars().all(uncased_or_plain_ascii) {
            return Self::Unfiltered;
        }
        let Some(bytes) = encode(needle) else {
            return Self::Unfiltered;
        };
        if needle.is_ascii() || bytes.iter().any(u8::is_ascii_alphabetic) {
            return AhoCorasick::builder()
                .ascii_case_insensitive(true)
                .build([bytes])
                .map_or(Self::Unfiltered, |ac| Self::Ascii(Box::new(ac)));
        }
        Self::Literal(Box::new(memmem::Finder::new(&bytes).into_owned()))
    }

    /// Offset of the first candidate in `hay`; for [`Self::Unfiltered`] the start.
    fn find(&self, hay: &[u8]) -> Option<usize> {
        match self {
            Self::Unfiltered => (!hay.is_empty()).then_some(0),
            Self::Ascii(ac) => ac.find(hay).map(|m| m.start()),
            Self::Literal(finder) => finder.find(hay),
        }
    }
}

/// Whether a character of a non-ASCII needle looks the same in the file as in the lowercased
/// line the check compares: ASCII except `i` and `k` (the dotted capital I and the Kelvin sign
/// lowercase to them), or a character without case that no other character lowercases to.
fn uncased_or_plain_ascii(c: char) -> bool {
    if c.is_ascii() {
        return c != 'i' && c != 'k';
    }
    !c.is_lowercase()
        && !c.is_uppercase()
        && c.to_lowercase().eq(std::iter::once(c))
        && c.to_uppercase().eq(std::iter::once(c))
        // Combining marks: the lowercase of a dotted capital I ends in one.
        && !('\u{300}'..='\u{36F}').contains(&c)
}

/// Case-insensitive text to find.
#[derive(Clone, Debug)]
pub struct ContentMatcher {
    /// Lowercase needle.
    needle: String,
    /// Finds candidate lines in a block.
    prefilter: Prefilter,
    legacy: LegacyText,
    /// Finds candidate lines in a block of legacy text before it is decoded, which takes longer
    /// than anything else here. Made when the first such block is read.
    legacy_prefilter: OnceLock<Prefilter>,
}

impl ContentMatcher {
    /// `None` for blank text.
    pub fn new(text: &str) -> Option<Self> {
        let text = text.trim();
        (!text.is_empty()).then(|| {
            let needle = text.to_lowercase();
            Self {
                prefilter: Prefilter::new(&needle, |text| Some(text.as_bytes().to_vec())),
                needle,
                legacy: LegacyText::default(),
                legacy_prefilter: OnceLock::new(),
            }
        })
    }

    /// Reads text in the system's legacy encoding with `legacy`.
    #[must_use]
    pub fn reading(mut self, legacy: &LegacyText) -> Self {
        self.legacy = legacy.clone();
        self.legacy_prefilter = OnceLock::new();
        self
    }

    /// Adds `bytes` of legacy text, whole characters, to `out`: all of it, or without the lines
    /// between the first and the last when none of them can have the needle. Those two go on in
    /// other blocks.
    fn decode_legacy(&self, bytes: &[u8], out: &mut String) {
        let prefilter = self
            .legacy_prefilter
            .get_or_init(|| Prefilter::new(&self.needle, |text| self.legacy.encode(text)));
        let first = memchr::memchr(b'\n', bytes).map_or(0, |at| at + 1);
        let last = memchr::memrchr(b'\n', bytes).map_or(0, |at| at + 1);
        let parts = if prefilter.find(&bytes[first..last]).is_some() {
            [bytes, &[]]
        } else {
            [&bytes[..first], &bytes[last..]]
        };
        for part in parts.into_iter().filter(|part| !part.is_empty()) {
            out.push_str(&(self.legacy.0)(part));
        }
    }

    /// Searches one file through `fs` for its first matching line (for a document, the matching
    /// paragraph, cell or line of a slide or page). A binary file has nothing. A document is cut
    /// short after [`DOCUMENT_TIME`]; a search of the `whole` goes on as long as it gets on with
    /// it. Cancelled, it comes to anything but a match.
    pub fn search_file(
        &self,
        fs: &dyn Fs,
        path: &Path,
        whole: bool,
        cancel: &AtomicBool,
    ) -> Searched<String> {
        let searched = match kind_of_document(path) {
            Some(kind) => fs
                .open(path)
                .map(|reader| self.search_document(reader, kind, whole, cancel)),
            None => fs
                .open_sequential(path)
                .and_then(|mut reader| self.find(&mut reader, cancel))
                .map(|line| line.map_or(Searched::Nothing, Searched::Found)),
        };
        searched.unwrap_or_else(|err| {
            // Deleted since it was listed: nothing to search.
            if err.kind() == io::ErrorKind::NotFound {
                Searched::Nothing
            } else {
                Searched::Broken
            }
        })
    }

    fn search_document(
        &self,
        reader: Box<dyn crate::fs::ReadSeek>,
        kind: DocumentKind,
        whole: bool,
        cancel: &AtomicBool,
    ) -> Searched<String> {
        let mut deadline = Instant::now() + DOCUMENT_TIME;
        let mut found = |line: &str| self.match_line(line);
        // Parsers of untrusted files: a panic in one costs that file, not the search.
        std::panic::catch_unwind(AssertUnwindSafe(|| match kind {
            DocumentKind::Office(kind) => {
                // It takes no longer than its size does: the whole needs no deadline.
                let mut stop =
                    || cancel.load(Ordering::Relaxed) || (!whole && Instant::now() >= deadline);
                crate::office::search_text(reader, kind, whole, &mut stop, &mut found)
                    .unwrap_or(Searched::Broken)
            }
            DocumentKind::Pdf => {
                let mut stop = |at| {
                    let now = Instant::now();
                    if whole && at == At::Step {
                        deadline = now + DOCUMENT_TIME;
                    }
                    cancel.load(Ordering::Relaxed) || now >= deadline
                };
                crate::pdf_text::search_text(reader, &mut stop, &mut found)
            }
        }))
        .unwrap_or(Searched::Broken)
    }

    /// Searches a stream (see [`Self::search_file`]).
    pub fn find(&self, reader: &mut dyn Read, cancel: &AtomicBool) -> io::Result<Option<String>> {
        self.find_blocks(reader, cancel, BLOCK)
    }

    fn find_blocks(
        &self,
        reader: &mut dyn Read,
        cancel: &AtomicBool,
        block: usize,
    ) -> io::Result<Option<String>> {
        let mut buf = vec![0u8; block.max(4)];
        let mut lines = Lines::new(self);
        let mut decoder: Option<Decoder> = None;
        // Reused for blocks that are decoded (UTF-16, legacy, a character split across blocks).
        let mut scratch = String::new();
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Ok(None);
            }
            let n = read_full(reader, &mut buf)?;
            let mut chunk = &buf[..n];
            if decoder.is_none() {
                let Some(encoding) = told_by_start(&chunk[..n.min(SNIFF)]) else {
                    return Ok(None);
                };
                let marked = bom_len(chunk);
                chunk = &chunk[marked..];
                decoder = Some(Decoder::new(encoding, (marked == 0).then_some(self)));
            }
            let Some(decoder) = decoder.as_mut() else {
                return Ok(None);
            };
            let last = n == 0;
            decoder.ending = n < buf.len();
            let block_text = if let Some(valid) = decoder.valid_utf8(chunk, last) {
                valid
            } else {
                scratch.clear();
                decoder.decode(chunk, last, &mut scratch);
                scratch.as_str()
            };
            if let Some(hit) = lines.feed(block_text) {
                return Ok(Some(hit));
            }
            if n == 0 {
                return Ok(lines.finish());
            }
        }
    }

    /// The snippet if `line` contains the needle.
    fn match_line(&self, line: &str) -> Option<String> {
        let at_char = if self.needle.is_ascii() {
            let needle = self.needle.as_bytes();
            let at = line
                .as_bytes()
                .windows(needle.len())
                .position(|w| w.eq_ignore_ascii_case(needle))?;
            line[..at].chars().count()
        } else {
            let lower = line.to_lowercase();
            let at = lower.find(&self.needle)?;
            // Lowercasing rarely changes the length; the position only places the snippet.
            lower[..at].chars().count()
        };
        Some(snippet(line, at_char))
    }
}

/// Fills `buf` as far as the stream allows (short reads are normal for pipes and network files).
fn read_full(reader: &mut dyn Read, buf: &mut [u8]) -> io::Result<usize> {
    let mut filled = 0;
    while filled < buf.len() {
        match reader.read(&mut buf[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
            Err(err) => return Err(err),
        }
    }
    Ok(filled)
}

/// A byte below this is always a character of its own: the later bytes of a character in the
/// legacy encodings (Big5, GBK, GB18030, Shift-JIS, EUC-KR) are this or above.
const SECOND_BYTES: u8 = b'0';

/// How much of `bytes` of legacy text to decode without the bytes that follow: up to the last one
/// that no character can be split after. A text without any such byte is cut anywhere once it is
/// as long as a line gets.
fn whole_characters(bytes: &[u8]) -> usize {
    match bytes.iter().rposition(|&b| b < SECOND_BYTES) {
        Some(at) => at + 1,
        None if bytes.len() < MAX_LINE => 0,
        None => bytes.len(),
    }
}

/// Streaming decoder: keeps a split character for the next block.
struct Decoder<'a> {
    /// What the start of the file told. A block of a "UTF-8" file that isn't valid is judged by
    /// itself: a log can have both.
    encoding: TextEncoding,
    pending: Vec<u8>,
    /// Decodes legacy text. `None` for a file whose byte order mark says what it is.
    legacy: Option<&'a ContentMatcher>,
    /// What came last that isn't ASCII was in the legacy encoding.
    in_legacy: bool,
    /// The file ends with this block. It can be too short to tell by itself, as a name in a line
    /// of its own is, so it is in what the text before it was if that was the legacy encoding.
    ending: bool,
}

impl<'a> Decoder<'a> {
    const fn new(encoding: TextEncoding, legacy: Option<&'a ContentMatcher>) -> Self {
        Self {
            encoding,
            pending: Vec::new(),
            legacy,
            in_legacy: false,
            ending: false,
        }
    }

    /// UTF-8 blocks that are valid as they are (or end in a split character, which is kept for
    /// the next block) are searched in place, without decoding into another buffer.
    fn valid_utf8<'c>(&mut self, chunk: &'c [u8], last: bool) -> Option<&'c str> {
        if self.encoding != TextEncoding::Utf8
            || !self.pending.is_empty()
            || (self.in_legacy && self.ending)
        {
            return None;
        }
        match std::str::from_utf8(chunk) {
            Ok(text) => {
                self.in_legacy = self.in_legacy && text.is_ascii();
                Some(text)
            }
            Err(err) if err.error_len().is_none() && !last && !self.in_legacy => {
                let (valid, split) = chunk.split_at(err.valid_up_to());
                self.pending = split.to_vec();
                // Checked by from_utf8 just now.
                std::str::from_utf8(valid).ok()
            }
            Err(_) => None,
        }
    }

    fn decode(&mut self, chunk: &[u8], last: bool, out: &mut String) {
        let mut bytes = std::mem::take(&mut self.pending);
        bytes.extend_from_slice(chunk);
        if matches!(self.encoding, TextEncoding::Utf16Le | TextEncoding::Utf16Be) {
            self.decode_utf16(&bytes, last, out);
            return;
        }
        if !(self.in_legacy && self.ending) {
            self.in_legacy = self.legacy.is_some()
                && (is_legacy(&bytes) || (self.in_legacy && bytes.is_ascii()));
        }
        match self.legacy {
            Some(matcher) if self.in_legacy => {
                if !last {
                    self.pending = bytes.split_off(whole_characters(&bytes));
                }
                matcher.decode_legacy(&bytes, out);
            }
            _ => self.decode_utf8(bytes, last, out),
        }
    }

    fn decode_utf8(&mut self, bytes: Vec<u8>, last: bool, out: &mut String) {
        let mut rest = bytes.as_slice();
        loop {
            match std::str::from_utf8(rest) {
                Ok(text) => {
                    out.push_str(text);
                    return;
                }
                Err(err) => {
                    let (valid, after) = rest.split_at(err.valid_up_to());
                    // Checked by from_utf8 just now.
                    out.push_str(std::str::from_utf8(valid).unwrap_or_default());
                    match err.error_len() {
                        Some(bad) => {
                            out.push(char::REPLACEMENT_CHARACTER);
                            rest = &after[bad..];
                        }
                        // A character split across blocks: finish it next time.
                        None if !last => {
                            self.pending = after.to_vec();
                            return;
                        }
                        None => {
                            out.push(char::REPLACEMENT_CHARACTER);
                            return;
                        }
                    }
                }
            }
        }
    }

    fn decode_utf16(&mut self, bytes: &[u8], last: bool, out: &mut String) {
        let pairs = bytes.len() / 2;
        let mut units: Vec<u16> = (0..pairs)
            .map(|i| {
                let pair = [bytes[2 * i], bytes[2 * i + 1]];
                if self.encoding == TextEncoding::Utf16Le {
                    u16::from_le_bytes(pair)
                } else {
                    u16::from_be_bytes(pair)
                }
            })
            .collect();
        let mut keep: Vec<u8> = bytes[pairs * 2..].to_vec();
        // A surrogate pair split across blocks: keep the high half for next time.
        if !last && units.last().is_some_and(|u| (0xD800..0xDC00).contains(u)) {
            let at = (units.len() - 1) * 2;
            keep.splice(0..0, bytes[at..at + 2].iter().copied());
            units.pop();
        }
        self.pending = if last { Vec::new() } else { keep };
        out.extend(char::decode_utf16(units).map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER)));
    }
}

/// Splits decoded text into lines across blocks and checks each.
struct Lines<'a> {
    matcher: &'a ContentMatcher,
    carry: String,
}

impl<'a> Lines<'a> {
    const fn new(matcher: &'a ContentMatcher) -> Self {
        Self {
            matcher,
            carry: String::new(),
        }
    }

    fn feed(&mut self, text: &str) -> Option<String> {
        if self.carry.is_empty() {
            // Search the block in place; only the unfinished last line is copied.
            let (hit, done) = scan_lines(self.matcher, text);
            if hit.is_some() {
                return hit;
            }
            self.carry.push_str(&text[done..]);
        } else {
            self.carry.push_str(text);
            let (hit, done) = scan_lines(self.matcher, &self.carry);
            if hit.is_some() {
                return hit;
            }
            self.carry.drain(..done);
        }
        if self.carry.len() > MAX_LINE {
            // A huge line: check what we have, keep a tail so a match across the cut is found.
            if let Some(hit) = self.matcher.match_line(&self.carry) {
                return Some(hit);
            }
            let keep = self.matcher.needle.len() * 4;
            let mut cut = self.carry.len().saturating_sub(keep);
            while !self.carry.is_char_boundary(cut) {
                cut -= 1;
            }
            self.carry.drain(..cut);
        }
        None
    }

    fn finish(&mut self) -> Option<String> {
        let line = std::mem::take(&mut self.carry);
        self.matcher.match_line(line.trim_end_matches('\r'))
    }
}

/// Checks the complete lines of `text` (those ending in a line break) in order. Returns the
/// first hit, or `None` and the length of the complete lines.
fn scan_lines(matcher: &ContentMatcher, text: &str) -> (Option<String>, usize) {
    let Some(last_nl) = text.rfind('\n') else {
        return (None, 0);
    };
    let bytes = text.as_bytes();
    let mut start = 0;
    while start < last_nl {
        // Only the complete lines are searched, so a hit never reaches into the unfinished one.
        let Some(at) = matcher.prefilter.find(&bytes[start..last_nl]) else {
            break;
        };
        let at = start + at;
        let line_start = memchr::memrchr(b'\n', &bytes[start..at]).map_or(start, |i| start + i + 1);
        let line_end = memchr::memchr(b'\n', &bytes[at..]).map_or(last_nl, |i| at + i);
        if let Some(line) = text.get(line_start..line_end)
            && let Some(hit) = matcher.match_line(line.trim_end_matches('\r'))
        {
            return (Some(hit), 0);
        }
        start = line_end + 1;
    }
    (None, last_nl + 1)
}

/// The line, trimmed and shortened around the match (`at` is in characters).
fn snippet(line: &str, at: usize) -> String {
    let lead = line.chars().take_while(|c| c.is_whitespace()).count();
    let line: String = line
        .trim()
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let len = line.chars().count();
    if len <= SNIPPET_CHARS {
        return line;
    }
    let at = at.saturating_sub(lead);
    let start = at.saturating_sub(SNIPPET_LEAD).min(len - SNIPPET_CHARS);
    let mut out = String::new();
    if start > 0 {
        out.push('…');
    }
    out.extend(line.chars().skip(start).take(SNIPPET_CHARS));
    if start + SNIPPET_CHARS < len {
        out.push('…');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fs::RealFs;
    use std::path::PathBuf;

    struct TempDir(
        PathBuf,
        #[expect(dead_code, reason = "held for its Drop, which deletes the folder")]
        tempfile::TempDir,
    );

    impl TempDir {
        fn new(tag: &str) -> Self {
            let guard = tempfile::Builder::new()
                .prefix(&format!("arke-content-{tag}-"))
                .tempdir()
                .unwrap();
            Self(guard.path().to_path_buf(), guard)
        }

        fn file(&self, name: &str, bytes: &[u8]) -> PathBuf {
            let path = self.0.join(name);
            std::fs::write(&path, bytes).unwrap();
            path
        }
    }

    fn utf16(text: &str, little: bool) -> Vec<u8> {
        let mut out = if little {
            vec![0xFF, 0xFE]
        } else {
            vec![0xFE, 0xFF]
        };
        for unit in text.encode_utf16() {
            out.extend(if little {
                unit.to_le_bytes()
            } else {
                unit.to_be_bytes()
            });
        }
        out
    }

    fn find(needle: &str, path: &Path) -> Option<String> {
        ContentMatcher::new(needle)
            .unwrap()
            .search_file(&RealFs, path, false, &AtomicBool::new(false))
            .line()
    }

    #[test]
    fn finds_text_in_every_supported_encoding() {
        let dir = TempDir::new("enc");
        let body = "first line\r\n  Total due: 42 EUR\r\nlast 發票 line\n";
        let plain = dir.file("plain.txt", body.as_bytes());
        let mut bom = vec![0xEF, 0xBB, 0xBF];
        bom.extend_from_slice(body.as_bytes());
        let bom = dir.file("bom.txt", &bom);
        let le = dir.file("le.txt", &utf16(body, true));
        let be = dir.file("be.txt", &utf16(body, false));
        for path in [&plain, &bom, &le, &be] {
            assert_eq!(
                find("TOTAL DUE", path).as_deref(),
                Some("Total due: 42 EUR"),
                "{}",
                path.display()
            );
            assert_eq!(find("發票", path).as_deref(), Some("last 發票 line"));
            assert_eq!(find("missing", path), None);
        }
    }

    /// A small double-byte encoding, as GBK is. The second byte of some characters is a letter or
    /// a backslash, and 票 is a UTF-8 character as well.
    const GBK: [(&str, &[u8]); 6] = [
        ("發", b"\xB0\x6C"),
        ("票", b"\xC6\xB1"),
        ("許", b"\xD4\x5C"),
        ("中", b"\xD6\xD0"),
        ("文", b"\xCE\xC4"),
        ("總", b"\xBF\x82"),
    ];

    fn gbk(text: &str) -> Vec<u8> {
        let mut out = Vec::new();
        for c in text.chars() {
            match GBK.iter().find(|(s, _)| s.starts_with(c)) {
                Some((_, bytes)) => out.extend_from_slice(bytes),
                None => out.push(u8::try_from(u32::from(c)).expect("ASCII")),
            }
        }
        out
    }

    fn from_gbk(bytes: &[u8]) -> String {
        let mut out = String::new();
        let mut rest = bytes;
        while let Some(&first) = rest.first() {
            let found = GBK.iter().find(|(_, b)| rest.starts_with(b));
            if let Some((text, _)) = found {
                out.push_str(text);
            } else if first.is_ascii() {
                out.push(char::from(first));
            } else {
                out.push(char::REPLACEMENT_CHARACTER);
            }
            rest = &rest[found.map_or(1, |(_, b)| b.len())..];
        }
        out
    }

    fn in_gbk(needle: &str) -> ContentMatcher {
        let matcher = ContentMatcher::new(needle).unwrap();
        matcher.reading(&LegacyText::new(from_gbk))
    }

    #[test]
    fn legacy_text_is_read_as_the_same_text_in_utf8_is() {
        let cancel = AtomicBool::new(false);
        let mut text = String::from("plain first line\r\n");
        for n in 0..3_000 {
            let _ = std::fmt::Write::write_fmt(
                &mut text,
                format_args!("中文 {n} 總票\r\n許總中文發{}\r\n", "文".repeat(n % 40)),
            );
        }
        text.push_str("發票 Total 許\r\nlast 發票");
        let bytes = gbk(&text);
        assert!(bytes.len() > BLOCK * 3);
        for needle in [
            "發票",
            "TOTAL 許",
            "中文 2999 總",
            "last",
            "票發",
            "l",
            "gone",
            "\\",
        ] {
            let matcher = in_gbk(needle);
            let utf8 = matcher
                .find_blocks(&mut text.as_bytes(), &cancel, BLOCK)
                .unwrap();
            for block in [256, 1000, 4096, BLOCK] {
                let got = matcher.find_blocks(&mut &*bytes, &cancel, block).unwrap();
                assert_eq!(got, utf8, "needle {needle:?}, block {block}");
                assert_eq!(got, oracle(&matcher, &bytes, block), "needle {needle:?}");
            }
        }
        // A line longer than a block, without a byte to cut at.
        let long = gbk(&format!("{}\n發票 here\n", "中文".repeat(BLOCK)));
        let hit = in_gbk("發票").find(&mut &*long, &cancel).unwrap();
        assert_eq!(hit.as_deref(), Some("發票 here"));
    }

    /// Looking for the needle's bytes needs one way to write each of its characters.
    #[test]
    fn a_needle_is_looked_for_in_legacy_text_before_decoding() {
        let legacy = LegacyText::new(from_gbk);
        assert_eq!(
            legacy.encode("發票 a").as_deref(),
            Some(&b"\xB0\x6C\xC6\xB1 a"[..])
        );
        assert_eq!(legacy.encode("發票 é"), None, "not in the encoding");
        let twice = LegacyText::new(|bytes| from_gbk(bytes).replace('總', "票"));
        assert_eq!(twice.encode("票"), None, "written in two ways");
        assert_eq!(twice.encode("發").as_deref(), Some(&b"\xB0\x6C"[..]));
        let cancel = AtomicBool::new(false);
        let matcher = ContentMatcher::new("票").unwrap().reading(&twice);
        let body = gbk("中文\n發總\n中文\n");
        let hit = matcher.find(&mut &*body, &cancel).unwrap();
        assert_eq!(hit.as_deref(), Some("發票"));
    }

    #[cfg(windows)]
    #[test]
    fn the_systems_own_encoding_is_looked_for_before_decoding() {
        let legacy = LegacyText::new(system_gbk);
        assert_eq!(
            legacy.encode("发票 a").as_deref(),
            Some(&b"\xB7\xA2\xC6\xB1 a"[..])
        );
    }

    /// The end of a file is too short to tell: 票 alone is a UTF-8 character too.
    #[test]
    fn the_end_of_legacy_text_is_legacy_text() {
        let cancel = AtomicBool::new(false);
        let find = |needle: &str, bytes: &[u8], block| {
            let hit = in_gbk(needle).find_blocks(&mut &*bytes, &cancel, block);
            hit.unwrap()
        };
        let body = gbk("許總中文發\n許總中文發 a\n票");
        assert_eq!(find("票", &body, BLOCK).as_deref(), Some("票"));
        // In a block of its own.
        assert_eq!(find("票", &body, body.len() - 2).as_deref(), Some("票"));
    }

    /// A log that two programs write: a line in one encoding doesn't hide those in the other.
    #[test]
    fn a_file_in_two_encodings_is_read_in_both() {
        let mut bytes = gbk("許總中文發\n");
        bytes.extend("a line of a log\n".repeat(BLOCK / 8).bytes());
        bytes.extend("總計 in UTF-8\n".repeat(BLOCK / 8).bytes());
        let cancel = AtomicBool::new(false);
        for (needle, line) in [("中文", "許總中文發"), ("總計", "總計 in UTF-8")] {
            let hit = in_gbk(needle).find(&mut &*bytes, &cancel).unwrap();
            assert_eq!(hit.as_deref(), Some(line));
        }
        // A byte order mark says it all.
        let mut marked = vec![0xEF, 0xBB, 0xBF];
        marked.extend(gbk("許總中文發\n"));
        assert_eq!(in_gbk("中文").find(&mut &*marked, &cancel).unwrap(), None);
    }

    #[test]
    fn utf16_without_a_mark_is_read_and_binary_is_not() {
        let cancel = AtomicBool::new(false);
        let matcher = ContentMatcher::new("total").unwrap();
        for little in [true, false] {
            let wide = utf16("a line\nthe Total here\n", little)[2..].to_vec();
            let hit = matcher.find(&mut &*wide, &cancel).unwrap();
            assert_eq!(hit.as_deref(), Some("the Total here"));
        }
        let binary = b"Total\0\0\x01\0Total\0\x02";
        assert_eq!(matcher.find(&mut &binary[..], &cancel).unwrap(), None);
    }

    /// `bytes` of GBK as the system decodes them.
    #[cfg(windows)]
    fn system_gbk(bytes: &[u8]) -> String {
        use windows::Win32::Globalization::{MULTI_BYTE_TO_WIDE_CHAR_FLAGS, MultiByteToWideChar};
        let flags = MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0);
        // SAFETY: pure conversion; without a buffer it only returns the length needed.
        let len = unsafe { MultiByteToWideChar(936, flags, bytes, None) };
        let mut wide = vec![0u16; usize::try_from(len).unwrap()];
        // SAFETY: pure conversion into a buffer of the length asked for.
        unsafe { MultiByteToWideChar(936, flags, bytes, Some(&mut wide)) };
        String::from_utf16_lossy(&wide)
    }

    /// Text of 64 MB in memory searched for what it doesn't have, in each encoding. Run with
    /// `cargo nextest run -p arke-core --release --run-ignored only --no-capture encodings_speed`.
    #[test]
    #[ignore = "benchmark; run manually"]
    #[expect(clippy::print_stderr, reason = "a benchmark prints its timings")]
    fn encodings_speed() {
        let line = "2026-12-31 INFO worker: 中文總票 finished in 12 ms, 許發 left\r\n";
        let ascii = "2026-12-31 INFO worker: one finished in 12 ms, another left it\r\n";
        let times = 64 * 1024 * 1024 / line.len();
        let dense = "中文總票發許".repeat(12) + "\r\n";
        let cancel = AtomicBool::new(false);
        for (name, bytes) in [
            ("ASCII", ascii.repeat(times).into_bytes()),
            ("UTF-8", line.repeat(times).into_bytes()),
            ("UTF-16", utf16(&line.repeat(times), true)),
            ("legacy", gbk(line).repeat(times)),
            ("legacy, dense", gbk(&dense).repeat(times / 3)),
        ] {
            for needle in ["absent", "文中"] {
                #[cfg(windows)]
                let legacy = LegacyText::new(system_gbk);
                #[cfg(not(windows))]
                let legacy = LegacyText::default();
                let matcher = ContentMatcher::new(needle).unwrap().reading(&legacy);
                let took = (0..5)
                    .map(|_| {
                        let started = Instant::now();
                        assert_eq!(matcher.find(&mut &*bytes, &cancel).unwrap(), None);
                        started.elapsed()
                    })
                    .min()
                    .unwrap();
                let mb = bytes.len() as f64 / f64::from(1024 * 1024);
                eprintln!("{name}, {needle}: {:.0} MB/s", mb / took.as_secs_f64());
            }
        }
    }

    #[test]
    fn non_ascii_text_is_case_insensitive() {
        let dir = TempDir::new("case");
        let path = dir.file("de.md", "Grüße aus ÄGYPTEN\n".as_bytes());
        assert!(find("ägypten", &path).is_some());
        assert!(
            find("GRÜSSE", &path).is_none(),
            "no full case folding, only lowercase"
        );
        assert!(find("grüße", &path).is_some());
    }

    #[test]
    fn binary_files_are_skipped() {
        let dir = TempDir::new("bin");
        let mut bytes = b"MZ needle".to_vec();
        bytes.extend([0, 1, 2, 3]);
        let path = dir.file("tool.dat", &bytes);
        assert_eq!(find("needle", &path), None, "NUL bytes mean binary");
        // Unreadable files are just no match.
        assert_eq!(find("needle", &dir.0.join("gone.txt")), None);
    }

    #[test]
    fn lines_and_characters_split_across_blocks_still_match() {
        let matcher = ContentMatcher::new("needle").unwrap();
        let cancel = AtomicBool::new(false);
        let text = format!(
            "{}\nhay hay neédle? no: the NEEDLE here\nend",
            "x".repeat(37)
        );
        for block in [4, 5, 7, 16, 1024] {
            let hit = matcher
                .find_blocks(&mut text.as_bytes(), &cancel, block)
                .unwrap();
            assert_eq!(hit.as_deref(), Some("hay hay neédle? no: the NEEDLE here"));
            // UTF-16 with a surrogate pair (emoji) split across blocks.
            let wide = utf16("🎉 party\n🎉 Needle 🎉\n", true);
            let hit = matcher.find_blocks(&mut wide.as_slice(), &cancel, block);
            assert_eq!(
                hit.unwrap().as_deref(),
                Some("🎉 Needle 🎉"),
                "block {block}"
            );
        }
        // A line far longer than the line limit, match near the end, no newline at all.
        let long = format!("{}needle{}", "a".repeat(MAX_LINE * 3), "b".repeat(500));
        let hit = matcher
            .find_blocks(&mut long.as_bytes(), &cancel, 4096)
            .unwrap()
            .unwrap();
        assert!(hit.contains("needle") && hit.starts_with('…') && hit.ends_with('…'));
        assert!(hit.chars().count() <= SNIPPET_CHARS + 2, "{hit}");
    }

    /// The search as it was before blocks were scanned whole: every line is checked in turn.
    /// Kept as the reference the block scan must agree with.
    fn oracle(matcher: &ContentMatcher, bytes: &[u8], block: usize) -> Option<String> {
        let mut reader = bytes;
        let mut buf = vec![0u8; block.max(4)];
        let mut decoder: Option<Decoder> = None;
        let mut carry = String::new();
        loop {
            let n = read_full(&mut reader, &mut buf).unwrap();
            let mut chunk = &buf[..n];
            if decoder.is_none() {
                let encoding = told_by_start(&chunk[..n.min(SNIFF)])?;
                let marked = bom_len(chunk);
                chunk = &chunk[marked..];
                decoder = Some(Decoder::new(encoding, (marked == 0).then_some(matcher)));
            }
            let decoder = decoder.as_mut().unwrap();
            decoder.ending = n < buf.len();
            let mut text = String::new();
            decoder.decode(chunk, n == 0, &mut text);
            carry.push_str(&text);
            let mut done = 0;
            while let Some(nl) = carry[done..].find('\n') {
                let line = &carry[done..done + nl];
                if let Some(hit) = matcher.match_line(line.trim_end_matches('\r')) {
                    return Some(hit);
                }
                done += nl + 1;
            }
            carry.drain(..done);
            if carry.len() > MAX_LINE {
                if let Some(hit) = matcher.match_line(&carry) {
                    return Some(hit);
                }
                let mut cut = carry.len().saturating_sub(matcher.needle.len() * 4);
                while !carry.is_char_boundary(cut) {
                    cut -= 1;
                }
                carry.drain(..cut);
            }
            if n == 0 {
                return matcher.match_line(carry.trim_end_matches('\r'));
            }
        }
    }

    /// The block scan and the reference agree on `bytes`, at several block sizes.
    fn assert_same(needle: &str, bytes: &[u8]) -> Option<String> {
        let matcher = ContentMatcher::new(needle).unwrap();
        let cancel = AtomicBool::new(false);
        for block in [4, 5, 13, 64, 1000, BLOCK] {
            let got = matcher.find_blocks(&mut &*bytes, &cancel, block).unwrap();
            assert_eq!(
                got,
                oracle(&matcher, bytes, block),
                "needle {needle:?}, block {block}"
            );
        }
        oracle(&matcher, bytes, BLOCK)
    }

    #[test]
    fn block_scan_agrees_with_the_line_by_line_search() {
        let words = [
            "alpha",
            "Needle",
            "NEEDLE",
            "nEeDlE",
            "發票",
            "總計 Total",
            "ägypten",
            "ÄGYPTEN",
            "Grüße",
            "K發",
            "İstanbul",
            "x",
            "",
        ];
        let mut seed = 0x2545_F491_4F6C_DD1Du64;
        let mut text = String::new();
        for _ in 0..600 {
            for _ in 0..(seed % 5) {
                seed = seed
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407);
                text.push_str(words[(seed >> 33) as usize % words.len()]);
                text.push(' ');
            }
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            text.push_str(if (seed >> 40) & 1 == 0 { "\r\n" } else { "\n" });
        }
        let no_match = text.to_lowercase().replace("needle", "n");
        let needles = [
            "needle",
            "NEEDLE",
            "發票",
            "總計 total",
            "ägypten",
            "ÄGYPTEN",
            "k發",
            "İstanbul",
            "istanbul",
            "x",
            "alpha needle",
            "gone",
            "total\r",
            "a\nb",
            "needle \r",
        ];
        for needle in needles {
            for body in [&text, &no_match] {
                let plain = body.as_bytes().to_vec();
                let mut bom = vec![0xEF, 0xBB, 0xBF];
                bom.extend_from_slice(&plain);
                for bytes in [
                    plain,
                    bom,
                    utf16(body, true),
                    utf16(body, false),
                    // No line break at the end.
                    body.trim_end().as_bytes().to_vec(),
                ] {
                    assert_same(needle, &bytes);
                }
            }
        }
    }

    #[test]
    fn match_across_the_block_boundary_is_found() {
        let filler = |len: usize| "abcdefghij".repeat(len / 10 + 1)[..len].to_string();
        // The needle starts a few bytes before the 64 KB mark, and ends after it.
        for offset in [1, 2, 3, 5] {
            let mut text = filler(BLOCK - offset - 1);
            text.push('\n');
            text.push_str("NeEdLe tail\nnext line\n");
            // Line ends exactly before the boundary, needle straddles it.
            let mut straddle = filler(BLOCK - offset);
            straddle.push_str("NeEdLe tail\nnext line\n");
            let hit = assert_same("needle", straddle.as_bytes());
            assert_eq!(
                hit.map(|h| h.ends_with("NeEdLe tail")),
                Some(true),
                "offset {offset}"
            );
            assert!(assert_same("needle", text.as_bytes()).is_some());
        }
        // A CJK character cut in two by the boundary, and a CJK needle across it.
        let mut cjk = "a".repeat(BLOCK - 1);
        cjk.push_str("發票 total\n");
        assert_eq!(
            assert_same("發票", cjk.as_bytes()).map(|h| h.ends_with("發票 total")),
            Some(true)
        );
        let mut cjk = "a".repeat(BLOCK - 4);
        cjk.push_str("發票發票\n");
        assert!(assert_same("票發", cjk.as_bytes()).is_some());
        // Needle across the boundary in UTF-16 (the boundary is in the middle of the code units).
        let wide = utf16(&format!("{}Needle\n", "ab".repeat(BLOCK / 4 - 2)), true);
        assert!(assert_same("needle", &wide).is_some());
        // Absent text is still absent.
        assert_eq!(assert_same("needlf", straddle_text().as_bytes()), None);
    }

    fn straddle_text() -> String {
        format!("{}needle\n", "x".repeat(BLOCK - 3))
    }

    #[test]
    fn first_last_line_and_line_endings() {
        let hit = |needle: &str, body: &str| assert_same(needle, body.as_bytes());
        assert_eq!(
            hit("first", "  The FIRST line  \nsecond\nthird").as_deref(),
            Some("The FIRST line")
        );
        assert_eq!(
            hit("third", "first\nsecond\nTHIRD").as_deref(),
            Some("THIRD")
        );
        assert_eq!(
            hit("third", "first\r\nsecond\r\nthird\r\n").as_deref(),
            Some("third")
        );
        assert_eq!(
            hit("third", "first\r\nsecond\r\nthird\r").as_deref(),
            Some("third")
        );
        assert_eq!(
            hit("second", "a\r\nsecond\r\n\r\nz").as_deref(),
            Some("second")
        );
        // A match is one line: never across a line break, and not on the CR of a CRLF.
        assert_eq!(hit("a b", "a\nb"), None);
        assert_eq!(hit("a\nb", "a\nb"), None);
        // The first matching line wins.
        assert_eq!(hit("dup", "one DUP\ntwo dup\n").as_deref(), Some("one DUP"));
    }

    #[test]
    fn utf16_files_use_the_same_scan() {
        let dir = TempDir::new("wide");
        let body = format!("{}\r\n總計 Total due\r\nend\r\n", "line\r\n".repeat(30_000));
        let le = dir.file("le.txt", &utf16(&body, true));
        let be = dir.file("be.txt", &utf16(&body, false));
        for path in [&le, &be] {
            assert_eq!(find("TOTAL DUE", path).as_deref(), Some("總計 Total due"));
            assert_eq!(find("總計", path).as_deref(), Some("總計 Total due"));
            assert_eq!(find("missing", path), None);
        }
    }

    #[test]
    fn needles_with_case_variants_are_not_filtered_out() {
        // The Kelvin sign lowercases to `k`, the dotted capital I to `i` and a dot.
        assert_eq!(
            assert_same("k發", "\u{212A}發 here\n".as_bytes()).as_deref(),
            Some("\u{212A}發 here")
        );
        // Lowercase "İ" is "i" plus a combining dot: plain "istanbul" never matched it.
        assert!(assert_same("istanbul", "İSTANBUL\n".as_bytes()).is_none());
        assert!(assert_same("i\u{307}stanbul", "İSTANBUL\n".as_bytes()).is_some());
        assert!(assert_same("ägypten", "ÄGYPTEN\n".as_bytes()).is_some());
        // These can use the plain byte search.
        assert!(matches!(
            ContentMatcher::new("發票").unwrap().prefilter,
            Prefilter::Literal(_)
        ));
        assert!(matches!(
            ContentMatcher::new("Needle").unwrap().prefilter,
            Prefilter::Ascii(_)
        ));
        assert!(matches!(
            ContentMatcher::new("ägypten").unwrap().prefilter,
            Prefilter::Unfiltered
        ));
    }

    #[test]
    fn cancel_stops_reading() {
        let matcher = ContentMatcher::new("x").unwrap();
        let cancel = AtomicBool::new(true);
        assert_eq!(matcher.find(&mut &b"x"[..], &cancel).unwrap(), None);
    }

    #[test]
    fn only_local_text_like_files_are_opened() {
        let file = |name: &str, size: u64, attrs: u32| {
            Entry::new(name, EntryKind::File, size, None, attrs)
        };
        assert!(worth_reading(&file("notes.txt", 10, 0)));
        assert!(worth_reading(&file("main.rs", 10, 0)));
        assert!(
            worth_reading(&file("README", 10, 0)),
            "unknown types get sniffed"
        );
        assert!(worth_reading(&file("logo.svg", 10, 0)));
        assert!(!worth_reading(&file("a.jpg", 10, 0)));
        assert!(!worth_reading(&file("a.zip", 10, 0)));
        assert!(worth_reading(&file("big.log", u64::MAX, 0)), "however big");
        assert!(!worth_reading(&file("empty.txt", 0, 0)));
        // OneDrive online-only: reading would download it.
        assert!(!worth_reading(&file("cloud.txt", 10, 0x40_0000)));
        // Offline files.
        assert!(!worth_reading(&file("offline.txt", 10, 0x1000)));
        let dir = Entry::new("src", EntryKind::Dir, 0, None, 0);
        assert!(!worth_reading(&dir));
        // Documents too; the old binary formats aren't read.
        for name in ["a.docx", "a.DOCM", "a.xlsx", "a.pptx", "a.pdf"] {
            assert!(worth_reading(&file(name, u64::MAX, 0)), "{name}");
            assert!(!worth_reading(&file(name, 10, 0x40_0000)), "{name}");
        }
        for name in ["a.doc", "a.xls", "a.ppt", "a.odt"] {
            assert!(!worth_reading(&file(name, 10, 0)), "{name}");
        }
    }

    #[test]
    fn finds_text_inside_office_documents_and_pdfs() {
        use crate::office::fixtures as office;
        let dir = TempDir::new("docs");
        let docx = dir.file(
            "memo.docx",
            &office::docx(
                "<w:p><w:r><w:t>Dear team,</w:t></w:r></w:p><w:tbl><w:tr><w:tc><w:p><w:r><w:t>  Total due: 42 EUR</w:t></w:r></w:p></w:tc></w:tr></w:tbl>",
            ),
        );
        let xlsx = dir.file(
            "book.xlsx",
            &office::xlsx(
                &[("S", r#"<row r="1"><c r="A1" t="s"><v>0</v></c></row>"#)],
                &["Total due per month"],
                "",
            ),
        );
        let pptx = dir.file(
            "deck.pptx",
            &office::pptx(&[("Plan", &["total due next week"])], None),
        );
        let pdf = dir.file(
            "scan.pdf",
            &crate::pdf_text::fixtures::pdf(&[&["cover"], &["發票", "TOTAL DUE 99"]], true),
        );
        assert_eq!(
            find("total due", &docx).as_deref(),
            Some("Total due: 42 EUR")
        );
        assert_eq!(
            find("total due", &xlsx).as_deref(),
            Some("Total due per month")
        );
        assert_eq!(
            find("total due", &pptx).as_deref(),
            Some("total due next week")
        );
        assert_eq!(find("total due", &pdf).as_deref(), Some("TOTAL DUE 99"));
        assert_eq!(find("發票", &pdf).as_deref(), Some("發票"));
        for path in [&docx, &xlsx, &pptx, &pdf] {
            assert_eq!(find("missing", path), None, "{}", path.display());
        }
        // A long paragraph is cut around the match like a long line.
        let long = format!("{} needle {}", "word ".repeat(200), "word ".repeat(200));
        let long = dir.file(
            "long.docx",
            &office::docx(&format!("<w:p><w:r><w:t>{long}</w:t></w:r></w:p>")),
        );
        let hit = find("needle", &long).unwrap();
        assert!(
            hit.starts_with('…') && hit.ends_with('…') && hit.contains("needle"),
            "{hit}"
        );
        // Broken documents are just no match, under any name.
        let broken = dir.file("broken.pdf", b"%PDF-1.4 needle");
        assert_eq!(find("needle", &broken), None);
        let fake = dir.file("fake.docx", b"needle");
        assert_eq!(find("needle", &fake), None);
        // Cancelled before it starts.
        let matcher = ContentMatcher::new("total due").unwrap();
        for path in [&pdf, &docx] {
            let searched = matcher.search_file(&RealFs, path, true, &AtomicBool::new(true));
            assert_eq!(searched, Searched::Cut);
        }
    }
}
