// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! The page several items are renamed on (#506). It takes the place of the list, and shows what
//! each item would be called as the boxes above are filled in.
//!
//! - What the names are is worked out in `rules.rs`, and names that clash are numbered by the same
//!   code as a rename in the list (`ops/batch_names.rs`). Both run when something changed, not when
//!   the page is drawn.
//! - Any one of the new names can be typed by hand; the boxes then leave it alone.
//! - It is a page of the folder it was opened on: going anywhere else, or searching, closes it.
//! - Whatever gives the pane the keyboard gives it to the page: its root has the list's focus
//!   handle, and [`Explorer::sync_batch_rename`] hands the keyboard on to the control that had it.

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use arke_core::Entry;
use arke_core::path::JoinName as _;
use arke_core::thumbs::THUMBNAIL_SIZE;
use gpui::{
    App, AppContext as _, Context, Entity, FocusHandle, Focusable as _, KeyBinding, MouseDownEvent,
    Pixels, ScrollStrategy, SharedString, Subscription, UniformListScrollHandle, Window, actions,
};

use self::rules::{ByHand, Insert, Item, Lacks, Letters, Made, Mode, Outcome, Rules, Taken};
use self::used::UsedRenames;
use super::Explorer;
use super::ops::{BatchRename, BatchRenameFiles, RenameFile, TakenNames};
use super::view::name_text::NamePlace;
use crate::keynav::{next_within, prev_within};
use crate::media::MediaKey;
use crate::text_input::{InputEvent, PastedLines, TextInput};

mod draw;
mod menus;
mod rules;
pub(crate) mod used;

actions!(
    batch_rename,
    [
        /// Tab: the next control of the page, or the next name while one is typed.
        PageNext,
        /// Shift+Tab: the one before.
        PagePrev,
        /// Up while a name is typed: the name above.
        NameUp,
        /// Down while a name is typed: the name below.
        NameDown,
        /// Escape: back to the list, or out of the name typed.
        PageLeave,
        /// Up in one of the page's menus.
        ChoiceUp,
        /// Down there.
        ChoiceDown,
        /// Enter, Space: takes the row the keyboard is on.
        ChoiceTake,
        /// Escape, Tab: closes the menu.
        ChoiceLeave
    ]
);

const PAGE: &str = "BatchRename";
const MENU: &str = "BatchRenameMenu";

pub(super) fn bind_keys(cx: &mut App) {
    let page = Some(PAGE);
    let menu = Some(MENU);
    cx.bind_keys([
        KeyBinding::new("tab", PageNext, page),
        KeyBinding::new("shift-tab", PagePrev, page),
        KeyBinding::new("up", NameUp, page),
        KeyBinding::new("down", NameDown, page),
        KeyBinding::new("escape", PageLeave, page),
        KeyBinding::new("up", ChoiceUp, menu),
        KeyBinding::new("down", ChoiceDown, menu),
        KeyBinding::new("enter", ChoiceTake, menu),
        KeyBinding::new("space", ChoiceTake, menu),
        KeyBinding::new("escape", ChoiceLeave, menu),
        KeyBinding::new("tab", ChoiceLeave, menu),
        KeyBinding::new("shift-tab", ChoiceLeave, menu),
    ]);
}

/// A box of the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Field {
    Name,
    Number,
    Find,
    To,
    Before,
    After,
}

impl Field {
    const ALL: [Self; 6] = [
        Self::Name,
        Self::Number,
        Self::Find,
        Self::To,
        Self::Before,
        Self::After,
    ];

    /// The one a mode starts with.
    const fn first_of(mode: Mode) -> Option<Self> {
        match mode {
            Mode::Name => Some(Self::Name),
            Mode::Replace => Some(Self::Find),
            Mode::Add => Some(Self::Before),
            Mode::Case => None,
        }
    }

    /// What can be put into it.
    fn inserts(self) -> &'static [Insert] {
        match self {
            Self::Name => &Insert::ALL,
            // The name the item has is there anyway.
            Self::To | Self::Before | Self::After => &Insert::ALL[..3],
            Self::Number | Self::Find => &[],
        }
    }

    fn placeholder(self) -> SharedString {
        match self {
            Self::Name => t!("rename_many.name"),
            Self::Number => t!("rename_many.no_numbers"),
            Self::Find => t!("rename_many.find"),
            Self::To => t!("rename_many.to"),
            Self::Before => t!("rename_many.before"),
            Self::After => t!("rename_many.after"),
        }
        .into_owned()
        .into()
    }

    const fn text_of(self, rules: &mut Rules) -> &mut String {
        match self {
            Self::Name => &mut rules.name,
            Self::Number => &mut rules.number,
            Self::Find => &mut rules.find,
            Self::To => &mut rules.to,
            Self::Before => &mut rules.before,
            Self::After => &mut rules.after,
        }
    }
}

/// The page's boxes, in the order of [`Field::ALL`].
struct Boxes([Entity<TextInput>; 6]);

impl Boxes {
    const fn of(&self, field: Field) -> &Entity<TextInput> {
        &self.0[field as usize]
    }
}

/// The new name being typed by hand.
struct Cell {
    at: usize,
    input: Entity<TextInput>,
    _heard: [Subscription; 2],
}

/// The page while it is open.
pub(super) struct Page {
    /// Where it was opened: the folder shown, or the top of the search, and what was typed in the
    /// search box.
    dir: PathBuf,
    search: bool,
    query: String,
    /// What is renamed, in the order shown.
    entries: Arc<Vec<Entry>>,
    items: Vec<Item>,
    /// What the photo reader knew when the items were last told the day they were taken.
    days: Option<u64>,
    rules: Rules,
    by_hand: ByHand,
    /// How many names were pasted into the name box, while they are what the items get.
    pasted: Option<usize>,
    /// What becomes of each item, names that clash numbered.
    made: Vec<Made>,
    sum: Sum,
    /// What is looked for isn't a regular expression (yet).
    bad_pattern: bool,
    batch: Box<BatchRename>,
    names: Vec<String>,
    /// The names in the items' folders, as the list `listed` has them.
    taken: TakenNames,
    listed: Option<Arc<Vec<Entry>>>,
    boxes: Boxes,
    cell: Option<Cell>,
    menu: Option<menus::Menu>,
    /// The menu the press now being handled closed.
    shut: Option<menus::Kind>,
    /// Some of the items may show a picture of what is in them.
    pictures: bool,
    modes: FocusHandle,
    list: FocusHandle,
    go: FocusHandle,
    /// The control the keyboard was on last: gets it back when the page does.
    last: FocusHandle,
    /// The name the arrows are on.
    at: usize,
    /// Part of a name an item has is being selected with the mouse.
    picking: Option<Picking>,
    scroll: UniformListScrollHandle,
    bar: crate::scrollbar::ScrollbarDrag,
    _heard: Vec<Subscription>,
}

/// Selecting part of the name item `at` has: what the press took of it (nothing, or a word), and
/// where the name is drawn.
struct Picking {
    at: usize,
    from: Range<usize>,
    place: NamePlace,
    /// Something was selected.
    took: bool,
}

/// How many of the items are what.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Sum {
    renamed: usize,
    left: usize,
    numbered: usize,
    /// Something of the item's own is still being read.
    unread: usize,
    /// It can't have the name.
    invalid: usize,
}

impl Sum {
    fn of(made: &[Made]) -> Self {
        let mut sum = Self::default();
        for made in made {
            match made.outcome {
                Outcome::Renamed => sum.renamed += 1,
                Outcome::Same | Outcome::Lacks(Lacks::None(_)) => sum.left += 1,
                Outcome::Lacks(Lacks::Unread(_)) => sum.unread += 1,
                Outcome::Invalid(_) => sum.invalid += 1,
            }
            sum.numbered += usize::from(made.numbered);
        }
        sum
    }
}

impl Page {
    /// Works out the names again.
    fn work_out(&mut self) {
        let made = self.rules.names(&self.items, &self.by_hand);
        self.bad_pattern = made.is_err();
        let mut made = made.unwrap_or_else(|_bad| {
            self.items
                .iter()
                .map(|item| Made::left(item, Outcome::Same))
                .collect()
        });
        let wanted = made
            .iter()
            .zip(&self.items)
            .map(|(made, item)| {
                if made.renames() {
                    made.name.clone()
                } else {
                    item.name.to_string()
                }
            })
            .collect();
        self.names = self.batch.want(wanted, &self.taken);
        for ((made, item), name) in made.iter_mut().zip(&self.items).zip(&self.names) {
            if !made.renames() || made.name == *name {
                continue;
            }
            if **name == *item.name {
                // Its own number is the first free one.
                *made = Made::left(item, Outcome::Same);
            } else {
                made.give_number(name.clone(), item.is_dir);
            }
        }
        self.sum = Sum::of(&made);
        self.made = made;
    }

    /// Whether the names can be given as they are.
    const fn ready(&self) -> bool {
        let sum = self.sum;
        sum.renamed > 0 && sum.unread == 0 && sum.invalid == 0 && !self.bad_pattern
    }

    /// The days pictures were taken are needed.
    fn wants_days(&self) -> bool {
        self.rules.needs_taken() || self.menu.as_ref().is_some_and(menus::Menu::inserts)
    }

    /// The names pasted aren't what the items get any more.
    fn drop_pasted(&mut self, cx: &mut App) {
        if self.pasted.take().is_some() {
            self.by_hand.clear();
            self.boxes.of(Field::Name).update(cx, |input, cx| {
                input.set_placeholder(Field::Name.placeholder(), cx);
            });
        }
    }

    /// `lines` are the names of the items from `from` on.
    fn take_names(&mut self, lines: &[String], from: usize) {
        for ((at, item), line) in self.items.iter().enumerate().skip(from).zip(lines) {
            self.by_hand
                .insert(at, rules::pasted_stem(line, item).to_owned());
        }
    }

    /// The control that has the keyboard, the list of names while one of them is typed.
    fn focused(&self, window: &Window, cx: &App) -> Option<FocusHandle> {
        if self.cell.is_some() && self.list.contains_focused(window, cx) {
            return Some(self.list.clone());
        }
        window.focused(cx)
    }
}

/// The label an [`Insert`] is drawn as in a box.
fn token(mark: char) -> Option<SharedString> {
    Insert::of(mark).map(insert_label)
}

fn insert_label(insert: Insert) -> SharedString {
    match insert {
        Insert::Taken => t!("rename_many.taken"),
        Insert::Modified => t!("col.modified"),
        Insert::Folder => t!("rename_many.folder"),
        Insert::Original => t!("rename_many.original"),
    }
    .into_owned()
    .into()
}

/// The last folder of `path`, as it is called there.
fn folder_name(path: Option<&Path>) -> Arc<str> {
    path.and_then(Path::file_name)
        .map_or_else(|| Arc::from(""), |name| name.to_string_lossy().into())
}

/// A day as it goes into a name: sorted by name, the files are in its order.
fn day(year: u16, month: u16, day: u16) -> Arc<str> {
    format!("{year:04}-{month:02}-{day:02}").into()
}

impl Explorer {
    /// The rename page is open.
    pub(crate) const fn renaming_many(&self) -> bool {
        self.rename_page.is_some()
    }

    /// "Batch rename", Ctrl+M: the page for what is selected. One item is renamed in the list.
    pub(super) fn batch_rename(
        &mut self,
        _: &BatchRenameFiles,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.renaming_many() {
            return;
        }
        let Some((dir, rows)) = self.rename_root(None).zip(self.list_rows()) else {
            return;
        };
        let entries: Vec<Entry> = self.chosen().map_or_default(|chosen| {
            rows.iter()
                .filter(|entry| chosen.contains(&entry.name))
                .cloned()
                .collect()
        });
        if entries.len() < 2 {
            self.rename_file(&RenameFile, window, cx);
            return;
        }
        if self.refused_in_archive(&dir, cx) {
            return;
        }
        let items = self.items_to_rename(&dir, &entries);
        let batch = BatchRename::each(
            &dir,
            entries.iter().zip(&items).map(|(entry, item)| {
                let name = Arc::clone(&entry.name);
                (name, item.name.to_string(), entry.is_dir_like())
            }),
        );
        let Some(taken) = self.names_taken(&batch, &rows) else {
            return;
        };
        let rules = Rules {
            name: items[0].folder.to_string(),
            number: "001".to_owned(),
            stem: Letters::Lower,
            ..Rules::default()
        };
        let pictures = self.display.show_thumbnails
            && self.media_ok(&dir, cx)
            && entries.iter().any(|entry| {
                MediaKey::sized(&dir, entry, Some(THUMBNAIL_SIZE))
                    .is_some_and(|key| key.kind.is_picture())
            });
        let (boxes, mut heard) = Self::rename_boxes(&rules, window, cx);
        let used = used::UsedRenames::global(cx);
        heard.push(cx.observe(&used, |_, _, cx| cx.notify()));
        let last = boxes.of(Field::Name).focus_handle(cx);
        let stop = |cx: &mut Context<Self>| cx.focus_handle().tab_index(0).tab_stop(true);
        let mut page = Page {
            dir,
            search: self.search.mode,
            query: self.query.clone(),
            entries: Arc::new(entries),
            items,
            days: None,
            rules,
            by_hand: ByHand::new(),
            pasted: None,
            made: Vec::new(),
            sum: Sum::default(),
            bad_pattern: false,
            batch: Box::new(batch),
            names: Vec::new(),
            taken,
            listed: self.model.as_ref().map(|model| Arc::clone(&model.entries)),
            boxes,
            cell: None,
            menu: None,
            shut: None,
            pictures,
            modes: stop(cx),
            list: stop(cx),
            go: stop(cx),
            last,
            at: 0,
            picking: None,
            scroll: UniformListScrollHandle::new(),
            bar: crate::scrollbar::ScrollbarDrag::default(),
            _heard: heard,
        };
        page.work_out();
        window.focus(&page.last, cx);
        self.rename_page = Some(Box::new(page));
        cx.notify();
    }

    fn items_to_rename(&self, dir: &Path, entries: &[Entry]) -> Vec<Item> {
        // Most are in one folder: its name is shared.
        let mut folder: (Option<PathBuf>, Arc<str>) = (None, Arc::from(""));
        entries
            .iter()
            .map(|entry| {
                let path = dir.join_name(&*entry.name);
                let parent = path.parent();
                if folder.0.as_deref() != parent {
                    folder = (parent.map(Path::to_path_buf), folder_name(parent));
                }
                Item {
                    name: arke_core::tree::leaf(&entry.name).into(),
                    is_dir: entry.is_dir_like(),
                    folder: Arc::clone(&folder.1),
                    modified: entry
                        .modified
                        .and_then(|time| self.services.shell.local_parts(time))
                        .map(|[year, month, date, ..]| day(year, month, date)),
                    taken: Taken::Unread,
                }
            })
            .collect()
    }

    fn rename_boxes(
        rules: &Rules,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> (Boxes, Vec<Subscription>) {
        let mut heard = Vec::new();
        let mut rules = rules.clone();
        let boxes = Field::ALL.map(|field| {
            let text = std::mem::take(field.text_of(&mut rules));
            let input = cx.new(|cx| {
                let mut input = TextInput::new(field.placeholder(), cx).key_stop();
                if !field.inserts().is_empty() {
                    input.set_tokens(token, cx);
                }
                input.set_takes_lines(field == Field::Name);
                input.set_text(text, cx);
                input.select_all_text(cx);
                input
            });
            heard.push(cx.subscribe_in(
                &input,
                window,
                move |this, _, event: &InputEvent, window, cx| {
                    this.on_rename_box(field, event, window, cx);
                },
            ));
            if field == Field::Name {
                heard.push(cx.subscribe_in(
                    &input,
                    window,
                    |this, _, lines: &PastedLines, _, cx| this.paste_names(&lines.0, cx),
                ));
            }
            input
        });
        (Boxes(boxes), heard)
    }

    fn on_rename_box(
        &mut self,
        field: Field,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Changed => {
                let Some(page) = self.rename_page.as_mut() else {
                    return;
                };
                // What an input method is still composing isn't text yet.
                let text = page.boxes.of(field).read(cx).committed_text();
                if *field.text_of(&mut page.rules) == text {
                    return;
                }
                *field.text_of(&mut page.rules) = text;
                page.drop_pasted(cx);
                page.work_out();
                cx.notify();
            }
            InputEvent::Confirm if field == Field::Find => {
                self.go_to_rename_box(Field::To, window, cx);
            }
            InputEvent::Confirm => self.run_batch_rename(window, cx),
            InputEvent::Cancel => {
                self.close_batch_rename(window, cx);
            }
        }
    }

    /// The keyboard goes to the box `field`, all of its text selected.
    fn go_to_rename_box(&mut self, field: Field, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(page) = &self.rename_page {
            let input = page.boxes.of(field).clone();
            input.update(cx, TextInput::select_all_text);
            window.focus(&input.focus_handle(cx), cx);
            cx.notify();
        }
    }

    /// Several lines pasted into the name box: a name each, from the first item on.
    fn paste_names(&mut self, lines: &[String], cx: &mut Context<Self>) {
        let Some(page) = self.rename_page.as_mut() else {
            return;
        };
        page.cell = None;
        page.by_hand.clear();
        page.take_names(lines, 0);
        let count = lines.len().min(page.items.len());
        page.pasted = Some(count);
        page.rules.name.clear();
        page.rules.number.clear();
        page.boxes
            .of(Field::Number)
            .update(cx, |input, cx| input.set_text("", cx));
        page.boxes.of(Field::Name).update(cx, |input, cx| {
            input.set_text("", cx);
            input.set_placeholder(tn!("rename_many.pasted", count).into_owned(), cx);
        });
        page.work_out();
        cx.notify();
    }

    /// The way to rename is `mode` now; `focus`: the keyboard goes to its first box.
    fn set_rename_mode(
        &mut self,
        mode: Mode,
        focus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(page) = self.rename_page.as_mut() else {
            return;
        };
        page.cell = None;
        if page.rules.mode != mode {
            page.rules.mode = mode;
            page.work_out();
        }
        match Field::first_of(mode).filter(|_| focus) {
            Some(field) => self.go_to_rename_box(field, window, cx),
            None => window.focus(&page.modes, cx),
        }
        cx.notify();
    }

    /// `change` to what the page is set to, the boxes apart.
    fn change_rename_rules(&mut self, change: impl FnOnce(&mut Rules), cx: &mut Context<Self>) {
        if let Some(page) = self.rename_page.as_mut() {
            change(&mut page.rules);
            page.work_out();
            cx.notify();
        }
    }

    /// The page is set to `rules`, boxes and all.
    fn use_rename_rules(&mut self, rules: Rules, window: &mut Window, cx: &mut Context<Self>) {
        let Some(page) = self.rename_page.as_mut() else {
            return;
        };
        page.drop_pasted(cx);
        page.by_hand.clear();
        page.cell = None;
        page.rules = rules;
        for field in Field::ALL {
            let text = field.text_of(&mut page.rules).clone();
            page.boxes
                .of(field)
                .update(cx, |input, cx| input.set_text(text, cx));
        }
        page.work_out();
        // Enter renames then.
        window.focus(&page.go, cx);
        cx.notify();
    }

    /// Puts `insert` into the box `field` where the caret is. All of a box being selected is how
    /// it starts, so that text stays, after what is put in.
    fn insert_into_rename(
        &mut self,
        field: Field,
        insert: Insert,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(page) = &self.rename_page else {
            return;
        };
        let input = page.boxes.of(field).clone();
        input.update(cx, |input, cx| {
            let mut range = input.selection();
            if range == (0..input.text().len()) {
                range = 0..0;
            }
            let mut put = insert.mark().to_string();
            let next = input.text()[range.end..].chars().next();
            if next.is_some_and(|c| !c.is_whitespace()) {
                put.push(' ');
            }
            input.insert(&range, &put, window, cx);
        });
        window.focus(&input.focus_handle(cx), cx);
    }

    /// A press on the name item `at` has, drawn at `place`: what is selected from there on is what
    /// to look for. The second press of a double click takes the word.
    fn press_old_name(
        &mut self,
        at: usize,
        place: NamePlace,
        event: &MouseDownEvent,
        cx: &mut Context<Self>,
    ) {
        let Some(page) = self.rename_page.as_mut() else {
            return;
        };
        let Some(item) = page.items.get(at) else {
            return;
        };
        let Some(from) = place.offset_at(&item.name, event.position.x) else {
            return;
        };
        let word = event.click_count > 1;
        let from = if word {
            crate::text_input::word_at(&item.name, from)
        } else {
            from..from
        };
        page.at = at;
        page.picking = Some(Picking {
            at,
            from: from.clone(),
            place,
            took: word,
        });
        if word {
            self.find_part_of_name(at, from, cx);
        }
        cx.notify();
    }

    /// The pointer is at `x` with part of a name being selected.
    fn pick_to(&mut self, x: Pixels, cx: &mut Context<Self>) {
        let Some(page) = self.rename_page.as_mut() else {
            return;
        };
        let Some((picking, item)) = page
            .picking
            .as_mut()
            .and_then(|picking| Some((page.items.get(picking.at)?, picking)))
            .map(|(item, picking)| (picking, item))
        else {
            return;
        };
        let Some(to) = picking.place.offset_at(&item.name, x) else {
            return;
        };
        let range = picking.from.start.min(to)..picking.from.end.max(to);
        if !range.is_empty() {
            picking.took = true;
            let at = picking.at;
            self.find_part_of_name(at, range, cx);
        }
    }

    /// The button came up: what the part becomes is typed next.
    fn stop_picking(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picked = self
            .rename_page
            .as_mut()
            .and_then(|page| page.picking.take());
        if picked.is_some_and(|picking| picking.took) {
            self.go_to_rename_box(Field::To, window, cx);
        }
        cx.notify();
    }

    /// `range` of the name item `at` has is what to look for.
    fn find_part_of_name(&mut self, at: usize, range: Range<usize>, cx: &mut Context<Self>) {
        let Some(page) = self.rename_page.as_mut() else {
            return;
        };
        let Some(item) = page.items.get(at) else {
            return;
        };
        let (stem, ext) = rules::split(&item.name, item.is_dir);
        // Some of the extension is all of it, with its dot: that is what changes it.
        let part = if !ext.is_empty() && range.start >= stem.len() {
            Some(ext)
        } else {
            item.name.get(range)
        };
        let Some(part) = part.filter(|part| !part.is_empty()).map(str::to_owned) else {
            return;
        };
        if page.rules.find == part && !page.rules.regex {
            return;
        }
        page.boxes
            .of(Field::Find)
            .update(cx, |input, cx| input.set_text(part.clone(), cx));
        page.rules.find = part;
        page.rules.regex = false;
        page.work_out();
        cx.notify();
    }

    /// The new name of item `at` can be typed.
    fn edit_new_name(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(page) = self.rename_page.as_mut() else {
            return;
        };
        let (Some(made), Some(item)) = (page.made.get(at), page.items.get(at)) else {
            return;
        };
        let stem = page
            .by_hand
            .get(&at)
            .cloned()
            .unwrap_or_else(|| rules::split(&made.name, item.is_dir).0.to_owned());
        page.at = at;
        page.scroll.scroll_to_item(at, ScrollStrategy::Nearest);
        let input = cx.new(|cx| {
            let mut input = TextInput::new("", cx);
            input.set_takes_lines(true);
            input.set_text(stem, cx);
            input.select_all_text(cx);
            input
        });
        window.focus(&input.focus_handle(cx), cx);
        let heard = [
            cx.subscribe_in(
                &input,
                window,
                move |this, input, event: &InputEvent, window, cx| match event {
                    InputEvent::Changed => {
                        let text = input.read(cx).committed_text();
                        this.name_by_hand(at, text, cx);
                    }
                    InputEvent::Confirm => this.run_batch_rename(window, cx),
                    InputEvent::Cancel => this.leave_new_name(window, cx),
                },
            ),
            cx.subscribe_in(
                &input,
                window,
                move |this, _, lines: &PastedLines, window, cx| {
                    if let Some(page) = this.rename_page.as_mut() {
                        page.take_names(&lines.0, at);
                        page.work_out();
                        this.edit_new_name(at, window, cx);
                    }
                },
            ),
        ];
        page.cell = Some(Cell {
            at,
            input,
            _heard: heard,
        });
        cx.notify();
    }

    fn name_by_hand(&mut self, at: usize, text: String, cx: &mut Context<Self>) {
        if let Some(page) = self.rename_page.as_mut()
            && page.by_hand.get(&at) != Some(&text)
        {
            page.by_hand.insert(at, text);
            page.work_out();
            cx.notify();
        }
    }

    /// Escape in a new name: what was typed stays in the list, and the keyboard goes along the
    /// names again.
    fn leave_new_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(page) = self.rename_page.as_mut() {
            page.cell = None;
            window.focus(&page.list, cx);
            cx.notify();
        }
    }

    /// Up, Down and Tab in a new name go on to the one before or after; `false` when none is
    /// typed, or there is none further.
    fn step_new_name(
        &mut self,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let next = self.rename_page.as_ref().and_then(|page| {
            let cell = page.cell.as_ref()?;
            if !cell.input.focus_handle(cx).is_focused(window) {
                return None;
            }
            let next = if forward {
                cell.at + 1
            } else {
                cell.at.checked_sub(1)?
            };
            (next < page.items.len()).then_some(next)
        });
        let Some(next) = next else {
            return false;
        };
        self.edit_new_name(next, window, cx);
        true
    }

    fn step_rename_page(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.step_new_name(forward, window, cx) {
            return;
        }
        if let Some(page) = self.rename_page.as_mut().filter(|page| page.cell.is_some()) {
            // The name typed is of the list, which is one stop.
            page.cell = None;
            window.focus(&page.list, cx);
        }
        if forward {
            next_within(&self.list_focus, window, cx);
        } else {
            prev_within(&self.list_focus, window, cx);
        }
        cx.notify();
    }

    /// Renames the items as the page shows it, and goes back to the list.
    fn run_batch_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(page) = self.rename_page.take_if(|page| page.ready()) else {
            return;
        };
        if page.by_hand.is_empty() {
            UsedRenames::remember(page.rules, cx);
        }
        window.focus(&self.list_focus, cx);
        self.rename_each(page.batch, &page.names, cx);
        cx.notify();
    }

    /// Back to the list, with nothing renamed; `false` when the page wasn't open.
    pub(crate) fn close_batch_rename(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        // Asked while it is still drawn: what has the keyboard is in it.
        let held = self.list_focus.contains_focused(window, cx);
        if self.rename_page.take().is_none() {
            return false;
        }
        if held {
            window.focus(&self.list_focus, cx);
        }
        cx.notify();
        true
    }

    /// Before each render: the page goes once its folder isn't what is shown, follows what the list
    /// and the pictures say, and gets the keyboard the pane was given.
    pub(super) fn sync_batch_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(page) = &self.rename_page else {
            return;
        };
        let elsewhere = page.search != self.search.mode
            || page.query != self.query
            || self.rename_root(None).as_ref() != Some(&page.dir);
        if elsewhere {
            self.close_batch_rename(window, cx);
            return;
        }
        self.sync_names_taken();
        self.sync_days_taken();
        let Some(page) = self.rename_page.as_mut() else {
            return;
        };
        if page.menu.as_ref().is_some_and(|menu| !menu.held(window)) {
            page.menu = None;
        }
        if self.list_focus.is_focused(window) {
            // From a dialog, a page of the window, or a click beside the controls.
            window.focus(&page.last, cx);
        }
        let inside = self.list_focus.contains_focused(window, cx);
        if inside
            && page
                .cell
                .as_ref()
                .is_some_and(|cell| !cell.input.focus_handle(cx).is_focused(window))
        {
            page.cell = None;
        }
        if inside
            && page.menu.is_none()
            && let Some(focused) = page.focused(window, cx)
        {
            page.last = focused;
        }
    }

    /// The list changed: what is in the way of the new names may have.
    fn sync_names_taken(&mut self) {
        let listed = self.model.as_ref().map(|model| Arc::clone(&model.entries));
        let changed = self
            .rename_page
            .take_if(|page| match (&page.listed, &listed) {
                (Some(then), Some(now)) => !Arc::ptr_eq(then, now),
                (then, now) => then.is_some() || now.is_some(),
            });
        let Some(mut page) = changed else {
            return;
        };
        let rows = self.list_rows().unwrap_or_default();
        if let Some(taken) = self.names_taken(&page.batch, &rows) {
            page.taken = taken;
        }
        page.listed = listed;
        page.work_out();
        self.rename_page = Some(page);
    }

    /// The days pictures were taken, once something needs them: read in the background by the
    /// photo wall's reader (`photos/meta.rs`).
    fn sync_days_taken(&mut self) {
        let Some(page) = self.rename_page.as_mut().filter(|page| page.wants_days()) else {
            return;
        };
        let may_read = !arke_core::site::off_disk(&page.dir);
        let mut every = |_: &Entry| true;
        let headers = &mut self.photos.headers;
        headers.want(
            &page.dir,
            &page.entries,
            0,
            may_read.then_some(&mut every),
            (&self.services.fs, &self.events_tx),
        );
        if page.days == Some(headers.revision) {
            return;
        }
        page.days = Some(headers.revision);
        for (item, entry) in page.items.iter_mut().zip(page.entries.iter()) {
            item.taken = if may_read && arke_core::filetype::can_read_photo_header(entry) {
                match headers.get(entry) {
                    None => Taken::Unread,
                    Some(meta) => meta.taken.map_or(Taken::No, |date| {
                        Taken::Day(day(date.year, date.month.into(), date.day.into()))
                    }),
                }
            } else {
                Taken::No
            };
        }
        page.work_out();
    }
}
