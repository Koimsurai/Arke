// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! Which branch a Git working copy is on, how many commits it and the branch it follows on the
//! server have that the other hasn't, and the branches there are (#268).
//!
//! Read as the marks are (`super`): from the records alone, without running `git`, without the
//! network, and without fetching what a cloud keeps of them. What the server has is what it had
//! when it was last asked.

use std::collections::{BTreeMap, BinaryHeap, HashMap, HashSet};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::git::{Home, Last, Oid, names_under, setting_of, text};
use super::objects::{Kind, Objects};
use super::{Records, Unread, working_copy};
use crate::entry::EntryKind;
use crate::fs::Fs;

/// The Git working copy a folder is in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitPlace {
    /// Its top folder.
    pub root: PathBuf,
    /// What it shows.
    pub head: GitHead,
    /// The ends of the branch it is on and of the one that follows, when there is one.
    pub ends: Option<Ends>,
    /// It knows a server, so there is something to pull from and push to.
    pub has_server: bool,
    /// When the server was last asked for what is new.
    pub asked: Option<SystemTime>,
}

/// What a working copy shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GitHead {
    /// The branch of this name.
    Branch(String),
    /// A commit by itself, on no branch: the first digits of its id.
    Commit(String),
}

impl GitHead {
    /// The name of the branch, or the commit's digits.
    #[must_use]
    pub fn name(&self) -> &str {
        match self {
            Self::Branch(name) | Self::Commit(name) => name,
        }
    }
}

/// The last commit of a branch and of the one it follows. While both are the same, so is their
/// [`Distance`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ends {
    mine: Oid,
    theirs: Oid,
}

/// How far a branch and the one it follows are apart.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Distance {
    /// Commits only here: to push.
    pub ahead: usize,
    /// Commits only there: to pull.
    pub behind: usize,
}

/// A branch to switch to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitBranch {
    /// Its name, without the server's.
    pub name: String,
    /// The working copy is on it.
    pub current: bool,
    /// When its last commit was made.
    pub committed: Option<SystemTime>,
    /// It is only on this server so far.
    pub only_on: Option<String>,
}

/// How many digits of a commit's id tell it from the others.
const SHORT_ID: usize = 7;

const LOCAL: &str = "refs/heads/";
const REMOTE: &str = "refs/remotes/";

/// The Git working copy `dir` is in. `None` when it is in none, or in one that can't be read
/// without the network.
///
/// # Errors
/// Its records can't be read now.
pub fn git_place(fs: &dyn Fs, dir: &Path) -> Result<Option<GitPlace>, Unread> {
    let Some((root, Records::Git(records))) = working_copy(fs, dir)? else {
        return Ok(None);
    };
    let Some(home) = Home::open(fs, &root, records)? else {
        return Ok(None);
    };
    let Some(at) = text(fs, &home.records.join("HEAD"))? else {
        return Ok(None);
    };
    // Branches kept in a table of their own aren't read, nor is a name the file only stands in for.
    if !home.has_plain_references() {
        return Ok(None);
    }
    let on = at.strip_prefix("ref:").map(|name| name.trim().to_owned());
    let head = match &on {
        Some(name) => GitHead::Branch(name.strip_prefix(LOCAL).unwrap_or(name).to_owned()),
        None => GitHead::Commit(at.chars().take(SHORT_ID).collect()),
    };
    let ends = on.and_then(|name| {
        let followed = followed(&home.config, name.strip_prefix(LOCAL)?)?;
        let end = |name: &str| match home.follow(fs, format!("ref: {name}"))? {
            Last::Commit(oid) => Some(oid),
            Last::None => None,
        };
        Some(Ends {
            mine: end(&name)?,
            theirs: end(&followed)?,
        })
    });
    let asked = [&home.records, &home.shared]
        .into_iter()
        .filter_map(|folder| fs.stat(&folder.join("FETCH_HEAD")).ok()?.modified)
        .max();
    Ok(Some(GitPlace {
        has_server: !names_under(&home.config, "remote").is_empty(),
        root,
        head,
        ends,
        asked,
    }))
}

/// The reference that has what the server's branch was when `branch`, which follows it, was last
/// brought up to date.
fn followed(config: &str, branch: &str) -> Option<String> {
    let of_branch = |key| setting_of(config, "branch", Some(branch), key);
    let (remote, there) = (of_branch("remote")?, of_branch("merge")?);
    // One that follows another branch here.
    if remote == "." {
        return Some(there);
    }
    let kept_as = setting_of(config, "remote", Some(&remote), "fetch")?;
    let (from, to) = kept_as.trim_start_matches('+').split_once(':')?;
    match from.split_once('*') {
        Some((before, after)) => {
            let name = there.strip_prefix(before)?.strip_suffix(after)?;
            Some(to.replacen('*', name, 1))
        }
        None => (from == there).then(|| to.to_owned()),
    }
}

/// How far apart the ends of `place` are. `None` when that can't be told, or once `stale` says that
/// nobody waits any more.
pub fn git_distance(fs: &dyn Fs, place: &GitPlace, stale: &dyn Fn() -> bool) -> Option<Distance> {
    let ends = place.ends?;
    if ends.mine == ends.theirs {
        return Some(Distance::default());
    }
    let (root, Records::Git(records)) = working_copy(fs, &place.root).ok()?? else {
        return None;
    };
    let home = Home::open(fs, &root, records).ok()??;
    let shallow = text(fs, &home.shared.join("shallow")).ok()?;
    let mut commits = Commits {
        objects: home.objects(fs)?,
        cut_off: (shallow.unwrap_or_default().lines())
            .filter_map(Oid::from_hex)
            .collect(),
    };
    apart(&mut commits, ends, stale)
}

/// The commits of a repository.
struct Commits<'a> {
    objects: Objects<'a>,
    /// Those whose history before them wasn't copied from the server.
    cut_off: HashSet<Oid>,
}

struct Commit {
    parents: Vec<Oid>,
    /// Seconds since 1970.
    made: i64,
}

impl Commits<'_> {
    fn read(&mut self, oid: Oid) -> Option<Commit> {
        let (Kind::Commit, bytes) = self.objects.read(oid)? else {
            return None;
        };
        let mut parents = Vec::new();
        let mut made = 0;
        // Up to the empty line before the message.
        for line in bytes.split(|&b| b == b'\n').take_while(|l| !l.is_empty()) {
            if let Some(id) = line.strip_prefix(b"parent ") {
                parents.push(Oid::from_hex(std::str::from_utf8(id).ok()?)?);
            } else if let Some(who) = line.strip_prefix(b"committer ") {
                // "Name <mail> seconds zone"
                let when = who.rsplit(|&b| b == b' ').nth(1);
                made = when
                    .and_then(|when| std::str::from_utf8(when).ok()?.parse().ok())
                    .unwrap_or(0);
            }
        }
        if self.cut_off.contains(&oid) {
            parents.clear();
        }
        Some(Commit { parents, made })
    }
}

/// Which of the two ends a commit is reached from.
const MINE: u8 = 1;
const THEIRS: u8 = 2;
const BOTH: u8 = MINE | THEIRS;

struct Reached {
    commit: Commit,
    from: u8,
    queued: bool,
    /// Its parents were told of it once.
    passed: bool,
}

impl Reached {
    /// Whether what it tells its parents may change the answer: one reached from both ends only
    /// leads to more of those.
    const fn matters(&self) -> bool {
        self.from != BOTH || self.passed
    }
}

/// Goes back from both ends, the latest commit first, until all that is left is reached from both.
fn apart(commits: &mut Commits<'_>, ends: Ends, stale: &dyn Fn() -> bool) -> Option<Distance> {
    let mut known: HashMap<Oid, usize> = HashMap::new();
    let mut reached: Vec<Reached> = Vec::new();
    let mut queue: BinaryHeap<(i64, usize)> = BinaryHeap::new();
    // How many in the queue matter.
    let mut open = 0_usize;
    let mut told = vec![(ends.mine, MINE), (ends.theirs, THEIRS)];
    loop {
        for (oid, from) in told.drain(..) {
            let at = if let Some(&at) = known.get(&oid) {
                at
            } else {
                reached.push(Reached {
                    commit: commits.read(oid)?,
                    from: 0,
                    queued: false,
                    passed: false,
                });
                known.insert(oid, reached.len() - 1);
                reached.len() - 1
            };
            let it = &mut reached[at];
            if it.from | from == it.from {
                continue;
            }
            let counted = it.queued && it.matters();
            it.from |= from;
            if !it.queued {
                it.queued = true;
                queue.push((it.commit.made, at));
            }
            open = open + usize::from(it.matters()) - usize::from(counted);
        }
        if open == 0 {
            break;
        }
        if stale() {
            return None;
        }
        let (_, at) = queue.pop()?;
        let it = &mut reached[at];
        open -= usize::from(it.matters());
        it.queued = false;
        it.passed = true;
        told.extend(it.commit.parents.iter().map(|&parent| (parent, it.from)));
    }
    let only = |from| reached.iter().filter(|it| it.from == from).count();
    Some(Distance {
        ahead: only(MINE),
        behind: only(THEIRS),
    })
}

/// The branches of the working copy whose top folder is `root`: the one it is on, the others here,
/// then those only on a server, each group with the latest commit first.
///
/// # Errors
/// Its records can't be read now.
pub fn git_branches(fs: &dyn Fs, root: &Path) -> Result<Vec<GitBranch>, Unread> {
    let Some((root, Records::Git(records))) = working_copy(fs, root)? else {
        return Ok(Vec::new());
    };
    let Some(home) = Home::open(fs, &root, records)? else {
        return Ok(Vec::new());
    };
    if !home.has_plain_references() {
        return Ok(Vec::new());
    }
    let ends = references(fs, &home)?;
    let on = text(fs, &home.records.join("HEAD"))?
        .and_then(|at| Some(at.strip_prefix("ref:")?.trim().to_owned()));
    let mut commits = home.objects(fs).map(|objects| Commits {
        objects,
        cut_off: HashSet::new(),
    });
    let mut committed = |end: Option<Oid>| {
        let made = commits.as_mut()?.read(end?)?.made;
        UNIX_EPOCH.checked_add(Duration::from_secs(u64::try_from(made).ok()?))
    };
    let mut branches: Vec<GitBranch> = Vec::new();
    let mut here: HashSet<String> = HashSet::new();
    for (full, end) in &ends {
        let Some(name) = full.strip_prefix(LOCAL) else {
            continue;
        };
        here.extend(followed(&home.config, name));
        branches.push(GitBranch {
            name: name.to_owned(),
            current: on.as_ref() == Some(full),
            committed: committed(*end),
            only_on: None,
        });
    }
    // Without a commit yet, a branch is only where the working copy says that it is.
    if let Some(name) = on.as_deref().and_then(|on| on.strip_prefix(LOCAL))
        && !branches.iter().any(|branch| branch.current)
    {
        branches.push(GitBranch {
            name: name.to_owned(),
            current: true,
            committed: None,
            only_on: None,
        });
    }
    let servers = names_under(&home.config, "remote");
    for (full, end) in &ends {
        let there = full.strip_prefix(REMOTE).and_then(|rest| {
            let server = (servers.iter())
                .filter(|server| rest.starts_with(&format!("{server}/")))
                .max_by_key(|server| server.len())?;
            Some((server, &rest[server.len() + 1..]))
        });
        let Some((server, name)) = there else {
            continue;
        };
        // `HEAD` there names the server's main branch.
        if name == "HEAD"
            || here.contains(full)
            || ends.contains_key(&format!("{LOCAL}{name}"))
            || branches.iter().any(|branch| branch.name == name)
        {
            continue;
        }
        branches.push(GitBranch {
            name: name.to_owned(),
            current: false,
            committed: committed(*end),
            only_on: Some(server.clone()),
        });
    }
    branches.sort_by(|a, b| {
        let group = |branch: &GitBranch| (!branch.current, branch.only_on.is_some());
        (group(a).cmp(&group(b)))
            .then_with(|| b.committed.cmp(&a.committed))
            .then_with(|| a.name.cmp(&b.name))
    });
    Ok(branches)
}

/// All branches, here and on servers, by full name, with their last commit unless that can't be
/// told.
fn references(fs: &dyn Fs, home: &Home) -> Result<BTreeMap<String, Option<Oid>>, Unread> {
    let mut found = BTreeMap::new();
    let packed = text(fs, &home.shared.join("packed-refs"))?.unwrap_or_default();
    for line in packed.lines().filter(|line| !line.starts_with(['#', '^'])) {
        if let Some((id, name)) = line.split_once(' ')
            && (name.starts_with(LOCAL) || name.starts_with(REMOTE))
        {
            found.insert(name.to_owned(), Oid::from_hex(id));
        }
    }
    // Those in files of their own are newer.
    let mut folders = vec![LOCAL.to_owned(), REMOTE.to_owned()];
    while let Some(below) = folders.pop() {
        let folder = home.shared.join(&below);
        let listing = match fs.read_dir(&folder) {
            Ok(listing) => listing,
            Err(err) if err.kind() == ErrorKind::NotFound => continue,
            Err(_) => return Err(Unread),
        };
        for entry in listing.flatten() {
            let name = format!("{below}{}", entry.name);
            match entry.kind {
                EntryKind::Dir => folders.push(format!("{name}/")),
                // One being written.
                EntryKind::File if entry.extension() == "lock" => {}
                EntryKind::File => {
                    let id = text(fs, &folder.join(&*entry.name)).ok().flatten();
                    let end = id.and_then(|id| Oid::from_hex(id.lines().next()?));
                    found.insert(name, end);
                }
                EntryKind::Link { .. } => {}
            }
        }
    }
    Ok(found)
}
