// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! Files opened from a server: a program works on a copy on this PC, and what it saves there goes
//! back to the server (#2920, #381; the app's `save_back.rs` watches the copies and sends them).
//!
//! Each file has a folder of its own under `opened`, apart from the copies made for previews, so
//! nothing is ever downloaded over a copy with changes that aren't on the server. The app has that
//! folder among its own ([`Opened::keep_in`]), not in the temporary one, which the system and
//! others clean up. What is known of each is kept in `opened.json` beside them: changes saved
//! while Arke wasn't running, or that couldn't be sent, are found at the next start.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, SystemTime};

use arke_core::remote::RemoteUrl;
use arke_core::{Entry, EntryKind};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use sha2::Digest as _;

use super::{Remotes, mark_used, put_in_place, same_time};
use crate::error::{RemoteError, RemoteResult};

/// A file as it was at some moment: what tells whether it changed since.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stamp {
    /// Its size in bytes.
    pub size: u64,
    /// Its last change; `None` where the server gives none.
    pub modified: Option<SystemTime>,
}

impl Stamp {
    fn of(entry: &Entry) -> Self {
        Self {
            size: entry.size,
            modified: entry.modified,
        }
    }

    /// The file at `path` on this PC; `None` when there is none.
    #[must_use]
    pub fn on_disk(path: &Path) -> Option<Self> {
        let meta = std::fs::metadata(path)
            .ok()
            .filter(std::fs::Metadata::is_file)?;
        Some(Self {
            size: meta.len(),
            modified: meta.modified().ok(),
        })
    }

    /// Whether `now` is still the same file, as far as sizes and dates tell: servers keep some
    /// dates to the second only.
    #[must_use]
    pub fn is(&self, now: Self) -> bool {
        self.size == now.size
            && match (self.modified, now.modified) {
                (None, None) => true,
                (then, now) => same_time(then, now),
            }
    }
}

/// A file opened from a server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenedCopy {
    /// The file as it was opened.
    pub url: RemoteUrl,
    /// Where it is: `url`, or the file a link there leads to.
    pub at: RemoteUrl,
    /// The copy the program has.
    pub local: PathBuf,
    /// The file on the server when it was last the same as the copy.
    pub server: Stamp,
    /// The copy at that time.
    pub sent: Stamp,
}

/// [`OpenedCopy`] in `opened.json`.
#[derive(Serialize, Deserialize)]
struct Saved {
    url: String,
    at: String,
    /// From the folder of the copies: a portable Arke's may be on another drive next time.
    local: PathBuf,
    server: Stamp,
    sent: Stamp,
}

impl Saved {
    fn of(copy: &OpenedCopy, root: &Path) -> Self {
        let local = copy.local.strip_prefix(root).unwrap_or(&copy.local);
        Self {
            url: copy.url.to_string(),
            at: copy.at.to_string(),
            local: local.to_path_buf(),
            server: copy.server,
            sent: copy.sent,
        }
    }

    fn copy(self, root: &Path) -> Option<OpenedCopy> {
        Some(OpenedCopy {
            url: RemoteUrl::from_path(Path::new(&self.url))?,
            at: RemoteUrl::from_path(Path::new(&self.at))?,
            local: root.join(self.local),
            server: self.server,
            sent: self.sent,
        })
    }
}

/// Which copies are worth looking at now ([`Opened::on_wake`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Wake {
    /// This one, which was just opened.
    Copy(PathBuf),
    /// The ones of this server ([`RemoteUrl::origin`]), which was just signed in to.
    Server(String),
    /// All of them.
    All,
    /// None in particular: the notice that one was saved may not have come.
    Missed,
}

/// The files opened from servers whose copies are on this PC.
pub struct Opened {
    /// The folder they are in ([`Self::keep_in`]), else the one in the download cache.
    root: OnceLock<PathBuf>,
    cached: PathBuf,
    /// Read from `opened.json` when first asked for.
    copies: Mutex<Option<Vec<OpenedCopy>>>,
    /// Who sends what is saved in them ([`Self::on_wake`]).
    sender: OnceLock<Box<dyn Fn(Wake) + Send + Sync>>,
}

impl Opened {
    pub(super) fn new(cache_dir: &Path) -> Self {
        Self {
            root: OnceLock::new(),
            cached: cache_dir.join("opened"),
            copies: Mutex::new(None),
            sender: OnceLock::new(),
        }
    }

    /// Keeps the copies in the folder `root`. Before anything else is asked of them.
    pub fn keep_in(&self, root: PathBuf) {
        if self.root.set(root).is_err() {
            log::error!("the folder of files opened from servers was set too late");
        }
    }

    /// `wake` is called when copies are worth looking at: one was opened, its server was signed in
    /// to, the user asked. Only the first one set counts; `false` for any other.
    pub fn on_wake(&self, wake: impl Fn(Wake) + Send + Sync + 'static) -> bool {
        self.sender.set(Box::new(wake)).is_ok()
    }

    /// Whether [`Self::on_wake`] was set.
    #[must_use]
    pub fn is_watched(&self) -> bool {
        self.sender.get().is_some()
    }

    /// Has the copies `which` looked at.
    pub fn wake(&self, which: Wake) {
        if let Some(sender) = self.sender.get() {
            sender(which);
        }
    }

    /// [`Wake::Missed`], when there are copies as far as is known. Touches no disk and waits for
    /// nothing.
    pub fn look_again(&self) {
        let any = |copies: &Vec<OpenedCopy>| !copies.is_empty();
        if (self.copies.try_lock()).is_some_and(|copies| copies.as_ref().is_some_and(any)) {
            self.wake(Wake::Missed);
        }
    }

    /// The folder all copies are in, each in one of its own.
    #[must_use]
    pub fn root(&self) -> &Path {
        self.root.get_or_init(|| self.cached.clone())
    }

    /// Whether `local` is a file in a folder of its own in [`Self::root`].
    fn holds(&self, local: &Path) -> bool {
        let mut inside = match local.strip_prefix(self.root()) {
            Ok(rest) => rest.components(),
            Err(_) => return false,
        };
        let plain = |part| matches!(part, Some(std::path::Component::Normal(_)));
        plain(inside.next()) && plain(inside.next()) && inside.next().is_none()
    }

    fn list(&self) -> PathBuf {
        self.root().with_extension("json")
    }

    fn read(&self) -> Vec<OpenedCopy> {
        let bytes = match std::fs::read(self.list()) {
            Ok(bytes) => bytes,
            Err(err) => {
                if err.kind() != std::io::ErrorKind::NotFound {
                    log::warn!("the files opened from servers can't be read: {err}");
                }
                return Vec::new();
            }
        };
        match serde_json::from_slice::<Vec<Saved>>(&bytes) {
            // Only what is in Arke's own folder is ever sent or deleted.
            Ok(saved) => (saved
                .into_iter()
                .filter_map(|saved| saved.copy(self.root())))
            .filter(|copy| self.holds(&copy.local))
            .collect(),
            Err(err) => {
                log::warn!("the files opened from servers can't be read: {err}");
                Vec::new()
            }
        }
    }

    /// Changes the list and saves it. What `change` returns is returned.
    fn change<T>(&self, change: impl FnOnce(&mut Vec<OpenedCopy>) -> T) -> T {
        let mut slot = self.copies.lock();
        let copies = slot.get_or_insert_with(|| self.read());
        let result = change(copies);
        let root = self.root();
        let saved: Vec<Saved> = copies.iter().map(|copy| Saved::of(copy, root)).collect();
        let list = self.list();
        let written = serde_json::to_vec_pretty(&saved)
            .map_err(std::io::Error::other)
            .and_then(|bytes| {
                std::fs::create_dir_all(root)?;
                arke_core::fs::replace_file(&list, &list.with_extension("json.tmp"), bytes)
            });
        // Held while it is written, so an older list never replaces a newer one.
        drop(slot);
        if let Err(err) = written {
            log::warn!("the files opened from servers can't be saved: {err}");
        }
        result
    }

    /// Every copy there is. Background thread.
    #[must_use]
    pub fn copies(&self) -> Vec<OpenedCopy> {
        let mut slot = self.copies.lock();
        slot.get_or_insert_with(|| self.read()).clone()
    }

    fn of(&self, url: &RemoteUrl) -> Option<OpenedCopy> {
        self.copies().into_iter().find(|copy| copy.url == *url)
    }

    /// The copies with changes that aren't on the server, each as it is now. One that is gone (or
    /// is just being replaced by the program that saves it) isn't among them. Background thread.
    #[must_use]
    pub fn unsent(&self) -> Vec<(OpenedCopy, Stamp)> {
        let changed = |copy: OpenedCopy| {
            let now = Stamp::on_disk(&copy.local)?;
            (now != copy.sent).then_some((copy, now))
        };
        self.copies().into_iter().filter_map(changed).collect()
    }

    /// The copy `local`, as it was at `sent`, is what the server has at `at`, there as `server`.
    pub fn is_sent(&self, local: &Path, at: &RemoteUrl, server: Stamp, sent: Stamp) {
        self.note(local, |copy| {
            copy.at.clone_from(at);
            copy.server = server;
            copy.sent = sent;
        });
    }

    /// The changes in `local`, as it was at `now`, aren't to go to the server: the user kept what
    /// is there.
    pub fn leave(&self, local: &Path, now: Stamp) {
        self.note(local, |copy| copy.sent = now);
    }

    /// Writing `local` into the file on the server left that as `server`, all of it or not.
    pub fn left(&self, local: &Path, server: Stamp) {
        self.note(local, |copy| copy.server = server);
    }

    fn note(&self, local: &Path, note: impl FnOnce(&mut OpenedCopy)) {
        self.change(|copies| {
            if let Some(copy) = copies.iter_mut().find(|copy| copy.local == local) {
                note(copy);
            }
        });
    }

    /// Deletes the copies the server has all of that weren't used for `max_age`, unless `in_use`
    /// says a program has one open. One with changes that aren't on the server stays, however old.
    /// Background thread.
    pub fn prune(&self, now: SystemTime, max_age: Duration, in_use: &dyn Fn(&Path) -> bool) {
        let old = |copy: &OpenedCopy| {
            let Ok(meta) = std::fs::metadata(&copy.local) else {
                return true;
            };
            let used = [
                meta.created().ok(),
                meta.accessed().ok(),
                meta.modified().ok(),
            ];
            let used = used.into_iter().flatten().max();
            Stamp::on_disk(&copy.local) == Some(copy.sent)
                && used.is_some_and(|used| now.duration_since(used).is_ok_and(|age| age > max_age))
                && !in_use(&copy.local)
        };
        let gone: Vec<OpenedCopy> = self.copies().into_iter().filter(old).collect();
        if gone.is_empty() {
            return;
        }
        for copy in &gone {
            if let Err(err) = std::fs::remove_file(&copy.local)
                && err.kind() != std::io::ErrorKind::NotFound
            {
                log::info!("an old opened copy was not removed: {err}");
            }
            // Stays while there is more in it: something a program saved beside the copy.
            if let Some(folder) = copy.local.parent() {
                let _ = std::fs::remove_dir(folder);
            }
        }
        self.change(|copies| copies.retain(|copy| !gone.contains(copy)));
    }
}

impl Remotes {
    /// The files opened from servers.
    #[must_use]
    pub const fn opened(&self) -> &Opened {
        &self.opened
    }

    /// The copy of the file at `url` for a program to open, whose changes go back to the server.
    /// It is downloaded unless the copy there is has all the server has; one with changes that
    /// aren't on the server is given as it is, without asking the server.
    pub fn open_copy(&self, url: &RemoteUrl, max: u64) -> RemoteResult<PathBuf> {
        let local = self.copy_to_open(url, max)?;
        self.opened.wake(Wake::Copy(local.clone()));
        Ok(local)
    }

    fn copy_to_open(&self, url: &RemoteUrl, max: u64) -> RemoteResult<PathBuf> {
        let changed =
            |copy: &OpenedCopy| Stamp::on_disk(&copy.local).is_some_and(|now| now != copy.sent);
        let before = self.opened.of(url);
        if let Some(copy) = before.as_ref().filter(|copy| changed(copy)) {
            log::info!("{}: opened with changes that aren't there yet", url.host);
            return Ok(copy.local.clone());
        }
        let (at, entry) = self.file_at(url)?;
        if entry.is_dir_like() {
            return Err(RemoteError::Server("not a file".into()));
        }
        if entry.size > max {
            return Err(RemoteError::TooLarge);
        }
        if let Some(copy) = &before
            && copy.at == at
            && copy.server.is(Stamp::of(&entry))
            && copy.local.is_file()
        {
            mark_used(&copy.local);
            return Ok(copy.local.clone());
        }
        let digest = sha2::Sha256::digest(url.to_string().as_bytes());
        let dir = self
            .opened
            .root()
            .join(arke_core::format::hex(&digest[..8]));
        let name = url.name().unwrap_or_default();
        let (part, local) = self.download_beside(&at, &entry, &dir, name)?;
        if before.is_some_and(|copy| changed(&copy)) {
            // Saved in a program that has it open, while the newer one came: that isn't lost.
            let _ = std::fs::remove_file(&part);
            return Ok(local);
        }
        put_in_place(&part, &local)?;
        let sent = Stamp::on_disk(&local).ok_or(RemoteError::NotFound)?;
        let copy = OpenedCopy {
            url: url.clone(),
            at,
            local: local.clone(),
            server: Stamp::of(&entry),
            sent,
        };
        self.opened.change(|copies| {
            copies.retain(|other| other.url != copy.url && other.local != copy.local);
            copies.push(copy);
        });
        Ok(local)
    }

    /// The file `url` names and where it is: a link on an SFTP server is followed, so what is
    /// saved goes to the file it leads to and the link stays.
    fn file_at(&self, url: &RemoteUrl) -> RemoteResult<(RemoteUrl, Entry)> {
        let entry = self.stat(url)?;
        let link = matches!(entry.kind, EntryKind::Link { is_dir: false });
        if !link || !url.scheme.is_sftp() {
            return Ok((url.clone(), entry));
        }
        let path = url.path.clone();
        let real = self.with_sftp(url, |c| {
            let path = path.clone();
            async move { c.real_path(&path).await }
        })?;
        let at = url.with_path(&real);
        let entry = self.stat(&at)?;
        Ok((at, entry))
    }

    /// What is at `url` now, as [`OpenedCopy::server`] keeps it; `None` when nothing is.
    pub fn stamp_at(&self, url: &RemoteUrl) -> RemoteResult<Option<Stamp>> {
        match self.stat(url) {
            Ok(entry) => Ok(Some(Stamp::of(&entry))),
            Err(RemoteError::NotFound) => Ok(None),
            Err(err) => Err(err),
        }
    }

    /// Gives the file at `to` the permissions of the one at `from`, whose place it takes: a script
    /// stays one that runs. Only an SFTP server says and takes them. Best effort. `false` when
    /// they belong to different users or groups, which can't be changed.
    pub fn keep_permissions(&self, from: &RemoteUrl, to: &RemoteUrl) -> bool {
        if !from.scheme.is_sftp() {
            return true;
        }
        let (a, b) = (from.path.clone(), to.path.clone());
        let result = self.with_sftp(from, |c| {
            let (a, b) = (a.clone(), b.clone());
            async move { c.copy_permissions(&a, &b).await }
        });
        result.unwrap_or_else(|err| {
            log::info!("{}: a file's permissions weren't kept: {err}", from.host);
            true
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(secs: u64) -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(secs)
    }

    fn url(name: &str) -> RemoteUrl {
        RemoteUrl::from_path(Path::new(&format!("sftp://me@host/docs/{name}"))).unwrap()
    }

    #[test]
    fn a_stamp_is_the_same_file_only_as_far_as_the_server_says() {
        let stamp = |size, modified| Stamp { size, modified };
        let then = stamp(3, Some(at(10)));
        assert!(then.is(stamp(3, Some(at(10)))));
        assert!(!then.is(stamp(4, Some(at(10)))));
        assert!(!then.is(stamp(3, Some(at(60)))));
        assert!(stamp(3, None).is(stamp(3, None)), "no dates there");
        assert!(!then.is(stamp(3, None)));
    }

    /// A copy in `opened` as if it was downloaded.
    fn put(opened: &Opened, name: &str, text: &str) -> PathBuf {
        let folder = opened.root().join(name);
        std::fs::create_dir_all(&folder).unwrap();
        let local = folder.join(name);
        std::fs::write(&local, text).unwrap();
        let sent = Stamp::on_disk(&local).unwrap();
        let copy = OpenedCopy {
            url: url(name),
            at: url(name),
            local: local.clone(),
            server: sent,
            sent,
        };
        opened.change(|copies| copies.push(copy));
        local
    }

    #[test]
    fn changes_that_were_not_sent_are_known_after_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let opened = Opened::new(dir.path());
        assert!(opened.copies().is_empty());
        let local = put(&opened, "a.txt", "old");
        let same = put(&opened, "b.txt", "same");
        assert!(opened.unsent().is_empty());

        std::fs::write(&local, "newer").unwrap();
        let again = Opened::new(dir.path());
        assert_eq!(again.copies().len(), 2);
        let unsent = again.unsent();
        assert_eq!(unsent.len(), 1);
        assert_eq!(unsent[0].0.local, local);
        assert_eq!(unsent[0].1.size, 5);

        // Sent under another name: what is saved next goes there.
        let there = Stamp {
            size: 5,
            modified: Some(at(99)),
        };
        again.is_sent(&local, &url("a (2).txt"), there, unsent[0].1);
        assert!(again.unsent().is_empty());
        let copy = again.of(&url("a.txt")).unwrap();
        assert_eq!(copy.at, url("a (2).txt"));
        assert_eq!(copy.server, there);
        assert!(same.exists());
    }

    #[test]
    fn only_copies_the_server_has_all_of_are_deleted() {
        let dir = tempfile::tempdir().unwrap();
        let opened = Opened::new(dir.path());
        let sent = put(&opened, "sent.txt", "sent");
        let changed = put(&opened, "changed.txt", "old");
        let held = put(&opened, "held.txt", "held");
        std::fs::write(&changed, "not on the server").unwrap();
        let day = Duration::from_hours(24);
        let in_use = |path: &Path| path == held;

        opened.prune(SystemTime::now(), day, &in_use);
        assert_eq!(opened.copies().len(), 3, "used just now");

        opened.prune(SystemTime::now() + 2 * day, day, &in_use);
        assert!(!sent.exists());
        assert!(changed.exists() && held.exists());
        assert_eq!(opened.copies().len(), 2);
        // Kept as it is on the server after all.
        opened.leave(&changed, Stamp::on_disk(&changed).unwrap());
        opened.prune(SystemTime::now() + 2 * day, day, &in_use);
        assert!(!changed.exists());
    }

    /// A portable Arke on a stick that is another drive this time.
    #[test]
    fn the_copies_are_found_in_a_folder_that_moved() {
        let dir = tempfile::tempdir().unwrap();
        let opened = Opened::new(&dir.path().join("cache"));
        opened.keep_in(dir.path().join("one").join("opened"));
        let local = put(&opened, "a.txt", "old");
        std::fs::write(local, "newer").unwrap();
        std::fs::rename(dir.path().join("one"), dir.path().join("two")).unwrap();
        let again = Opened::new(&dir.path().join("cache"));
        let moved = dir.path().join("two").join("opened");
        again.keep_in(moved.clone());
        let [(copy, _)] = again.unsent().try_into().unwrap();
        assert_eq!(copy.local, moved.join("a.txt").join("a.txt"));
    }

    #[test]
    fn a_list_that_names_other_files_is_not_followed() {
        let dir = tempfile::tempdir().unwrap();
        let outside = dir.path().join("mine.txt");
        std::fs::write(&outside, "mine").unwrap();
        let stamp = Stamp {
            size: 1,
            modified: None,
        };
        let saved = Saved {
            url: url("a.txt").to_string(),
            at: url("a.txt").to_string(),
            local: outside,
            server: stamp,
            sent: stamp,
        };
        let list = serde_json::to_vec(&vec![saved]).unwrap();
        std::fs::write(dir.path().join("opened.json"), list).unwrap();
        assert!(Opened::new(dir.path()).copies().is_empty());
    }
}
