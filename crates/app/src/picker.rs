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
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use gpui::{App, ForeignParent};
use parking_lot::{Condvar, Mutex};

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

impl Choice {
    /// A value that is none of the options, or for a check box neither of its two, is as if none
    /// was given: the first option, or not checked.
    pub(crate) fn new(
        id: String,
        label: String,
        mut value: String,
        options: Vec<(String, String)>,
    ) -> Self {
        match options.first() {
            Some((first, _)) if options.iter().all(|(id, _)| *id != value) => {
                value.clone_from(first);
            }
            None if value != "true" => value = "false".into(),
            _ => {}
        }
        Self {
            id,
            label,
            value,
            options,
        }
    }
}

/// Whether `name` is the name of one item and no path, as a program gives it.
pub(crate) fn is_name(name: &Path) -> bool {
    use std::path::Component;
    let mut parts = name.components();
    matches!(parts.next(), Some(Component::Normal(part)) if part == name.as_os_str())
        && parts.next().is_none()
}

/// The window `parent` names, as the desktop portals write it: `x11:` and its id in hexadecimal,
/// or `wayland:` and its xdg-foreign handle. `None` for any other: the picker stands on its own.
pub(crate) fn parent_window(parent: &str) -> Option<ForeignParent> {
    if let Some(handle) = parent.strip_prefix("wayland:") {
        return (!handle.is_empty()).then(|| ForeignParent::Wayland(handle.into()));
    }
    let id = parent.strip_prefix("x11:")?;
    let id = u32::from_str_radix(id.strip_prefix("0x").unwrap_or(id), 16).ok()?;
    (id != 0).then_some(ForeignParent::X11(id))
}

/// A program's wish to have something chosen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Request {
    pub(crate) mode: Mode,
    /// What the program calls itself: a desktop entry's name, or its file. Empty: it doesn't say,
    /// and nothing is remembered for it.
    pub(crate) app: String,
    pub(crate) title: Option<String>,
    /// The program's window, which the picker stays above. Linux only so far.
    pub(crate) parent: Option<ForeignParent>,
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
pub(crate) struct Reply(Option<flume::Sender<(Outcome, OnTheWay)>>);

/// Where a [`Reply`] comes out.
pub(crate) type Answers = flume::Receiver<(Outcome, OnTheWay)>;

impl Reply {
    /// With where the answer comes out.
    pub(crate) fn new() -> (Self, Answers) {
        let (tx, rx) = flume::bounded(1);
        (Self(Some(tx)), rx)
    }

    fn send(&mut self, outcome: Outcome) {
        if let Some(tx) = self.0.take() {
            // Full: answered before. Closed: nobody waits any more, the program is gone.
            let _ = tx.try_send((outcome, OnTheWay::new()));
        }
    }
}

impl Drop for Reply {
    fn drop(&mut self) {
        self.send(Outcome::Cancelled);
    }
}

/// Kept with an answer until the program has it: Arke may quit with the window that gave it, which
/// waits for these ([`let_answers_out`]).
#[derive(Debug)]
pub(crate) struct OnTheWay(());

static ON_THE_WAY: (Mutex<usize>, Condvar) = (Mutex::new(0), Condvar::new());

impl OnTheWay {
    fn new() -> Self {
        *ON_THE_WAY.0.lock() += 1;
        Self(())
    }
}

impl Drop for OnTheWay {
    fn drop(&mut self) {
        *ON_THE_WAY.0.lock() -= 1;
        ON_THE_WAY.1.notify_all();
    }
}

/// Waits, while Arke quits, until the answers given have reached the programs, at most `limit`.
pub(crate) fn let_answers_out(limit: Duration) {
    let mut left = ON_THE_WAY.0.lock();
    (ON_THE_WAY.1).wait_while_for(&mut left, |left| *left > 0, limit);
}

/// The pickers asked for whose window isn't there yet.
static COMING: AtomicUsize = AtomicUsize::new(0);

/// Whether a picker is about to open: Arke doesn't quit for having no window then.
pub(crate) fn coming() -> bool {
    COMING.load(Ordering::Acquire) > 0
}

/// Counts as [`coming`] for as long as it lives.
struct Coming(());

impl Coming {
    fn new() -> Self {
        COMING.fetch_add(1, Ordering::AcqRel);
        Self(())
    }
}

impl Drop for Coming {
    fn drop(&mut self) {
        COMING.fetch_sub(1, Ordering::AcqRel);
    }
}

/// A [`Request`] on its way to the UI thread ([`serve`]).
pub(crate) struct Asked {
    request: Request,
    /// The activation token the program sent along, for the window to take the focus (Wayland).
    token: Option<String>,
    reply: Reply,
    gone: flume::Receiver<()>,
    /// Gets something once the UI thread has it: from then on the answer takes as long as the
    /// user does.
    accepted: flume::Sender<()>,
    coming: Coming,
}

/// The program's side of a [`Request`] sent with [`ask`].
pub(crate) struct Asking {
    /// Gets something once the window is being made.
    #[cfg_attr(
        all(test, not(target_os = "linux")),
        expect(dead_code, reason = "only Linux lets programs ask for files yet")
    )]
    pub(crate) accepted: flume::Receiver<()>,
    pub(crate) answers: Answers,
    /// Dropped, the program doesn't want the answer any more, and the window goes away.
    pub(crate) wanted: flume::Sender<()>,
}

/// Sends `request` to the UI thread. `None`: Arke is quitting. Any thread.
pub(crate) fn ask(
    queue: &flume::Sender<Asked>,
    request: Request,
    token: Option<String>,
) -> Option<Asking> {
    // Full speed from now, as for any other window (`resident_service.rs`).
    crate::resident::leave();
    let (reply, answers) = Reply::new();
    let (wanted, gone) = flume::bounded(1);
    let (has_it, accepted) = flume::bounded(1);
    let asked = Asked {
        request,
        token,
        reply,
        gone,
        accepted: has_it,
        coming: Coming::new(),
    };
    queue.send(asked).ok()?;
    Some(Asking {
        accepted,
        answers,
        wanted,
    })
}

/// Shows a window for each request sent to the queue it returns ([`ask`]).
pub(crate) fn serve(services: Services, cx: &mut App) -> flume::Sender<Asked> {
    let (tx, rx) = flume::unbounded::<Asked>();
    cx.spawn(async move |cx| {
        while let Ok(asked) = rx.recv_async().await {
            let _ = asked.accepted.try_send(());
            let services = services.clone();
            cx.update(|cx| show(services, asked, cx));
        }
    })
    .detach();
    tx
}

/// How long looking up where a picker starts may hold its window back. A folder that takes longer
/// is on a server or a disk that doesn't answer.
const LOOKUP: Duration = Duration::from_secs(1);

/// What is looked up before the window is there.
struct Start {
    folder: PathBuf,
    types: Vec<filters::Type>,
}

/// Shows a window for what was asked, over the others. It goes away once nothing can come from
/// `gone` any more: the program doesn't want the answer, or is no longer there.
fn show(services: Services, asked: Asked, cx: &mut App) {
    let Asked {
        request,
        token,
        mut reply,
        gone,
        coming,
        ..
    } = asked;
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
        if gone.is_disconnected() {
            drop((reply, coming));
            cx.update(crate::resident_service::no_window_came);
            return;
        }
        cx.update(|cx| {
            if let Some(token) = token {
                cx.set_activation_token(token);
            }
            if let Err(err) = window::open(services, request, start, &mut reply, gone, cx) {
                log::error!("cannot open a picker: {err}");
                reply.send(Outcome::Failed);
            }
            drop(coming);
            crate::resident_service::no_window_came(cx);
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
    fn a_parent_is_read_as_the_portals_write_it() {
        assert_eq!(
            parent_window("x11:3a00007"),
            Some(ForeignParent::X11(0x3a0_0007))
        );
        assert_eq!(parent_window("x11:0x1F"), Some(ForeignParent::X11(0x1f)));
        let handle = "wayland:a:b-c";
        assert_eq!(
            parent_window(handle),
            Some(ForeignParent::Wayland("a:b-c".into()))
        );
        for none in ["", "x11:", "x11:0", "x11:zz", "wayland:", "0x1A2B3C"] {
            assert_eq!(parent_window(none), None, "{none:?}");
        }
    }

    #[test]
    fn quitting_waits_for_an_answer_on_its_way() {
        let (mut reply, answers) = Reply::new();
        reply.send(Outcome::Cancelled);
        let taken = answers.recv().unwrap();
        let started = std::time::Instant::now();
        let_answers_out(Duration::from_millis(50));
        assert!(started.elapsed() >= Duration::from_millis(50));
        let slow = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(20));
            drop(taken);
        });
        let_answers_out(Duration::from_secs(20));
        assert!(started.elapsed() < Duration::from_secs(10));
        slow.join().unwrap();
    }

    #[test]
    fn a_request_is_answered_once_and_always() {
        let (mut reply, answer) = Reply::new();
        reply.send(Outcome::Failed);
        drop(reply);
        let answers: Vec<Outcome> = answer.drain().map(|(outcome, _)| outcome).collect();
        assert_eq!(answers, [Outcome::Failed]);

        let (reply, answer) = Reply::new();
        drop(reply);
        assert_eq!(answer.try_recv().unwrap().0, Outcome::Cancelled);
    }
}
