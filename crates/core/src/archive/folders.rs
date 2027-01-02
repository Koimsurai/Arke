// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! The folders an extraction writes into. On Windows they stay open while files go into them, and
//! each file is made in the open folder ([`Folder`]): in a destination others can write to as well,
//! one that is replaced meanwhile, by a link say, gets nothing. It also saves looking for the folder
//! once for each file. Elsewhere everything goes by its path.

#[cfg(windows)]
use std::collections::HashSet;
use std::fs::{self, File};
use std::io;
use std::path::Path;
#[cfg(windows)]
use std::path::PathBuf;
#[cfg(windows)]
use std::sync::Arc;

#[cfg(windows)]
use parking_lot::Mutex;

#[cfg(windows)]
use crate::at::Folder;

/// The folders of one extraction, shared by its threads.
#[derive(Default)]
pub(super) struct Folders {
    /// The folders the extraction was given: links there are the user's, those below aren't gone
    /// through.
    #[cfg(windows)]
    given: HashSet<PathBuf>,
    /// The ones used last, at most as many as there are threads.
    #[cfg(windows)]
    open: Mutex<Vec<(PathBuf, Arc<Folder>)>>,
}

impl Folders {
    /// Everything goes into these folders, each made when it is needed. What goes elsewhere has
    /// the folder it is in for its own.
    pub(super) fn of<'a>(given: impl IntoIterator<Item = &'a Path>) -> Self {
        #[cfg(windows)]
        {
            Self {
                given: given.into_iter().map(Path::to_path_buf).collect(),
                open: Mutex::default(),
            }
        }
        #[cfg(not(windows))]
        {
            drop(given);
            Self::default()
        }
    }

    /// Makes the folder `path` with those above it, unless they are there.
    #[cfg_attr(
        not(windows),
        expect(clippy::unused_self, reason = "only Windows keeps folders open")
    )]
    pub(super) fn make(&self, path: &Path) -> io::Result<()> {
        #[cfg(windows)]
        {
            self.folder(path).map(drop)
        }
        #[cfg(not(windows))]
        {
            fs::create_dir_all(path)
        }
    }

    /// Where the file `path` goes; makes the folder it is in.
    pub(super) fn spot<'p>(&self, path: &'p Path) -> io::Result<Spot<'p>> {
        #[cfg(windows)]
        {
            let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
                return Err(io::ErrorKind::InvalidInput.into());
            };
            Ok(Spot {
                folder: self.folder(parent)?,
                name,
            })
        }
        #[cfg(not(windows))]
        {
            if let Some(parent) = path.parent() {
                self.make(parent)?;
            }
            Ok(Spot { path })
        }
    }
}

#[cfg(windows)]
impl Folders {
    /// The folder `path`, open; made when it isn't there.
    pub(super) fn folder(&self, path: &Path) -> io::Result<Arc<Folder>> {
        if let Some(folder) = self.known(path) {
            return Ok(folder);
        }
        let below_given = || path.ancestors().skip(1).any(|up| self.given.contains(up));
        let folder = match (path.parent(), path.file_name()) {
            (Some(parent), Some(name)) if !self.given.contains(path) && below_given() => {
                self.folder(parent)?.make_folder(name)?
            }
            _ => {
                fs::create_dir_all(path)?;
                Folder::open(path)?
            }
        };
        let folder = Arc::new(folder);
        let mut open = self.open.lock();
        if open.len() >= super::zip_parallel::MAX_WORKERS {
            // The one given stays, which would be looked for by its path again.
            let other = open.iter().position(|(at, _)| !self.given.contains(at));
            open.remove(other.unwrap_or(0));
        }
        open.push((path.to_path_buf(), Arc::clone(&folder)));
        drop(open);
        Ok(folder)
    }

    /// The folder `path` if it is one of those kept open.
    fn known(&self, path: &Path) -> Option<Arc<Folder>> {
        let mut open = self.open.lock();
        // The one used last is at the end, and mostly the one asked for.
        let at = open.iter().rposition(|(at, _)| at == path)?;
        open[at..].rotate_left(1);
        open.last().map(|(_, folder)| Arc::clone(folder))
    }

    /// The folders of `at`, which is open.
    pub(super) fn inside(at: &Path, folder: Arc<Folder>) -> Self {
        // Found there each time, so it is never looked for by its path.
        Self {
            given: HashSet::new(),
            open: Mutex::new(vec![(at.to_path_buf(), folder)]),
        }
    }

    /// The file `path` below the folder these are [`inside`](Self::inside) of. Makes nothing.
    pub(super) fn existing<'p>(&self, path: &'p Path) -> io::Result<Spot<'p>> {
        let top = self.open.lock().first().cloned();
        let (at, mut folder) = top.ok_or(io::ErrorKind::NotFound)?;
        let below = path
            .strip_prefix(&at)
            .map_err(|_outside| io::ErrorKind::InvalidInput)?;
        let (Some(parent), Some(name)) = (below.parent(), below.file_name()) else {
            return Err(io::ErrorKind::InvalidInput.into());
        };
        for part in parent {
            folder = Arc::new(folder.folder(part)?);
        }
        Ok(Spot { folder, name })
    }
}

/// The place of one file.
pub(super) struct Spot<'p> {
    #[cfg(windows)]
    folder: Arc<Folder>,
    #[cfg(windows)]
    name: &'p std::ffi::OsStr,
    #[cfg(not(windows))]
    path: &'p Path,
}

#[cfg(windows)]
impl Spot<'_> {
    /// Makes the file and opens it for writing. An error when something is there: a file of the
    /// user's is never overwritten.
    pub(super) fn create(&self) -> io::Result<File> {
        self.folder.create_file(self.name)
    }

    /// Opens the file that is there for reading.
    pub(super) fn open(&self) -> io::Result<File> {
        self.folder.open_file(self.name)
    }

    /// Opens the stream `stream` of the file for writing.
    pub(super) fn stream(&self, stream: &str) -> io::Result<File> {
        self.folder.create_stream(self.name, stream)
    }

    /// Deletes the file, which was made here.
    pub(super) fn remove(&self) {
        let _ = self.folder.remove_file(self.name, false);
    }

    /// Moves the file `from` here, or copies it where it can't be moved. An error when something
    /// is here.
    pub(super) fn take(&self, from: &Self) -> io::Result<()> {
        let moved = from.folder.move_file(from.name, &self.folder, self.name);
        match moved {
            Err(e) if e.kind() != io::ErrorKind::AlreadyExists => {
                let mut source = from.open()?;
                let mut file = self.create()?;
                let copied = io::copy(&mut source, &mut file).and_then(|_| {
                    let modified = source.metadata()?.modified()?;
                    file.set_modified(modified)
                });
                drop(file);
                if copied.is_err() {
                    self.remove();
                }
                copied
            }
            done => done,
        }
    }
}

#[cfg(not(windows))]
impl Spot<'_> {
    /// Makes the file and opens it for writing. An error when something is there: a file of the
    /// user's is never overwritten.
    pub(super) fn create(&self) -> io::Result<File> {
        // create_new: atomic create-if-absent.
        File::options().write(true).create_new(true).open(self.path)
    }

    /// Opens the file that is there for reading.
    pub(super) fn open(&self) -> io::Result<File> {
        File::open(self.path)
    }

    /// Opens the stream `stream` of the file for writing, which only Windows has.
    #[expect(clippy::unused_self, reason = "Windows needs it")]
    pub(super) fn stream(&self, _stream: &str) -> io::Result<File> {
        Err(io::ErrorKind::Unsupported.into())
    }

    /// Deletes the file, which was made here.
    pub(super) fn remove(&self) {
        let _ = fs::remove_file(self.path);
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::io::Write as _;

    fn junction(at: &Path, to: &Path) {
        let made = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(at)
            .arg(to)
            .output()
            .unwrap();
        assert!(made.status.success());
    }

    /// A folder replaced by a link while files go into it gets no more of them, and nor does what
    /// the link leads to.
    #[test]
    fn a_link_in_the_place_of_a_folder_gets_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let (given, other) = (dir.path().join("given"), dir.path().join("other"));
        fs::create_dir(&other).unwrap();
        // The folder given may be a link.
        fs::create_dir(dir.path().join("real")).unwrap();
        junction(&given, &dir.path().join("real"));
        let folders = Folders::of([given.as_path()]);
        let write = |rel: &str| {
            let path = given.join(rel);
            let spot = folders.spot(&path)?;
            spot.create()?.write_all(b"x")
        };
        write(r"a\1.txt").unwrap();
        fs::rename(given.join("a"), given.join("moved")).unwrap();
        junction(&given.join("a"), &other);
        // Into the folder that was made, wherever it is.
        write(r"a\2.txt").unwrap();
        assert!(given.join(r"moved\2.txt").exists());
        write(r"a\b\3.txt").unwrap();
        assert!(given.join(r"moved\b\3.txt").exists());
        // One not open yet is found to be a link.
        junction(&given.join("link"), &other);
        assert!(write(r"link\4.txt").is_err());
        assert!(write(r"link\b\4.txt").is_err());
        assert!(folders.make(&given.join(r"link\c")).is_err());
        assert_eq!(fs::read_dir(&other).unwrap().count(), 0);
        let again = write(r"a\1.txt").unwrap_err();
        assert_eq!(again.kind(), io::ErrorKind::AlreadyExists);
    }

    #[test]
    fn files_are_taken_only_from_the_folder_that_is_open() {
        let dir = tempfile::tempdir().unwrap();
        let (from, to) = (dir.path().join("from"), dir.path().join("to"));
        fs::create_dir_all(from.join("sub")).unwrap();
        fs::write(from.join(r"sub\a.txt"), b"a").unwrap();
        let staged = Folders::inside(&from, Arc::new(Folder::open(&from).unwrap()));
        fs::rename(&from, dir.path().join("moved")).unwrap();
        fs::create_dir_all(from.join("sub")).unwrap();
        fs::write(from.join(r"sub\a.txt"), b"other").unwrap();
        let folders = Folders::of([to.as_path()]);
        let (source, target) = (from.join(r"sub\a.txt"), to.join(r"x\a.txt"));
        let spot = folders.spot(&target).unwrap();
        spot.take(&staged.existing(&source).unwrap()).unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"a");
        assert!(staged.existing(&source).unwrap().open().is_err(), "moved");
        assert!(staged.existing(&target).is_err(), "elsewhere");
    }
}
