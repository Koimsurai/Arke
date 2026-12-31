// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! "Copy to" and "Move to" (#2638): the submenus that put the menu's items into another folder
//! without going there.
//!
//! They list the other pane's folder while the view is split, the folders something was put into
//! last ([`Explorer::remember_put_in`]), the favorites, and "Choose folder…". A folder the items
//! are in already, or one of them, isn't listed. All of it is known without the disk: a folder
//! that is gone is found out when it is picked.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{App, Context, SharedString, Window};

use super::build::menu_name;
use super::{KEYED, MenuCommand, MenuEntry, MenuItem, glyph_for, heading, text_row};
use crate::assets::Icon;
use crate::explorer::dnd::useful_drop;
use crate::explorer::{AppEvent, Explorer};
use crate::place_names::place_label;
use crate::settings::SettingsStore;
use crate::shell::PickRequest;
use crate::workspace::{favorite_folders, folder_of, recent_label, root_icon};

/// The submenus' keys (`MenuEntry::Submenu::key`), their entries in Settings › Context menu.
const COPY_TO: &str = "copy_to";
const MOVE_TO: &str = "move_to";

/// How many of the folders something was put into are listed: the last few, at a glance.
const RECENT: usize = 3;

/// Which folder a row of the submenus stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PutIn {
    /// The one at this place in the menu's list (`ContextMenu::put_in`).
    Place(usize),
    /// The one chosen in the dialog it opens.
    Choose,
}

/// A folder listed, with its name and icon.
type Listed = (PathBuf, String, Icon);

/// The two submenus with "Choose folder…" only; the folders come with [`Explorer::fill_put_in`].
pub(super) fn submenus() -> [MenuEntry; 2] {
    let submenu = |key, label: SharedString, glyph, choose| MenuEntry::Submenu {
        label,
        access: None,
        enabled: true,
        icon: None,
        glyph: Some(glyph),
        // A page has no dialog for it.
        children: (!cfg!(target_family = "wasm"))
            .then(|| {
                MenuEntry::Item(MenuItem {
                    glyph: Some(Icon::More),
                    ..text_row(t!("menu.choose_folder").into(), None, choose, true)
                })
            })
            .into_iter()
            .collect(),
        shell: false,
        lazy: None,
        key: Some(key),
        pin: None,
    };
    [
        submenu(
            COPY_TO,
            t!("menu.copy_to").into(),
            Icon::Copy,
            MenuCommand::CopyTo(PutIn::Choose),
        ),
        submenu(
            MOVE_TO,
            t!("menu.move_to").into(),
            Icon::ArrowRight,
            MenuCommand::MoveTo(PutIn::Choose),
        ),
    ]
}

/// Whether `entry` is no row that can be picked: a heading or a line.
pub(super) const fn between_rows(entry: &MenuEntry) -> bool {
    match entry {
        MenuEntry::Item(item) => item.heading,
        MenuEntry::Separator => true,
        MenuEntry::Submenu { .. } | MenuEntry::Actions(_) => false,
    }
}

/// The rows of one of the submenus: `groups` with a line between two of them.
fn with_lines(groups: Vec<Vec<MenuEntry>>) -> Vec<MenuEntry> {
    let mut rows = Vec::new();
    for group in groups.into_iter().filter(|group| !group.is_empty()) {
        if !rows.is_empty() {
            rows.push(MenuEntry::Separator);
        }
        rows.extend(group);
    }
    rows
}

/// Names the folders so that no two read the same: one whose name another has too says which
/// folder it is in.
fn tell_apart(listed: &mut [Listed]) {
    let names: Vec<String> = listed.iter().map(|(_, name, _)| name.clone()).collect();
    for (ix, (path, name, _)) in listed.iter_mut().enumerate() {
        let shared = (names.iter().enumerate()).any(|(other, known)| other != ix && known == name);
        if let Some(folder) = folder_of(path).filter(|_| shared) {
            *name = format!("{name} ({folder})");
        }
    }
}

impl Explorer {
    /// Fills "Copy to" and "Move to" among `entries` for `targets`. The folders they list are
    /// returned, for the menu to keep.
    pub(super) fn fill_put_in(
        &self,
        entries: &mut Vec<MenuEntry>,
        targets: &[(PathBuf, bool)],
        cx: &mut App,
    ) -> Vec<PathBuf> {
        let ours = |entry: &MenuEntry| {
            matches!(
                entry,
                MenuEntry::Submenu {
                    key: Some(COPY_TO | MOVE_TO),
                    ..
                }
            )
        };
        if !entries.iter().any(ours) {
            return Vec::new();
        }
        let (recent, favorites) = self.put_in_folders(targets, cx);
        for entry in entries.iter_mut() {
            let MenuEntry::Submenu {
                children,
                key: Some(key @ (COPY_TO | MOVE_TO)),
                ..
            } = entry
            else {
                continue;
            };
            let is_move = *key == MOVE_TO;
            let command = |to| {
                if is_move {
                    MenuCommand::MoveTo(to)
                } else {
                    MenuCommand::CopyTo(to)
                }
            };
            let row = |ix: usize, (_, name, icon): &Listed| {
                MenuEntry::Item(MenuItem {
                    glyph: Some(*icon),
                    ..text_row(
                        menu_name(name).into(),
                        None,
                        command(PutIn::Place(ix)),
                        true,
                    )
                })
            };
            let group = |title: SharedString, first: usize, listed: &[Listed]| {
                let rows = (listed.iter().enumerate()).map(|(ix, folder)| row(first + ix, folder));
                let title = (!listed.is_empty()).then(|| heading(title));
                title.into_iter().chain(rows).collect::<Vec<_>>()
            };
            // Split view: Alt+C / Alt+M are hard to find from the keyboard alone.
            let peer = self.pane.peer.is_some().then(|| {
                let command = if is_move {
                    MenuCommand::MoveToPeer
                } else {
                    MenuCommand::CopyToPeer
                };
                MenuEntry::Item(MenuItem {
                    glyph: glyph_for(command),
                    ..text_row(t!("menu.other_pane").into(), KEYED, command, true)
                })
            });
            let choose = std::mem::take(children);
            *children = with_lines(vec![
                peer.into_iter().collect(),
                group(t!("menu.put_in_recent").into(), 0, &recent),
                group(t!("sidebar.favorites").into(), recent.len(), &favorites),
                choose,
            ]);
        }
        entries.retain(|entry| {
            let empty = matches!(entry, MenuEntry::Submenu { children, .. } if children.is_empty());
            !(empty && ours(entry))
        });
        let listed = recent.into_iter().chain(favorites);
        listed.map(|(path, ..)| path).collect()
    }

    /// The folders `targets` can be put into: the last few something was put into, and the
    /// favorites.
    fn put_in_folders(
        &self,
        targets: &[(PathBuf, bool)],
        cx: &mut App,
    ) -> (Vec<Listed>, Vec<Listed>) {
        let sources: Vec<&Path> = targets.iter().map(|(path, _)| path.as_path()).collect();
        let store = SettingsStore::global(cx).read(cx);
        let settings = &store.settings;
        let mut favorites = favorite_folders(settings, &self.places);
        let known: Vec<PathBuf> = favorites.iter().map(|(path, ..)| path.clone()).collect();
        favorites.retain(|(path, ..)| useful_drop(&sources, path));
        let recent: Vec<PathBuf> = {
            let state = store.state.get();
            crate::session_state::each_place_once(&state.put_in)
                .filter(|path| !known.iter().any(|p| arke_core::path::same(p, path)))
                .filter(|path| useful_drop(&sources, path))
                .take(RECENT)
                .cloned()
                .collect()
        };
        let named = recent.into_iter().map(|path| {
            let name = recent_label(&path, &self.places, |place| {
                place_label(&settings.place_names, place)
            });
            let icon = root_icon(&path, &self.places)
                .unwrap_or_else(|| crate::assets::folder_glyph(&path));
            (path, name, icon)
        });
        // Named together: a recent folder can be called what a favorite is.
        let mut listed: Vec<Listed> = named.collect();
        let first = listed.len();
        listed.append(&mut favorites);
        tell_apart(&mut listed);
        let favorites = listed.split_off(first);
        (listed, favorites)
    }

    /// Something is put into `folder`: it comes first in the submenus' list from now on, unless
    /// remembering folders is off. The inside of an archive isn't a place of its own.
    pub(in crate::explorer) fn remember_put_in(folder: &Path, cx: &mut App) {
        if arke_core::archive_path::in_archive(folder) {
            return;
        }
        let store = SettingsStore::global(cx).read(cx);
        let on = store.settings.remember_folders;
        store.state.change_if(|st| st.remember_put_in(folder, on));
    }

    /// Copies or moves `targets` into the folder of a row picked, `folders` being the menu's.
    pub(super) fn put_in(
        &self,
        to: PutIn,
        is_move: bool,
        targets: Vec<(PathBuf, bool)>,
        folders: &[PathBuf],
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let sources: Vec<PathBuf> = targets.into_iter().map(|(path, _)| path).collect();
        match to {
            PutIn::Place(ix) => {
                if let Some(folder) = folders.get(ix) {
                    self.put_in_listed(sources, folder.clone(), is_move, cx);
                }
            }
            PutIn::Choose => {
                let title = if is_move {
                    t!("menu.move_to")
                } else {
                    t!("menu.copy_to")
                };
                let request = PickRequest {
                    folders: true,
                    title: title.into_owned(),
                    filter_name: String::new(),
                    patterns: String::new(),
                    folder: (self.current_path())
                        .filter(|path| !arke_core::site::off_disk(path))
                        .map(Path::to_path_buf),
                };
                let shell = &self.services.shell;
                crate::pick_file::pick_file(shell, request, window, cx, move |this, folder, cx| {
                    if is_move && crate::explorer::dnd::already_in(&sources, &folder) {
                        this.notice.text = Some(t!("ops.already_there").into_owned());
                        cx.notify();
                        return;
                    }
                    this.run_told_transfer(sources, folder, is_move, cx);
                });
            }
        }
    }

    /// Puts `sources` into `folder`, one listed: it may be gone since it was, which is said, and a
    /// recent one isn't listed again.
    fn put_in_listed(
        &self,
        sources: Vec<PathBuf>,
        folder: PathBuf,
        is_move: bool,
        cx: &mut Context<Self>,
    ) {
        let fs = Arc::clone(&self.services.fs);
        let looked = folder.clone();
        let there = crate::ask::on_thread("put-in", move || fs.stat(&looked).map(drop));
        cx.spawn(async move |this, cx| {
            let gone = match there.await {
                Some(Err(err)) if err.kind() == std::io::ErrorKind::NotFound => Some(err),
                // Anything else is the operation's to tell.
                _ => None,
            };
            let _ = this.update(cx, |this, cx| {
                let Some(err) = gone else {
                    this.run_told_transfer(sources, folder, is_move, cx);
                    return;
                };
                let store = SettingsStore::global(cx).read(cx);
                store.state.change(|st| {
                    st.put_in
                        .retain(|path| !arke_core::path::same(path, &folder));
                });
                let name = crate::place_names::folder_name(&folder);
                let text = t!("error.open_failed", name = name, error = err).into_owned();
                let _ = this.events_tx.send(AppEvent::Notice(Err(text)));
            });
        })
        .detach();
    }
}
