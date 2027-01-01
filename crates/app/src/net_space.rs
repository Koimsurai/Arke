// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! Free space of what can take its time to say it: network drives (#939, #863) and phones (#2637),
//! for their usage bar in the sidebar and on Home like a local drive's.
//!
//! A server that doesn't answer can keep a free-space query waiting for as long as Windows gives
//! it (half a minute or more), and a phone does one thing at a time: what is asked while a copy
//! runs is answered after it. So the drive list never asks them itself. Each is asked here on a
//! thread of its own, after the list is in, and its bar comes or changes whenever the answer does.
//! However many panes ask, one thread at most waits for each.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::shell::{Place, PlaceKind, Shell};

/// What asking one of them brought.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Answer {
    /// Its free and total bytes.
    pub(crate) space: Option<(u64, u64)>,
    /// Whether a mapped drive's server is within reach (#3029), which the same question shows.
    pub(crate) reached: Option<bool>,
}

/// Asks one of them. Background thread.
pub(crate) type Read = Arc<dyn Fn(&Path) -> Answer + Send + Sync>;
/// Takes the answer, on the thread that asked.
pub(crate) type Tell = Box<dyn Fn(&Path, Answer) + Send>;

/// The ones being asked now, and who asked since: they are told after one more read, as what they
/// asked about (a delete that just ended) may be newer than the read under way.
static ASKED: parking_lot::Mutex<Vec<(PathBuf, Vec<Tell>)>> = parking_lot::Mutex::new(Vec::new());

/// Asks for the space of `root` by `read` and hands it to `tell`. Returns at once.
pub(crate) fn ask(root: PathBuf, read: Read, tell: Tell) {
    {
        let mut asked = ASKED.lock();
        if let Some((_, waiting)) = asked.iter_mut().find(|(r, _)| *r == root) {
            waiting.push(tell);
            return;
        }
        asked.push((root.clone(), Vec::new()));
    }
    crate::explorer::spawn_thread("net-space", move || {
        let mut told = vec![tell];
        while !told.is_empty() {
            let answer = read(&root);
            for tell in &told {
                tell(&root, answer);
            }
            let mut asked = ASKED.lock();
            let Some(at) = asked.iter().position(|(r, _)| *r == root) else {
                return;
            };
            told = std::mem::take(&mut asked[at].1);
            if told.is_empty() {
                asked.swap_remove(at);
            }
        }
    });
}

/// The question [`ask`] puts to `place`, through the system or the phone.
pub(crate) fn question(shell: Arc<dyn Shell>, place: &Place) -> Read {
    let drive = matches!(place.kind, PlaceKind::Drive { .. });
    Arc::new(move |root| {
        // A mapped drive has none to tell until it is connected, and the list is read again then.
        if drive && shell.is_drive_unconnected(root) {
            return Answer::default();
        }
        let space = shell
            .disk_spaces(std::slice::from_ref(&root.to_path_buf()))
            .into_iter()
            .next()
            .map(|(_, space)| space);
        Answer {
            space,
            reached: drive.then(|| space.is_some() || !shell.is_connection_lost(root)),
        }
    })
}

/// Whether the drive list leaves `kind`'s space to be asked here.
pub(crate) const fn asked_here(kind: PlaceKind) -> bool {
    matches!(
        kind,
        PlaceKind::Drive { remote: true, .. } | PlaceKind::Phone { .. }
    )
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    const LONG: Duration = Duration::from_secs(10);

    /// However often a server that doesn't answer is asked, one read waits for it, and it keeps no
    /// other from answering. Who asked meanwhile gets what one more read says, not the old answer.
    #[test]
    fn one_read_at_a_time_and_the_last_to_ask_gets_the_newest() {
        let (release, held) = flume::unbounded::<()>();
        let (reading, under_way) = flume::unbounded::<()>();
        let reads = Arc::new(parking_lot::Mutex::new(0));
        let count = Arc::clone(&reads);
        let read: Read = Arc::new(move |root| {
            if root == Path::new("X:") {
                return Answer {
                    space: Some((1, 2)),
                    reached: None,
                };
            }
            let _ = reading.send(());
            let _ = held.recv_timeout(LONG);
            let mut count = count.lock();
            *count += 1;
            Answer {
                space: Some((*count, 9)),
                reached: None,
            }
        });
        let (tx, rx) = flume::unbounded();
        let ask_as = |who: &'static str, root: &str| {
            let tx = tx.clone();
            let tell: Tell = Box::new(move |_, answer| {
                let _ = tx.send((who, answer.space));
            });
            ask(PathBuf::from(root), Arc::clone(&read), tell);
        };
        ask_as("first", "Y:");
        under_way.recv_timeout(LONG).expect("the first read");
        ask_as("second", "Y:");
        ask_as("third", "Y:");
        ask_as("other", "X:");
        assert_eq!(rx.recv_timeout(LONG), Ok(("other", Some((1, 2)))));

        let _ = release.send(());
        assert_eq!(rx.recv_timeout(LONG), Ok(("first", Some((1, 9)))));
        let _ = release.send(());
        assert_eq!(rx.recv_timeout(LONG), Ok(("second", Some((2, 9)))));
        assert_eq!(rx.recv_timeout(LONG), Ok(("third", Some((2, 9)))));
        assert_eq!(*reads.lock(), 2, "three asked, two reads");

        // And again once all were told.
        let _ = release.send(());
        ask_as("later", "Y:");
        assert_eq!(rx.recv_timeout(LONG), Ok(("later", Some((3, 9)))));
    }
}
