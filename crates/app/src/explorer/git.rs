// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! The branch the folder shown is on (#268), at the end of the status row, and the menu that opens
//! from it (`git/menu.rs`): switching, making and deleting branches, and what goes to the server
//! and comes from it.
//!
//! - Read when the marks of the same folder are (`version_marks.rs`), and gone with them: off with
//!   the setting, and nothing on a server. The name shows first; how far the branch is from the
//!   server's is counted after it, and only when either moved.
//! - It stays while going from folder to folder of the same project.
//! - Nothing asks the server by itself: what is new there is what it was when it was last asked,
//!   and the menu says when that was.
//! - What is done runs on a thread of its own ([`arke_remote::Remotes::git`]), one thing at a time
//!   in a tab; the pane can go elsewhere meanwhile. Arke doesn't quit in the middle of it.
//! - What Arke won't do itself says why, with the terminal beside it, and changes nothing.

mod menu;

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use arke_core::vcs::{Distance, Ends, GitBranch, GitHead, GitPlace, Unread};
use arke_remote::hub::git::{self, GitDone, GitRun, GitSignIn, GitStop, GitTask};
use gpui::{Context, Window};

use super::confirm::{ConfirmAction, some_names};
use super::{ErrorAction, Explorer, ExplorerEvent};
use crate::motion::Leaving;

pub(in crate::explorer) use menu::bind_keys;

/// What is being done to a repository in any window.
static WORKING: AtomicUsize = AtomicUsize::new(0);

/// Whether anything is being done to a repository: quitting waits for it.
pub(crate) fn working() -> bool {
    WORKING.load(Ordering::Acquire) > 0
}

/// Counts in [`WORKING`] for as long as it lives.
struct Working;

impl Working {
    fn new() -> Self {
        WORKING.fetch_add(1, Ordering::AcqRel);
        Self
    }
}

impl Drop for Working {
    fn drop(&mut self) {
        WORKING.fetch_sub(1, Ordering::AcqRel);
    }
}

/// What a tab knows of the repository its folder is in.
#[derive(Default)]
pub(crate) struct GitCorner {
    place: Option<Rc<GitPlace>>,
    /// How far apart these two are; `None` when that couldn't be told.
    apart: Option<(Ends, Option<Distance>)>,
    /// The folder being read, and set to end the count that follows.
    reading: Option<(PathBuf, Arc<AtomicBool>)>,
    /// Something changed while it was read.
    again: bool,
    /// The two being counted, and set to end that.
    counting: Option<(Ends, Arc<AtomicBool>)>,
    /// The branches of the repository with this top folder.
    branches: Option<(PathBuf, Rc<[GitBranch]>)>,
    /// Counts the reads of the branches: only the last one counts.
    branches_read: u64,
    job: Option<Job>,
    /// The server that wants a sign-in before the job goes on, until the window has asked.
    sign_in: Option<GitSignIn>,
    menu: Option<menu::Menu>,
    closing: Option<Leaving<menu::Menu>>,
    /// The pointer is on the corner.
    on_chip: bool,
    /// What screen readers were told last, and how often they were told anything.
    said: (usize, Option<String>),
}

/// What is being done.
struct Job {
    task: GitTask,
    root: PathBuf,
    run: Arc<GitRun>,
    /// `false` while it waits for the sign-in to its server.
    running: bool,
    /// The window asked for a sign-in, and its dialog is up until the job is over.
    asked: bool,
}

/// What a read tells, one after the other.
enum Told {
    Place(Result<Option<GitPlace>, Unread>),
    Apart(Ends, Option<Distance>),
}

impl GitCorner {
    /// The project's name: that of its top folder.
    fn name(place: &GitPlace) -> String {
        place.root.file_name().map_or_else(
            || place.root.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        )
    }

    /// How far the branch shown is from the server's, once that is known.
    fn distance(&self) -> Option<Distance> {
        let ends = self.place.as_ref()?.ends?;
        self.apart
            .filter(|(counted, _)| *counted == ends)
            .and_then(|(_, distance)| distance)
    }

    /// Ends what is being read and counted.
    fn give_up(&mut self) {
        for stale in (self.reading.take().map(|(_, stale)| stale))
            .into_iter()
            .chain(self.counting.take().map(|(_, stale)| stale))
        {
            stale.store(true, Ordering::Relaxed);
        }
    }

    fn say(&mut self, text: String) {
        self.said = (self.said.0 + 1, Some(text));
    }
}

impl Drop for GitCorner {
    fn drop(&mut self) {
        self.give_up();
    }
}

impl Explorer {
    /// The repository to show: that of the folder shown, not of the one shown before.
    fn git_shown(&self) -> Option<&Rc<GitPlace>> {
        let shown = self.current_path()?;
        self.git
            .place
            .as_ref()
            .filter(|place| shown.starts_with(&place.root))
            .filter(|_| !self.search.global && self.failed.is_none())
    }

    /// Whether the status row ends in a branch, which F6 goes to.
    pub(crate) fn git_chip_shown(&self) -> bool {
        self.display.status_chip && self.git_shown().is_some()
    }

    /// Forgets the repository: the marks were turned off, or the folder is on a server.
    pub(super) fn forget_git(&mut self) {
        if self.git.place.is_some() || self.git.reading.is_some() {
            self.git.give_up();
            self.git.place = None;
        }
    }

    /// Whether the folder shown is in no repository, as far as is known.
    pub(super) fn no_git_known(&self) -> bool {
        self.git_shown().is_none()
    }

    /// Reads which branch the folder shown is on, on a thread, and then how far it is from the
    /// server's if either moved.
    pub(super) fn read_git_place(&mut self, cx: &mut Context<Self>) {
        if !git::AVAILABLE {
            return;
        }
        let Some(dir) = self.current_path().map(Path::to_path_buf) else {
            return;
        };
        let corner = &mut self.git;
        if corner.reading.as_ref().is_some_and(|(of, _)| *of == dir) {
            corner.again = true;
            return;
        }
        if let Some((_, stale)) = corner.reading.take() {
            stale.store(true, Ordering::Relaxed);
        }
        let stale = Arc::new(AtomicBool::new(false));
        corner.reading = Some((dir.clone(), Arc::clone(&stale)));
        corner.again = false;
        let known = (corner.counting.as_ref().map(|(ends, _)| *ends))
            .or_else(|| corner.apart.map(|(ends, _)| ends));
        let fs = Arc::clone(&self.services.fs);
        let (tell, told) = flume::unbounded();
        let ended = Arc::clone(&stale);
        super::spawn_thread("git-place", move || {
            let place = arke_core::vcs::git_place(&*fs, &dir);
            let count = (place.as_ref().ok())
                .and_then(Option::as_ref)
                .filter(|place| place.ends.is_some() && place.ends != known)
                .cloned();
            let _ = tell.send(Told::Place(place));
            if let Some(place) = count
                && let Some(ends) = place.ends
            {
                let stale = || ended.load(Ordering::Relaxed);
                let distance = arke_core::vcs::git_distance(&*fs, &place, &stale);
                if !stale() {
                    let _ = tell.send(Told::Apart(ends, distance));
                }
            }
        });
        cx.spawn(async move |this, cx| {
            while let Ok(told) = told.recv_async().await {
                let heard = this.update(cx, |this, cx| {
                    if !stale.load(Ordering::Relaxed) {
                        this.git_told(told, &stale, cx);
                    }
                });
                if heard.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn git_told(&mut self, told: Told, stale: &Arc<AtomicBool>, cx: &mut Context<Self>) {
        let corner = &mut self.git;
        match told {
            Told::Place(place) => {
                corner.reading = None;
                // What can't be read for a moment stays as it was.
                if let Ok(place) = place {
                    let ends = place.as_ref().and_then(|place| place.ends);
                    let known = corner.apart.map(|(counted, _)| counted);
                    let counting = corner.counting.as_ref().map(|(counted, _)| *counted);
                    if ends != counting
                        && let Some((_, stale)) = corner.counting.take()
                    {
                        stale.store(true, Ordering::Relaxed);
                    }
                    if let Some(ends) = ends
                        && Some(ends) != known
                        && Some(ends) != counting
                    {
                        corner.counting = Some((ends, Arc::clone(stale)));
                    }
                    if corner.place.as_deref() != place.as_ref() {
                        corner.place = place.map(Rc::new);
                        cx.notify();
                        if self.git.menu.is_some() {
                            self.read_git_branches(cx);
                        }
                    }
                }
                if std::mem::take(&mut self.git.again) {
                    self.read_git_place(cx);
                }
            }
            Told::Apart(ends, distance) => {
                corner.counting = None;
                corner.apart = Some((ends, distance));
                cx.notify();
            }
        }
    }

    /// Reads the branches there are; those read before show until then.
    fn read_git_branches(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.git_shown().map(|place| place.root.clone()) else {
            return;
        };
        self.git.branches_read += 1;
        let read = self.git.branches_read;
        let (fs, of) = (Arc::clone(&self.services.fs), root.clone());
        let found = crate::ask::on_thread("git-branches", move || {
            arke_core::vcs::git_branches(&*fs, &of)
        });
        cx.spawn(async move |this, cx| {
            let Some(Ok(found)) = found.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if this.git.branches_read == read {
                    this.git_branches_read(root, found.into(), cx);
                }
            });
        })
        .detach();
    }

    /// The branches to list. Before they are read, the one the folder is on.
    fn git_branches(&self) -> Rc<[GitBranch]> {
        let Some(place) = self.git_shown() else {
            return Rc::default();
        };
        match (&self.git.branches, &place.head) {
            (Some((root, branches)), _) if *root == place.root => Rc::clone(branches),
            (_, GitHead::Branch(name)) => Rc::new([GitBranch {
                name: name.clone(),
                current: true,
                committed: None,
                only_on: None,
            }]),
            (_, GitHead::Commit(_)) => Rc::default(),
        }
    }

    /// Does `task` in the repository shown. Nothing while something else is being done.
    fn run_git(&mut self, task: GitTask, window: &Window, cx: &mut Context<Self>) {
        let Some(root) = self.git_shown().map(|place| place.root.clone()) else {
            return;
        };
        if self.git.job.is_some() {
            return;
        }
        self.git.job = Some(Job {
            task,
            root,
            run: Arc::default(),
            running: false,
            asked: false,
        });
        self.go_on_with_git(window, cx);
    }

    /// Starts what is to be done, or starts it again now that the server knows who it is.
    fn go_on_with_git(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(job) = self.git.job.as_mut().filter(|job| !job.running) else {
            return;
        };
        job.running = true;
        let (root, task, run) = (job.root.clone(), job.task.clone(), Arc::clone(&job.run));
        let remotes = Arc::clone(&self.services.remotes);
        // From now on, not only once the thread runs.
        let working = Working::new();
        let ended = crate::ask::on_thread("git", move || {
            let _working = working;
            remotes.git(&root, &task, &run)
        });
        cx.spawn_in(window, async move |this, cx| {
            let ended = ended
                .await
                .unwrap_or_else(|| Err(GitStop::Failed(String::new())));
            let _ = this.update_in(cx, |this, window, cx| this.git_ended(ended, window, cx));
        })
        .detach();
        cx.notify();
    }

    /// Stops what is being done, as soon as nothing is left half done.
    pub(crate) fn stop_git(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(job) = &self.git.job else {
            return;
        };
        if job.running {
            job.run.stop();
            cx.notify();
        } else {
            self.git_ended(Err(GitStop::Cancelled), window, cx);
        }
    }

    /// The sign-in the window asks the user for before the job goes on ([`Self::git_signed_in`]).
    pub(crate) fn git_sign_in(&mut self) -> Option<(GitSignIn, PathBuf)> {
        let ask = self.git.sign_in.take()?;
        let job = self.git.job.as_ref()?;
        Some((ask, job.root.clone()))
    }

    /// The user signed in: the job goes on, and tells whether the server took it.
    pub(crate) fn git_signed_in(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.go_on_with_git(window, cx);
    }

    /// The job is over, or it needs a sign-in to go on.
    fn git_ended(
        &mut self,
        ended: Result<GitDone, GitStop>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(mut job) = self.git.job.take() else {
            return;
        };
        cx.notify();
        let ended = match ended {
            // Stopped just as it asked: it isn't to go on.
            Err(GitStop::SignIn(_)) if job.run.is_stopped() => Err(GitStop::Cancelled),
            Err(GitStop::SignIn(ask)) => {
                (job.running, job.asked) = (false, true);
                self.git.job = Some(job);
                self.close_git_menu(window, cx);
                self.git.sign_in = Some(*ask);
                cx.emit(ExplorerEvent::GitSignIn);
                return;
            }
            ended => ended,
        };
        let Job {
            task, root, asked, ..
        } = job;
        if asked {
            cx.emit(ExplorerEvent::GitSignInOver);
        }
        self.read_git_place(cx);
        self.read_git_branches(cx);
        self.reread_version_marks(cx);
        match ended {
            Ok(done) => self.git_done(&task, done, window, cx),
            Err(GitStop::Cancelled | GitStop::SignIn(_)) => {}
            // Typed in the menu: said under the box, to be put right there.
            Err(stop @ (GitStop::BadName(_) | GitStop::Exists(_)))
                if self.git_name_refused(&stop) => {}
            Err(GitStop::Unmerged(name)) => {
                self.close_git_menu(window, cx);
                self.ask(
                    t!("repo.delete_title").into_owned(),
                    GitStop::Unmerged(name.clone()).to_string(),
                    t!("repo.delete").into_owned(),
                    true,
                    ConfirmAction::DeleteBranch(name),
                    window,
                    cx,
                );
            }
            Err(stop) => {
                self.close_git_menu(window, cx);
                self.error_action = needs_git(&stop).then_some(ErrorAction::GitTerminal(root));
                self.error = Some(told_short(stop).to_string());
            }
        }
    }

    fn git_done(
        &mut self,
        task: &GitTask,
        done: GitDone,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = match task {
            GitTask::Check => {
                self.git.say(t!("repo.check_done").into_owned());
                return;
            }
            GitTask::Switch { name, .. } | GitTask::Create { name } => {
                self.close_git_menu(window, cx);
                self.git
                    .say(t!("repo.on_branch", name = name.as_str()).into_owned());
                return;
            }
            GitTask::Delete { name, .. } => t!("repo.deleted", name = name.as_str()).into_owned(),
            GitTask::Pull | GitTask::Push | GitTask::Sync => {
                let parts: Vec<String> = [
                    (done.pulled > 0).then(|| tn!("repo.pulled", done.pulled).into_owned()),
                    (done.pushed > 0).then(|| tn!("repo.pushed", done.pushed).into_owned()),
                ]
                .into_iter()
                .flatten()
                .collect();
                if parts.is_empty() {
                    t!("repo.up_to_date").into_owned()
                } else {
                    parts.join(" · ")
                }
            }
        };
        self.notice.text = Some(text);
    }

    /// Deletes the branch `name` with the commits only it has, as was agreed to.
    pub(super) fn delete_unmerged(
        &mut self,
        name: String,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let task = GitTask::Delete {
            name,
            unmerged: true,
        };
        self.run_git(task, window, cx);
    }
}

/// Whether this is something for the user's own Git tool, so that the terminal is offered.
const fn needs_git(stop: &GitStop) -> bool {
    match stop {
        GitStop::Hook(_)
        | GitStop::Signed
        | GitStop::Filtered(_)
        | GitStop::Sparse
        | GitStop::OtherWay
        | GitStop::Conflicts(_)
        | GitStop::InTheWay(_)
        | GitStop::Unfinished
        | GitStop::Detached
        | GitStop::OtherName { .. }
        | GitStop::NoServer
        | GitStop::NoName
        | GitStop::Refused(_) => true,
        GitStop::Behind
        | GitStop::Unmerged(_)
        | GitStop::BadName(_)
        | GitStop::Exists(_)
        | GitStop::UsedElsewhere(_)
        | GitStop::NotYours
        | GitStop::Busy
        | GitStop::SignIn(_)
        | GitStop::Cancelled
        | GitStop::Unsupported
        | GitStop::Failed(_) => false,
    }
}

/// `stop` naming a few of its files and counting the others: there may be thousands.
fn told_short(stop: GitStop) -> GitStop {
    match stop {
        GitStop::Conflicts(names) => GitStop::Conflicts(vec![some_names(&names)]),
        GitStop::InTheWay(names) => GitStop::InTheWay(vec![some_names(&names)]),
        other => other,
    }
}
