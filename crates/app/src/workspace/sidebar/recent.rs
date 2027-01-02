// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! The recent folders as a section of the sidebar (#1779): the ones visited last, newest first,
//! from the list the path bar's own one shows. Off as built: the layout editor and the sidebar's
//! "Show hidden items" put it there. The collapsed sidebar has no buttons for them, which would
//! all look the same; opened over the content it lists them.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui::{AnyElement, App, Context, SharedString, div, prelude::*};

use super::sections::{section_id, section_rule};
use super::tree::{FlatRow, child_name};
use super::{FileDropTarget as _, MenuFor, Root, Sidebar, folder_or_root};
use crate::explorer::DropPlace;
use crate::explorer::drop_policy::Role;
use crate::place_names::{place_label, share_label};
use crate::session_state::each_place_once;
use crate::settings::{SettingsStore, SidebarSection};
use crate::shell::Place;
use crate::theme;

/// How many it lists: the last few places, at a glance. The path bar's list has more.
const SHOWN: usize = 5;

impl Sidebar {
    /// The section's heading and its rows. `rule`: it is the first under the tabs.
    pub(super) fn render_recent(
        &self,
        places: &[Place],
        current: Option<&Path>,
        rule: bool,
        items: &mut Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) {
        const SECTION: SidebarSection = SidebarSection::RecentFolders;
        if rule {
            items.push(section_rule(section_id(SECTION).0));
        }
        let collapsed = SettingsStore::global(cx)
            .read(cx)
            .settings
            .is_collapsed(SECTION);
        items.push(
            self.section_header(SECTION, collapsed, Vec::new(), cx)
                .into_any_element(),
        );
        if collapsed {
            return;
        }
        let start = items.len();
        let folders = recent_folders(places, current, cx);
        if folders.is_empty() {
            items.push(none_row());
        }
        for path in folders {
            items.push(self.recent_row(&path, places, cx));
        }
        self.drop_in(SECTION, items, start);
    }

    /// The row of a recent folder: its icon, its name, and the folder it is in, which tells two of
    /// the same name apart.
    fn recent_row(&self, path: &Path, places: &[Place], cx: &mut Context<Self>) -> AnyElement {
        let shared: Rc<Path> = Rc::from(path);
        let label = {
            let names = &SettingsStore::global(cx).read(cx).settings.place_names;
            recent_label(path, places, |place| place_label(names, place))
        };
        let root = self
            .props
            .view
            .as_ref()
            .and_then(|view| Root::of(path, places, &view.read(cx).known));
        let icon = if let Some(ext) = crate::assets::archive_type(path) {
            crate::assets::archive_visual(&ext, theme::icon())
        } else if root.is_some() {
            folder_or_root(root.as_ref())
        } else {
            self.tree_folder_icon(Rc::clone(&shared), cx)
        };
        let key = SharedString::from(format!("recent-{}", path.display()));
        let drop_key = key.clone();
        let row = FlatRow {
            key,
            selector: format!("recent {label}"),
            label,
            aside: folder_of(path),
            icon,
            // The whole path, as the row has only its end.
            tip: Some(path.display().to_string().into()),
            renaming: None,
            parent: None,
            at: MenuFor::Recent,
        };
        let workspace = self.workspace.clone();
        self.flat_row(
            path,
            row,
            move |row, cx| {
                let place = DropPlace::folder(
                    shared,
                    Role::Tree { children: false },
                    crate::spring::Target::Workspace(workspace),
                )
                .key(drop_key);
                row.with_file_drop(place, cx)
            },
            cx,
        )
    }
}

/// The folders the section lists: the ones visited last, but for the one shown now and, while the
/// favorites are in the sidebar too, the favorites.
fn recent_folders(places: &[Place], current: Option<&Path>, cx: &mut App) -> Vec<PathBuf> {
    let store = SettingsStore::global(cx).read(cx);
    let settings = &store.settings;
    let mut listed: Vec<PathBuf> = Vec::new();
    if !settings.is_hidden(SidebarSection::Favorites) {
        listed.extend(settings.tiles(places));
        listed.extend(settings.pinned.iter().cloned());
    }
    listed.extend(current.map(Path::to_path_buf));
    let state = store.state.get();
    each_place_once(&state.recent)
        .filter(|path| !listed.iter().any(|p| arke_core::path::same(p, path)))
        .take(SHOWN)
        .cloned()
        .collect()
}

/// What a recent folder is called: a place as the sidebar calls it (`named`), a share with its
/// server, any other by its own name.
pub(crate) fn recent_label(
    path: &Path,
    places: &[Place],
    named: impl Fn(&Place) -> String,
) -> String {
    match places.iter().find(|p| arke_core::path::same(&p.path, path)) {
        Some(place) => named(place),
        None if arke_core::net::is_share_root(path) => share_label(path),
        None => child_name(path),
    }
}

/// The name of the folder `path` is in (`D:` for one at the top of a drive); `None` for a drive or
/// a share, which is in none.
pub(crate) fn folder_of(path: &Path) -> Option<String> {
    let name = child_name(path.parent()?);
    let bare = name.trim_end_matches('\\');
    Some(if bare.is_empty() {
        name
    } else {
        bare.to_owned()
    })
}

/// In the rows' place while there are none: visited folders aren't remembered, or none was yet. Its
/// text is where a row's name would be.
fn none_row() -> AnyElement {
    div()
        .flex_none()
        .h(theme::h_row_side())
        .flex()
        .items_center()
        .gap(theme::s_8())
        .px(theme::s_8())
        .text_size(theme::fs_12())
        .text_color(theme::text_subtle())
        .child(div().size(theme::icon()).flex_none())
        .child(
            div()
                .debug_selector(|| "recent-none".to_owned())
                .min_w_0()
                .truncate()
                .child(t!("path.no_history").into_owned()),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::PlaceKind;

    #[test]
    #[cfg_attr(not(windows), ignore = "written with Windows paths")]
    fn a_recent_folder_says_which_folder_it_is_in() {
        let of = |path: &str| folder_of(Path::new(path));
        assert_eq!(of(r"D:\Projects\Reports").as_deref(), Some("Projects"));
        assert_eq!(of(r"D:\Projects").as_deref(), Some("D:"));
        assert_eq!(of(r"D:\"), None);
        assert_eq!(of(r"\\nas\docs\2026").as_deref(), Some("docs"));
        assert_eq!(of(r"\\nas\docs"), None);
    }

    #[test]
    #[cfg_attr(not(windows), ignore = "written with Windows paths")]
    fn a_recent_folder_is_called_what_the_sidebar_calls_it() {
        let drive = Place {
            label: "Data (D:)".into(),
            path: PathBuf::from(r"D:\"),
            kind: PlaceKind::Drive {
                remote: false,
                space: None,
            },
        };
        let places = [drive];
        let called = |path: &str| recent_label(Path::new(path), &places, |p| p.label.clone());
        assert_eq!(called(r"D:\"), "Data (D:)");
        assert_eq!(called(r"D:\Projects"), "Projects");
        assert!(called(r"\\nas\docs").contains("nas"));
    }
}
