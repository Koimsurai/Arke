// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! Tabs on a drive that is being removed. Nothing in Arke may keep the drive busy, so each of them
//! goes to the user folder before Windows or Arke's own eject takes the drive away. When the
//! removal is refused, the drive stays, and the tabs that are still where they were put go back to
//! their folders.

use std::path::{Path, PathBuf};

use gpui::{App, Context, Entity, Global};

use super::Workspace;
use crate::explorer::Explorer;

/// The drives Arke is ejecting itself, one entry for each eject under way. Arke tries more than
/// once, and Windows tells of each refusal: the tabs wait for the end of it
/// ([`eject_ended`]), as going back in between would keep the drive busy.
#[derive(Default)]
struct Ejecting(Vec<PathBuf>);

impl Global for Ejecting {}

fn ejecting(drive: &Path, cx: &App) -> bool {
    cx.try_global::<Ejecting>()
        .is_some_and(|ejecting| ejecting.0.iter().any(|d| d == drive))
}

/// `drive` is being removed or dismounted: every window moves its tabs off it. A removal before
/// this one is over, however it went: what had left the drive then stays where it is.
pub(crate) fn leave_drive_everywhere(drive: &Path, cx: &mut App) {
    if !ejecting(drive, cx) {
        in_every_window(cx, |ws, cx| ws.forget_drive(drive, cx));
    }
    in_every_window(cx, |ws, cx| ws.leave_drive(drive, cx));
}

/// `drive` is gone: its tabs leave it for good.
pub(crate) fn drive_gone_everywhere(drive: &Path, cx: &mut App) {
    in_every_window(cx, |ws, cx| {
        ws.leave_drive(drive, cx);
        ws.forget_drive(drive, cx);
    });
}

/// The removal of `drive` was refused: the tabs that left it for that go back.
pub(crate) fn drive_stays_everywhere(drive: &Path, cx: &mut App) {
    if !ejecting(drive, cx) {
        in_every_window(cx, |ws, cx| ws.return_to_drive(drive, cx));
    }
}

/// Arke starts to eject `drive`.
pub(super) fn eject_begins(drive: &Path, cx: &mut App) {
    leave_drive_everywhere(drive, cx);
    cx.default_global::<Ejecting>().0.push(drive.to_path_buf());
}

/// Arke's eject of `drive` ended; `gone` when it went.
pub(super) fn eject_ended(drive: &Path, gone: bool, cx: &mut App) {
    let under_way = &mut cx.default_global::<Ejecting>().0;
    if let Some(ix) = under_way.iter().position(|d| d == drive) {
        under_way.remove(ix);
    }
    if gone {
        drive_gone_everywhere(drive, cx);
    } else {
        drive_stays_everywhere(drive, cx);
    }
}

fn in_every_window(cx: &mut App, mut change: impl FnMut(&mut Workspace, &mut Context<Workspace>)) {
    for window in crate::app_windows::explorer_windows(cx) {
        let _ = window.update(cx, |ws, _, cx| change(ws, cx));
    }
}

/// Whether `path` is on the drive whose root is `drive`: by its letter (in any case) or its share,
/// and on Linux by the folder it is mounted at.
fn on_drive(path: &Path, drive: &Path) -> bool {
    use arke_core::archive_path::ArchivePath;
    use arke_core::watches::volume_key;
    volume_key(drive).map_or_else(
        || match ArchivePath::from_path(path) {
            Some(place) => place.file().starts_with(drive),
            None => path.starts_with(drive),
        },
        |drive| volume_key(path) == Some(drive),
    )
}

impl Workspace {
    /// The panes of every tab whose folder, as `folder` gives it, is on `drive`.
    fn panes_on(
        &self,
        drive: &Path,
        folder: impl Fn(&Explorer) -> Option<&Path>,
        cx: &App,
    ) -> Vec<Entity<Explorer>> {
        self.tabs
            .iter()
            .flat_map(|t| t.panes.iter().map(|p| &p.view))
            .filter(|view| folder(view.read(cx)).is_some_and(|path| on_drive(path, drive)))
            .cloned()
            .collect()
    }

    fn leave_drive(&mut self, drive: &Path, cx: &mut Context<Self>) {
        let home = super::home();
        for view in self.panes_on(drive, Explorer::display_path, cx) {
            // A page over the tab (the Recycle Bin, Home) stays where it is, and the folder it
            // returns to is the user folder with nothing of the drive left.
            let covered = self.keep_pages_over(view.entity_id(), &home);
            let home = home.clone();
            view.update(cx, |v, cx| v.leave_drive(home, covered, cx));
        }
    }

    fn return_to_drive(&mut self, drive: &Path, cx: &mut Context<Self>) {
        for view in self.panes_on(drive, Explorer::left_on_drive, cx) {
            let Some(folder) = view.update(cx, |v, _| v.take_left_on_drive()) else {
                continue;
            };
            let covered = self.keep_pages_over(view.entity_id(), &folder);
            view.update(cx, |v, cx| v.return_to_drive(folder, covered, cx));
        }
    }

    fn forget_drive(&self, drive: &Path, cx: &mut Context<Self>) {
        for view in self.panes_on(drive, Explorer::left_on_drive, cx) {
            view.update(cx, |v, _| v.take_left_on_drive());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What leaves a drive before it is ejected.
    #[test]
    fn a_folder_is_on_the_drive_it_is_below() {
        let on = |path: &str, drive: &str| on_drive(Path::new(path), Path::new(drive));
        assert!(on("/media/me/Stick", "/media/me/Stick"));
        assert!(on("/media/me/Stick/a/b", "/media/me/Stick"));
        assert!(!on("/media/me/Stick 2", "/media/me/Stick"));
        assert!(!on("/home/me", "/media/me/Stick"));
        if cfg!(windows) {
            assert!(on(r"e:\a", r"E:\"));
            assert!(!on(r"C:\a", r"E:\"));
        }
    }
}
