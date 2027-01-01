// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! Finding a workspace in the list of them all by typing (#1065): the box at the top of that menu,
//! as the one over the tags in the file list's menu (`crate::menu_find`).
//!
//! What is typed leaves the rows with it in their names, the first of them highlighted, so Enter
//! opens it; Up and Down go to the others. Esc takes the text away first, then closes the menu.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Context, Entity, Focusable as _, Pixels, SharedString, Size, Subscription,
    Window, canvas, prelude::*,
};

use super::menu::{MenuAt, SidebarMenu};
use super::{SidebarAction, SidebarRow};
use crate::menu_find::{name_has, shown_box, typed_box};
use crate::text_input::{InputEvent, TextInput};
use crate::theme;
use crate::workspace::Workspace;

/// What a menu with the box has for it.
pub(super) struct Find {
    input: Entity<TextInput>,
    /// Every row of the menu; its own are the ones found.
    all: Vec<SidebarRow>,
    /// How large the menu is with all of its rows. It stays so while rows are left out: one that
    /// opened over its control would else take the box down with it, away from the eye.
    full: Rc<Cell<Size<Pixels>>>,
    _heard: [Subscription; 2],
}

/// Whether `row` is something to choose, which typing finds: not "Save tabs as workspace…".
const fn can_be_found(row: &SidebarRow) -> bool {
    matches!(
        row.1,
        SidebarAction::OpenWorkspace { .. } | SidebarAction::OpenUnsavedTabs { .. }
    )
}

impl Find {
    fn typed(&self, cx: &App) -> String {
        self.input.read(cx).query_text()
    }

    /// The rows for what is typed: all of them with nothing typed.
    fn rows(&self, typed: &str) -> Vec<SidebarRow> {
        let found = |row: &&SidebarRow| {
            typed.trim().is_empty() || (can_be_found(row) && name_has(&row.0, typed))
        };
        self.all.iter().filter(found).cloned().collect()
    }

    /// The box as the menu shows it.
    pub(super) fn shown(&self, cx: &App) -> AnyElement {
        shown_box(Some(&self.input), &t!("workspaces.find"), cx)
            .debug_selector(|| "sidebar-menu-find".to_owned())
            .into_any_element()
    }

    /// The least size of the menu now.
    pub(super) fn least_size(&self, cx: &App) -> Option<Size<Pixels>> {
        (!self.input.read(cx).text().is_empty()).then(|| self.full.get())
    }

    /// Notes how large the menu is with all of its rows, drawn in it.
    pub(super) fn measure(&self, cx: &App) -> Option<impl IntoElement + use<>> {
        let full = Rc::clone(&self.full);
        self.input.read(cx).text().is_empty().then(|| {
            canvas(move |bounds, _, _| full.set(bounds.size), |_, (), _, _| {})
                .absolute()
                .top_0()
                .left_0()
                .size_full()
        })
    }
}

impl SidebarMenu {
    /// The line in place of the rows when what is typed is in none of the names.
    pub(super) fn nothing_found(&self) -> Option<SharedString> {
        (self.find.is_some() && self.items.is_empty()).then(|| t!("list.no_match").into())
    }

    /// The box typed into, in the window the menu is of.
    pub(super) fn find_input(&self, window: &Window) -> Option<AnyElement> {
        let find = self.find.as_ref()?;
        let corner = self.popup.state().and_then(|state| state.corner_in(window));
        let at = corner.unwrap_or(self.position);
        let words = || {
            let row = self.highlighted.and_then(|ix| self.items.get(ix));
            row.map(|(label, _)| label.to_string())
                .or_else(|| self.nothing_found().map(|line| line.to_string()))
        };
        Some(typed_box(&find.input, at, theme::menu_min_w(), words).into_any_element())
    }
}

impl Workspace {
    /// Opens the menu `items` of a control, over or under it, with the box that finds its rows
    /// when there is more than one to choose.
    pub(super) fn open_find_menu_at(
        &mut self,
        from: MenuAt,
        items: Vec<SidebarRow>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let box_for =
            (items.iter().filter(|row| can_be_found(row)).count() > 1).then(|| items.clone());
        self.open_sidebar_menu_at(from, items, cx);
        let (Some(all), Some(menu)) = (box_for, self.menu.as_mut()) else {
            return;
        };
        let input = cx.new(|cx| TextInput::new(t!("workspaces.find"), cx));
        let heard = [
            cx.subscribe_in(&input, window, Self::on_menu_find),
            // The box in the menu shows its caret too.
            cx.observe(&input, |_, _, cx| cx.notify()),
        ];
        menu.focus = input.focus_handle(cx);
        // A letter is typed, and is no row's access key.
        menu.access.clear();
        menu.find = Some(Find {
            input,
            all,
            full: Rc::default(),
            _heard: heard,
        });
    }

    fn on_menu_find(
        &mut self,
        input: &Entity<TextInput>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Changed => self.find_menu_rows(cx),
            InputEvent::Confirm => self.sidebar_menu_confirm(window, cx),
            InputEvent::Cancel if !input.read(cx).text().is_empty() => {
                input.update(cx, |input, cx| input.set_text("", cx));
                self.find_menu_rows(cx);
            }
            InputEvent::Cancel => {
                self.menu = None;
                cx.notify();
            }
        }
    }

    /// Leaves the open menu the rows for what is typed in its box.
    fn find_menu_rows(&mut self, cx: &mut Context<Self>) {
        let Some(menu) = self.menu.as_mut() else {
            return;
        };
        let Some(find) = &menu.find else {
            return;
        };
        let typed = find.typed(cx);
        menu.items = find.rows(&typed);
        let first = !typed.trim().is_empty() && !menu.items.is_empty();
        menu.highlight(first.then_some(0));
        cx.notify();
    }
}
