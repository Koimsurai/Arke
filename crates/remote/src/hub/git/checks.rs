// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! What `git` would do and libgit2 leaves out, found before anything is touched.

use std::path::{Path, PathBuf};

use arke_core::path::JoinName as _;
use git2::{AttrCheckFlags, AttrValue, Commit, Repository, RepositoryState, Tree};

use super::GitStop;

/// The folder with the repository's hooks.
fn hooks(repo: &Repository) -> PathBuf {
    let set = (repo.config()).and_then(|config| config.get_path("core.hooksPath"));
    match (set, repo.workdir()) {
        (Ok(set), Some(top)) => top.join(set),
        (Ok(set), None) => set,
        (Err(_), _) => repo.commondir().join("hooks"),
    }
}

/// Stops when the project has a hook of one of these names: a program `git` would run now.
pub(super) fn no_hooks(repo: &Repository, names: &[&str]) -> Result<(), GitStop> {
    let folder = hooks(repo);
    match names.iter().find(|name| has_hook(&folder, name)) {
        Some(name) => Err(GitStop::Hook((*name).to_owned())),
        None => Ok(()),
    }
}

fn has_hook(folder: &Path, name: &str) -> bool {
    let Ok(text) = std::fs::read(folder.join_name(name)) else {
        return folder.join(format!("{name}.exe")).is_file();
    };
    // The one Git's extension for large files puts there only moves those, and they are stopped at
    // by themselves ([`filtered`]).
    if text.windows(7).any(|part| part == b"git lfs") {
        return false;
    }
    // One and the same file under every name only looks for the real one in the folder above.
    // `applypatch-msg` is for mail; nobody writes that one alone.
    let stands_in = name != "applypatch-msg"
        && std::fs::read(folder.join("applypatch-msg")).is_ok_and(|other| other == text);
    match (stands_in, folder.parent()) {
        (true, Some(above)) => above.join_name(name).is_file(),
        _ => true,
    }
}

/// Stops in the middle of a merge, a rebase and the like.
pub(super) fn at_rest(repo: &Repository) -> Result<(), GitStop> {
    if repo.state() == RepositoryState::Clean {
        Ok(())
    } else {
        Err(GitStop::Unfinished)
    }
}

/// Whether a setting that is yes or no is on.
pub(super) fn is_on(repo: &Repository, setting: &str) -> bool {
    (repo.config()).is_ok_and(|config| config.get_bool(setting).unwrap_or(false))
}

/// The value of a setting, when it has one.
pub(super) fn setting(repo: &Repository, name: &str) -> Option<String> {
    repo.config().ok()?.get_string(name).ok()
}

/// The first file that differs between the two and goes through a program on its way.
pub(super) fn filtered(
    repo: &Repository,
    from: Option<&Tree<'_>>,
    to: &Tree<'_>,
) -> Result<Option<String>, GitStop> {
    for delta in repo.diff_tree_to_tree(from, Some(to), None)?.deltas() {
        for file in [delta.old_file(), delta.new_file()] {
            let Some(path) = file.path().filter(|_| file.exists()) else {
                continue;
            };
            for what in ["filter", "working-tree-encoding"] {
                let set = repo.get_attr_bytes(path, what, AttrCheckFlags::default())?;
                if matches!(AttrValue::from_bytes(set), AttrValue::String(_)) {
                    return Ok(Some(path.display().to_string()));
                }
            }
        }
    }
    Ok(None)
}

/// What a `.gitattributes` sends through a program first: the files as it names them (`*.big`).
/// `[attr]` and a name when it only gives such a rule that name.
fn sent_through(attributes: &str) -> Option<&str> {
    let line = (attributes.lines().map(str::trim))
        .filter(|line| !line.starts_with('#'))
        .find(|line| line.contains("filter=") || line.contains("working-tree-encoding="))?;
    match line.strip_prefix('"') {
        Some(quoted) => quoted.split('"').next(),
        None => line.split_whitespace().next(),
    }
}

/// The first of such files a list that differs between the two is for, as the list has them:
/// which ones these are isn't known before it is written.
fn changed_filters(
    repo: &Repository,
    from: Option<&Tree<'_>>,
    to: &Tree<'_>,
) -> Result<Option<String>, GitStop> {
    for delta in repo.diff_tree_to_tree(from, Some(to), None)?.deltas() {
        for file in [delta.old_file(), delta.new_file()] {
            let Some(path) = (file.path()).filter(|path| {
                path.file_name()
                    .is_some_and(|name| name == ".gitattributes")
            }) else {
                continue;
            };
            let Ok(list) = repo.find_blob(file.id()) else {
                continue;
            };
            if let Some(files) = sent_through(&String::from_utf8_lossy(list.content())) {
                return Ok(Some(if files.starts_with("[attr]") {
                    path.display().to_string()
                } else {
                    files.to_owned()
                }));
            }
        }
    }
    Ok(None)
}

/// Stops where going `from` one state of the project `to` another would write files otherwise than
/// `git` does.
pub(super) fn writes_as_git(
    repo: &Repository,
    from: Option<&Tree<'_>>,
    to: &Tree<'_>,
) -> Result<(), GitStop> {
    let mut found = filtered(repo, from, to)?;
    if found.is_none() {
        found = changed_filters(repo, from, to)?;
    }
    if let Some(path) = found {
        return Err(GitStop::Filtered(path));
    }
    if is_on(repo, "core.sparseCheckout") {
        return Err(GitStop::Sparse);
    }
    Ok(())
}

/// Stops where `commit` has a file whose contents are kept beside the repository: the extension
/// that sends those isn't run.
pub(super) fn is_whole(repo: &Repository, commit: &Commit<'_>) -> Result<(), GitStop> {
    let tree = commit.tree()?;
    let mut found = None;
    if commit.parent_count() == 0 {
        found = filtered(repo, None, &tree)?;
    }
    // Of a merge, only what is in none of the merged ones.
    for parent in commit.parents() {
        found = filtered(repo, Some(&parent.tree()?), &tree)?;
        if found.is_none() {
            break;
        }
    }
    found.map_or(Ok(()), |path| Err(GitStop::Filtered(path)))
}

/// Stops when another working copy of the repository is on the branch `name`.
pub(super) fn not_used_elsewhere(repo: &Repository, name: &str) -> Result<(), GitStop> {
    let shared = repo.commondir();
    let mut others = vec![shared.to_path_buf()];
    if let Ok(more) = std::fs::read_dir(shared.join("worktrees")) {
        others.extend(more.flatten().map(|entry| entry.path()));
    }
    let own = std::fs::canonicalize(repo.path()).ok();
    let at = format!("ref: refs/heads/{name}");
    let used = others.iter().any(|records| {
        std::fs::canonicalize(records).ok() != own
            && std::fs::read_to_string(records.join("HEAD")).is_ok_and(|head| head.trim() == at)
    });
    if used {
        Err(GitStop::UsedElsewhere(name.to_owned()))
    } else {
        Ok(())
    }
}
