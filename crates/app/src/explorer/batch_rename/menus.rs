// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! The rename page's menus: what it was set to the last times, what a box can have put in, and
//! what becomes of the case of letters. Each has the keyboard while open (Up, Down, Enter, Escape)
//! and gives it back.

use gpui::{
    AnyElement, App, Context, Div, FocusHandle, MouseDownEvent, Pixels, SharedString, Stateful,
    Window, anchored, deferred, div, prelude::*,
};

use super::rules::{Insert, Item, Lacks, Letters, Mode};
use super::used::{self, UsedRenames};
use super::{ChoiceDown, ChoiceLeave, ChoiceTake, ChoiceUp, Field, MENU, insert_label};
use crate::a11y::A11yExt as _;
use crate::components::{Dropdown, DropdownOption, MenuRow};
use crate::explorer::Explorer;
use crate::keynav::step_around;
use crate::theme;

/// What a menu of the page is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    /// The renames done last.
    Used,
    /// What can be put into a box.
    Insert(Field),
    /// The case of the names' letters.
    Stem,
    /// That of the extensions'.
    Extension,
}

/// The menu that is open.
pub(super) struct Menu {
    pub(super) kind: Kind,
    focus: FocusHandle,
    /// What had the keyboard before.
    back: Option<FocusHandle>,
    /// The row the arrows are on.
    at: Option<usize>,
}

impl Menu {
    /// It offers what the items have of their own.
    pub(super) const fn inserts(&self) -> bool {
        matches!(self.kind, Kind::Insert(_))
    }

    /// Whether it (still) has the keyboard.
    pub(super) fn held(&self, window: &Window) -> bool {
        self.focus.is_focused(window)
    }
}

const STEMS: [Letters; 4] = [
    Letters::Keep,
    Letters::Lower,
    Letters::Upper,
    Letters::Words,
];
const EXTENSIONS: [Letters; 3] = [Letters::Keep, Letters::Lower, Letters::Upper];

/// What becomes of the case of a name, the extension apart.
pub(super) fn stem_label(letters: Letters) -> String {
    match letters {
        Letters::Keep => t!("rename_many.stem_keep"),
        Letters::Lower => t!("rename_many.stem_lower"),
        Letters::Upper => t!("rename_many.stem_upper"),
        Letters::Words => t!("rename_many.stem_words"),
    }
    .into_owned()
}

/// What becomes of the case of an extension, for which there is nothing between the two.
pub(super) fn ext_label(letters: Letters) -> String {
    match letters {
        Letters::Keep => t!("rename_many.ext_keep"),
        Letters::Lower => t!("rename_many.ext_lower"),
        Letters::Upper | Letters::Words => t!("rename_many.ext_upper"),
    }
    .into_owned()
}

pub(super) fn mode_label(mode: Mode) -> SharedString {
    match mode {
        Mode::Name => t!("rename_many.mode_name"),
        Mode::Replace => t!("rename_many.mode_replace"),
        Mode::Add => t!("rename_many.mode_add"),
        Mode::Case => t!("rename_many.mode_case"),
    }
    .into_owned()
    .into()
}

/// What `insert` puts into the name of `item`, for the menu.
fn example(insert: Insert, item: &Item) -> String {
    match item.value(insert) {
        Ok(value) => value.to_owned(),
        Err(Lacks::None(_)) => t!("rename_many.none").into_owned(),
        Err(Lacks::Unread(_)) => t!("rename_many.reading").into_owned(),
    }
}

/// Where a closed dropdown is on `letters`, and how many there are.
fn place_of(letters: Letters, all: &[Letters]) -> Option<usize> {
    all.iter().position(|other| *other == letters)
}

impl Explorer {
    /// How many rows the menu has.
    fn rename_choices(kind: Kind, cx: &App) -> usize {
        match kind {
            Kind::Used => UsedRenames::all(cx).len(),
            Kind::Insert(field) => field.inserts().len(),
            Kind::Stem => STEMS.len(),
            Kind::Extension => EXTENSIONS.len(),
        }
    }

    /// Opens the menu `kind`, or closes it if it is open. Opened by key, the first row is on.
    pub(super) fn toggle_rename_menu(
        &mut self,
        kind: Kind,
        by_key: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(page) = self.rename_page.as_mut() else {
            return;
        };
        // The press of this very click closed it.
        if page.shut.take() == Some(kind) {
            return;
        }
        if page.menu.as_ref().is_some_and(|menu| menu.kind == kind) {
            self.close_rename_menu(window, cx);
            return;
        }
        let at = match kind {
            Kind::Stem => place_of(page.rules.stem, &STEMS),
            Kind::Extension => place_of(page.rules.ext, &EXTENSIONS),
            Kind::Used | Kind::Insert(_) => by_key.then_some(0),
        };
        let focus = cx.focus_handle();
        let back = page
            .menu
            .take()
            .map_or_else(|| window.focused(cx), |menu| menu.back);
        window.focus(&focus, cx);
        page.menu = Some(Menu {
            kind,
            focus,
            back,
            at,
        });
        cx.notify();
    }

    /// Closes the page's menu, and gives the keyboard back.
    pub(super) fn close_rename_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(menu) = self.rename_page.as_mut().and_then(|page| page.menu.take()) {
            if let Some(back) = menu.back.as_ref().filter(|_| menu.held(window)) {
                window.focus(back, cx);
            }
            cx.notify();
        }
    }

    fn step_rename_choice(&mut self, forward: bool, cx: &mut Context<Self>) {
        let menu = self
            .rename_page
            .as_mut()
            .and_then(|page| page.menu.as_mut());
        if let Some(menu) = menu {
            let count = Self::rename_choices(menu.kind, cx);
            menu.at = Some(step_around(menu.at, count, forward));
            cx.notify();
        }
    }

    /// Takes row `at` of the menu that is open.
    fn take_rename_choice(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(kind) = self
            .rename_page
            .as_ref()
            .and_then(|page| page.menu.as_ref())
            .map(|menu| menu.kind)
        else {
            return;
        };
        self.close_rename_menu(window, cx);
        match kind {
            Kind::Used => {
                if let Some(rules) = UsedRenames::all(cx).get(at).cloned() {
                    self.use_rename_rules(rules, window, cx);
                }
            }
            Kind::Insert(field) => {
                if let Some(insert) = field.inserts().get(at) {
                    self.insert_into_rename(field, *insert, window, cx);
                }
            }
            Kind::Stem | Kind::Extension => self.pick_letters(kind, at, cx),
        }
    }

    /// The case of the names (`kind`) or extensions is the one listed at `at`.
    fn pick_letters(&mut self, kind: Kind, at: usize, cx: &mut Context<Self>) {
        self.change_rename_rules(
            |rules| {
                if kind == Kind::Stem {
                    rules.stem = STEMS.get(at).copied().unwrap_or_default();
                } else {
                    rules.ext = EXTENSIONS.get(at).copied().unwrap_or_default();
                }
            },
            cx,
        );
    }

    /// A key on a closed dropdown of the case page: Up, Down, Home and End change what it is set
    /// to, as a Windows combo box does.
    pub(super) fn letters_key(&mut self, kind: Kind, key: &str, cx: &mut Context<Self>) -> bool {
        let Some(page) = &self.rename_page else {
            return false;
        };
        let (letters, all): (_, &[Letters]) = if kind == Kind::Stem {
            (page.rules.stem, &STEMS)
        } else {
            (page.rules.ext, &EXTENSIONS)
        };
        let at = place_of(letters, all).unwrap_or(0);
        let Some(to) = crate::components::dropdown::step(at, all.len(), key) else {
            return false;
        };
        self.pick_letters(kind, to, cx);
        true
    }

    /// The menu under what opened it, if that is `kind`: `width` wide, `below` its top.
    pub(super) fn render_rename_menu(
        &self,
        kind: Kind,
        width: Pixels,
        below: Pixels,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let page = self.rename_page.as_ref()?;
        let menu = page.menu.as_ref().filter(|menu| menu.kind == kind)?;
        let panel = match kind {
            Kind::Used => Self::choice_menu(t!("rename_many.used"), width).children(
                UsedRenames::all(cx).iter().enumerate().map(|(at, rules)| {
                    Self::choice_row(menu, at, used::label(rules), mode_label(rules.mode), cx)
                }),
            ),
            Kind::Insert(field) => Self::choice_menu(t!("rename_many.insert"), width).children(
                field.inserts().iter().enumerate().map(|(at, insert)| {
                    let example = page
                        .items
                        .first()
                        .map_or_default(|item| example(*insert, item));
                    Self::choice_row(menu, at, insert_label(*insert), example.into(), cx)
                }),
            ),
            Kind::Stem => Self::letters_menu(menu, page.rules.stem, &STEMS, stem_label, width, cx),
            Kind::Extension => {
                Self::letters_menu(menu, page.rules.ext, &EXTENSIONS, ext_label, width, cx)
            }
        };
        // The menu itself has the keyboard: that is what a screen reader follows its rows from.
        let held = panel
            .key_context(MENU)
            .track_focus(&menu.focus)
            .on_action(cx.listener(|this, _: &ChoiceUp, _, cx| this.step_rename_choice(false, cx)))
            .on_action(cx.listener(|this, _: &ChoiceDown, _, cx| this.step_rename_choice(true, cx)))
            .on_action(cx.listener(|this, _: &ChoiceTake, window, cx| {
                let at = this
                    .rename_page
                    .as_ref()
                    .and_then(|page| page.menu.as_ref()?.at);
                if let Some(at) = at {
                    this.take_rename_choice(at, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ChoiceLeave, window, cx| {
                this.close_rename_menu(window, cx);
            }))
            .on_mouse_down_out(cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                // What it was opened with doesn't open it again with this press.
                if let Some(page) = this.rename_page.as_mut() {
                    page.shut = Some(kind);
                }
                this.close_rename_menu(window, cx);
            }));
        Some(
            div()
                .absolute()
                .top(below)
                .left_0()
                .child(
                    deferred(
                        anchored()
                            .snap_to_window_with_margin(theme::s_8())
                            .child(held),
                    )
                    .with_priority(1),
                )
                .into_any_element(),
        )
    }

    /// The sheet of a menu whose rows do something, read as a menu called `label`.
    fn choice_menu(label: impl Into<SharedString>, width: Pixels) -> Stateful<Div> {
        use crate::theme::UiFont as _;
        div()
            .id("rename-menu")
            .debug_selector(|| "rename-menu".to_owned())
            .a11y(gpui::Role::Menu, label)
            .occlude()
            .w(width)
            .py(theme::menu_inset())
            .flex()
            .flex_col()
            .rounded(theme::r_12())
            .bg(theme::overlay())
            .shadow(theme::elev_menu())
            .ui_font()
            .text_size(theme::fs_14())
            .text_color(theme::text())
    }

    fn choice_row(
        menu: &Menu,
        at: usize,
        label: SharedString,
        detail: SharedString,
        cx: &Context<Self>,
    ) -> AnyElement {
        MenuRow::new(("rename-choice", at), format!("{label}, {detail}"))
            .marks(false)
            // The long one of the two is the text the user typed: that is cut, not what it is.
            .label_element(div().truncate().child(label))
            .child(
                div()
                    .flex_none()
                    .text_size(theme::fs_12())
                    .text_color(theme::text_muted())
                    .child(detail),
            )
            .highlighted(menu.at == Some(at))
            .selector(format!("rename-choice-{at}"))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.take_rename_choice(at, window, cx);
            }))
            .into_any_element()
    }

    fn letters_menu(
        menu: &Menu,
        chosen: Letters,
        all: &[Letters],
        label: fn(Letters) -> String,
        width: Pixels,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let name = if menu.kind == Kind::Stem {
            t!("rename_many.name")
        } else {
            t!("rename_many.extension")
        };
        Dropdown::new("rename-letters", all.len())
            .label(name)
            .into_div()
            .w(width)
            .children(all.iter().enumerate().map(|(at, letters)| {
                DropdownOption::new(("rename-letters", at), label(*letters))
                    .selected(*letters == chosen)
                    .highlighted(menu.at == Some(at))
                    .focused(menu.at == Some(at))
                    .position(at, all.len())
                    .selector(format!("rename-letters-{at}"))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.take_rename_choice(at, window, cx);
                    }))
            }))
    }
}
