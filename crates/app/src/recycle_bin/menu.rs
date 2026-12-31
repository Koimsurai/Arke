// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! The menu of the Recycle Bin's items, and the one of its empty space, for the whole bin (#3237):
//! which rows they have and what they do. The rest (its window,
//! keys, access keys and what a screen reader is told) is the file list's own menu, which the list
//! of the page's tab opens ([`PageMenu`]).

use std::rc::Rc;

use gpui::{App, Context, Entity, Pixels, Point, SharedString, WeakEntity, Window, point, px};

use super::{Job, RecycleBin};
use crate::assets::Icon;
use crate::explorer::{Explorer, MenuCommand, PageMenu, SideRow, TypedList as _, assign_access};

/// A row of the menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MenuPick {
    Restore,
    /// Open the original location (one item selected)
    Origin,
    /// Cut, to paste them into a folder (#739)
    Cut,
    Purge,
    /// All of the bin, as the page's bar and the sidebar's menu have it
    RestoreAll,
    Empty,
}

/// What the menu is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MenuSubject {
    /// The items selected.
    Selected,
    /// The whole bin: the menu of the list's empty space (#3237).
    Bin,
}

impl MenuPick {
    fn label(self) -> SharedString {
        match self {
            Self::RestoreAll => t!("recycle.restore_all"),
            Self::Empty => t!("recycle.empty_bin"),
            Self::Restore => t!("recycle.restore"),
            Self::Origin => t!("recycle.open_from"),
            Self::Cut => t!("menu.cut"),
            Self::Purge => t!("recycle.purge"),
        }
        .into_owned()
        .into()
    }

    /// The `access.*` name of the row's access key: Delete permanently has the key a folder's
    /// Delete has (#844).
    const fn access_name(self) -> &'static str {
        match self {
            Self::Restore => "restore",
            Self::Origin => "open_from",
            Self::Cut => "recycle_cut",
            Self::Purge => "purge",
            Self::RestoreAll => "restore_all",
            Self::Empty => "empty_bin",
        }
    }

    const fn icon(self) -> Icon {
        match self {
            Self::Restore | Self::RestoreAll => Icon::Restore,
            Self::Origin => Icon::Open,
            Self::Cut => Icon::Cut,
            Self::Purge | Self::Empty => Icon::Trash,
        }
    }
}

impl RecycleBin {
    /// The list of the page's tab, which draws the menu.
    pub(crate) fn menu_list(&self) -> Option<Entity<Explorer>> {
        self.runner.as_ref().and_then(WeakEntity::upgrade)
    }

    /// Whether the page's menu is open.
    pub(super) fn menu_open(&self, cx: &App) -> bool {
        self.menu_list()
            .is_some_and(|list| list.read(cx).page_menu_open())
    }

    /// The page is gone: its menu closes with it.
    pub(super) fn take_menu_along(&mut self, cx: &mut App) {
        if self.menu_open(cx)
            && let Some(list) = self.menu_list()
        {
            list.update(cx, Explorer::drop_page_menu);
        }
    }

    /// The menu's rows for `subject`; none when nothing can be done with it now.
    fn menu_picks(&self, subject: MenuSubject, cx: &App) -> Vec<MenuPick> {
        if subject == MenuSubject::Bin {
            let offered = self.whole_bin_offered(cx);
            return if offered {
                vec![MenuPick::RestoreAll, MenuPick::Empty]
            } else {
                Vec::new()
            };
        }
        if self.selection.is_empty() || Self::busy(cx).is_some() {
            return Vec::new();
        }
        let one = self.selection.len() == 1;
        let mut picks = vec![MenuPick::Restore];
        picks.extend(one.then_some(MenuPick::Origin));
        picks.extend([MenuPick::Cut, MenuPick::Purge]);
        picks
    }

    /// Opens the menu of `subject` at `position`. `by_key`: with the keyboard.
    pub(super) fn open_menu(
        &mut self,
        subject: MenuSubject,
        position: Point<Pixels>,
        by_key: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let picks = self.menu_picks(subject, cx);
        if picks.is_empty() || self.ask.is_some() {
            return;
        }
        let Some(list) = self.menu_list() else {
            return;
        };
        self.notice = None;
        let labels: Vec<SharedString> = picks.iter().map(|pick| pick.label()).collect();
        let named: Vec<(Option<&'static str>, &str)> = picks
            .iter()
            .zip(&labels)
            .map(|(pick, label)| (Some(pick.access_name()), &**label))
            .collect();
        let access = assign_access(&named);
        let rows = picks
            .iter()
            .enumerate()
            .zip(labels.iter().zip(access))
            .map(|((ix, pick), (label, access))| SideRow {
                label: label.clone(),
                command: MenuCommand::Side(ix, None),
                access,
                icon: Some(pick.icon()),
                checked: false,
                danger: matches!(pick, MenuPick::Purge | MenuPick::Empty),
                line_before: *pick == MenuPick::Purge,
                shortcut: None,
                children: Vec::new(),
            })
            .collect();
        let page = cx.weak_entity();
        let run = move |command, _: &mut Window, cx: &mut App| {
            if let MenuCommand::Side(ix, _) = command
                && let Some(&pick) = picks.get(ix)
            {
                let _ = page.update(cx, |this, cx| this.run_pick(pick, cx));
            }
        };
        let menu = PageMenu {
            rows,
            run: Rc::new(run),
            by_key,
            position,
            back: self.focus.clone(),
        };
        list.update(cx, |list, cx| list.open_page_menu(menu, window, cx));
        cx.notify();
    }

    /// Shift+F10 or the menu key: the menu of the item the cursor is on (it alone, unless it is
    /// selected too), beside its row. On none, the menu of the whole bin, as in a folder.
    pub(super) fn menu_from_keys(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.ask.is_some() {
            return;
        }
        let target = self.menu_target();
        let at = self
            .typing()
            .cursor_bounds()
            .filter(|_| target.is_some() && self.cursor == target)
            .map_or_else(
                || point(px(48.), px(96.)),
                |row| point(row.left() + px(24.), row.bottom()),
            );
        let subject = if let Some(row) = target {
            self.select_for_menu(row);
            MenuSubject::Selected
        } else {
            MenuSubject::Bin
        };
        self.open_menu(subject, at, true, window, cx);
    }

    fn run_pick(&mut self, pick: MenuPick, cx: &mut Context<Self>) {
        match pick {
            // Both ask first.
            MenuPick::RestoreAll => self.ask_whole(Job::Restore, cx),
            MenuPick::Empty => self.ask_whole(Job::Purge, cx),
            MenuPick::Restore => self.restore_chosen(cx),
            MenuPick::Cut => self.cut_chosen(cx),
            MenuPick::Origin => self.open_origin(cx),
            MenuPick::Purge => self.ask_purge_chosen(cx),
        }
    }
}
