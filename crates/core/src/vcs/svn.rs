// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! A Subversion working copy's records: the database `.svn/wc.db` at its top (Subversion 1.7 and
//! later; before that every folder had records of its own, in another form).
//!
//! Subversion can't write to it while it is read, and gives up ("database is locked") after ten
//! seconds. A large working copy has millions of rows, so:
//!
//! - Every query names the folder it is about in the way the database is sorted by; none goes
//!   through all of it for a part.
//! - What may be long is read a little at a time ([`Database::rows_from`]).
//! - While Subversion is at work there, what was read before does ([`at_work`]).

use std::collections::HashMap;
use std::io::{Read as _, Seek as _, SeekFrom};
use std::path::Path;

use ignore::gitignore::{Gitignore, GitignoreBuilder};

use super::sqlite::{Database, Row};
use super::{
    Look, Recorded, Stamp, Told, Tracked, Tree, Unread, VcsScan, VcsStatus, folder_in, join, split,
};
use crate::entry::{Entry, EntryKind};
use crate::fs::Fs;

/// The database in the `.svn` folder.
pub(super) const DATABASE: &str = "wc.db";

/// What Subversion ignores everywhere unless the user's settings say otherwise.
const IGNORED: &str = "*.o *.lo *.la *.al .libs *.so *.so.[0-9]* *.a *.pyc *.pyo __pycache__ \
                       *.rej *~ #*# .#* .*.swp .DS_Store [Tt]humbs.db";

/// Some rows of a table. They are sorted by the working copy before anything else, so a query that
/// doesn't name it goes through all of them; there is one only.
macro_rules! rows {
    ($select:literal, $from:literal, $which:literal) => {
        concat!(
            "SELECT ",
            $select,
            " FROM ",
            $from,
            " WHERE wc_id = (SELECT wc_id FROM nodes LIMIT 1) AND ",
            $which
        )
    };
}

/// Those of the paths from `?1` on and before `?2`, in their order ([`Database::rows_from`]).
macro_rules! paths {
    ($select:literal, $from:literal, $order:literal) => {
        text(concat!(
            rows!(
                $select,
                $from,
                "local_relpath >= ?1 AND local_relpath < ?2 ORDER BY "
            ),
            $order,
            "\0"
        ))
    };
}

/// The paths of the folder `folder` and of everything below it, as places in their order: from the
/// first on and before the second.
fn below_it(folder: &str) -> Vec<(String, String)> {
    if folder.is_empty() {
        // No path comes after the last letter there is.
        return vec![(String::new(), char::MAX.to_string())];
    }
    // Between a folder and what is in it come those whose name goes on from its own with a letter
    // before `/`; and `/` is followed by `0`.
    vec![
        (folder.to_owned(), format!("{folder}\u{1}")),
        (format!("{folder}/"), format!("{folder}0")),
    ]
}

/// A query put together with the NUL at its end; none at all without one, which no test gets by.
const fn text(query: &'static str) -> &'static std::ffi::CStr {
    match std::ffi::CStr::from_bytes_with_nul(query.as_bytes()) {
        Ok(query) => query,
        Err(_) => c"",
    }
}

/// A change copied, moved or added stands over what was there before, at a higher `op_depth`: the
/// last row of a path is the one that counts.
const NODES: &std::ffi::CStr = paths!(
    "local_relpath, op_depth, presence, kind, translated_size, last_mod_time, checksum, properties",
    "nodes",
    "local_relpath, op_depth"
);
/// Changes to properties, and conflicts.
const ACTUAL: &std::ffi::CStr = paths!(
    "local_relpath, conflict_data IS NOT NULL, properties",
    "actual_node",
    "local_relpath"
);
/// The same in the databases of Subversion 1.7.
const ACTUAL_17: &std::ffi::CStr = paths!(
    "local_relpath, conflict_old IS NOT NULL OR conflict_new IS NOT NULL OR \
     conflict_working IS NOT NULL OR prop_reject IS NOT NULL OR tree_conflict_data IS NOT NULL, \
     properties",
    "actual_node",
    "local_relpath"
);
/// The properties of the folder `?1`; the last ones count.
const PROPERTIES: &std::ffi::CStr = text(concat!(
    rows!("op_depth, properties", "nodes", "local_relpath = ?1"),
    " UNION ALL ",
    rows!(
        "1000000, properties",
        "actual_node",
        "local_relpath = ?1 AND properties IS NOT NULL"
    ),
    " ORDER BY 1\0"
));
/// The path `?1`, if there is one.
const PATH: &std::ffi::CStr = text(concat!(
    rows!("local_relpath", "nodes", "local_relpath = ?1 LIMIT 1"),
    "\0"
));
/// The paths of the items right in the folder `?1`.
const ITEMS: &std::ffi::CStr = text(concat!(
    rows!("DISTINCT local_relpath", "nodes", "parent_relpath = ?1"),
    "\0"
));
/// Subversion is changing the working copy, or was when it was cut short.
const LOCKED: &std::ffi::CStr = c"SELECT 1 FROM wc_lock LIMIT 1";

/// The queries that ask for some of the rows, for the test that they don't go through all.
#[cfg(test)]
pub(super) const OF_SOME: [&std::ffi::CStr; 5] = [NODES, ACTUAL, PROPERTIES, PATH, ITEMS];

/// Which change of the database was the last one: SQLite counts them in the file itself.
pub(super) type Change = [u8; 4];

/// The last change of the database at `path`.
fn last_change(fs: &dyn Fs, path: &Path) -> Option<Change> {
    /// Where the count is in the file (SQLite's documented file format).
    const COUNT_AT: u64 = 24;
    let mut file = fs.open_sequential(path).ok()?;
    let _ = file.seek(SeekFrom::Start(COUNT_AT)).ok()?;
    let mut change = Change::default();
    file.read_exact(&mut change).ok()?;
    Some(change)
}

/// Whether Subversion is in the middle of something in the working copy: it has it locked, and
/// wrote to the database since the marks were asked `of` the last time. It writes to it again when
/// it is done, so they are read once then and not after every file of an update.
///
/// A lock left behind when Subversion was cut short changes nothing any more, and the marks are
/// read in spite of it.
fn at_work(look: &mut Look<'_>, database: &Database, of: &Path, records: &Path) -> bool {
    let Some(change) = last_change(look.fs, &records.join(DATABASE)) else {
        return false;
    };
    let before = look.compared.asked.insert(of.to_path_buf(), change);
    if before.is_none_or(|before| before == change) {
        return false;
    }
    let mut locked = false;
    let _ = database.rows(LOCKED, &[], |_| {
        locked = true;
        Some(())
    });
    locked
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum NodeKind {
    Folder,
    File,
    /// What Windows has in the place of a link isn't compared.
    Link,
}

/// What a node is, from its rows.
struct Node {
    kind: NodeKind,
    /// On disk, by the records; one deleted, or left out of the working copy, isn't.
    present: bool,
    /// An update of it was cut short.
    incomplete: bool,
    /// Added since the last commit, or deleted when it isn't present.
    differs: bool,
    size: Option<u64>,
    stamp: Option<Stamp>,
    recorded: Option<Recorded>,
}

/// What the database has of a folder.
struct Known {
    database: Database,
    /// The folder as the database spells it.
    folder: String,
    tree: Tree,
    /// What the records alone tell of the folder itself.
    itself: Option<VcsStatus>,
    /// It is under version control.
    present: bool,
}

/// What the working copy is as a whole ([`super::whole`]).
pub(super) fn whole(look: &mut Look<'_>, records: &Path) -> Result<Option<VcsStatus>, Unread> {
    let root = look.root.clone();
    let known = read(look, &root, "", records, records).ok_or(Unread)?;
    Ok(look.folder(&known.tree, "", &root, known.itself))
}

pub(super) fn scan(
    look: &mut Look<'_>,
    dir: &Path,
    below: &str,
    records: &Path,
    entries: &[Entry],
    told: &mut dyn FnMut(Told<'_>),
) -> Option<VcsScan> {
    let known = read(look, dir, below, records, dir)?;
    let ignored = ignored(look, &known.database, dir, &known.folder);
    let mut scan = VcsScan {
        records: Some(records.to_path_buf()),
        ..VcsScan::default()
    };
    look.marks(
        &known.tree,
        (dir, below),
        entries,
        &mut scan,
        &mut |path, entry| {
            // In a folder that isn't under version control itself, only that one is told.
            known.present
                && !ignored
                    .matched(path, entry.kind == EntryKind::Dir)
                    .is_ignore()
        },
        told,
    )?;
    Some(scan)
}

/// Reads what the database in `records` has of the folder `dir`, `below` in the [`Tree`], for the
/// marks `of` something ([`at_work`]).
fn read(look: &mut Look<'_>, dir: &Path, below: &str, records: &Path, of: &Path) -> Option<Known> {
    let database = Database::open(&records.join(DATABASE))?;
    if at_work(look, &database, of, records) {
        return None;
    }
    // Subversion's own spelling of the folder, which the database is searched by.
    let folder = spelled(look, &database, dir)?;
    let places = below_it(&folder);
    let mut nodes: HashMap<String, Node> = HashMap::new();
    for (from, to) in &places {
        database.rows_from(NODES, from, to, |row| {
            if (look.stale)() {
                return None;
            }
            let key = look.fold(row.text(0)?);
            let before = nodes.remove(&key);
            nodes.insert(key, node(row, before.as_ref())?);
            Some(())
        })?;
    }
    let mut tree = Tree::new();
    let mut itself = None;
    for (path, node) in &nodes {
        if !node.present {
            continue;
        }
        if node.kind == NodeKind::Folder {
            let folder = folder_in(&mut tree, below, path);
            folder.versioned = true;
            folder.partial = node.incomplete;
        }
        if path == below {
            continue;
        }
        let (parent, name) = split(path);
        let status = node.differs.then_some(VcsStatus::Added);
        let parent = folder_in(&mut tree, below, parent);
        if node.kind == NodeKind::Folder {
            *parent.folders.entry(name.to_owned()).or_default() = status;
        } else {
            parent.files.insert(
                name.to_owned(),
                Tracked {
                    size: node.size,
                    stamp: node.stamp,
                    recorded: node.recorded,
                    runs: None,
                    status,
                    link: false,
                    let_be: node.kind == NodeKind::Link,
                    left_out: false,
                },
            );
        }
    }
    // A deletion that isn't committed is a change to the folder it was in.
    for (path, node) in &nodes {
        if !node.present && node.differs && path != below {
            let changed = split(path).0;
            note(&mut tree, below, changed, VcsStatus::Modified, &mut itself);
        }
    }
    let mut changed = |row: &Row<'_>| {
        let key = look.fold(row.text(0)?);
        let status = if row.number(1).is_some_and(|conflict| conflict != 0) {
            VcsStatus::Conflicted
        } else if row.bytes(2).is_some() {
            VcsStatus::Modified
        } else {
            return Some(());
        };
        note(&mut tree, below, &key, status, &mut itself);
        Some(())
    };
    for (from, to) in &places {
        database
            .rows_from(ACTUAL, from, to, &mut changed)
            .or_else(|| database.rows_from(ACTUAL_17, from, to, &mut changed))?;
    }
    Some(Known {
        present: nodes.get(below).is_some_and(|node| node.present),
        database,
        folder,
        tree,
        itself,
    })
}

/// Notes `status` of the item `path` in `tree`, or of the folder looked at in `itself`, unless a
/// worse one is known.
fn note(
    tree: &mut Tree,
    below: &str,
    path: &str,
    status: VcsStatus,
    itself: &mut Option<VcsStatus>,
) {
    if path == below {
        *itself = (*itself).max(Some(status));
        return;
    }
    let (parent, name) = split(path);
    let folder = folder_in(tree, below, parent);
    if let Some(file) = folder.files.get_mut(name) {
        file.status = file.status.max(Some(status));
    } else {
        let known = folder.folders.entry(name.to_owned()).or_default();
        *known = (*known).max(Some(status));
    }
}

/// `dir` as the database spells it, or as it was given when the database doesn't know it.
fn spelled(look: &Look<'_>, database: &Database, dir: &Path) -> Option<String> {
    let given = dir.strip_prefix(&look.root).ok()?.to_str()?;
    let given = given.replace('\\', "/");
    let mut known = false;
    database.rows(PATH, &[&given], |_| {
        known = true;
        Some(())
    })?;
    if known || !look.folds {
        return Some(given);
    }
    // Perhaps in another letter case than Subversion has it in: looked for from the top down.
    let mut at = String::new();
    for name in given.split('/') {
        let key = look.fold(&join(&at, name));
        let mut found = None;
        database.rows(ITEMS, &[&at], |row| {
            let path = row.text(0)?;
            if look.fold(path) == key {
                found = Some(path.to_owned());
            }
            Some(())
        })?;
        let Some(found) = found else {
            return Some(given);
        };
        at = found;
    }
    Some(at)
}

/// What `row` of [`NODES`] says, over what the path's rows before it did.
fn node(row: &Row<'_>, before: Option<&Node>) -> Option<Node> {
    let changed = row.number(1)? > 0;
    let presence = row.text(2)?;
    let present = matches!(presence, "normal" | "incomplete");
    let existed = before.is_some_and(|before| before.present);
    Some(Node {
        kind: match row.text(3)? {
            "dir" => NodeKind::Folder,
            "symlink" => NodeKind::Link,
            _ => NodeKind::File,
        },
        present,
        incomplete: presence == "incomplete",
        // One in the place of another is a changed file, not a new one.
        differs: changed && (present != existed || before.is_some_and(|before| before.differs)),
        size: row.number(4).and_then(|size| u64::try_from(size).ok()),
        stamp: row
            .number(5)
            .filter(|&micros| micros != 0)
            .map(|micros| Stamp {
                nanos: i128::from(micros) * 1000,
                unit: 1000,
            }),
        recorded: row.text(6).and_then(|sum| {
            let hex = sum.strip_prefix("$sha1$")?;
            Some(Recorded::Plain(
                crate::format::from_hex(hex)?.try_into().ok()?,
            ))
        }),
    })
}

/// The names ignored in the folder looked at: `svn:ignore` of the folder itself,
/// `svn:global-ignores` of it and of those it is in, and Subversion's own list.
fn ignored(look: &Look<'_>, database: &Database, dir: &Path, folder: &str) -> Gitignore {
    let mut builder = GitignoreBuilder::new(dir);
    let _ = builder.case_insensitive(look.folds);
    let mut add = |patterns: &str| {
        for pattern in patterns.split_whitespace() {
            // These two only mean something to Git.
            let own = if pattern.starts_with(['#', '!']) {
                "\\"
            } else {
                ""
            };
            let _ = builder.add_line(None, &format!("{own}{pattern}"));
        }
    };
    add(IGNORED);
    let mut at = folder;
    loop {
        let mut properties = None;
        let _ = database.rows(PROPERTIES, &[at], |row| {
            properties = row
                .bytes(1)
                .map(<[u8]>::to_vec)
                .or_else(|| properties.take());
            Some(())
        });
        for (name, value) in pairs(&properties.unwrap_or_default()) {
            if name == "svn:global-ignores" || (name == "svn:ignore" && at == folder) {
                add(&value);
            }
        }
        if at.is_empty() {
            break;
        }
        at = split(at).0;
    }
    builder.build().unwrap_or_else(|_| Gitignore::empty())
}

/// The names and values in a list of properties, as Subversion writes them: `(name value ...)`,
/// each either a word as it is, or its length, a space, and its bytes.
fn pairs(list: &[u8]) -> Vec<(String, String)> {
    fn item<'l>(rest: &mut &'l [u8]) -> Option<&'l [u8]> {
        *rest = rest.trim_ascii_start();
        let first = *rest.first()?;
        let end = rest
            .iter()
            .position(|&b| b.is_ascii_whitespace() || b == b')')
            .unwrap_or(rest.len());
        let word = &rest[..end];
        if first.is_ascii_digit() {
            let len: usize = std::str::from_utf8(word).ok()?.parse().ok()?;
            let start = end + 1;
            let value = rest.get(start..start.checked_add(len)?)?;
            *rest = &rest[start + len..];
            return Some(value);
        }
        *rest = &rest[end..];
        (!word.is_empty()).then_some(word)
    }
    let mut found = Vec::new();
    let Some(mut rest) = list.trim_ascii().strip_prefix(b"(") else {
        return found;
    };
    while let Some(name) = item(&mut rest) {
        let Some(value) = item(&mut rest) else { break };
        found.push((
            String::from_utf8_lossy(name).into_owned(),
            String::from_utf8_lossy(value).into_owned(),
        ));
    }
    found
}
