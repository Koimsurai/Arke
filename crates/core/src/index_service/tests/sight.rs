// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! Folders the user may not list, with an index service that leaves out what is in them.

use super::*;
use crate::journal::Sight;
use std::io::ErrorKind::PermissionDenied;

const TEAM: &str = r"C:\data\team";

/// `C:\data` with `plan-a.txt` and `team`, which holds `plan-b.txt` and `deep\plan-c.txt`.
fn team_fs() -> Arc<FakeFs> {
    let fs = FakeFs::new();
    let file = |name: &str| Entry::new(name, EntryKind::File, 10, None, 0);
    fs.insert_dir(r"C:\data", vec![file("plan-a.txt")]);
    fs.insert_dir(TEAM, vec![file("plan-b.txt")]);
    fs.insert_dir(r"C:\data\team\deep", vec![file("plan-c.txt")]);
    fs
}

fn start(fs: &Arc<FakeFs>, cache: &Path, journal: &Arc<FakeJournal>) -> IndexService {
    let svc = IndexService::start(
        Arc::clone(fs) as Arc<dyn Fs>,
        journal_opts(cache, journal),
        || {},
    );
    wait("followed", || ready(&svc) && svc.status().live);
    svc
}

/// How many of the three plans are found.
fn plans(svc: &IndexService) -> usize {
    found(svc, "plan").len()
}

/// Bytes in `C:\data`, and whether that isn't all, by each way of counting.
fn counted(svc: &IndexService) -> [(u64, bool); 2] {
    let cancel = AtomicBool::new(false);
    let below = svc
        .usage_below(Path::new(r"C:\data"), 0, None, &cancel, &mut |_| {})
        .unwrap()
        .usage;
    let children = svc.child_dir_sizes(Path::new(r"C:\"), &cancel).unwrap();
    let data = children.iter().find(|(name, _)| name == "data").unwrap().1;
    [(below.bytes, below.partial), (data.bytes, data.partial)]
}

/// A folder the service left out for want of permission isn't found and makes a size "at least";
/// given permission what is in it is found, all the way down, and taken away again it isn't.
/// Remembered over a restart.
#[test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn what_is_found_follows_the_permissions_of_a_folder() {
    let (_, cache, _tmp) = temp_cache("sight");
    let fs = team_fs();
    let journal = FakeJournal::new(3);
    journal.set_sight(Sight::User);
    fs.fail(TEAM, PermissionDenied);
    journal.set_listing_from(&*fs, r"C:\");
    let svc = start(&fs, &cache, &journal);
    assert_eq!(plans(&svc), 1);
    assert_eq!(counted(&svc), [(10, true); 2]);
    let rebuilds = svc.rebuilds();

    fs.stop_failing(Path::new(TEAM));
    journal.push(TEAM, false);
    wait("found once allowed", || plans(&svc) == 3);
    assert_eq!(counted(&svc), [(30, false); 2]);

    fs.fail(TEAM, PermissionDenied);
    journal.push(TEAM, false);
    wait("gone once not", || plans(&svc) == 1);
    assert_eq!(counted(&svc), [(10, true); 2]);
    assert_eq!(svc.rebuilds(), rebuilds, "no rebuild for any of it");

    drop(svc);
    let svc = start(&fs, &cache, &journal);
    assert_eq!(plans(&svc), 1);
    assert_eq!(counted(&svc), [(10, true); 2]);
    // As Windows passes permissions on: what is in the folder gets its own first.
    fs.stop_failing(Path::new(TEAM));
    journal.push(r"C:\data\team\deep", false);
    wait("one in it", || !found(&svc, "deep").is_empty());
    journal.push(TEAM, false);
    wait("found after a restart too", || plans(&svc) == 3);

    // Let in while Arke didn't run, without a change to the folder.
    fs.fail(TEAM, PermissionDenied);
    journal.push(TEAM, false);
    wait("gone again", || plans(&svc) == 1);
    drop(svc);
    fs.stop_failing(Path::new(TEAM));
    let svc = start(&fs, &cache, &journal);
    wait("found at the next start", || plans(&svc) == 3);
    assert_eq!(svc.rebuilds(), 0);
}

/// Permissions given to a folder while one in it stays closed: that one is left out, and comes
/// when it is opened too, also by its new name after the folder is renamed.
#[test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn a_closed_folder_in_an_opened_one_stays_out() {
    let (_, cache, _tmp) = temp_cache("sight-deep");
    let fs = team_fs();
    let journal = FakeJournal::new(3);
    journal.set_sight(Sight::User);
    let deep = Path::new(r"C:\data\team\deep");
    fs.fail(TEAM, PermissionDenied);
    fs.fail(deep, PermissionDenied);
    journal.set_listing_from(&*fs, r"C:\");
    let svc = start(&fs, &cache, &journal);
    fs.stop_failing(Path::new(TEAM));
    journal.push(TEAM, false);
    wait("the opened one", || plans(&svc) == 2);
    wait("still not all", || counted(&svc) == [(20, true); 2]);

    let moved = Path::new(r"C:\data\group");
    fs.rename_dir(Path::new(TEAM), moved);
    fs.fail(moved.join("deep"), PermissionDenied);
    journal.push_rename(TEAM, moved);
    wait("renamed", || {
        found(&svc, "plan-b") == [r"C:\data\group\plan-b.txt"]
    });
    assert_eq!(counted(&svc), [(20, true); 2]);
    fs.stop_failing(&moved.join("deep"));
    journal.push(moved.join("deep"), false);
    wait("all of it", || plans(&svc) == 3);
    assert_eq!(counted(&svc), [(30, false); 2]);
}

/// A service that doesn't look at permissions: a folder that can't be listed keeps what the
/// index has of it, as before.
#[test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn with_an_older_service_a_closed_folder_keeps_what_it_has() {
    let (_, cache, _tmp) = temp_cache("sight-older");
    let fs = team_fs();
    let journal = FakeJournal::new(3);
    journal.set_listing_from(&*fs, r"C:\");
    let svc = start(&fs, &cache, &journal);
    assert_eq!(plans(&svc), 3);
    fs.fail(TEAM, PermissionDenied);
    fs.add_file(Path::new(r"C:\data"), "later.txt", 1);
    journal.push(TEAM, false);
    journal.push(r"C:\data\later.txt", false);
    wait("went on", || found(&svc, "later").len() == 1);
    assert_eq!(plans(&svc), 3);
}

/// An index built with other eyes than the service looks with now is built again, once: after
/// the service was updated (while Arke runs, and while it didn't), and when Arke runs as
/// administrator or no longer does. Not when the service doesn't say.
#[test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn an_index_built_with_other_permissions_is_built_again() {
    let (_, cache, _tmp) = temp_cache("sight-changed");
    let fs = team_fs();
    let journal = FakeJournal::new(3);
    journal.set_listing_from(&*fs, r"C:\");
    let svc = start(&fs, &cache, &journal);
    assert_eq!((svc.rebuilds(), plans(&svc)), (1, 3));

    // Updated while it is followed.
    fs.fail(TEAM, PermissionDenied);
    journal.set_listing_from(&*fs, r"C:\");
    journal.set_sight(Sight::User);
    journal.disconnect();
    wait("built again", || {
        svc.last_rebuild() == Some(Rebuild::SightChanged) && ready(&svc) && plans(&svc) == 1
    });
    drop(svc);

    let restarted = |sight: Sight| {
        journal.set_sight(sight);
        let svc = start(&fs, &cache, &journal);
        (svc.rebuilds(), plans(&svc))
    };
    assert_eq!(restarted(Sight::User), (0, 1), "as it was");
    fs.stop_failing(Path::new(TEAM));
    journal.set_listing_from(&*fs, r"C:\");
    assert_eq!(restarted(Sight::Administrator), (1, 3));
    assert_eq!(restarted(Sight::Administrator), (0, 3));
    assert_eq!(restarted(Sight::Unlimited), (0, 3), "an older one again");
    fs.fail(TEAM, PermissionDenied);
    journal.set_listing_from(&*fs, r"C:\");
    assert_eq!(restarted(Sight::User), (1, 1));
}

/// Folders the rules leave out, and those the service says nothing of, aren't looked into when
/// they change.
#[test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn a_folder_left_out_by_the_rules_stays_empty() {
    let (_, cache, _tmp) = temp_cache("sight-rules");
    let fs = team_fs();
    let journal = FakeJournal::new(3);
    journal.set_sight(Sight::User);
    journal.set_listing_from(&*fs, r"C:\");
    let svc = IndexService::start(
        Arc::clone(&fs) as Arc<dyn Fs>,
        IndexOptions {
            excluded: vec![PathBuf::from(TEAM)],
            ..journal_opts(&cache, &journal)
        },
        || {},
    );
    wait("followed", || ready(&svc) && svc.status().live);
    assert_eq!(plans(&svc), 1);
    fs.add_file(Path::new(r"C:\data"), "later.txt", 1);
    journal.push_batch(vec![
        crate::journal::Change::at(TEAM, false),
        crate::journal::Change::at(r"C:\data\later.txt", false),
    ]);
    wait("went on", || found(&svc, "later").len() == 1);
    std::thread::sleep(SETTLE * 3);
    assert_eq!(plans(&svc), 1);
}
