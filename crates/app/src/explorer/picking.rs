// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! A pane in the window another program asked for files through (`crate::picker`, #2109).
//!
//! It is the pane of any tab, with its list, views, search, path bar and preview. What differs is
//! here:
//!
//! - One click always selects and a double click acts, whatever "Single click opens" says: a click
//!   that opened would answer the program.
//! - A file isn't opened: opening one answers with it ([`ExplorerEvent::PickAccept`]). Archives
//!   are files like any.
//! - Only the commands in [`allowed`] work, and of the menu only the rows in [`keeps`]. A command
//!   made later doesn't until it is listed there.
//! - Something dropped or pasted is gone to and selected, not copied here.
//! - What the user changes of the view is this window's, and isn't remembered for the folder.

use std::any::TypeId;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use arke_core::failure::FailReason;
use arke_core::index_query::{Kind, Query};
use arke_core::wildcard::NameFilter;
use arke_core::{Entry, NavKind};
use gpui::{
    AnyElement, ClipboardEntry, Context, Focusable as _, IntoElement as _, Pixels, RenderImage,
    Window, px,
};

use super::drop_policy::Target as DropTarget;
use super::menu::{MenuCommand, MenuEntry};
use super::{Added, DropPlace, Explorer, ExplorerEvent, TakesDrops as _, ViewMode};
use crate::shell::{ItemFailure, ShellError};
use crate::theme;

/// What the program takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Takes {
    Files {
        several: bool,
    },
    Folders {
        several: bool,
    },
    /// A folder and a name to save under.
    Name,
}

impl Takes {
    /// Only folders can be chosen: files show, greyed.
    pub(crate) const fn folders_only(self) -> bool {
        matches!(self, Self::Folders { .. })
    }

    const fn several(self) -> bool {
        matches!(
            self,
            Self::Files { several: true } | Self::Folders { several: true }
        )
    }
}

/// What a pane of a picker is for.
pub(crate) struct Picking {
    pub(crate) takes: Takes,
    /// The files listed: those of the type chosen. `None`: all.
    pub(crate) only: Option<NameFilter>,
    /// The program wants pictures: folders with no view of their own show as icons.
    pub(crate) pictures: bool,
    /// The preview is open here. Not the setting of Arke's windows.
    pub(crate) preview: bool,
    /// How wide what the window draws beside the pane is.
    pub(crate) side: Pixels,
    /// The selection [`Explorer::keep_pickable`] last looked at: the search results' or the
    /// folder's, and its state.
    seen: Option<(bool, u64)>,
    /// What the preview draws with nothing, or several items, selected (`view/picker.rs`).
    pub(super) shown: Shown,
}

/// What the preview draws where it isn't one item's.
#[derive(Default)]
pub(super) struct Shown {
    /// The folder listed, or the first of what is selected, each with its picture once made.
    pub(super) items: Vec<(Entry, Option<Arc<RenderImage>>)>,
    /// The free space where the folder is, asked for once for each folder; `None` until known.
    pub(super) free: Option<(PathBuf, Option<u64>)>,
}

impl Picking {
    pub(crate) fn new(takes: Takes, only: Option<NameFilter>, preview: bool) -> Self {
        Self {
            takes,
            only,
            pictures: false,
            preview,
            side: px(0.),
            seen: None,
            shown: Shown::default(),
        }
    }
}

/// What decides what is chosen, as last looked at ([`Explorer::chosen_since`]).
#[derive(PartialEq, Eq)]
pub(crate) struct Seen {
    /// In search results, whether one was picked.
    found: Option<bool>,
    revision: u64,
    level: Option<PathBuf>,
}

/// A part of the pane the keyboard is in, for the picker's Tab order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PanePart {
    /// The row over the list: the path bar and the buttons beside it.
    Path,
    Search,
    List,
}

/// Whether the command `A` works in a picker: going places, looking, and what is done to the
/// items on the way to choosing one (a new folder, a rename, the trash, and Undo).
pub(super) fn allowed<A: gpui::Action>() -> bool {
    use super as e;
    let this = TypeId::of::<A>();
    [
        TypeId::of::<e::GoBack>(),
        TypeId::of::<e::GoForward>(),
        TypeId::of::<e::GoUp>(),
        TypeId::of::<e::Refresh>(),
        TypeId::of::<e::FocusPathBar>(),
        TypeId::of::<e::FocusFilter>(),
        TypeId::of::<e::FocusSearch>(),
        TypeId::of::<e::FocusComputerSearch>(),
        TypeId::of::<e::ToggleSearchMode>(),
        TypeId::of::<e::ToggleHidden>(),
        TypeId::of::<e::CollapseAllGroups>(),
        TypeId::of::<e::ExpandAllGroups>(),
        TypeId::of::<e::ViewDetails>(),
        TypeId::of::<e::ViewIcons>(),
        TypeId::of::<e::ViewIconsExtraLarge>(),
        TypeId::of::<e::ViewIconsMedium>(),
        TypeId::of::<e::ViewIconsSmall>(),
        TypeId::of::<e::ViewColumns>(),
        TypeId::of::<e::ViewPhotos>(),
        TypeId::of::<e::ViewList>(),
        TypeId::of::<e::CopyAsPath>(),
        TypeId::of::<e::CopyFiles>(),
        // Goes to what is on the clipboard (`pick_pasted`).
        TypeId::of::<e::PasteFiles>(),
        TypeId::of::<e::NewFolder>(),
        TypeId::of::<e::RenameFile>(),
        TypeId::of::<e::ops::RenameNext>(),
        TypeId::of::<e::ops::RenamePrev>(),
        TypeId::of::<e::DeleteFiles>(),
        TypeId::of::<e::UndoFileOp>(),
        TypeId::of::<e::RedoFileOp>(),
    ]
    .contains(&this)
}

/// Whether the menu has the row of `command` in a picker.
const fn keeps(command: MenuCommand) -> bool {
    matches!(
        command,
        MenuCommand::NewFolder
            | MenuCommand::Rename
            | MenuCommand::Delete
            | MenuCommand::CopyPath
            | MenuCommand::Undo
            | MenuCommand::Redo
    )
}

/// The rows of `entries` a picker's menu has.
pub(super) fn menu(entries: Vec<MenuEntry>) -> Vec<MenuEntry> {
    entries
        .into_iter()
        .filter_map(|entry| match entry {
            MenuEntry::Item(item) => keeps(item.command).then_some(MenuEntry::Item(item)),
            MenuEntry::Actions(mut items) => {
                items.retain(|item| keeps(item.command));
                (!items.is_empty()).then_some(MenuEntry::Actions(items))
            }
            // "New folder" is in the folder's "New".
            MenuEntry::Submenu { children, .. } => children.into_iter().find(
                |child| matches!(child, MenuEntry::Item(i) if i.command == MenuCommand::NewFolder),
            ),
            MenuEntry::Separator => Some(MenuEntry::Separator),
        })
        .collect()
}

impl Explorer {
    /// What the pane is for, in a picker.
    pub(crate) const fn picking(&self) -> Option<&Picking> {
        self.picking.as_ref()
    }

    /// One click opens what it is on (the setting). In a picker it only ever selects.
    pub(super) fn opens_on_click(&self) -> bool {
        self.picking.is_none() && crate::prefs::single_click()
    }

    /// The preview pane is on: in a picker its own, else the setting `on`.
    pub(super) fn wants_preview(&self, on: bool) -> bool {
        self.picking.as_ref().map_or(on, |p| p.preview)
    }

    /// The window drew what is beside the pane `side` wide.
    pub(crate) fn set_pick_side(&mut self, side: Pixels, cx: &mut Context<Self>) {
        if let Some(picking) = &mut self.picking
            && picking.side != side
        {
            picking.side = side;
            cx.notify();
        }
    }

    /// Another type was chosen: the files listed, and found, are the ones `only` takes.
    pub(crate) fn set_pick_filter(&mut self, only: Option<NameFilter>, cx: &mut Context<Self>) {
        let Some(picking) = &mut self.picking else {
            return;
        };
        if picking.only == only {
            return;
        }
        picking.only = only;
        self.dir_service.show_only(self.listed_files());
        if let Some(here) = self.current_path().map(Path::to_path_buf) {
            self.navigate(here, NavKind::Refresh, cx);
        }
        if self.search.mode {
            self.update_search(cx);
        }
    }

    /// What the list is limited to.
    pub(super) fn listed_files(&self) -> Option<Arc<NameFilter>> {
        self.picking.as_ref()?.only.clone().map(Arc::new)
    }

    /// `query`, looking only for what can be chosen: files of the type chosen and folders, or
    /// folders alone where a file is of no use.
    pub(super) fn pickable(&self, mut query: Query) -> Query {
        if let Some(picking) = &self.picking {
            query.only = self.listed_files();
            if !matches!(picking.takes, Takes::Files { .. }) {
                query.kind = Some(Kind::Folder);
            }
        }
        query
    }

    /// The text to search the whole computer for `query` with, as [`Self::pickable`] limits it.
    pub(super) fn pickable_text(&self, query: String) -> String {
        match &self.picking {
            Some(p) if !query.is_empty() && !matches!(p.takes, Takes::Files { .. }) => {
                format!("{query} folder:")
            }
            _ => query,
        }
    }

    /// Of what a search of the computer found, keeps the folders and the files of the type chosen:
    /// the index is asked by text, which says nothing of types.
    pub(super) fn keep_pickable_hits(&self, found: &mut crate::global_search::Found) {
        let Some(only) = self.picking.as_ref().and_then(|p| p.only.as_ref()) else {
            return;
        };
        for hits in [Some(&mut found.exact), found.similar.as_mut()] {
            let Some(hits) = hits else {
                continue;
            };
            hits.retain(|hit| {
                let name = hit.path.file_name().map(std::ffi::OsStr::to_string_lossy);
                hit.is_dir || name.is_some_and(|name| only.is_match(&name))
            });
        }
    }

    /// Files show greyed: they can't be chosen.
    pub(super) fn greys_files(&self) -> bool {
        (self.picking.as_ref()).is_some_and(|p| p.takes.folders_only())
    }

    /// Takes out of the selection what the program can't be given: files where it asked for a
    /// folder, and all but the last one selected where it takes one. Run before each frame, so
    /// it holds whatever selected them (a click, a key, a marquee, Ctrl+A).
    pub(super) fn keep_pickable(&mut self) {
        let Some(picking) = &mut self.picking else {
            return;
        };
        let takes = picking.takes;
        let found = self.search.mode;
        let selection = if found {
            &self.search_pick.selection
        } else {
            &self.selection
        };
        if picking.seen == Some((found, selection.revision())) {
            return;
        }
        if takes.folders_only() && !selection.is_empty() {
            let files: Vec<Arc<str>> = if self.search.mode {
                (self.search.results.iter().flat_map(|r| r.hits.iter()))
                    .filter(|hit| !hit.entry.is_dir_like() && selection.contains(&hit.rel))
                    .map(|hit| Arc::clone(&hit.rel))
                    .collect()
            } else {
                let view = self.view();
                (view.iter().flat_map(|view| view.iter()))
                    .filter(|e| !e.is_dir_like() && selection.contains(&e.name))
                    .map(|e| Arc::clone(&e.name))
                    .collect()
            };
            self.pick_selection().remove_names(&files);
        }
        let selection = self.pick_selection();
        if !takes.several()
            && selection.len() > 1
            && let Some(last) =
                (selection.cursor().cloned()).or_else(|| selection.names().next().cloned())
        {
            selection.select_name(last);
        }
        let seen = selection.revision();
        if let Some(picking) = &mut self.picking {
            picking.seen = Some((found, seen));
        }
    }

    const fn pick_selection(&mut self) -> &mut arke_core::Selection {
        if self.search.mode {
            &mut self.search_pick.selection
        } else {
            &mut self.selection
        }
    }

    /// Opening a file, or several, answers with what is selected. Returns whether this pane does
    /// that instead of opening them.
    pub(super) fn accept_pick(&self, cx: &mut Context<Self>) -> bool {
        let Some(picking) = &self.picking else {
            return false;
        };
        if !picking.takes.folders_only() {
            cx.emit(ExplorerEvent::PickAccept);
        }
        true
    }

    /// The file `path`, item `ix`, was opened. The keyboard may be on one that isn't selected.
    pub(super) fn pick_index(&mut self, ix: usize, path: &Path, cx: &mut Context<Self>) {
        if !self.menu_targets().iter().any(|(target, _)| target == path) {
            self.select_index(ix, cx);
        }
        self.accept_pick(cx);
    }

    /// Enter in the search box: selects the first result, and once one is selected answers.
    pub(super) fn pick_from_box(&mut self, cx: &mut Context<Self>) {
        if self.chosen().is_empty() {
            if self.list_len() > 0 {
                self.select_index(0, cx);
            }
        } else {
            cx.emit(ExplorerEvent::PickAccept);
        }
    }

    /// What is selected in the list, and whether each is a folder. The first of the results
    /// counts as selected in a tab, but nobody chose it.
    pub(crate) fn chosen(&self) -> Vec<(PathBuf, bool)> {
        if self.search.mode && !self.search_pick.picked {
            return Vec::new();
        }
        self.menu_targets()
    }

    /// [`Self::chosen`], if it may have changed since it was `seen`, which is kept for the next
    /// time. Looks at the selection alone, so it can be asked whenever the pane changed.
    pub(crate) fn chosen_since(&mut self, seen: &mut Option<Seen>) -> Option<Vec<(PathBuf, bool)>> {
        self.keep_pickable();
        let now = Seen {
            found: (self.search.mode).then_some(self.search_pick.picked),
            revision: self.pick_selection().revision(),
            level: self.level_pick_item().map(|(path, _)| path),
        };
        if seen.as_ref() == Some(&now) {
            return None;
        }
        *seen = Some(now);
        Some(self.chosen())
    }

    /// The folder that is chosen, or saved in, while nothing in it is: the one listed, if it is a
    /// real folder of the disk. None while a page covers it or results of the whole computer show.
    pub(crate) fn pick_here(&self) -> Option<&Path> {
        let everywhere = self.search.mode && self.search.global;
        self.current_path()
            .filter(|path| self.page.is_none() && !everywhere && !arke_core::site::off_disk(path))
    }

    /// The part of the pane the keyboard is in; the list while it is somewhere else.
    pub(crate) fn pick_part(&self, window: &Window, cx: &gpui::App) -> PanePart {
        let on = |input: &gpui::Entity<crate::text_input::TextInput>| {
            input.focus_handle(cx).contains_focused(window, cx)
        };
        if on(&self.filter_input) {
            PanePart::Search
        } else if on(&self.path_bar.input) {
            PanePart::Path
        } else {
            PanePart::List
        }
    }

    /// What went wrong, for the picker's strip to say in place of the pane's toast.
    pub(crate) fn take_pick_error(&mut self) -> Option<String> {
        self.error_action = None;
        self.error_failures = None;
        self.error.take()
    }

    /// Says that `paths` stay, having no trash to go to.
    pub(super) fn pick_keeps(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let failure = |path| ItemFailure::new(path, FailReason::NoRecycleBin, String::new());
        let error = ShellError::Items {
            failed: paths.into_iter().map(failure).collect(),
        };
        self.show_op_failure("delete", &error, None, None, None, cx);
        cx.notify();
    }

    /// Clears the search. Returns whether there was one.
    pub(crate) fn clear_pick_search(&mut self, cx: &mut Context<Self>) -> bool {
        let there = !self.query.is_empty() || self.search.mode;
        if there {
            self.reset_filter(cx);
            self.resolve_cursor();
            cx.notify();
        }
        there
    }

    /// Whether the command `A` does anything here.
    pub(super) fn allows<A: gpui::Action>(&self) -> bool {
        self.picking.is_none() || allowed::<A>()
    }

    /// How wide what the window draws beside the pane is.
    pub(super) fn side_width(&self) -> Pixels {
        (self.picking.as_ref()).map_or_else(theme::sidebar_width, |p| p.side)
    }

    /// Before the first folder is listed.
    pub(super) fn start_picking(&mut self) {
        if self.picking.is_none() {
            return;
        }
        self.dir_service.show_only(self.listed_files());
        self.view_mode = self.pick_view(self.view_mode);
        self.keep_pick_display();
    }

    /// What of the display settings isn't followed here.
    pub(super) const fn keep_pick_display(&mut self) {
        if let Some(picking) = &self.picking {
            self.display.preview_pane = picking.preview;
            self.display.search_in_path = false;
        }
    }

    /// The row over the list.
    pub(super) fn render_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if self.picking.is_some() {
            self.render_pick_bar(None, window, cx)
        } else {
            self.render_pane_bar(window, cx).into_any_element()
        }
    }

    /// The pane of a picker takes files dropped anywhere on it.
    pub(super) fn takes_dropped_paths(
        d: gpui::Stateful<gpui::Div>,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let pane = cx.entity().downgrade();
        let place = DropPlace::new(
            DropTarget::Picker,
            crate::spring::Target::Explorer(pane.clone()),
        )
        .key("picker")
        .on_add(move |added, _, cx| {
            if let Added::Picked(paths) = added {
                let _ = pane.update(cx, |this, cx| this.pick_dropped(paths, cx));
            }
        });
        d.drop_target(place)
    }

    /// A path typed in the path bar.
    pub(super) fn pick_typed(&mut self, text: &str, cx: &mut Context<Self>) {
        let shell = &self.services.shell;
        let place = if arke_core::net::is_smb_address(text) {
            shell.smb_folder(text)
        } else {
            let base = self.display_path().map_or_default(Path::to_path_buf);
            arke_core::path::resolve_input(&base, &shell.expand_env(text))
        };
        if let Some(place) = place {
            self.pick_path(place, cx);
        }
    }

    /// Goes to `path`: into it if it is a folder, else to the folder it is in, with it selected
    /// (`arrived_at_plain_file`).
    pub(crate) fn pick_path(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.navigate(path, NavKind::New, cx);
    }

    /// The file `name` is about to be selected in its folder: it is listed even if it isn't of
    /// the type chosen.
    pub(super) fn list_picked(&mut self, name: &str) {
        let Some(picking) = &mut self.picking else {
            return;
        };
        if let Some(only) = picking.only.take_if(|only| !only.is_match(name)) {
            picking.only = Some(only.and(name));
            let only = self.listed_files();
            self.dir_service.show_only(only);
        }
    }

    /// Files dropped on the window are gone to, and selected. Several are when they are together
    /// and the program takes several; else the first is.
    pub(crate) fn pick_dropped(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let several = self.picking.as_ref().is_some_and(|p| p.takes.several());
        let folder = paths.first().and_then(|path| path.parent());
        if let Some(folder) = folder
            && several
            && paths.len() > 1
            && paths.iter().all(|path| path.parent() == Some(folder))
        {
            let names = paths.iter().filter_map(|path| path.file_name());
            let names: Vec<Arc<str>> = names
                .map(|name| Arc::from(name.to_string_lossy()))
                .collect();
            for name in &names {
                self.list_picked(name);
            }
            if !self.select_in_folder(folder, names.clone(), cx) {
                self.navigate_selecting_all(folder.to_path_buf(), NavKind::New, names, cx);
            }
        } else if let Some(path) = paths.into_iter().next() {
            self.pick_path(path, cx);
        }
    }

    /// Ctrl+V: a path on the clipboard, or a file copied, is gone to.
    pub(super) fn pick_pasted(&mut self, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else {
            return;
        };
        let path = item.entries().iter().find_map(|entry| match entry {
            ClipboardEntry::ExternalPaths(paths) => paths.paths().first().cloned(),
            ClipboardEntry::String(text) => {
                let line = text.text().lines().next()?;
                let base = self.display_path().map_or_default(Path::to_path_buf);
                let path = arke_core::path::resolve_input(&base, line)?;
                // A word that happens to be there isn't a path.
                (line.contains(['/', '\\'])).then_some(path)
            }
            ClipboardEntry::Image(_) => None,
        });
        if let Some(path) = path {
            self.pick_path(path, cx);
        }
    }

    /// The view of a folder with none of its own, `view` by the settings: pictures show as icons
    /// when that is what the program wants.
    pub(super) fn pick_view(&self, view: ViewMode) -> ViewMode {
        match &self.picking {
            Some(p) if p.pictures && view == ViewMode::Details => ViewMode::Icons,
            _ => view,
        }
    }

    /// Turns the preview pane on or off: in a picker its own, else the setting.
    pub(super) fn toggle_preview_pane(&mut self, cx: &mut Context<Self>) {
        let on = !self.display.preview_pane;
        let Some(picking) = &mut self.picking else {
            crate::settings::SettingsStore::global(cx)
                .update(cx, |s, cx| s.update(|st| st.preview_pane = on, cx));
            return;
        };
        picking.preview = on;
        self.display.preview_pane = on;
        if on {
            self.preview_cue.fire();
        }
        cx.notify();
    }
}
