// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! Git: switching, making and deleting branches, and asking the server for what is new, taking it
//! in and sending what is here (#268). What a working copy is on and how far it is from the server
//! is read without this, in `arke_core::vcs`.
//!
//! Done with libgit2 inside Arke, not with a `git` on the PC, with SSH over Arke's own
//! (`git/ssh.rs`) and the sign-ins Windows has saved for Git. libgit2 leaves out some of what `git`
//! does: it runs no hooks, no filters and signs nothing. Where that would make a difference Arke
//! stops before anything is touched and says which it is ([`GitStop`]); nothing is left out
//! without a word.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use arke_core::remote::RemoteUrl;
use parking_lot::Mutex;
use rust_i18n::t;

use super::Remotes;
use crate::error::RemoteError;

#[cfg(windows)]
mod checks;
#[cfg(windows)]
mod ssh;
#[cfg(all(test, windows))]
mod tests;
#[cfg(windows)]
mod work;

/// Whether this build does any of this. Linux would need OpenSSL for `https`.
pub const AVAILABLE: bool = cfg!(windows);

/// What to do with a working copy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GitTask {
    /// Go to another branch; one that is only on a server so far is made here, following it.
    Switch {
        /// The branch.
        name: String,
        /// The server it is only on.
        only_on: Option<String>,
    },
    /// Make a branch where the working copy is, and go to it.
    Create {
        /// Its name.
        name: String,
    },
    /// Delete a branch here; the server's stays.
    Delete {
        /// The branch.
        name: String,
        /// Also when it has commits no other branch has.
        unmerged: bool,
    },
    /// Ask the server what is new, without taking it in.
    Check,
    /// Take in what is new on the server.
    Pull,
    /// Send what is new here.
    Push,
    /// Both, one after the other.
    Sync,
}

/// What came of it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GitDone {
    /// Commits taken in.
    pub pulled: usize,
    /// Commits sent.
    pub pushed: usize,
}

/// A server that wants to know who it is.
#[derive(Debug)]
pub struct GitSignIn {
    /// The server, with the user name when that is known.
    pub url: RemoteUrl,
    /// The key file whose passphrase is missing.
    pub key_file: Option<PathBuf>,
    /// Why what there was didn't do.
    pub why: RemoteError,
}

/// Why it wasn't done. Nothing in the working copy has changed then.
#[derive(Debug, thiserror::Error)]
pub enum GitStop {
    /// The project has a program of its own to run at this point, which libgit2 doesn't run.
    #[error("{}", t!("git.hook", name = .0))]
    Hook(String),
    /// The settings ask for signed commits or pushes.
    #[error("{}", t!("git.signed"))]
    Signed,
    /// This file goes through a program on its way in or out (large files, encryption).
    #[error("{}", t!("git.filtered", name = .0))]
    Filtered(String),
    /// Only part of the project is on this PC.
    #[error("{}", t!("git.sparse"))]
    Sparse,
    /// Both sides have new commits, and the settings ask for something other than a merge.
    #[error("{}", t!("git.other_way"))]
    OtherWay,
    /// Both sides changed the same places in these files.
    #[error("{}", t!("git.conflicts", names = .0.join("\n")))]
    Conflicts(Vec<String>),
    /// These files here aren't saved in a commit and would be written over.
    #[error("{}", t!("git.in_the_way", names = .0.join("\n")))]
    InTheWay(Vec<String>),
    /// A merge or the like was begun and not finished.
    #[error("{}", t!("git.unfinished"))]
    Unfinished,
    /// On no branch.
    #[error("{}", t!("git.detached"))]
    Detached,
    /// The repository knows no server.
    #[error("{}", t!("git.no_server"))]
    NoServer,
    /// The branch follows one of another name.
    #[error("{}", t!("git.other_name", mine = .mine, theirs = .theirs))]
    OtherName {
        /// The branch here.
        mine: String,
        /// The one it follows.
        theirs: String,
    },
    /// The server has commits that aren't here yet.
    #[error("{}", t!("git.behind"))]
    Behind,
    /// The server didn't take it, for this reason of its own.
    #[error("{}", t!("git.refused", reason = .0))]
    Refused(String),
    /// The branch has commits no other one has.
    #[error("{}", t!("git.unmerged", name = .0))]
    Unmerged(String),
    /// Nobody's name to write in the commit.
    #[error("{}", t!("git.no_name"))]
    NoName,
    /// Not a name for a branch.
    #[error("{}", t!("git.bad_name", name = .0))]
    BadName(String),
    /// There is a branch of that name.
    #[error("{}", t!("git.exists", name = .0))]
    Exists(String),
    /// Another working copy of the same repository is on that branch.
    #[error("{}", t!("git.used_elsewhere", name = .0))]
    UsedElsewhere(String),
    /// The folder belongs to another user of this PC, who could have put anything in its settings.
    #[error("{}", t!("git.not_yours"))]
    NotYours,
    /// Another program is at work in the repository.
    #[error("{}", t!("git.busy"))]
    Busy,
    /// Signing in comes first.
    #[error("{}", .0.why)]
    SignIn(Box<GitSignIn>),
    /// The user stopped it.
    #[error("{}", t!("remote.cancelled"))]
    Cancelled,
    /// Not in this build ([`AVAILABLE`]), which offers none of it: only for the log.
    #[error("not in this build")]
    Unsupported,
    /// Anything else, in the library's or the server's words.
    #[error("{}", t!("git.failed", reason = .0))]
    Failed(String),
}

/// Something being done, to stop it from elsewhere.
#[derive(Debug, Default)]
pub struct GitRun {
    stopped: AtomicBool,
    /// Wakes whoever waits for a server.
    #[cfg(windows)]
    told: tokio::sync::Notify,
}

impl GitRun {
    /// Stops it as soon as nothing is left half done.
    pub fn stop(&self) {
        self.stopped.store(true, Ordering::Release);
        #[cfg(windows)]
        self.told.notify_one();
    }

    /// Whether it is to stop.
    pub fn is_stopped(&self) -> bool {
        self.stopped.load(Ordering::Acquire)
    }
}

/// A sign-in the user typed for a Git server.
#[derive(Clone)]
pub struct GitLogin {
    /// The user name; for SSH the one in the address.
    pub user: String,
    /// The password or token, or the passphrase of `key_file`.
    pub secret: String,
    /// The key file to sign in with.
    pub key_file: Option<PathBuf>,
    /// Save it once the server took it.
    pub remember: bool,
}

/// Those typed this session, by server.
#[derive(Default)]
pub(super) struct Typed(Mutex<HashMap<String, GitLogin>>);

/// What a sign-in is kept under: the server without the user.
#[cfg_attr(not(windows), expect(dead_code, reason = "nothing signs in"))]
fn server(url: &RemoteUrl) -> String {
    RemoteUrl {
        user: None,
        host: url.host.to_ascii_lowercase(),
        ..url.clone()
    }
    .origin()
}

impl Remotes {
    /// Does `task` in the working copy whose top folder is `root`. Blocks: background thread.
    ///
    /// # Errors
    /// It wasn't done; nothing in the working copy has changed.
    pub fn git(
        self: &Arc<Self>,
        root: &Path,
        task: &GitTask,
        run: &Arc<GitRun>,
    ) -> Result<GitDone, GitStop> {
        debug_assert!(!arke_core::fs::is_ui_thread(), "Git on the UI thread");
        #[cfg(windows)]
        {
            work::run(self, root, task, run)
        }
        #[cfg(not(windows))]
        {
            let _ = (root, task, run);
            Err(GitStop::Unsupported)
        }
    }

    /// Uses this sign-in for the server of `url` ([`GitSignIn::url`]) from now on; the next
    /// [`Self::git`] tells whether the server takes it.
    pub fn git_sign_in(&self, url: &RemoteUrl, login: GitLogin) {
        #[cfg(windows)]
        self.git.0.lock().insert(server(url), login);
        #[cfg(not(windows))]
        let _ = (url, login, &self.git.0);
    }
}
