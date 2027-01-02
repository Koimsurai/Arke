// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! Making room in a full Recycle Bin the way Windows does (#379): the oldest items are deleted
//! for good, without asking, until the new ones fit.
//!
//! The fast Recycle Bin first puts all of a delete's items in (renames that can still be undone),
//! then deletes older items, oldest deletion time (from their `$I` records) first. Items the same delete put there are never taken. Each one goes like "Delete
//! permanently" on the Recycle Bin page ([`crate::windows::purge::purge_bin`]): its `$R` data first,
//! its `$I` record only once that is all gone, so an item that can't be deleted completely stays in
//! the bin with what is left.
//!
//! An old folder of many files takes minutes, so the delete is over before this starts
//! ([`crate::types::Afterwork`]), this can be paused and cancelled by itself, and one at a time
//! goes on in a bin (#3535): what other deletes bring there meanwhile, it makes room for too.
//! Cancelled, the bin stays over its maximum until a later delete, as with Windows, which trims
//! the bin on the next one.
//!
//! Only a log line says what was deleted: names in the bin, never where the items came from (logs
//! end up in issue reports).

use std::collections::HashSet;
use std::io;
use std::path::Path;
use std::sync::Arc;

use crate::types::{OpOutcome, OpProgress};
use crate::windows::bin_usage::Candidate;
use crate::windows::fast_recycle::{Head, VERSION, head};

/// Older items of one bin to delete for good, oldest first. Made from what the tracker knows the
/// first time a delete needs room, then used for the rest of that delete.
pub(crate) struct Evictor {
    /// Oldest deletion first; by name for the same time, so the order is always the same.
    queue: std::vec::IntoIter<Candidate>,
    /// Bytes they all hold.
    total: u64,
}

impl Evictor {
    /// Leaves out `mine`, what the delete itself has put there so far.
    pub(crate) fn new(mut candidates: Vec<Candidate>, mine: &HashSet<String>) -> Self {
        candidates.retain(|c| !mine.contains(&c.name));
        candidates.sort_by(|a, b| a.deleted.cmp(&b.deleted).then_with(|| a.name.cmp(&b.name)));
        let total = candidates
            .iter()
            .fold(0, |sum: u64, c| sum.saturating_add(c.size));
        Self {
            queue: candidates.into_iter(),
            total,
        }
    }

    /// Whether deleting all of the items could free `need` bytes, asked before any is deleted.
    pub(crate) const fn can_free(&self, need: u64) -> bool {
        self.total >= need
    }

    /// Deletes items oldest first with `delete` until `need` says nothing is over the maximum any
    /// more, or none are left. It is asked before each item, as the bin changes meanwhile. An item
    /// that can't be deleted is skipped, and the next one is tried.
    pub(crate) fn evict(
        &mut self,
        need: impl Fn() -> u64,
        mut delete: impl FnMut(&Candidate) -> Fate,
    ) -> Evicted {
        let mut out = Evicted::default();
        while need() > 0 {
            let Some(c) = self.queue.next() else {
                out.end = End::Short;
                break;
            };
            match delete(&c) {
                Fate::Deleted => {
                    out.bytes = out.bytes.saturating_add(c.size);
                    out.items.push(c);
                }
                Fate::Gone => {}
                Fate::Kept => out.failed += 1,
                Fate::Stopped => {
                    out.end = End::Stopped;
                    break;
                }
            }
        }
        out
    }
}

/// What became of an item that was to go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Fate {
    /// Deleted for good.
    Deleted,
    /// It wasn't in the bin any more.
    Gone,
    /// It couldn't be deleted, or not all of it.
    Kept,
    /// The delete was cancelled.
    Stopped,
}

/// How making room ended.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum End {
    /// There is room.
    #[default]
    Fits,
    /// Nothing is left to delete. The bin stays over its maximum until a later delete.
    Short,
    /// Cancelled; the same then.
    Stopped,
}

/// What making room deleted, over one delete.
#[derive(Default)]
pub(crate) struct Evicted {
    pub(crate) items: Vec<Candidate>,
    pub(crate) bytes: u64,
    /// Items that couldn't be deleted (in use, changed since the bin was listed).
    pub(crate) failed: usize,
    pub(crate) end: End,
}

/// Names shown in the log line, at most.
const LOGGED_NAMES: usize = 20;

impl Evicted {
    /// Adds what was deleted after it.
    pub(crate) fn absorb(&mut self, more: Self) {
        self.items.extend(more.items);
        self.bytes = self.bytes.saturating_add(more.bytes);
        self.failed += more.failed;
        self.end = more.end;
    }

    /// One log line for a delete's whole eviction on `bin`, which took `took`: how many, how much,
    /// how old, and their names in the bin (no original paths).
    pub(crate) fn log(&self, bin: &Path, now: i64, took: std::time::Duration) {
        if self.items.is_empty() && self.failed == 0 && self.end == End::Fits {
            return;
        }
        let days = |filetime: i64| now.saturating_sub(filetime) / 864_000_000_000;
        let oldest = self.items.iter().map(|c| c.deleted).min().unwrap_or(now);
        let newest = self.items.iter().map(|c| c.deleted).max().unwrap_or(now);
        let names: Vec<String> = self
            .items
            .iter()
            .take(LOGGED_NAMES)
            .map(|c| data_name(&c.name))
            .collect();
        let more = self.items.len().saturating_sub(LOGGED_NAMES);
        log::info!(
            "recycle bin {}: deleted {} oldest items for good to make room in {took:.1?} ({} bytes, deleted {} to {} days ago): {}{}{}{}",
            bin.display(),
            self.items.len(),
            self.bytes,
            days(newest),
            days(oldest),
            names.join(", "),
            if more > 0 {
                format!(" and {more} more")
            } else {
                String::new()
            },
            if self.failed > 0 {
                format!("; {} could not be deleted", self.failed)
            } else {
                String::new()
            },
            match self.end {
                End::Fits => "",
                End::Short => "; still over its maximum",
                End::Stopped => "; cancelled, still over its maximum",
            },
        );
    }
}

/// The `$R` name paired with a `$I` record's name.
fn data_name(info: &str) -> String {
    info.strip_prefix("$I")
        .map_or_else(|| info.to_owned(), |rest| format!("$R{rest}"))
}

/// Deletes one bin item for good, if its `$I` record is still the one planned on (the bin may
/// have changed since the tracker last saw it), unless `whole`, the job that makes the room, is
/// cancelled.
pub(crate) fn delete_for_good(bin: &Path, c: &Candidate, whole: &Arc<OpProgress>) -> Fate {
    use crate::error::PlatformError;
    let tracker = crate::windows::bin_usage::tracker();
    let still = match std::fs::read(bin.join(&c.name)) {
        Ok(bytes) => head(&bytes),
        // Restored or deleted since: not counted any longer, or more would be deleted for it.
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            tracker.note_removed(bin, &c.name);
            return Fate::Gone;
        }
        Err(_) => None,
    };
    let planned = Head {
        version: VERSION,
        size: c.size,
        deleted: c.deleted,
    };
    if still != Some(planned) {
        return Fate::Kept;
    }
    let data = bin.join(data_name(&c.name));
    let item = crate::windows::purge::BinItem {
        shown: data.clone(),
        data,
    };
    match crate::windows::purge::purge_bin(&[item], &OpProgress::part_of(whole)) {
        Ok(OpOutcome::Done) => {
            tracker.note_removed(bin, &c.name);
            Fate::Deleted
        }
        Ok(OpOutcome::Cancelled) | Err(PlatformError::Stopped { .. }) => Fate::Stopped,
        Err(e) => {
            log::warn!(
                "recycle bin {}: {} not deleted to make room: {e}",
                bin.display(),
                data_name(&c.name)
            );
            Fate::Kept
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn item(name: &str, size: u64, deleted: i64) -> Candidate {
        Candidate {
            name: name.to_owned(),
            size,
            deleted,
        }
    }

    fn names(evicted: &Evicted) -> Vec<&str> {
        evicted.items.iter().map(|c| c.name.as_str()).collect()
    }

    fn all_of(items: Vec<Candidate>) -> Evictor {
        Evictor::new(items, &HashSet::new())
    }

    /// Makes room in a bin `over` bytes over its maximum, where `delete` says what becomes of each
    /// item.
    fn evict(
        evictor: &mut Evictor,
        over: &Cell<u64>,
        mut delete: impl FnMut(&Candidate) -> Fate,
    ) -> Evicted {
        evictor.evict(
            || over.get(),
            |c| {
                let fate = delete(c);
                if matches!(fate, Fate::Deleted | Fate::Gone) {
                    over.set(over.get().saturating_sub(c.size));
                }
                fate
            },
        )
    }

    #[test]
    fn the_oldest_go_first_until_there_is_room() {
        let mut evictor = all_of(vec![
            item("$INEW", 10, 300),
            item("$IOLD", 10, 100),
            item("$IMID-B", 10, 200),
            item("$IMID-A", 10, 200),
        ]);
        let first = evict(&mut evictor, &Cell::new(15), |_| Fate::Deleted);
        assert_eq!(names(&first), ["$IOLD", "$IMID-A"], "by time, then name");
        assert_eq!((first.bytes, first.end), (20, End::Fits));
        let second = evict(&mut evictor, &Cell::new(1), |_| Fate::Deleted);
        assert_eq!(names(&second), ["$IMID-B"], "goes on from there");
        let nothing = evict(&mut evictor, &Cell::new(0), |_| Fate::Deleted);
        assert!(nothing.items.is_empty(), "nothing needed");
    }

    #[test]
    fn items_of_the_same_delete_are_never_taken() {
        let candidates = vec![
            item("$IMINE1", 100, 1),
            item("$IOTHER", 10, 2),
            item("$IMINE2", 100, 3),
        ];
        let mine: HashSet<String> = ["$IMINE1", "$IMINE2"].map(String::from).into();
        let mut evictor = Evictor::new(candidates, &mine);
        assert!(evictor.can_free(10));
        assert!(
            !evictor.can_free(11),
            "this delete's own items don't count as room"
        );
        let evicted = evict(&mut evictor, &Cell::new(50), |_| Fate::Deleted);
        assert_eq!(names(&evicted), ["$IOTHER"]);
        assert_eq!(evicted.end, End::Short, "not enough room without them");
    }

    #[test]
    fn an_item_that_cant_be_deleted_is_skipped_and_not_counted() {
        let mut evictor = all_of(vec![
            item("$IA", 10, 1),
            item("$IB", 10, 2),
            item("$IC", 10, 3),
        ]);
        let evicted = evict(&mut evictor, &Cell::new(10), |c| match c.name.as_str() {
            "$IA" => Fate::Kept,
            _ => Fate::Deleted,
        });
        assert_eq!(names(&evicted), ["$IB"]);
        assert_eq!((evicted.bytes, evicted.failed), (10, 1));
    }

    /// An item that someone else deleted made its room already.
    #[test]
    fn an_item_gone_meanwhile_counts_as_room() {
        let mut evictor = all_of(vec![item("$IA", 10, 1), item("$IB", 10, 2)]);
        let evicted = evict(&mut evictor, &Cell::new(10), |_| Fate::Gone);
        assert!(evicted.items.is_empty());
        assert_eq!((evicted.failed, evicted.end), (0, End::Fits));
        assert_eq!(evictor.queue.len(), 1, "the next one stays");
    }

    /// #3535: cancelled while an item goes, no other one is begun.
    #[test]
    fn a_cancel_begins_no_other_item() {
        let mut evictor = all_of(vec![
            item("$IA", 10, 1),
            item("$IB", 10, 2),
            item("$IC", 10, 3),
        ]);
        let mut asked = Vec::new();
        let evicted = evict(&mut evictor, &Cell::new(30), |c| {
            asked.push(c.name.clone());
            if c.name == "$IB" {
                Fate::Stopped
            } else {
                Fate::Deleted
            }
        });
        assert_eq!(asked, ["$IA", "$IB"]);
        assert_eq!(names(&evicted), ["$IA"]);
        assert_eq!(evicted.end, End::Stopped);
    }

    /// What another delete brings while room is made is made room for too.
    #[test]
    fn what_comes_meanwhile_is_made_room_for() {
        let mut evictor = all_of(vec![
            item("$IA", 10, 1),
            item("$IB", 10, 2),
            item("$IC", 10, 3),
        ]);
        let over = Cell::new(10);
        let evicted = evict(&mut evictor, &over, |c| {
            if c.name == "$IA" {
                over.set(over.get() + 10);
            }
            Fate::Deleted
        });
        assert_eq!(names(&evicted), ["$IA", "$IB"]);
    }

    #[test]
    fn room_is_known_before_anything_moves() {
        let evictor = all_of(vec![item("$IA", 10, 1), item("$IB", 5, 2)]);
        assert!(evictor.can_free(0));
        assert!(evictor.can_free(15));
        assert!(!evictor.can_free(16));
        assert!(!all_of(Vec::new()).can_free(1));
    }

    #[test]
    fn evictions_add_up_over_a_delete() {
        let mut all = Evicted::default();
        all.absorb(Evicted {
            items: vec![item("$IA", 3, 1)],
            bytes: 3,
            failed: 1,
            end: End::Fits,
        });
        all.absorb(Evicted {
            items: vec![item("$IB", 4, 2)],
            bytes: 4,
            failed: 0,
            end: End::Short,
        });
        assert_eq!(names(&all), ["$IA", "$IB"]);
        assert_eq!((all.bytes, all.failed, all.end), (7, 1, End::Short));
    }

    #[test]
    fn logs_name_the_bin_items() {
        assert_eq!(data_name("$IAB12CD.txt"), "$RAB12CD.txt");
        assert_eq!(data_name("odd"), "odd");
    }

    /// An old item of `files` files in a made-up bin under %TEMP%.
    fn old_item(files: usize) -> (tempfile::TempDir, std::path::PathBuf, Candidate) {
        let dir = crate::windows::long_tempdir("arke-test-evict-");
        let bin = dir.path().join("$Recycle.Bin").join("S-1-5-21-1");
        let data = bin.join("$RAB12CD");
        std::fs::create_dir_all(&data).unwrap();
        for i in 0..files {
            std::fs::write(data.join(format!("f{i:04}.txt")), b"x").unwrap();
        }
        let c = item("$IAB12CD", files as u64, 5);
        let record = crate::windows::fast_recycle::encode(
            VERSION,
            c.size,
            c.deleted,
            Path::new(r"C:\arke-test-old"),
        );
        std::fs::write(bin.join(&c.name), record).unwrap();
        (dir, bin, c)
    }

    /// The old item goes whole, and its files aren't the delete's own.
    #[test]
    fn an_old_item_goes_without_counting_for_the_delete() {
        let (_dir, bin, c) = old_item(200);
        let whole = Arc::new(OpProgress::default());
        assert_eq!(delete_for_good(&bin, &c, &whole), Fate::Deleted);
        assert_eq!(std::fs::read_dir(&bin).unwrap().count(), 0);
        let done = whole.done.load(std::sync::atomic::Ordering::Relaxed);
        assert_eq!((done, whole.work().total), (0, 0));
        assert_eq!(delete_for_good(&bin, &c, &whole), Fate::Gone);
    }

    /// Cancelling the delete stops the one it makes room with (#3535).
    #[test]
    fn a_cancelled_delete_leaves_the_old_item() {
        let (_dir, bin, c) = old_item(200);
        let whole = Arc::new(OpProgress::default());
        whole.request_cancel();
        assert_eq!(delete_for_good(&bin, &c, &whole), Fate::Stopped);
        assert!(bin.join(&c.name).exists());
        assert_eq!(
            std::fs::read_dir(bin.join("$RAB12CD")).unwrap().count(),
            200
        );
    }
}
