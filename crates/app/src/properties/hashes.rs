// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! The checksums of the files the window is about: which were asked for, how far they are, and
//! whether a value someone gave is this file's. Nothing is read until one is asked for, and only
//! that one is worked out. `hash_card.rs` draws them.

use std::cell::Cell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use arke_core::checksum::{Algorithm, of_file, stated_in};
use gpui::{
    AppContext as _, Context, Entity, FocusHandle, ScrollStrategy, Subscription,
    UniformListScrollHandle, Window,
};

use super::{Loaded, Msg, Properties, leaf};
use crate::explorer::spawn_thread;
use crate::scrollbar::ScrollbarDrag;
use crate::text_input::{InputEvent, TextInput};

/// A checksum, or why it couldn't be worked out.
type Value = Result<String, String>;

/// A file whose checksums can be asked for.
pub(super) struct HashFile {
    /// Its place among the window's items.
    row: usize,
    /// Its name; its whole path when another of the files has the same name.
    pub(super) label: String,
    /// It isn't on this device, and a checksum doesn't download it.
    pub(super) online_only: bool,
    values: HashMap<Algorithm, Value>,
}

impl HashFile {
    pub(super) fn value(&self, algorithm: Algorithm) -> Option<&Value> {
        self.values.get(&algorithm)
    }

    /// Whether there is still something to work out, or to try again.
    fn lacks(&self, algorithm: Algorithm) -> bool {
        !self.online_only && !matches!(self.value(algorithm), Some(Ok(_)))
    }
}

/// A checksum being worked out, of one file after the other.
pub(super) struct Run {
    /// Tells its messages from those of a run cancelled before it.
    id: usize,
    pub(super) algorithm: Algorithm,
    /// The file it is at, and how much of it is read.
    pub(super) file: usize,
    pub(super) percent: u8,
}

/// What a run says of the file it is at.
pub(super) enum Step {
    Percent(u8),
    Value(Value),
}

/// Whether the value someone gave is the file's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Verdict {
    Same,
    Different,
    /// What was given is no checksum of a kind worked out here.
    Unknown,
}

/// What the box to compare with has in it.
enum Stated {
    /// Nothing yet, or something still being typed.
    Nothing,
    /// No checksum of a kind worked out here.
    Unknown,
    Checksum(Algorithm, String),
}

/// See the module.
pub(super) struct Hashes {
    pub(super) files: Vec<HashFile>,
    /// The ones asked for, in the order they are offered: each has a row with its value for one
    /// file, and with several files it is the one the list shows.
    asked: Vec<Algorithm>,
    pub(super) run: Option<Run>,
    /// Asked for while another was being worked out.
    waiting: Vec<Algorithm>,
    runs: usize,
    cancel: Arc<AtomicBool>,
    stated: Stated,
    /// The box and what comes of it are to be brought in sight: the values above them push them
    /// down.
    show_box: Cell<bool>,
    show_verdict: Cell<bool>,
    pub(super) input: Entity<TextInput>,
    /// The box's text before it changed, to tell what is pasted from what is typed.
    typed: String,
    /// Each algorithm's button, in [`Algorithm::ALL`]'s order.
    pub(super) buttons: [FocusHandle; Algorithm::ALL.len()],
    /// The control its row has now (Cancel, then Copy): one handle, so the keyboard stays on the
    /// row as they replace each other (#795). Several files have one such row.
    pub(super) controls: [FocusHandle; Algorithm::ALL.len()],
    /// The list of several files: where the arrow keys are in it, and how far it is scrolled.
    pub(super) list_focus: FocusHandle,
    pub(super) cursor: usize,
    pub(super) scroll: UniformListScrollHandle,
    pub(super) scrollbar: ScrollbarDrag,
}

/// Where `algorithm` is in [`Algorithm::ALL`].
pub(super) fn place(algorithm: Algorithm) -> usize {
    let at = Algorithm::ALL.iter().position(|a| *a == algorithm);
    at.unwrap_or_default()
}

/// Whether more than the one character of a key press came into `before` to make it `after`.
fn was_pasted(before: &str, after: &str) -> bool {
    let start = before.bytes().zip(after.bytes());
    let start = start.take_while(|(a, b)| a == b).count();
    let end = (before.bytes().skip(start).rev()).zip(after.bytes().skip(start).rev());
    let end = end.take_while(|(a, b)| a == b).count();
    let new = after.as_bytes().get(start..after.len() - end);
    // Characters, not bytes: those a character goes on with aren't counted.
    let characters = new.map_or(0, |new| new.iter().filter(|b| **b & 0xc0 != 0x80).count());
    characters > 1
}

impl Hashes {
    /// With what listens to its box.
    pub(super) fn new(window: &Window, cx: &mut Context<Properties>) -> (Self, Subscription) {
        let input = cx.new(|cx| TextInput::new(t!("props.hash_paste").into_owned(), cx).key_stop());
        let typed = cx.subscribe_in(&input, window, |this, _, event, window, cx| match event {
            InputEvent::Confirm => this.compare_hash(cx),
            InputEvent::Cancel => this.leave_stated(window, cx),
            InputEvent::Changed => this.stated_changed(cx),
        });
        let hashes = Self {
            files: Vec::new(),
            asked: Vec::new(),
            run: None,
            waiting: Vec::new(),
            runs: 0,
            cancel: Arc::default(),
            stated: Stated::Nothing,
            show_box: Cell::new(false),
            show_verdict: Cell::new(false),
            input,
            typed: String::new(),
            buttons: std::array::from_fn(|_| cx.focus_handle()),
            controls: std::array::from_fn(|_| cx.focus_handle()),
            list_focus: cx.focus_handle(),
            cursor: 0,
            scroll: UniformListScrollHandle::new(),
            scrollbar: ScrollbarDrag::default(),
        };
        (hashes, typed)
    }

    /// The items were read: the files among them. What is in an archive has none of these, nor has
    /// a single file that isn't on this device.
    pub(super) fn set_files(&mut self, loaded: &Loaded) {
        if loaded.archived.is_some() {
            return;
        }
        let rows = loaded.rows.iter().enumerate();
        let files: Vec<_> = rows.filter(|(_, row)| !row.entry.is_dir_like()).collect();
        let mut names: HashMap<String, usize> = HashMap::new();
        for (_, row) in &files {
            *names.entry(leaf(&row.path)).or_default() += 1;
        }
        self.files = files
            .into_iter()
            .map(|(at, row)| {
                let name = leaf(&row.path);
                let shared = names.get(&name).is_some_and(|n| *n > 1);
                HashFile {
                    row: at,
                    label: if shared {
                        arke_core::path::shown_text(&row.path)
                    } else {
                        name
                    },
                    online_only: row.entry.is_cloud_placeholder(),
                    values: HashMap::new(),
                }
            })
            .collect();
        if self.files.iter().all(|file| file.online_only) {
            self.files.clear();
        }
    }

    /// Stops what is being worked out: the window closes.
    pub(super) fn stop(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    pub(super) fn is_asked(&self, algorithm: Algorithm) -> bool {
        self.asked.contains(&algorithm)
    }

    /// The one the list of several files shows.
    pub(super) fn listed(&self) -> Option<Algorithm> {
        self.asked.first().copied()
    }

    /// Whether `algorithm` is being worked out or waits for another.
    pub(super) fn is_pending(&self, algorithm: Algorithm) -> bool {
        self.waiting.contains(&algorithm)
            || (self.run.as_ref()).is_some_and(|run| run.algorithm == algorithm)
    }

    /// Whether asking for `algorithm` would do anything.
    pub(super) fn can_ask(&self, algorithm: Algorithm) -> bool {
        !self.is_pending(algorithm)
            && (!self.is_asked(algorithm) || self.files.iter().any(|f| f.lacks(algorithm)))
    }

    /// Whether the value given is the file's, once that is known.
    pub(super) fn verdict(&self) -> Option<Verdict> {
        let (algorithm, stated) = match &self.stated {
            Stated::Nothing => return None,
            Stated::Unknown => return Some(Verdict::Unknown),
            Stated::Checksum(algorithm, stated) => (algorithm, stated),
        };
        let value = self.files.first()?.value(*algorithm)?.as_ref().ok()?;
        Some(if value == stated {
            Verdict::Same
        } else {
            Verdict::Different
        })
    }

    /// Whether the box is to come in sight now: once when something was given to compare with, and
    /// once when it is known what comes of it.
    pub(super) fn shows_box(&self) -> bool {
        let known = self.verdict().is_some() && self.show_verdict.take();
        self.show_box.take() || known
    }

    /// How many of the files have been read for `algorithm`, and of how many. Those that aren't on
    /// this device don't count.
    pub(super) fn progress(&self, algorithm: Algorithm) -> (usize, usize) {
        let here = self.files.iter().filter(|file| !file.online_only);
        let read = here.clone().filter(|file| file.value(algorithm).is_some());
        (read.count(), here.count())
    }

    /// How many of the files have each value of `algorithm`: more than one are the same.
    pub(super) fn counts(&self, algorithm: Algorithm) -> HashMap<&str, usize> {
        let mut counts = HashMap::new();
        for file in &self.files {
            if let Some(Ok(value)) = file.value(algorithm) {
                *counts.entry(value.as_str()).or_default() += 1;
            }
        }
        counts
    }

    /// The values of `algorithm` and the files they are of, a line each, as checksum files have
    /// them.
    pub(super) fn text(&self, algorithm: Algorithm) -> String {
        let line = |file: &HashFile| {
            let value = file.value(algorithm)?.as_ref().ok()?;
            Some(format!("{value}  {}", file.label))
        };
        let lines: Vec<String> = self.files.iter().filter_map(line).collect();
        lines.join("\r\n")
    }
}

impl Properties {
    /// Opened for the checksums ("Checksums" in the menu): their card comes in sight with the
    /// keyboard on its first button, once the items are read.
    pub(crate) fn start_at_hashes(&self, cx: &mut Context<Self>) {
        self.show_hashes.set(true);
        cx.notify();
    }

    /// Whether the window is about several items, whose files' checksums are listed.
    pub(super) const fn lists_hashes(&self) -> bool {
        self.targets.len() > 1
    }

    /// An algorithm's button was pressed: the keyboard goes on to what its row has next.
    pub(super) fn press_hash(
        &mut self,
        algorithm: Algorithm,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ask_hash(algorithm, cx);
        window.focus(&self.hashes.controls[self.control_of(algorithm)], cx);
    }

    /// The handle of the control in `algorithm`'s row: several files have one row for all.
    pub(super) fn control_of(&self, algorithm: Algorithm) -> usize {
        if self.lists_hashes() {
            0
        } else {
            place(algorithm)
        }
    }

    /// Works `algorithm` out for the files it isn't known of yet. One after the other is read: one
    /// asked for meanwhile waits for its turn, or with several files, which show one, takes it.
    fn ask_hash(&mut self, algorithm: Algorithm, cx: &mut Context<Self>) {
        let several = self.lists_hashes();
        let hashes = &mut self.hashes;
        if !hashes.can_ask(algorithm) {
            return;
        }
        if several {
            hashes.stop();
            hashes.run = None;
            hashes.asked = vec![algorithm];
        } else {
            let asked = |a: &Algorithm| *a == algorithm || hashes.asked.contains(a);
            hashes.asked = Algorithm::ALL.into_iter().filter(asked).collect();
        }
        for file in &mut hashes.files {
            // Failed before: tried again.
            if file.lacks(algorithm) {
                file.values.remove(&algorithm);
            }
        }
        if hashes.run.is_some() {
            hashes.waiting.push(algorithm);
        } else {
            self.start_hash(algorithm);
        }
        cx.notify();
    }

    fn start_hash(&mut self, algorithm: Algorithm) {
        let Some(loaded) = self.loaded.as_ref() else {
            return;
        };
        let hashes = &mut self.hashes;
        let work: Vec<(usize, PathBuf, u64)> = (hashes.files.iter().enumerate())
            .filter(|(_, file)| file.lacks(algorithm))
            .filter_map(|(at, file)| {
                let row = loaded.rows.get(file.row)?;
                Some((at, row.path.clone(), row.entry.size))
            })
            .collect();
        let Some((first, _, _)) = work.first() else {
            return;
        };
        hashes.runs += 1;
        let id = hashes.runs;
        hashes.run = Some(Run {
            id,
            algorithm,
            file: *first,
            percent: 0,
        });
        let cancel = Arc::new(AtomicBool::new(false));
        hashes.cancel = Arc::clone(&cancel);
        let fs = Arc::clone(&self.services.fs);
        let tx = self.tx.clone();
        spawn_thread("properties-hash", move || {
            for (file, path, total) in work {
                let say = |step| {
                    let _ = tx.send(Msg::Hash(id, file, step));
                };
                say(Step::Percent(0));
                let value = of_file(&*fs, &path, algorithm, total, &cancel, &mut |percent| {
                    say(Step::Percent(percent));
                });
                match value {
                    Ok(Some(value)) => say(Step::Value(Ok(value))),
                    // Cancelled: the window already knows.
                    Ok(None) => return,
                    Err(err) => say(Step::Value(Err(err.to_string()))),
                }
            }
            let _ = tx.send(Msg::HashesDone(id));
        });
    }

    /// The run `id` got this far with a file. What a cancelled one still says is dropped.
    pub(super) fn hash_step(&mut self, id: usize, at: usize, step: Step) {
        let hashes = &mut self.hashes;
        let Some(run) = hashes.run.as_mut().filter(|run| run.id == id) else {
            return;
        };
        run.file = at;
        match step {
            Step::Percent(percent) => run.percent = percent,
            Step::Value(value) => {
                if let Some(file) = hashes.files.get_mut(at) {
                    file.values.insert(run.algorithm, value);
                }
            }
        }
    }

    /// The run `id` is through its files: the next one's turn.
    pub(super) fn hashes_done(&mut self, id: usize) {
        if self.hashes.run.as_ref().is_some_and(|run| run.id == id) {
            self.next_hash();
        }
    }

    fn next_hash(&mut self) {
        self.hashes.run = None;
        if !self.hashes.waiting.is_empty() {
            let next = self.hashes.waiting.remove(0);
            self.start_hash(next);
        }
    }

    /// Cancel in `algorithm`'s row: the keyboard goes back to its button. With several files the
    /// values there are stay.
    pub(super) fn cancel_hash(
        &mut self,
        algorithm: Algorithm,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let several = self.lists_hashes();
        let hashes = &mut self.hashes;
        if !several {
            hashes.asked.retain(|a| *a != algorithm);
            hashes.waiting.retain(|a| *a != algorithm);
            if matches!(&hashes.stated, Stated::Checksum(stated, _) if *stated == algorithm) {
                hashes.stated = Stated::Nothing;
            }
        }
        if (hashes.run.as_ref()).is_some_and(|run| run.algorithm == algorithm) {
            hashes.stop();
            self.next_hash();
        }
        window.focus(&self.hashes.buttons[place(algorithm)], cx);
        cx.notify();
    }

    /// The text of the box to compare with changed. One pasted is compared at once; one that is
    /// typed, on Enter, as it is a checksum of another kind on the way.
    pub(super) fn stated_changed(&mut self, cx: &mut Context<Self>) {
        let text = self.hashes.input.read(cx).text().to_owned();
        let pasted = was_pasted(&self.hashes.typed, &text);
        self.hashes.typed = text;
        self.hashes.stated = Stated::Nothing;
        if pasted {
            self.compare_hash(cx);
        }
        cx.notify();
    }

    /// Compares the file with the value in the box: which checksum it is shows in its length, and
    /// that one is worked out.
    pub(super) fn compare_hash(&mut self, cx: &mut Context<Self>) {
        let text = self.hashes.input.read(cx).text().to_owned();
        if text.trim().is_empty() {
            return;
        }
        self.hashes.show_box.set(true);
        self.hashes.show_verdict.set(true);
        if let Some((algorithm, value)) = stated_in(&text) {
            self.hashes.stated = Stated::Checksum(algorithm, value);
            self.ask_hash(algorithm, cx);
        } else {
            self.hashes.stated = Stated::Unknown;
        }
        cx.notify();
    }

    /// Escape in the box empties it, and with nothing in it closes the window as everywhere else.
    pub(super) fn leave_stated(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.hashes.input.read(cx).text().is_empty() {
            self.close_window(window);
            return;
        }
        self.hashes
            .input
            .update(cx, |input, cx| input.set_text("", cx));
        self.hashes.typed.clear();
        self.hashes.stated = Stated::Nothing;
        cx.notify();
    }

    /// Up, Down, Page Up, Page Down, Home and End in the list of several files.
    pub(super) fn hash_list_key(&mut self, event: &gpui::KeyDownEvent, cx: &mut Context<Self>) {
        let hashes = &mut self.hashes;
        let count = hashes.files.len();
        let Some(to) = crate::keynav::list_step(&event.keystroke, hashes.cursor, count) else {
            return;
        };
        hashes.cursor = to;
        hashes.scroll.scroll_to_item(to, ScrollStrategy::Nearest);
        cx.stop_propagation();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::was_pasted;

    /// A key press adds a character at most, wherever it is typed; what is pasted adds more, also
    /// in place of something longer.
    #[test]
    fn pasted_text_is_told_from_typed_text() {
        for (before, after) in [
            ("", "a"),
            ("aa", "aaa"),
            ("ab", "axb"),
            ("abcdef", "x"),
            ("abcdef", ""),
            ("abc", "abc"),
            ("a", "a\u{96dc}"),
        ] {
            assert!(!was_pasted(before, after), "{before:?} to {after:?}");
        }
        for (before, after) in [("", "ab"), ("abcdefgh", "xyz"), ("ab", "axyb")] {
            assert!(was_pasted(before, after), "{before:?} to {after:?}");
        }
    }
}
