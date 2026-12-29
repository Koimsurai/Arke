// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! The window in which the user chooses files for another program: to open, to save under a name,
//! or a folder (#2109).
//!
//! A program's wish comes as a [`Request`], over the integration API or from the desktop
//! (`platform/linux`), and [`open`] shows a window for it. Each window answers its own request,
//! once ([`Reply`]): however it goes away, the program gets an answer. When the program goes away
//! first, so does the window.
//!
//! The list, the path bar, the search and the preview are a pane of Arke's windows
//! (`explorer/picking.rs`), and the sidebar is theirs too (`workspace/sidebar/picking.rs`). Here is
//! what only a picker has: the window and its title row (`window.rs`), the strip under the list
//! that says what is chosen and answers (`answer.rs`), the types of files (`filters.rs`) and the
//! name to save under (`names.rs`).
//!
//! What the program says is shown as plain text and nothing more. Arke never makes, writes or
//! deletes the file saved: it gives the path.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use gpui::App;

use crate::explorer::{Services, spawn_thread};
use crate::settings::SettingsStore;
use crate::shell::{KnownFolder, PlaceKind};

mod answer;
mod filters;
mod names;
mod window;

pub(crate) use filters::Filter;
pub(crate) use window::{Picker, bind_keys};

/// What a program wants chosen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    /// Files that are there.
    Open { several: bool },
    /// Folders; or, with `names`, the one these new files go in.
    Folder { several: bool, names: Vec<PathBuf> },
    /// Where a file goes, and its name.
    Save {
        /// The name it starts with, never a path.
        name: String,
        /// What a name without an extension gets. `None`: what the type chosen says.
        extension: Option<String>,
        /// Whether a name that is taken is asked about.
        confirm_replace: bool,
    },
}

/// Something else the program asks in the same window: a list to choose from, or a check box
/// where there is none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Choice {
    pub(crate) id: String,
    pub(crate) label: String,
    /// The `id` of the option chosen; `"true"` or `"false"` for a check box.
    pub(crate) value: String,
    /// The options: `id` and what is shown.
    pub(crate) options: Vec<(String, String)>,
}

/// A program's wish to have something chosen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Request {
    pub(crate) mode: Mode,
    /// What the program calls itself: a desktop entry's name, or its file. Empty: it doesn't say,
    /// and nothing is remembered for it.
    pub(crate) app: String,
    pub(crate) title: Option<String>,
    /// Where it starts. One that isn't there is as if none was given.
    pub(crate) folder: Option<PathBuf>,
    pub(crate) filters: Vec<Filter>,
    /// The one of `filters` it starts with.
    pub(crate) filter: usize,
    pub(crate) choices: Vec<Choice>,
    /// The button that answers.
    pub(crate) accept: Option<String>,
}

/// What was chosen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Answer {
    pub(crate) paths: Vec<PathBuf>,
    /// The type chosen, where the program gave any.
    pub(crate) filter: Option<usize>,
    /// The value of each of [`Request::choices`], in their order.
    pub(crate) choices: Vec<(String, String)>,
}

/// How a [`Request`] ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    Chosen(Answer),
    Cancelled,
    /// No window could be shown.
    Failed,
}

/// The one answer to a [`Request`]. Dropped without one, it says [`Outcome::Cancelled`]: whatever
/// closes the window, the program isn't left waiting.
pub(crate) struct Reply(Option<flume::Sender<Outcome>>);

impl Reply {
    /// With where the answer comes out.
    pub(crate) fn new() -> (Self, flume::Receiver<Outcome>) {
        let (tx, rx) = flume::bounded(1);
        (Self(Some(tx)), rx)
    }

    fn send(&mut self, outcome: Outcome) {
        if let Some(tx) = self.0.take() {
            // Full: answered before. Closed: nobody waits any more, the program is gone.
            let _ = tx.try_send(outcome);
        }
    }
}

impl Drop for Reply {
    fn drop(&mut self) {
        self.send(Outcome::Cancelled);
    }
}

/// How long looking up where a picker starts may hold its window back. A folder that takes longer
/// is on a server or a disk that doesn't answer.
const LOOKUP: Duration = Duration::from_secs(1);

/// What is looked up before the window is there.
struct Start {
    folder: PathBuf,
    types: Vec<filters::Type>,
}

/// Shows a window for `request`, over the others, which answers to `reply`. It goes away once
/// `gone` gets something or nothing can come from it any more: the program doesn't want the
/// answer, or is no longer there.
pub(crate) fn open(
    services: Services,
    request: Request,
    mut reply: Reply,
    gone: flume::Receiver<()>,
    cx: &mut App,
) {
    // It would be a window of its own, and a page has room for one.
    if cfg!(target_family = "wasm") {
        return reply.send(Outcome::Failed);
    }
    let last = (SettingsStore::global(cx).read(cx).state.get())
        .last_pick(&request.app)
        .map(Path::to_path_buf);
    let (tx, rx) = flume::bounded(2);
    let late = tx.clone();
    let (shell, fs) = (Arc::clone(&services.shell), Arc::clone(&services.fs));
    let wished = [request.folder.clone(), last];
    let filters = request.filters.clone();
    spawn_thread("picker-start", move || {
        let types = (filters.iter())
            .map(|filter| filters::Type::of(filter, |mime| shell.type_globs(mime)))
            .collect();
        let there = |path: &PathBuf| fs.stat(path).is_ok_and(|entry| entry.is_dir_like());
        let folder = (wished.into_iter().flatten().find(there)).unwrap_or_else(|| {
            let mut places = shell.load_places().into_iter();
            let downloads = PlaceKind::Folder(KnownFolder::Downloads);
            let downloads = places.find(|place| place.kind == downloads);
            downloads.map_or_else(crate::app_windows::home_folder, |place| place.path)
        });
        let _ = tx.send(Some(Start { folder, types }));
    });
    cx.spawn(async move |cx| {
        let timer = cx.background_executor().timer(LOOKUP);
        let waited = cx.background_executor().spawn(async move {
            timer.await;
            let _ = late.send(None);
        });
        let start = rx.recv_async().await.ok().flatten();
        drop(waited);
        let start = start.unwrap_or_else(|| Start {
            folder: crate::app_windows::home_folder(),
            types: (request.filters.iter())
                .map(|filter| filters::Type::of(filter, |_| Vec::new()))
                .collect(),
        });
        // Given up meanwhile.
        if gone.is_disconnected() || !gone.is_empty() {
            return;
        }
        cx.update(|cx| {
            if let Err(err) = window::open(services, request, start, &mut reply, gone, cx) {
                log::error!("cannot open a picker: {err}");
                reply.send(Outcome::Failed);
            }
        });
    })
    .detach();
}

/// The folders open in Arke's windows, those of the window used last first.
fn open_folders(cx: &App) -> Vec<PathBuf> {
    (crate::app_windows::windows_last_used_first(cx).into_iter())
        .filter_map(|window| Some(window.read(cx).ok()?.open_folders(cx)))
        .flatten()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_is_answered_once_and_always() {
        let (mut reply, answer) = Reply::new();
        reply.send(Outcome::Failed);
        drop(reply);
        assert_eq!(answer.drain().collect::<Vec<_>>(), [Outcome::Failed]);

        let (reply, answer) = Reply::new();
        drop(reply);
        assert_eq!(answer.try_recv(), Ok(Outcome::Cancelled));
    }
}
