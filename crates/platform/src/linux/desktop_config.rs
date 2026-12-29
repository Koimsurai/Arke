// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! Changing the settings of the user's desktop where Arke takes a job over (`folder_handler.rs`,
//! `portal_handler.rs`): one key of a file of groups and keys (`mimeapps.list`, `portals.conf`)
//! with every other line left as it is, files written whole or not at all, and Arke's record of
//! what to put back.

use std::ffi::OsStr;
use std::io::{self, Write as _};
use std::os::unix::ffi::OsStrExt as _;
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde::de::DeserializeOwned;

/// The files being changed, each read once and written once, and the group whose keys change.
pub(super) struct Edits {
    group: &'static str,
    files: Vec<(PathBuf, String, bool)>,
}

impl Edits {
    pub(super) const fn of(group: &'static str) -> Self {
        Self {
            group,
            files: Vec::new(),
        }
    }

    /// The text of `file` (empty when there is none yet), as changed so far.
    pub(super) fn text(&mut self, file: &Path) -> io::Result<&str> {
        Ok(&self.entry(file)?.1)
    }

    /// Sets `key` in `file` to `value`, or takes it out.
    pub(super) fn set(&mut self, file: &Path, key: &str, value: Option<&str>) -> io::Result<()> {
        let group = self.group;
        let entry = self.entry(file)?;
        entry.1 = with_value(&entry.1, group, key, value);
        entry.2 = true;
        Ok(())
    }

    fn entry(&mut self, file: &Path) -> io::Result<&mut (PathBuf, String, bool)> {
        let at = if let Some(at) = self.files.iter().position(|(f, _, _)| f == file) {
            at
        } else {
            let text = read_optional(file)?.unwrap_or_default();
            self.files.push((file.to_path_buf(), text, false));
            self.files.len() - 1
        };
        Ok(&mut self.files[at])
    }

    /// Writes the files that changed; how many.
    pub(super) fn write(self) -> io::Result<usize> {
        let mut written = 0;
        for (file, text, changed) in self.files {
            if changed {
                write_atomically(&file, &text)?;
                written += 1;
            }
        }
        Ok(written)
    }
}

/// The value of `key` in the group `group` (`[Name]`) of the file `text`: the last one, as GLib
/// reads a key given twice.
pub(super) fn value<'t>(text: &'t str, group: &str, key: &str) -> Option<&'t str> {
    let mut inside = false;
    let mut found = None;
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            inside = line == group;
        } else if inside && let Some(value) = value_of(line, key) {
            found = Some(value);
        }
    }
    found
}

/// The value of the line `line` (trimmed) when it sets `key`.
fn value_of<'l>(line: &'l str, key: &str) -> Option<&'l str> {
    if line.starts_with('#') {
        return None;
    }
    let (k, v) = line.split_once('=')?;
    (k.trim() == key).then_some(v.trim())
}

/// `text` with `key` in the group `group` set to `value`, or taken out for `None`; every other
/// line stays as it is. A key given twice is left once. The group is added at the end when there
/// is none.
pub(super) fn with_value(text: &str, group: &str, key: &str, value: Option<&str>) -> String {
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    let entry = value.map(|v| format!("{key}={v}"));
    match lines.iter().position(|l| l.trim() == group) {
        None => {
            if let Some(entry) = entry {
                if lines.last().is_some_and(|l| !l.trim().is_empty()) {
                    lines.push(String::new());
                }
                lines.push(group.to_owned());
                lines.push(entry);
            }
        }
        Some(start) => {
            let end = lines[start + 1..]
                .iter()
                .position(|l| l.trim_start().starts_with('['))
                .map_or(lines.len(), |at| start + 1 + at);
            let set: Vec<usize> = (start + 1..end)
                .filter(|&i| value_of(lines[i].trim(), key).is_some())
                .collect();
            if let Some((&first, rest)) = set.split_first() {
                for &i in rest.iter().rev() {
                    lines.remove(i);
                }
                match entry {
                    Some(entry) => lines[first] = entry,
                    None => {
                        lines.remove(first);
                    }
                }
            } else if let Some(entry) = entry {
                // After the group's last line, not after the blank lines that part it from the
                // next group.
                let at = (start + 1..end)
                    .rev()
                    .find(|&i| !lines[i].trim().is_empty())
                    .map_or(start + 1, |i| i + 1);
                lines.insert(at, entry);
            }
        }
    }
    let mut out = lines.join("\n");
    if !out.is_empty() {
        out.push('\n');
    }
    out
}

/// `word` for an activation file's `Exec=`, which the bus splits as a shell does: as it is when
/// that keeps it whole, else in single quotes.
pub(super) fn exec_word(word: &OsStr) -> String {
    let text = String::from_utf8_lossy(word.as_bytes());
    let plain = !text.is_empty()
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_./=:,+@%".contains(&b));
    if plain {
        text.into_owned()
    } else {
        format!("'{}'", text.replace('\'', r"'\''"))
    }
}

/// The text of `path`; `None` when there is no such file.
pub(super) fn read_optional(path: &Path) -> io::Result<Option<String>> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err),
    }
}

/// Arke's record; `None` when there is none.
pub(super) fn load<T: DeserializeOwned>(path: &Path) -> io::Result<Option<T>> {
    let Some(text) = read_optional(path)? else {
        return Ok(None);
    };
    serde_json::from_str(&text)
        .map(Some)
        .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))
}

pub(super) fn save<T: Serialize>(path: &Path, backup: &T) -> io::Result<()> {
    let text = serde_json::to_string_pretty(backup)
        .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
    write_atomically(path, &text)
}

/// Writes `text` to `path` through a file beside it renamed over it, so a reader never sees half
/// of it; with the old file's permissions. A file linked from elsewhere (a dotfiles folder) is
/// written where it is, so the link stays.
pub(super) fn write_atomically(path: &Path, text: &str) -> io::Result<()> {
    let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let dir = path
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "no folder to write in"))?;
    std::fs::create_dir_all(dir)?;
    let mut temp = path.clone().into_os_string();
    temp.push(".arke-new");
    let temp = PathBuf::from(temp);
    let written = write_over(&temp, &path, text);
    if written.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    written
}

/// Writes `text` to `temp`, then renames it over `path`.
fn write_over(temp: &Path, path: &Path, text: &str) -> io::Result<()> {
    let mut file = std::fs::File::create(temp)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    if let Ok(meta) = std::fs::metadata(path) {
        std::fs::set_permissions(temp, meta.permissions())?;
    }
    std::fs::rename(temp, path)
}
