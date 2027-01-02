// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! The name conflict dialog: one per copy or move, listing every item whose name is taken where
//! it goes (nested ones by their path), with both sides' size and modified date and the newer one
//! marked. The buttons at the bottom answer and run at once (Keep both, Skip, Replace), so the
//! usual question takes one click. The job waits on its own thread for the answer
//! (`conflicts::settle_with_user`).
//!
//! With several items each row also has its own choice, none made at first. The buttons then
//! answer for all, or for the rest once some rows have one, and when every row has one only Start
//! is left.
//!
//! Like the confirmation dialog (`confirm.rs`) it covers the whole window and owns the keyboard
//! while open: Esc cancels (nothing runs), Up and Down move between items, Left and Right (or 1,
//! 2, 3) change the item's choice, and Ctrl+1, 2, 3 set every item's. With one item there is no
//! row choice: Left and Right move between the buttons, and 1, 2, 3 take the keyboard to one. A
//! click outside does nothing: the choices made so far stay. The list draws only the rows in view,
//! so thousands of conflicts stay smooth.
//!
//! Every button is a Tab stop, each row's choices too, and Enter and Space press the one with the
//! keyboard as a click does: Enter on the press, Space on the release, as in the confirmation
//! dialog. It opens with the keyboard on Keep both, which loses nothing, so a screen reader is in
//! it at once (#795). Enter with no button focused does the same (or Start), never Replace.
//!
//! Every choice made is read out, for one item or for all, the same one again too; after a choice
//! for all also that Start runs it, and the keyboard goes to Start, so the next Enter does. Enter
//! held down counts once, so it doesn't choose and start in one press.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::ops::Range;
use std::rc::Rc;

use arke_core::format::{format_count, format_size};
use gpui::{
    App, ClickEvent, Context, FocusHandle, KeyBinding, KeyDownEvent, KeyUpEvent, ScrollStrategy,
    SharedString, UniformListScrollHandle, Window, actions, anchored, deferred, div, point,
    prelude::*, px, uniform_list,
};

use super::Explorer;
use super::conflicts::{Ask, Choice, Conflict, Side};
use crate::a11y::A11yExt as _;
use crate::components::{Button, DialogButtons};
use crate::folder_icon::folder_icon;
use crate::keynav::KeyStop as _;
use crate::scrollbar::ScrollbarDrag;
use crate::shell::FileOp;
use crate::theme;

actions!(
    explorer,
    [
        ConflictGo,
        ConflictCancel,
        ConflictUp,
        ConflictDown,
        ConflictFirst,
        ConflictLast,
        ConflictPrevChoice,
        ConflictNextChoice,
        ConflictKeepBoth,
        ConflictReplace,
        ConflictSkip,
        ConflictKeepBothAll,
        ConflictReplaceAll,
        ConflictSkipAll,
    ]
);

const CONTEXT: &str = "ConflictDialog";

/// Rows shown at most before the list scrolls.
const ROWS_SHOWN: usize = 7;

pub(crate) fn bind_keys(cx: &mut App) {
    let at = Some(CONTEXT);
    cx.bind_keys([
        KeyBinding::new("enter", ConflictGo, at),
        KeyBinding::new("escape", ConflictCancel, at),
        KeyBinding::new("up", ConflictUp, at),
        KeyBinding::new("down", ConflictDown, at),
        KeyBinding::new("home", ConflictFirst, at),
        KeyBinding::new("end", ConflictLast, at),
        KeyBinding::new("left", ConflictPrevChoice, at),
        KeyBinding::new("right", ConflictNextChoice, at),
        KeyBinding::new("1", ConflictKeepBoth, at),
        KeyBinding::new("2", ConflictReplace, at),
        KeyBinding::new("3", ConflictSkip, at),
        KeyBinding::new("ctrl-1", ConflictKeepBothAll, at),
        KeyBinding::new("ctrl-2", ConflictReplaceAll, at),
        KeyBinding::new("ctrl-3", ConflictSkipAll, at),
    ]);
}

/// A row's height: the name and a line for each side.
fn row_h() -> gpui::Pixels {
    // The name and two detail lines, with room above and below so that a row's last line
    // doesn't read as the first of the next.
    theme::height_for_text(76., 3., 12.)
}

/// A button of the dialog, as the keyboard presses it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Press {
    /// A button that answers for every item without a choice, and runs.
    Run(Choice),
    /// Row `.0`'s choice `.1` (an index into [`Choice::ALL`]).
    Row(usize, usize),
    Cancel,
    /// Start: every item has its choice.
    Go,
}

/// The open dialog.
struct Dialog {
    ask: Box<Ask>,
    /// One per conflict, in the list's order; `None` until the user chose for that item.
    choices: Vec<Option<Choice>>,
    /// The row the keys act on.
    cursor: usize,
    title: SharedString,
    body: SharedString,
    focus: FocusHandle,
    /// Each button's focus, so the keys know which one they press. The rows' are made as the rows
    /// are drawn.
    keys: RefCell<HashMap<Press, FocusHandle>>,
    /// The button Space went down on; it is pressed when Space comes up on it.
    space_down: Option<Press>,
    /// What a screen reader is told about the last choice, and how many there were, so the same
    /// choice again is read out again.
    said: (usize, Option<String>),
    scroll: UniformListScrollHandle,
    scrollbar: ScrollbarDrag,
}

impl Dialog {
    /// One item: its answer is the button pressed, with no choice on the row.
    const fn single(&self) -> bool {
        self.choices.len() == 1
    }

    /// How many items have no choice yet.
    fn unanswered(&self) -> usize {
        self.choices.iter().filter(|c| c.is_none()).count()
    }

    /// Some item without a choice may be replaced.
    fn offers_replace(&self) -> bool {
        self.choices
            .iter()
            .zip(&self.ask.scan.conflicts)
            .any(|(slot, conflict)| slot.is_none() && conflict.allows(Choice::Replace))
    }

    /// Each item's own choice, `rest` for those without one; Keep both where `rest` isn't
    /// offered, which loses nothing.
    fn answers(&self, rest: Choice) -> Vec<Choice> {
        self.choices
            .iter()
            .zip(&self.ask.scan.conflicts)
            .map(|(slot, conflict)| {
                slot.unwrap_or(if conflict.allows(rest) {
                    rest
                } else {
                    Choice::KeepBoth
                })
            })
            .collect()
    }

    /// Reads `text` out.
    fn say(&mut self, text: String) {
        self.said = (self.said.0 + 1, Some(text));
    }

    /// The focus of `press`'s button, made the first time it is asked for: a Tab stop (an
    /// element's `tab_index` doesn't make a focus it is given one, only one it makes itself).
    fn key(&self, press: Press, cx: &App) -> FocusHandle {
        self.keys
            .borrow_mut()
            .entry(press)
            .or_insert_with(|| cx.focus_handle().tab_stop(true))
            .clone()
    }

    /// The button with the keyboard, if one has it.
    fn keyboard_on(&self, window: &Window) -> Option<Press> {
        self.keys
            .borrow()
            .iter()
            .find(|(_, focus)| focus.is_focused(window))
            .map(|(press, _)| *press)
    }
}

/// The dialog's own state: the one open and the jobs waiting to ask. Only this module changes it.
pub(crate) struct Asks {
    open: Option<Dialog>,
    waiting: VecDeque<Box<Ask>>,
}

impl Asks {
    pub(super) const fn new() -> Self {
        Self {
            open: None,
            waiting: VecDeque::new(),
        }
    }

    /// The dialog is open.
    pub(super) const fn is_open(&self) -> bool {
        self.open.is_some()
    }
}

/// The dialog's title and text for `ask`: which names are taken where, and a line saying that
/// folders merge when some do.
fn question(ask: &Ask) -> (String, String) {
    let scan = &ask.scan;
    let dest = match &scan.op {
        FileOp::Copy { dest, .. } | FileOp::Move { dest, .. } => arke_core::path::shown_name(dest),
        _ => String::new(),
    };
    if let ([one], true) = (scan.conflicts.as_slice(), scan.changed_there) {
        let body = t!("save_back.changed", name = one.rel);
        return (
            t!("save_back.changed_title").into_owned(),
            body.into_owned(),
        );
    }
    let mut body = match scan.conflicts.as_slice() {
        [one] => t!("conflict.one", name = one.rel, dest = dest),
        many => t!(
            "conflict.many",
            count = format_count(many.len()),
            dest = dest
        ),
    }
    .into_owned();
    if scan.merges {
        body.push_str(&t!("confirm.gap"));
        body.push_str(&t!("conflict.merged"));
    }
    let title = if scan.conflicts.len() == 1 {
        t!("conflict.title_one")
    } else {
        t!("conflict.title")
    };
    (title.into_owned(), body)
}

/// "12 KB · 1/2/2026 10:00" for a file, "Folder · ..." for a folder.
fn details(side: &Side, time: &dyn Fn(std::time::SystemTime) -> String) -> String {
    let what = if side.is_dir {
        t!("conflict.folder").into_owned()
    } else {
        format_size(side.size)
    };
    match side.modified {
        Some(modified) => format!("{what}{}{}", t!("ops.separator"), time(modified)),
        None => what,
    }
}

/// The lines under an item's name, of its two sides' [`details`]: what comes in and what is there,
/// or what was saved and what the server has (`changed_there`).
fn side_lines([incoming, existing]: [String; 2], changed_there: bool) -> [String; 2] {
    let lines = if changed_there {
        [
            t!("save_back.mine", details = incoming),
            t!("save_back.theirs", details = existing),
        ]
    } else {
        [
            t!("conflict.incoming", details = incoming),
            t!("conflict.existing", details = existing),
        ]
    };
    lines.map(std::borrow::Cow::into_owned)
}

fn choice_label(choice: Choice) -> String {
    match choice {
        Choice::KeepBoth => t!("conflict.keep_both"),
        Choice::Replace => t!("conflict.replace"),
        Choice::Skip => t!("conflict.skip"),
    }
    .into_owned()
}

impl Explorer {
    /// A job asks about the names taken in its destination: the dialog opens on the next frame
    /// (see [`Self::poll_conflict_ask`]), after any open before it.
    pub(super) fn handle_conflict_ask(&mut self, ask: Box<Ask>, cx: &mut Context<Self>) {
        self.confirm_dialog.conflicts.waiting.push_back(ask);
        // Drawn only while this pane is: in a tab in the background the job would wait unseen
        // (its turn on the drive can come long after the paste, #642).
        cx.emit(super::ExplorerEvent::ConflictAsked);
        cx.notify();
    }

    /// Opens the next question once no other dialog is open, and closes one whose job was
    /// cancelled meanwhile (in the operation center). Called during render, since the dialog
    /// takes focus.
    pub(super) fn poll_conflict_ask(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use std::sync::atomic::Ordering;
        let cancelled = self
            .confirm_dialog
            .conflicts
            .open
            .as_ref()
            .is_some_and(|open| open.ask.progress.cancel.load(Ordering::Relaxed));
        if cancelled {
            self.answer_conflicts(None, window, cx);
            return;
        }
        if self.confirm_dialog.is_open() {
            return;
        }
        let asks = &mut self.confirm_dialog.conflicts;
        while let Some(ask) = asks.waiting.pop_front() {
            if ask.progress.cancel.load(Ordering::Relaxed) {
                let _ = ask.reply.send(None);
                continue;
            }
            let (title, body) = question(&ask);
            let open = Dialog {
                choices: vec![None; ask.scan.conflicts.len()],
                ask,
                cursor: 0,
                title: title.into(),
                body: body.into(),
                focus: cx.focus_handle(),
                keys: RefCell::default(),
                space_down: None,
                said: (0, None),
                scroll: UniformListScrollHandle::new(),
                scrollbar: ScrollbarDrag::default(),
            };
            // The keyboard starts on a button (#795), the one that loses nothing.
            window.focus(&open.key(Press::Run(Choice::KeepBoth), cx), cx);
            asks.open = Some(open);
            cx.notify();
            break;
        }
    }

    /// Closes the dialog with `answer` (`None` is Cancel) for the job waiting on it.
    fn answer_conflicts(
        &mut self,
        answer: Option<Vec<Choice>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(open) = self.confirm_dialog.conflicts.open.take() else {
            return;
        };
        if let Some(choices) = &answer {
            // Kept with the job: run again as administrator, it doesn't ask again (#586).
            let answers = open
                .ask
                .scan
                .conflicts
                .iter()
                .cloned()
                .zip(choices.iter().copied());
            crate::op_center::OpCenter::remember_answers(cx, &open.ask.progress, answers.collect());
        }
        // The job may have stopped meanwhile: then nobody waits for the answer.
        let _ = open.ask.reply.send(answer);
        window.focus(&self.list_focus, cx);
        cx.notify();
    }

    fn conflict_go(&mut self, _: &ConflictGo, window: &mut Window, cx: &mut Context<Self>) {
        self.conflict_run(Choice::KeepBoth, window, cx);
    }

    /// Runs with each item's own choice, and `rest` for those without one.
    fn conflict_run(&mut self, rest: Choice, window: &mut Window, cx: &mut Context<Self>) {
        let answers = self
            .confirm_dialog
            .conflicts
            .open
            .as_ref()
            .map(|open| open.answers(rest));
        if let Some(answers) = answers {
            self.answer_conflicts(Some(answers), window, cx);
        }
    }

    fn conflict_cancel(&mut self, _: &ConflictCancel, window: &mut Window, cx: &mut Context<Self>) {
        self.answer_conflicts(None, window, cx);
    }

    /// What a click on `press`'s button runs.
    fn conflict_press(&mut self, press: Press, window: &mut Window, cx: &mut Context<Self>) {
        match press {
            Press::Run(rest) => self.conflict_run(rest, window, cx),
            Press::Row(ix, k) => {
                if let Some(choice) = Choice::ALL.get(k).copied() {
                    self.choose_conflict(ix, choice, true, window, cx);
                }
            }
            Press::Cancel => self.conflict_cancel(&ConflictCancel, window, cx),
            Press::Go => self.conflict_go(&ConflictGo, window, cx),
        }
    }

    /// Enter presses the button with the keyboard at once, Space when it comes up (#795). Before
    /// the button's own handling, so neither presses it twice; Enter with no button focused is
    /// the dialog's (`ConflictGo`).
    fn conflict_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(open) = self.confirm_dialog.conflicts.open.as_mut() else {
            return;
        };
        let plain = !event.keystroke.modifiers.modified();
        match event.keystroke.key.as_str() {
            "enter" if plain => {
                if let Some(press) = open.keyboard_on(window) {
                    cx.stop_propagation();
                    open.space_down = None;
                    // A held key repeats: the first press counts.
                    if !event.is_held {
                        self.conflict_press(press, window, cx);
                    }
                }
            }
            "space" if plain => {
                if let Some(press) = open.keyboard_on(window) {
                    cx.stop_propagation();
                    // A held key repeats: the first press counts.
                    if !event.is_held {
                        open.space_down = Some(press);
                    }
                }
            }
            _ => open.space_down = None,
        }
    }

    fn conflict_key_up(&mut self, event: &KeyUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key != "space" {
            return;
        }
        let Some(open) = self.confirm_dialog.conflicts.open.as_mut() else {
            return;
        };
        let Some(press) = open.space_down.take() else {
            return;
        };
        cx.stop_propagation();
        // Still on the button it went down on.
        if open.keyboard_on(window) == Some(press) {
            self.conflict_press(press, window, cx);
        }
    }

    /// Moves the keys' row to `to` (clamped) and keeps it in view.
    fn conflict_cursor(&mut self, to: impl FnOnce(usize, usize) -> usize, cx: &mut Context<Self>) {
        let Some(open) = self.confirm_dialog.conflicts.open.as_mut() else {
            return;
        };
        let count = open.choices.len();
        if count == 0 {
            return;
        }
        open.cursor = to(open.cursor, count).min(count - 1);
        open.scroll
            .scroll_to_item(open.cursor, ScrollStrategy::Nearest);
        cx.notify();
    }

    /// Up, Down, Home and End move through the list: the keyboard goes to the dialog from a
    /// button, so a screen reader reads the row they reach (#795).
    fn keys_to_list(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(open) = self.confirm_dialog.conflicts.open.as_ref()
            && !open.focus.is_focused(window)
        {
            window.focus(&open.focus, cx);
        }
    }

    fn conflict_up(&mut self, _: &ConflictUp, window: &mut Window, cx: &mut Context<Self>) {
        self.keys_to_list(window, cx);
        self.conflict_cursor(|at, _| at.saturating_sub(1), cx);
    }

    fn conflict_down(&mut self, _: &ConflictDown, window: &mut Window, cx: &mut Context<Self>) {
        self.keys_to_list(window, cx);
        self.conflict_cursor(|at, _| at + 1, cx);
    }

    fn conflict_first(&mut self, _: &ConflictFirst, window: &mut Window, cx: &mut Context<Self>) {
        self.keys_to_list(window, cx);
        self.conflict_cursor(|_, _| 0, cx);
    }

    fn conflict_last(&mut self, _: &ConflictLast, window: &mut Window, cx: &mut Context<Self>) {
        self.keys_to_list(window, cx);
        self.conflict_cursor(|_, count| count, cx);
    }

    /// Sets row `ix`'s choice, if that item allows it. A click on the choice it has takes it
    /// back (`toggle`); the keys only set.
    fn choose_conflict(
        &mut self,
        ix: usize,
        choice: Choice,
        toggle: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(open) = self.confirm_dialog.conflicts.open.as_mut() else {
            return;
        };
        let (Some(conflict), Some(slot)) =
            (open.ask.scan.conflicts.get(ix), open.choices.get_mut(ix))
        else {
            return;
        };
        if conflict.allows(choice) {
            *slot = (!toggle || *slot != Some(choice)).then_some(choice);
            open.cursor = ix;
        }
        // What it has now: its own still, when it doesn't allow the one asked for.
        let now = *slot;
        let now = now.map_or_else(
            || tn!("conflict.unanswered", open.unanswered()).into_owned(),
            choice_label,
        );
        let said = crate::a11y::item_label(&conflict.rel, &[now]);
        open.say(said);
        self.keep_keyboard(window, cx);
        cx.notify();
    }

    /// The buttons change with the choices: the keyboard leaves one that goes away.
    fn keep_keyboard(&self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = self.confirm_dialog.conflicts.open.as_ref() else {
            return;
        };
        let to = match open.keyboard_on(window) {
            Some(Press::Run(_)) if open.unanswered() == 0 => Press::Go,
            Some(Press::Run(Choice::Replace)) if !open.offers_replace() => {
                Press::Run(Choice::KeepBoth)
            }
            _ => return,
        };
        window.focus(&open.key(to, cx), cx);
    }

    /// With one item the buttons are its answers: the keys of a choice take the keyboard to one,
    /// so Enter is what runs it. `false` with several items.
    fn keys_to_answer(&self, choice: Choice, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(open) = self.confirm_dialog.conflicts.open.as_ref() else {
            return false;
        };
        if !open.single() {
            return false;
        }
        if open.ask.scan.conflicts.iter().all(|c| c.allows(choice)) {
            window.focus(&open.key(Press::Run(choice), cx), cx);
        }
        true
    }

    /// Sets the choice of the keys' row.
    fn choose_at_cursor(&mut self, choice: Choice, window: &mut Window, cx: &mut Context<Self>) {
        if self.keys_to_answer(choice, window, cx) {
            return;
        }
        if let Some(at) = self
            .confirm_dialog
            .conflicts
            .open
            .as_ref()
            .map(|o| o.cursor)
        {
            self.choose_conflict(at, choice, false, window, cx);
        }
    }

    /// The keys' row takes the choice before or after its own (skipping one it doesn't allow),
    /// the first or the last one when it has none. With one item they move between the buttons.
    fn step_choice(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = self.confirm_dialog.conflicts.open.as_ref() else {
            return;
        };
        if open.single() {
            let scope = open.focus.clone();
            if forward {
                crate::keynav::next_within(&scope, window, cx);
            } else {
                crate::keynav::prev_within(&scope, window, cx);
            }
            return;
        }
        let at = open.cursor;
        let (Some(conflict), Some(current)) =
            (open.ask.scan.conflicts.get(at), open.choices.get(at))
        else {
            return;
        };
        let allowed: Vec<Choice> = Choice::ALL
            .into_iter()
            .filter(|c| conflict.allows(*c))
            .collect();
        let now = current.and_then(|current| allowed.iter().position(|c| *c == current));
        let next = match now {
            Some(now) if forward => (now + 1).min(allowed.len() - 1),
            Some(now) => now.saturating_sub(1),
            None if forward => 0,
            None => allowed.len().saturating_sub(1),
        };
        if let Some(choice) = allowed.get(next).copied() {
            self.choose_conflict(at, choice, false, window, cx);
        }
    }

    /// Every row takes `choice`; a row that doesn't allow it (Replace for a file against a
    /// folder) keeps its own, or both. The keyboard goes to Start.
    fn choose_all(&mut self, choice: Choice, window: &mut Window, cx: &mut Context<Self>) {
        if self.keys_to_answer(choice, window, cx) {
            return;
        }
        let Some(open) = self.confirm_dialog.conflicts.open.as_mut() else {
            return;
        };
        let mut set = 0;
        for (slot, conflict) in open.choices.iter_mut().zip(&open.ask.scan.conflicts) {
            if conflict.allows(choice) {
                *slot = Some(choice);
                set += 1;
            } else {
                slot.get_or_insert(Choice::KeepBoth);
            }
        }
        let total = open.choices.len();
        let count = if set == total {
            format_count(set)
        } else {
            format!("{} / {}", format_count(set), format_count(total))
        };
        open.say(
            t!(
                "conflict.said_all",
                count = count,
                choice = choice_label(choice),
                go = t!("conflict.start")
            )
            .into_owned(),
        );
        window.focus(&open.key(Press::Go, cx), cx);
        cx.notify();
    }

    /// The open dialog's rows and their choices (tests): the item's path from the destination,
    /// whether it may be replaced, and its choice.
    #[cfg(test)]
    pub(crate) fn conflict_rows(&self) -> Option<Vec<(String, bool, Option<Choice>)>> {
        let open = self.confirm_dialog.conflicts.open.as_ref()?;
        Some(
            open.ask
                .scan
                .conflicts
                .iter()
                .zip(&open.choices)
                .map(|(c, choice)| (c.rel.to_string(), c.replaceable, *choice))
                .collect(),
        )
    }

    /// The open dialog's text and the keys' row (tests).
    #[cfg(test)]
    pub(crate) fn conflict_text(&self) -> Option<(String, String, usize)> {
        let open = self.confirm_dialog.conflicts.open.as_ref()?;
        Some((open.title.to_string(), open.body.to_string(), open.cursor))
    }

    /// The veil and the dialog, while one is open.
    pub(super) fn render_conflicts(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let open = self.confirm_dialog.conflicts.open.as_ref()?;
        let viewport = window.viewport_size();
        let margin = theme::s_24();
        let count = open.choices.len();
        let list = uniform_list(
            "conflict-rows",
            count,
            cx.processor(move |this, range: Range<usize>, _, cx| {
                this.render_conflict_rows(range, cx)
            }),
        )
        .track_scroll(&open.scroll)
        .size_full();
        // Its lines above and below are part of its height: without them the last row is cut and
        // a list with room for all of its rows scrolls.
        let lines = px(2.);
        let list_h = row_h() * count.min(ROWS_SHOWN) as f32 + lines;
        let dialog = crate::components::Dialog::new("conflict-dialog", open.title.clone())
            .message(open.body.clone())
            .viewport(viewport)
            .key_context(CONTEXT)
            .focus_scope(&open.focus)
            .capture_key_down(cx.listener(Self::conflict_key_down))
            .capture_key_up(cx.listener(Self::conflict_key_up))
            .on_action(cx.listener(Self::conflict_go))
            .on_action(cx.listener(Self::conflict_cancel))
            .on_action(cx.listener(Self::conflict_up))
            .on_action(cx.listener(Self::conflict_down))
            .on_action(cx.listener(Self::conflict_first))
            .on_action(cx.listener(Self::conflict_last))
            .on_action(cx.listener(|this, _: &ConflictPrevChoice, window, cx| {
                this.step_choice(false, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ConflictNextChoice, window, cx| {
                this.step_choice(true, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ConflictKeepBoth, window, cx| {
                this.choose_at_cursor(Choice::KeepBoth, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ConflictReplace, window, cx| {
                this.choose_at_cursor(Choice::Replace, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ConflictSkip, window, cx| {
                this.choose_at_cursor(Choice::Skip, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ConflictKeepBothAll, window, cx| {
                this.choose_all(Choice::KeepBoth, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ConflictReplaceAll, window, cx| {
                this.choose_all(Choice::Replace, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ConflictSkipAll, window, cx| {
                this.choose_all(Choice::Skip, window, cx);
            }))
            // Wider than a form: each row has its name, both sides' details and its choices.
            .w(theme::width_for_text(640.))
            .max_w(viewport.width - margin * 2.)
            .max_h(viewport.height - margin * 2.)
            .a11y_announce_each(open.said.0, || open.said.1.clone())
            .child(
                div()
                    .id("conflict-list")
                    .a11y_list(|| t!("conflict.list").into_owned(), count)
                    .relative()
                    .w_full()
                    .h(list_h)
                    .min_h(row_h() + lines)
                    .flex_shrink(1.)
                    .border_t_1()
                    .border_b_1()
                    .border_color(theme::line())
                    .child(list)
                    .child(crate::scrollbar::scrollbar(
                        open.scroll.0.borrow().base_handle.clone(),
                        Rc::clone(&open.scrollbar),
                    )),
            )
            .buttons(Self::conflict_buttons(open, cx));
        // The veil covers the whole window and takes every press, hover and wheel turn, so
        // nothing behind it can be clicked or changed. A press on it does nothing (no
        // `on_dismiss`): the choices made so far are worth keeping.
        Some(
            deferred(anchored().position(point(px(0.), px(0.))).child(dialog))
                .with_priority(2)
                .into_any_element(),
        )
    }

    /// Cancel, apart at the left, and the answers: they run at once, for every item without a
    /// choice; Start alone once every item has one.
    fn conflict_buttons(open: &Dialog, cx: &mut Context<Self>) -> DialogButtons {
        let single = open.single();
        let unanswered = open.unanswered();
        let chosen = open.choices.len() - unanswered;
        let button = |id: &'static str, press: Press, label: std::borrow::Cow<'_, str>| {
            Button::new(id, label.into_owned())
                .track_focus(&open.key(press, cx))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.conflict_press(press, window, cx);
                }))
        };
        // What is to be saved back stays unsent without an answer, and is asked about again.
        let saving = open.ask.scan.changed_there;
        let cancel = if saving {
            t!("save_back.later")
        } else {
            t!("confirm.cancel")
        };
        let cancel = button("conflict-cancel", Press::Cancel, cancel);
        if unanswered == 0 {
            let start = button("conflict-go", Press::Go, t!("conflict.start"));
            return DialogButtons::new(cancel, start).cancel_apart().flex_none();
        }
        let (keep, skip, replace) = if saving {
            (
                t!("save_back.keep_both"),
                t!("save_back.leave"),
                t!("conflict.replace"),
            )
        } else if single {
            (
                t!("conflict.keep_both"),
                t!("conflict.skip"),
                t!("conflict.replace"),
            )
        } else if chosen == 0 {
            (
                t!("conflict.all_keep_both"),
                t!("conflict.all_skip"),
                t!("conflict.all_replace"),
            )
        } else {
            (
                t!("conflict.rest_keep_both"),
                t!("conflict.rest_skip"),
                t!("conflict.rest_replace"),
            )
        };
        let keep = button("conflict-keep", Press::Run(Choice::KeepBoth), keep);
        let skip = button("conflict-skip", Press::Run(Choice::Skip), skip);
        let buttons = if open.offers_replace() {
            let replace = button("conflict-replace", Press::Run(Choice::Replace), replace);
            // The pointer doesn't go to Replace by itself: one click there would write over.
            DialogButtons::new(cancel, replace)
                .between(keep)
                .between(skip)
                .default_cancel(true)
        } else {
            DialogButtons::new(cancel, skip).between(keep)
        };
        buttons
            .cancel_apart()
            .when(chosen > 0, |d| {
                d.child(
                    div()
                        .text_size(theme::fs_12())
                        .text_color(theme::text_muted())
                        .child(tn!("conflict.unanswered", unanswered).into_owned()),
                )
            })
            .flex_none()
    }

    /// The rows in view.
    fn render_conflict_rows(
        &mut self,
        range: Range<usize>,
        cx: &mut Context<Self>,
    ) -> Vec<gpui::AnyElement> {
        let Some(open) = self.confirm_dialog.conflicts.open.as_ref() else {
            return Vec::new();
        };
        let shell = &self.services.shell;
        let time = |at: std::time::SystemTime| shell.format_time(at);
        let single = open.single();
        range
            .filter_map(|ix| {
                let conflict = open.ask.scan.conflicts.get(ix)?;
                let choice = *open.choices.get(ix)?;
                let at_cursor = open.cursor == ix;
                // Marked only where the times shown differ: a few seconds apart reads as the same.
                let newer = conflict.incoming_newer().filter(|_| {
                    let shown = |side: &Side| side.modified.map(&time);
                    shown(&conflict.incoming) != shown(&conflict.existing)
                });
                let line = |label: String, mark: bool| {
                    div()
                        .flex()
                        .min_w_0()
                        .gap(theme::s_4())
                        .text_size(theme::fs_12())
                        .text_color(theme::text_muted())
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .child(div().min_w_0().truncate().child(label))
                        .when(mark, |d| {
                            d.child(
                                div()
                                    .flex_none()
                                    .text_color(theme::signal())
                                    .font_weight(theme::FW_STRONG)
                                    .child(t!("conflict.newer").into_owned()),
                            )
                        })
                };
                let sides = [&conflict.incoming, &conflict.existing];
                let sides = sides.map(|side| details(side, &time));
                let [incoming, existing] = side_lines(sides, open.ask.scan.changed_there);
                let label = {
                    let name = conflict.rel.to_string();
                    let (incoming, existing) = (incoming.clone(), existing.clone());
                    let choice = choice.map_or_default(choice_label);
                    move || crate::a11y::item_label(&name, &[incoming, existing, choice])
                };
                let row = div()
                    .id(("conflict-row", ix))
                    .debug_selector(move || format!("conflict-row-{ix}"))
                    .a11y_item(ix, false, at_cursor, label)
                    .w_full()
                    .h(row_h())
                    .pl(theme::s_8())
                    // Clear of the scrollbar of a long list.
                    .pr(theme::s_12())
                    .flex()
                    .items_center()
                    .gap(theme::s_12())
                    .rounded(theme::r_8())
                    // One item isn't picked from a list.
                    .when(!single && at_cursor, |d| d.bg(theme::selection()))
                    .when(!single && !at_cursor, |d| d.hover(|s| s.bg(theme::wash())))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.conflict_cursor(|_, _| ix, cx);
                    }))
                    .child(if conflict.incoming.is_dir {
                        folder_icon(&self.media, conflict.source.as_path(), theme::icon_lg())
                            .into_any_element()
                    } else {
                        super::path_icon(std::path::Path::new(&*conflict.rel), theme::icon_lg())
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(theme::s_2())
                            .child(
                                div()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    // A long path keeps its end: the item's own name.
                                    .text_ellipsis_start()
                                    .child(SharedString::from(conflict.rel.to_string())),
                            )
                            .child(line(incoming, newer == Some(true)))
                            .child(line(existing, newer == Some(false))),
                    )
                    .when(!single, |d| {
                        d.child(Self::render_choices(ix, conflict, choice, open, cx))
                    });
                Some(row.into_any_element())
            })
            .collect()
    }

    /// A row's choices as a segmented control; one the item doesn't allow is dimmed. Each one it
    /// allows is a Tab stop, which Enter and Space press (`conflict_key_down`, #795).
    fn render_choices(
        ix: usize,
        conflict: &Conflict,
        current: Option<Choice>,
        open: &Dialog,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        crate::components::Segmented::new()
            .into_div()
            // Enter on a choice presses it, not Go.
            .key_context(crate::components::dialog::BUTTONS_CONTEXT)
            .flex_none()
            .items_center()
            .children(Choice::ALL.into_iter().enumerate().map(|(k, choice)| {
                let active = current == Some(choice);
                let enabled = conflict.allows(choice);
                let label = choice_label(choice);
                let key = enabled.then(|| open.key(Press::Row(ix, k), cx));
                div()
                    .id(("conflict-choice", ix * Choice::ALL.len() + k))
                    .debug_selector(move || format!("conflict-{ix}-{k}"))
                    .a11y(gpui::Role::RadioButton, label.clone())
                    .when_some(key, |d, key| d.track_focus(&key).key_stop())
                    .aria_toggled(crate::a11y::toggled(active))
                    .a11y_disabled(!enabled)
                    .h(super::viewopts::segment_h())
                    .px(theme::s_8())
                    .flex()
                    .items_center()
                    .text_size(theme::fs_12())
                    .whitespace_nowrap()
                    .when(active || enabled, |d| {
                        crate::components::segment(d, active, theme::text_subtle())
                    })
                    .when(enabled, |d| {
                        let dialog = open.focus.clone();
                        // A click hands the keyboard back to the dialog, so Enter then runs it.
                        d.cursor_pointer().on_click(cx.listener(
                            move |this, event: &ClickEvent, window, cx| {
                                this.choose_conflict(ix, choice, true, window, cx);
                                if !event.is_keyboard() {
                                    window.focus(&dialog, cx);
                                }
                            },
                        ))
                    })
                    .when(!enabled, |d| d.text_color(theme::text_disabled()))
                    .child(label)
            }))
    }
}
