// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! Files opened from a server go back there when they are saved (#2920, #381). A program works on a
//! copy on this PC ([`arke_remote::hub::opened`]); the folder of the copies is watched, and one
//! that changed is sent (`remote_shell/send_back.rs`) once whoever saves it is done.
//!
//! - A server's file that was changed there meanwhile is never written over without asking: the
//!   dialog for names that are taken asks (`explorer/conflicts.rs`).
//! - A copy that can't be sent stays, however old, and the user is told, with a button to try
//!   again. Nothing is tried again by itself but when the server is signed in to, the file is
//!   opened again or it is saved again.
//! - Changes from an earlier run that aren't on the server are told once the first window is there.
//!
//! One thread looks after the copies, started when there are any. Each is sent on a thread of its
//! own, as an operation in the operation center: quitting waits for it.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use arke_core::fs::{Fs, WatchEvent};
use arke_core::net::FailKind;
use arke_remote::hub::opened::{OpenedCopy, Stamp, Wake};
use arke_remote::{RemoteError, Remotes};
use gpui::{App, AsyncApp};
use parking_lot::Mutex;

use crate::explorer::conflicts::{Choice, Side, ask_changed};
use crate::explorer::{AppEvent, Services, spawn_thread};
use crate::op_center::OpCenter;
use crate::remote_shell::{Sent, Taken, changed_elsewhere, send_back};
use crate::shell::{OpOutcome, OpProgress};

const VERB: &str = "op.save_back";

/// A copy that didn't change for this long is saved: programs write one in several steps.
const SETTLED: Duration = Duration::from_millis(300);

/// What the thread that looks after the copies is told.
enum News {
    /// Arke started, and there are copies from earlier.
    Started,
    /// Something in the folder of the copies changed.
    Changed,
    /// These are worth another try.
    Wake(Wake),
    /// Sending this one ended, however it did.
    Ended(PathBuf),
}

/// What the thread that looks after the copies has the app do.
enum Work {
    /// Send this copy as it is now.
    Send(Box<OpenedCopy>, Stamp),
    /// Say that these changes of an earlier run aren't on the server.
    Unsent(Vec<String>),
}

/// Looks after the files opened from servers from now on, once per app. Touches no disk here, and
/// no server until there is something to send.
///
/// Called whenever a window of Arke is activated: from the second time on the copies are looked at
/// once, in case a notice of the system about one didn't come.
pub(crate) fn start(services: &Services, cx: &App) {
    let remotes = &services.remotes;
    if remotes.opened().is_watched() {
        remotes.opened().look_again();
        return;
    }
    let (tell, news) = flume::unbounded();
    let (give, work) = flume::unbounded();
    let here = Arc::new(Mutex::new(HashSet::new()));
    let keeper = Keeper {
        remotes: Arc::clone(remotes),
        fs: Arc::clone(&services.fs),
        tell: tell.clone(),
        work: give,
        here: Arc::clone(&here),
        tried: HashMap::new(),
        sending: HashSet::new(),
        seen: HashMap::new(),
        pause: SETTLED,
    };
    // Started with the first copy: most people never open a file on a server.
    let idle = Mutex::new(Some((keeper, news)));
    let told = tell.clone();
    let tell_keeper = move |news: News| {
        let _ = told.send(news);
        let idle = idle.lock().take();
        if let Some((keeper, news)) = idle {
            spawn_thread("save-back", move || keeper.run(&news));
        }
    };
    let tell_keeper = Arc::new(tell_keeper);
    let wake = Arc::clone(&tell_keeper);
    let woken = move |which| {
        if let Wake::Copy(local) = &which {
            here.lock().insert(local.clone());
        }
        wake(News::Wake(which));
    };
    if !remotes.opened().on_wake(woken) {
        return;
    }
    let there = Arc::clone(remotes);
    spawn_thread("save-back-look", move || {
        if !there.opened().copies().is_empty() {
            tell_keeper(News::Started);
        }
    });
    let remotes = Arc::clone(remotes);
    cx.spawn(async move |cx| {
        while let Ok(work) = work.recv_async().await {
            match work {
                Work::Send(copy, now) => {
                    let ended = tell.clone();
                    let remotes = Arc::clone(&remotes);
                    cx.spawn(async move |cx| {
                        let local = copy.local.clone();
                        send(remotes, *copy, now, cx).await;
                        let _ = ended.send(News::Ended(local));
                    })
                    .detach();
                }
                Work::Unsent(names) => {
                    let text = match names.as_slice() {
                        [name] => t!("save_back.unsent_one", name = name),
                        names => t!("save_back.unsent_other", count = names.len()),
                    };
                    not_saved_back(text.into_owned(), None);
                }
            }
        }
    })
    .detach();
}

/// The thread that knows when which copy is to be sent.
struct Keeper {
    remotes: Arc<Remotes>,
    fs: Arc<dyn Fs>,
    tell: flume::Sender<News>,
    work: flume::Sender<Work>,
    /// The copies opened since Arke started, each before the program had it.
    here: Arc<Mutex<HashSet<PathBuf>>>,
    /// The copies that were sent, or couldn't be, as they were then: not again by themselves.
    tried: HashMap<PathBuf, Stamp>,
    /// The ones on their way.
    sending: HashSet<PathBuf>,
    /// The changed ones as they were when last looked at, and since when they are that way.
    seen: HashMap<PathBuf, (Stamp, Instant)>,
    /// How long to wait before looking again at one that isn't ready.
    pause: Duration,
}

impl Keeper {
    fn run(mut self, news: &flume::Receiver<News>) {
        let root = self.remotes.opened().root().to_path_buf();
        let _watch = self.watch(&root);
        let mut waiting = true;
        loop {
            let told = if waiting {
                news.recv_timeout(self.pause)
            } else {
                let gone = |flume::RecvError::Disconnected| flume::RecvTimeoutError::Disconnected;
                news.recv().map_err(gone)
            };
            match told {
                Ok(first) => {
                    self.pause = SETTLED;
                    self.take(first);
                    for more in news.try_iter() {
                        self.take(more);
                    }
                }
                // A program that keeps the file from being read may do so for hours.
                Err(flume::RecvTimeoutError::Timeout) => self.pause *= 2,
                Err(flume::RecvTimeoutError::Disconnected) => return,
            }
            waiting = self.look();
        }
    }

    fn watch(&self, root: &Path) -> Option<Box<dyn Send>> {
        let tell = self.tell.clone();
        let changed = Box::new(move |_: WatchEvent| {
            let _ = tell.send(News::Changed);
        });
        let watch = std::fs::create_dir_all(root).and_then(|()| self.fs.watch_tree(root, changed));
        watch
            .inspect_err(|err| log::warn!("files opened from servers aren't watched: {err}"))
            .ok()
    }

    fn take(&mut self, news: News) {
        let opened = self.remotes.opened();
        match news {
            News::Changed | News::Wake(Wake::Missed) => {}
            News::Ended(local) => {
                self.sending.remove(&local);
            }
            News::Wake(Wake::Copy(local)) => {
                self.tried.remove(&local);
            }
            News::Wake(Wake::All) => self.tried.clear(),
            News::Wake(Wake::Server(origin)) => {
                for copy in opened.copies() {
                    if copy.at.origin() == origin {
                        self.tried.remove(&copy.local);
                    }
                }
            }
            News::Started => {
                // Not sent without a word, maybe days later: the user is told first.
                let mut names = Vec::new();
                let unsent = opened.unsent();
                let here = self.here.lock();
                // One opened since may be saved already: that isn't from earlier.
                for (copy, now) in unsent {
                    if here.contains(&copy.local) {
                        continue;
                    }
                    names.push(name_of(&copy));
                    self.tried.insert(copy.local, now);
                }
                drop(here);
                if !names.is_empty() {
                    let _ = self.work.send(Work::Unsent(names));
                }
            }
        }
    }

    /// Has the copies sent that were saved. Whether there are some to look at again soon.
    fn look(&mut self) -> bool {
        let unsent = self.remotes.opened().unsent();
        self.seen
            .retain(|local, _| unsent.iter().any(|(copy, _)| copy.local == *local));
        let mut waiting = false;
        for (copy, now) in unsent {
            let local = &copy.local;
            if self.sending.contains(local) || self.tried.get(local) == Some(&now) {
                continue;
            }
            let seen = self
                .seen
                .entry(local.clone())
                .or_insert_with(|| (now, Instant::now()));
            if seen.0 != now {
                *seen = (now, Instant::now());
            }
            let settled = seen.1.elapsed() >= SETTLED && std::fs::File::open(local).is_ok();
            if settled {
                self.seen.remove(local);
                self.sending.insert(local.clone());
                self.tried.insert(local.clone(), now);
                let _ = self.work.send(Work::Send(Box::new(copy), now));
            } else {
                waiting = true;
            }
        }
        waiting
    }
}

/// How sending a copy ended, on its thread.
type Ended = Result<OpOutcome, RemoteError>;

/// Sends `copy` as an operation, and says so when it couldn't be.
async fn send(remotes: Arc<Remotes>, copy: OpenedCopy, now: Stamp, cx: &mut AsyncApp) {
    let name = name_of(&copy);
    let subject = Some((name.clone(), 1));
    let (job, progress) = cx.update(|cx| OpCenter::begin(cx, VERB, subject));
    // What the thread has to say, and at last how it ended.
    let (tell, told) = flume::unbounded::<Result<String, Ended>>();
    let from = copy.clone();
    spawn_thread("save-back-send", move || {
        let asks = |text| {
            let _ = tell.send(Ok(text));
        };
        let ended = send_asking(&remotes, &from, now, &progress, asks);
        let _ = tell.send(Err(ended));
    });
    let ended = loop {
        match told.recv_async().await {
            Ok(Ok(question)) => cx.update(|cx| {
                let title = t!("save_back.changed_title").into_owned();
                OpCenter::notify_away(title, question, cx);
            }),
            Ok(Err(ended)) => break ended,
            // The thread is gone: the copy is still there to be sent.
            Err(_) => {
                break Err(RemoteError::Server(t!("ops.crashed").into_owned()));
            }
        }
    };
    let ended = match ended {
        Err(RemoteError::Cancelled) => Ok(OpOutcome::Cancelled),
        ended => ended,
    };
    cx.update(|cx| {
        OpCenter::finish(cx, job, VERB, &ended);
        if let Err(err) = ended {
            let text = t!("save_back.failed", name = name, error = err).into_owned();
            let title = t!("save_back.failed_title").into_owned();
            OpCenter::notify_away(title, text.clone(), cx);
            let sign_in = (err.fail_kind() == FailKind::NeedsLogin)
                .then(|| copy.at.parent())
                .flatten();
            not_saved_back(text, sign_in.map(|folder| folder.to_path()));
        }
    });
}

/// Sends `copy`, asking what becomes of it when the server's file was changed too: `asks` gets the
/// question then. Background thread.
fn send_asking(
    remotes: &Remotes,
    copy: &OpenedCopy,
    now: Stamp,
    progress: &Arc<OpProgress>,
    asks: impl Fn(String),
) -> Ended {
    let folder = copy.at.parent().unwrap_or_else(|| copy.at.clone());
    let folder = folder.to_path();
    let name = name_of(copy);
    let mut taken = Taken::Ask;
    loop {
        let there = match send_back(remotes, copy, now, taken, progress)? {
            Sent::Done => break,
            Sent::Changed(there) => there,
        };
        let dest = arke_core::path::shown_name(&folder);
        asks(t!("save_back.changed", name = name, dest = dest).into_owned());
        let sides = [side(now), side(there)];
        match ask_changed(&copy.local, folder.clone(), &name, sides, progress) {
            Some(Choice::Replace) => taken = Taken::Replace(there),
            Some(Choice::KeepBoth) => taken = Taken::KeepBoth,
            Some(Choice::Skip) => {
                remotes.opened().leave(&copy.local, now);
                return Ok(OpOutcome::Cancelled);
            }
            None => return Ok(OpOutcome::Cancelled),
        }
    }
    changed_elsewhere(folder);
    Ok(OpOutcome::Done)
}

/// The file's name on the server.
fn name_of(copy: &OpenedCopy) -> String {
    copy.at.name().unwrap_or_default().to_owned()
}

const fn side(stamp: Stamp) -> Side {
    Side {
        is_dir: false,
        size: stamp.size,
        modified: stamp.modified,
    }
}

/// Shows `text` in the window used last, with the button that tries again, or the one that signs
/// in to the server of the folder `sign_in`.
fn not_saved_back(text: String, sign_in: Option<PathBuf>) {
    // No tab started it.
    let (no_tab, _) = flume::bounded(1);
    crate::finish_first::deliver(&no_tab, AppEvent::NotSavedBack { text, sign_in });
}
