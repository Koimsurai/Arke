// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! What is in an open folder, reached by its name in it instead of by a path.
//!
//! A path is looked up again each time it is used, and may lead elsewhere by then: someone else who
//! can write to the folder may have moved it and put another folder, or a link, in its place. Work
//! that goes on in a folder for a while (emptying it, extracting into it) therefore keeps it open
//! and asks for what is in it here. No link is followed, neither by [`Folder`] nor by a name in it.
//!
//! As cheap as the same by path: one open for each item, and only its own name to look up. Only
//! where several threads work in one folder they wait for each other here, which they don't by path;
//! see [`Folder::hold`].

use std::ffi::OsStr;
use std::fs::{File, OpenOptions};
use std::io;
use std::os::windows::ffi::OsStrExt as _;
use std::os::windows::fs::OpenOptionsExt as _;
use std::os::windows::io::{AsRawHandle as _, FromRawHandle as _};
use std::path::Path;

use windows::Wdk::Foundation::OBJECT_ATTRIBUTES;
use windows::Wdk::Storage::FileSystem::{
    FILE_CREATE, FILE_DIRECTORY_FILE, FILE_NON_DIRECTORY_FILE, FILE_OPEN,
    FILE_OPEN_FOR_BACKUP_INTENT, FILE_OPEN_IF, FILE_OPEN_REPARSE_POINT, FILE_OVERWRITE_IF,
    FILE_RENAME_INFORMATION, FILE_SYNCHRONOUS_IO_NONALERT, FileRenameInformation,
    NTCREATEFILE_CREATE_DISPOSITION, NTCREATEFILE_CREATE_OPTIONS, NtCreateFile,
    NtSetInformationFile,
};
use windows::Win32::Foundation::{
    ERROR_DIRECTORY, ERROR_FILENAME_EXCED_RANGE, ERROR_INVALID_FUNCTION, ERROR_INVALID_PARAMETER,
    ERROR_NOT_SUPPORTED, HANDLE, NTSTATUS, OBJ_CASE_INSENSITIVE, OBJ_DONT_REPARSE,
    OBJECT_ATTRIBUTE_FLAGS, RtlNtStatusToDosError, STATUS_INVALID_PARAMETER, STATUS_NAME_TOO_LONG,
    UNICODE_STRING, WIN32_ERROR,
};
use windows::Win32::Storage::FileSystem::{
    DELETE, FILE_ACCESS_RIGHTS, FILE_ATTRIBUTE_NORMAL, FILE_BASIC_INFO,
    FILE_DISPOSITION_FLAG_DELETE, FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE,
    FILE_DISPOSITION_FLAG_POSIX_SEMANTICS, FILE_DISPOSITION_INFO, FILE_DISPOSITION_INFO_EX,
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_GENERIC_READ,
    FILE_GENERIC_WRITE, FILE_INFO_BY_HANDLE_CLASS, FILE_LIST_DIRECTORY, FILE_NAME_NORMALIZED,
    FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_MODE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    FILE_WRITE_ATTRIBUTES, FileBasicInfo, FileDispositionInfo, FileDispositionInfoEx,
    GETFINALPATHNAMEBYHANDLE_FLAGS, GetFinalPathNameByHandleW, SYNCHRONIZE,
    SetFileInformationByHandle, VOLUME_NAME_NT,
};
use windows::Win32::System::IO::IO_STATUS_BLOCK;
use windows::core::PWSTR;

/// A folder that is open. Others may still do with it what they like, also move it: what is done
/// through this is done in the folder it was when it was opened, wherever that is.
#[derive(Debug)]
pub struct Folder {
    file: File,
    held: Option<Held>,
}

/// Where a folder is, which it can't leave until this is dropped ([`Folder::hold`]).
#[derive(Debug)]
struct Held {
    /// `\Device\HarddiskVolume3\...`, without a link in it.
    place: Vec<u16>,
    _open: File,
}

impl Folder {
    /// Opens the folder at `path`, wherever its links lead.
    pub fn open(path: &Path) -> io::Result<Self> {
        Self::plain(
            OpenOptions::new()
                .access_mode((FILE_READ_ATTRIBUTES | SYNCHRONIZE).0)
                .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
                .open(path)?,
        )
    }

    /// Opens the folder at `path` to list it ([`Self::list`]). An error when it is a link itself.
    pub fn open_listed(path: &Path) -> io::Result<Self> {
        Self::plain(
            OpenOptions::new()
                .access_mode((FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES | SYNCHRONIZE).0)
                .custom_flags((FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT).0)
                .open(path)?,
        )
    }

    /// The folder `name` in it, to list it. An error when it is a link.
    pub fn listed(&self, name: &OsStr) -> io::Result<Self> {
        let access = FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES;
        Self::plain(self.reach(name, access, FILE_OPEN, FILE_DIRECTORY_FILE)?)
    }

    /// The folder `name` in it. An error when it is a link.
    pub fn folder(&self, name: &OsStr) -> io::Result<Self> {
        Self::plain(self.reach(name, FILE_READ_ATTRIBUTES, FILE_OPEN, FILE_DIRECTORY_FILE)?)
    }

    /// The folder `name` in it, made if there is none. An error when it is a link.
    pub fn make_folder(&self, name: &OsStr) -> io::Result<Self> {
        Self::plain(self.reach(
            name,
            FILE_READ_ATTRIBUTES,
            FILE_OPEN_IF,
            FILE_DIRECTORY_FILE,
        )?)
    }

    /// `file` as a folder, unless it is a link or a file.
    fn plain(file: File) -> io::Result<Self> {
        if file.metadata()?.is_dir() {
            Ok(Self { file, held: None })
        } else {
            Err(win32(ERROR_DIRECTORY))
        }
    }

    /// Keeps the folder where it is until this is dropped, for many threads to delete what is in
    /// it: Windows looks up one name at a time in an open folder, but by a path as many as are
    /// asked for. Neither this folder nor one above can be moved meanwhile, and a path is refused
    /// once there is a link in it, so it leads here as surely. Where that can't be had (someone is
    /// just moving the folder, an older Windows, a server), all is done as without, only slower.
    pub fn hold(&mut self) {
        self.held = self.try_hold();
    }

    fn try_hold(&self) -> Option<Held> {
        let place = place_of(&self.file)?;
        // A server may let others move it all the same.
        if String::from_utf16_lossy(&place).starts_with(r"\Device\Mup\") {
            return None;
        }
        let open = open_at(
            None,
            &place,
            OBJ_CASE_INSENSITIVE | OBJ_DONT_REPARSE,
            // Without the right to list, how it is shared would not count.
            FILE_LIST_DIRECTORY,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            FILE_OPEN,
            FILE_DIRECTORY_FILE,
        )
        .ok()?;
        // What is there can't leave any more. It is this folder if this one is there now.
        (place_of(&self.file)? == place).then_some(Held { place, _open: open })
    }

    /// The folder's own metadata.
    pub fn metadata(&self) -> io::Result<std::fs::Metadata> {
        self.file.metadata()
    }

    /// Lists the folder, once, if it was opened for that. `dir` is its path, for the log. `None`
    /// where that doesn't work, and it has to be listed by its path. Background threads only.
    pub fn list(&self, dir: &Path) -> Option<crate::fs::DirIter> {
        crate::fs::debug_assert_not_ui_thread("list", dir);
        crate::winfs::list_open(&self.file, dir)
    }

    /// Makes the file `name` in it and opens it for writing. An error when something by that name
    /// is there ([`io::ErrorKind::AlreadyExists`]).
    pub fn create_file(&self, name: &OsStr) -> io::Result<File> {
        self.reach(
            name,
            FILE_GENERIC_WRITE,
            FILE_CREATE,
            FILE_NON_DIRECTORY_FILE,
        )
    }

    /// Opens the file `name` in it for reading.
    pub fn open_file(&self, name: &OsStr) -> io::Result<File> {
        self.reach(name, FILE_GENERIC_READ, FILE_OPEN, FILE_NON_DIRECTORY_FILE)
    }

    /// Opens the stream `stream` of the file `name` in it for writing, empty.
    pub fn create_stream(&self, name: &OsStr, stream: &str) -> io::Result<File> {
        let mut name = name.to_owned();
        name.push(":");
        name.push(stream);
        self.reach(
            &name,
            FILE_GENERIC_WRITE,
            FILE_OVERWRITE_IF,
            FILE_NON_DIRECTORY_FILE,
        )
    }

    /// Deletes the file or the link to a file `name` in it, also when it is read-only
    /// (`readonly`, as it was listed).
    pub fn remove_file(&self, name: &OsStr, readonly: bool) -> io::Result<()> {
        self.remove(name, readonly, FILE_NON_DIRECTORY_FILE)
    }

    /// Deletes the empty folder or the link to a folder `name` in it, as [`Self::remove_file`]
    /// does.
    pub fn remove_folder(&self, name: &OsStr, readonly: bool) -> io::Result<()> {
        self.remove(name, readonly, FILE_DIRECTORY_FILE)
    }

    fn remove(
        &self,
        name: &OsStr,
        readonly: bool,
        kind: NTCREATEFILE_CREATE_OPTIONS,
    ) -> io::Result<()> {
        let mut file = self.reach_to_delete(name, DELETE, kind)?;
        let mut flags = FILE_DISPOSITION_FLAG_DELETE.0 | FILE_DISPOSITION_FLAG_POSIX_SEMANTICS.0;
        if readonly {
            flags |= FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE.0;
        }
        let mut info = FILE_DISPOSITION_INFO_EX::default();
        info.Flags.0 = flags;
        match set(&file, FileDispositionInfoEx, &info) {
            // Older Windows, and drives and servers that don't know this way.
            Err(e) if unknown(&e) => {}
            done => return done,
        }
        if readonly {
            let writable = FILE_BASIC_INFO {
                FileAttributes: FILE_ATTRIBUTE_NORMAL.0,
                ..FILE_BASIC_INFO::default()
            };
            file = self.reach_to_delete(name, DELETE | FILE_WRITE_ATTRIBUTES, kind)?;
            set(&file, FileBasicInfo, &writable)?;
        }
        set(
            &file,
            FileDispositionInfo,
            &FILE_DISPOSITION_INFO { DeleteFile: true },
        )
    }

    /// Moves the file `name` of this folder into the folder `to` on the same drive, under the name
    /// `new`. An error when something by that name is there.
    pub fn move_file(&self, name: &OsStr, to: &Self, new: &OsStr) -> io::Result<()> {
        let file = self.reach(name, DELETE, FILE_OPEN, FILE_NON_DIRECTORY_FILE)?;
        let new = units(new)?;
        let start = std::mem::offset_of!(FILE_RENAME_INFORMATION, FileName);
        let bytes = start + new.len() * 2;
        let room = bytes.max(size_of::<FILE_RENAME_INFORMATION>());
        // `u64`s, which are aligned as the structure has to be.
        let mut buf = vec![0u64; room.div_ceil(8)];
        let info = buf.as_mut_ptr().cast::<FILE_RENAME_INFORMATION>();
        // SAFETY: `buf` is as large as the structure, aligned for it and zeroed, which is a valid
        // one (nothing there is replaced).
        unsafe {
            (*info).RootDirectory = HANDLE(to.file.as_raw_handle());
        }
        // SAFETY: as above.
        unsafe {
            (*info).FileNameLength = (new.len() * 2) as u32;
        }
        // SAFETY: as above; only the address of the name in it.
        let at = unsafe { &raw mut (*info).FileName };
        // SAFETY: `buf` has room for the whole name from there on.
        unsafe { std::ptr::copy_nonoverlapping(new.as_ptr(), at.cast::<u16>(), new.len()) };
        let mut status = IO_STATUS_BLOCK::default();
        // SAFETY: both folders and the file are open; `buf` holds the structure with its name, of
        // the length passed.
        let moved = unsafe {
            NtSetInformationFile(
                HANDLE(file.as_raw_handle()),
                &raw mut status,
                buf.as_ptr().cast(),
                room as u32,
                FileRenameInformation,
            )
        };
        done(moved)
    }

    /// Opens `name` in it, itself if it is a link, as the options say.
    fn reach(
        &self,
        name: &OsStr,
        access: FILE_ACCESS_RIGHTS,
        disposition: NTCREATEFILE_CREATE_DISPOSITION,
        kind: NTCREATEFILE_CREATE_OPTIONS,
    ) -> io::Result<File> {
        let name = units(name)?;
        let open = |attributes| {
            let within = Some(&self.file);
            open_at(within, &name, attributes, access, ANYONE, disposition, kind)
        };
        // Links are refused on the way too. There are none in one name, but this folder can have
        // become one since it was opened.
        match open(OBJ_CASE_INSENSITIVE | OBJ_DONT_REPARSE) {
            // A Windows 10 from before that could be asked for.
            Err(STATUS_INVALID_PARAMETER) => open(OBJ_CASE_INSENSITIVE),
            opened => opened,
        }
        .map_err(error)
    }

    /// Opens `name` in it to delete it: by the folder's place while that is held, and otherwise, or
    /// when that fails, as [`Self::reach`] does.
    fn reach_to_delete(
        &self,
        name: &OsStr,
        access: FILE_ACCESS_RIGHTS,
        kind: NTCREATEFILE_CREATE_OPTIONS,
    ) -> io::Result<File> {
        if let Some(held) = &self.held {
            let name = units(name)?;
            let path = [held.place.as_slice(), &[u16::from(b'\\')], &name].concat();
            let strict = OBJ_CASE_INSENSITIVE | OBJ_DONT_REPARSE;
            if let Ok(file) = open_at(None, &path, strict, access, ANYONE, FILE_OPEN, kind) {
                return Ok(file);
            }
        }
        self.reach(name, access, FILE_OPEN, kind)
    }
}

/// Others may read, write and delete what is opened so.
const ANYONE: FILE_SHARE_MODE =
    FILE_SHARE_MODE(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0 | FILE_SHARE_DELETE.0);

/// Opens `name`, itself if it is a link: in the folder `within`, or a whole path as [`place_of`]
/// gives one.
fn open_at(
    within: Option<&File>,
    name: &[u16],
    attributes: OBJECT_ATTRIBUTE_FLAGS,
    access: FILE_ACCESS_RIGHTS,
    share: FILE_SHARE_MODE,
    disposition: NTCREATEFILE_CREATE_DISPOSITION,
    kind: NTCREATEFILE_CREATE_OPTIONS,
) -> Result<File, NTSTATUS> {
    let Ok(bytes) = u16::try_from(name.len() * 2) else {
        return Err(STATUS_NAME_TOO_LONG);
    };
    let name = UNICODE_STRING {
        Length: bytes,
        MaximumLength: bytes,
        // Only read.
        Buffer: PWSTR(name.as_ptr().cast_mut()),
    };
    let object = OBJECT_ATTRIBUTES {
        Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
        RootDirectory: within.map_or_else(HANDLE::default, |it| HANDLE(it.as_raw_handle())),
        ObjectName: &raw const name,
        Attributes: attributes,
        ..OBJECT_ATTRIBUTES::default()
    };
    let mut handle = HANDLE::default();
    let mut status = IO_STATUS_BLOCK::default();
    // SAFETY: the folder is open, and `object` with the name it points to and both out pointers
    // are valid for the call.
    let created = unsafe {
        NtCreateFile(
            &raw mut handle,
            access | SYNCHRONIZE,
            &raw const object,
            &raw mut status,
            None,
            FILE_ATTRIBUTE_NORMAL,
            share,
            disposition,
            kind | FILE_OPEN_REPARSE_POINT
                | FILE_OPEN_FOR_BACKUP_INTENT
                | FILE_SYNCHRONOUS_IO_NONALERT,
            None,
            0,
        )
    };
    if created.is_err() {
        return Err(created);
    }
    // SAFETY: the handle was just opened, and nothing else has it.
    Ok(unsafe { File::from_raw_handle(handle.0) })
}

/// Where the open `file` is now, as the system names it.
fn place_of(file: &File) -> Option<Vec<u16>> {
    let form = GETFINALPATHNAMEBYHANDLE_FLAGS(FILE_NAME_NORMALIZED.0 | VOLUME_NAME_NT.0);
    let mut buf = vec![0u16; 512];
    loop {
        // SAFETY: the file is open, and `buf` is writable for the length the wrapper passes.
        let len = unsafe {
            GetFinalPathNameByHandleW(HANDLE(file.as_raw_handle()), &mut buf, form) as usize
        };
        match len {
            0 => return None,
            len if len < buf.len() => {
                buf.truncate(len);
                return Some(buf);
            }
            // The size it needs.
            len => buf.resize(len, 0),
        }
    }
}

/// `name` in UTF-16. An error when it is no name of one item: with a separator in it, it would lead
/// further down.
fn units(name: &OsStr) -> io::Result<Vec<u16>> {
    let units: Vec<u16> = name.encode_wide().collect();
    let separator = |unit: &u16| [u16::from(b'\\'), u16::from(b'/'), 0].contains(unit);
    if units.is_empty() || units.iter().any(separator) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    // The length has to fit a `UNICODE_STRING`.
    if units.len() * 2 > usize::from(u16::MAX) {
        return Err(win32(ERROR_FILENAME_EXCED_RANGE));
    }
    Ok(units)
}

/// Sets `info` on the open `file`.
fn set<T>(file: &File, class: FILE_INFO_BY_HANDLE_CLASS, info: &T) -> io::Result<()> {
    // SAFETY: the file is open, and `info` is valid for its size, which is passed.
    unsafe {
        SetFileInformationByHandle(
            HANDLE(file.as_raw_handle()),
            class,
            std::ptr::from_ref(info).cast(),
            size_of::<T>() as u32,
        )
    }
    // The plain system code, whose kind std knows.
    .map_err(|_error| io::Error::last_os_error())
}

/// Whether `error` says that what was asked isn't known here.
fn unknown(error: &io::Error) -> bool {
    [
        ERROR_INVALID_PARAMETER,
        ERROR_NOT_SUPPORTED,
        ERROR_INVALID_FUNCTION,
    ]
    .iter()
    .any(|code| error.raw_os_error() == Some(code.0.cast_signed()))
}

fn done(status: NTSTATUS) -> io::Result<()> {
    if status.is_ok() {
        Ok(())
    } else {
        Err(error(status))
    }
}

/// The error with the system code that stands for `status`.
fn error(status: NTSTATUS) -> io::Error {
    // SAFETY: only looks the number up.
    win32(WIN32_ERROR(unsafe { RtlNtStatusToDosError(status) }))
}

fn win32(code: WIN32_ERROR) -> io::Error {
    io::Error::from_raw_os_error(code.0.cast_signed())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::io::{Read as _, Write as _};

    fn name(name: &str) -> &OsStr {
        OsStr::new(name)
    }

    /// A folder that is held stays where it is, with those above it, while what is in it goes.
    #[test]
    fn a_held_folder_cant_be_moved() {
        let dir = tempfile::tempdir().unwrap();
        let (above, x) = (dir.path().join("above"), dir.path().join("x"));
        let (at, moved) = (above.join("at"), above.join("moved"));
        fs::create_dir_all(&at).unwrap();
        for file in ["a.txt", "b.txt", "c.txt"] {
            fs::write(at.join(file), b"x").unwrap();
        }
        let mut permissions = fs::metadata(at.join("b.txt")).unwrap().permissions();
        permissions.set_readonly(true);
        fs::set_permissions(at.join("b.txt"), permissions).unwrap();

        // Moved before it was held: it is held where it is by then.
        let mut folder = Folder::open_listed(&at).unwrap();
        fs::rename(&at, &moved).unwrap();
        fs::create_dir(&at).unwrap();
        fs::write(at.join("a.txt"), b"other").unwrap();
        folder.hold();
        assert!(folder.held.is_some());
        assert!(fs::rename(&moved, &x).is_err());
        assert!(fs::rename(&above, &x).is_err());
        folder.remove_file(name("a.txt"), false).unwrap();
        folder.remove_file(name("b.txt"), true).unwrap();
        let gone = folder.remove_file(name("a.txt"), false).unwrap_err();
        assert_eq!(gone.kind(), io::ErrorKind::NotFound);
        assert_eq!(fs::read_dir(&moved).unwrap().count(), 1);
        assert_eq!(fs::read(at.join("a.txt")).unwrap(), b"other");
        drop(folder);
        fs::rename(&moved, &x).unwrap();
    }

    /// One that can't be held, since someone may be moving it, is emptied all the same.
    #[test]
    fn a_folder_that_cant_be_held_is_reached_as_before() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), b"x").unwrap();
        let _moving = OpenOptions::new()
            .access_mode(DELETE.0)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
            .open(dir.path())
            .unwrap();
        let mut folder = Folder::open_listed(dir.path()).unwrap();
        folder.hold();
        assert!(folder.held.is_none());
        folder.remove_file(name("a.txt"), false).unwrap();
        assert!(!dir.path().join("a.txt").exists());
    }

    /// Everything goes on in the folder that was opened, wherever it is by now and whatever is at
    /// its path.
    #[test]
    fn work_stays_in_the_folder_that_was_opened() {
        let dir = tempfile::tempdir().unwrap();
        let (at, away) = (dir.path().join("at"), dir.path().join("away"));
        fs::create_dir(&at).unwrap();
        fs::write(at.join("old.txt"), b"old").unwrap();
        let folder = Folder::open_listed(&at).unwrap();
        fs::rename(&at, &away).unwrap();
        fs::create_dir(&at).unwrap();
        fs::write(at.join("old.txt"), b"other").unwrap();

        let mut file = folder.create_file(name("new.txt")).unwrap();
        file.write_all(b"new").unwrap();
        drop(file);
        let mut read = String::new();
        let mut old = folder.open_file(name("old.txt")).unwrap();
        old.read_to_string(&mut read).unwrap();
        assert_eq!(read, "old");
        drop(old);
        let sub = folder.make_folder(name("sub")).unwrap();
        folder
            .move_file(name("old.txt"), &sub, name("moved.txt"))
            .unwrap();
        assert_eq!(fs::read(away.join(r"sub\moved.txt")).unwrap(), b"old");
        assert_eq!(fs::read(away.join("new.txt")).unwrap(), b"new");
        let listed = folder.list(&at).unwrap().map(|entry| entry.unwrap().name);
        let mut listed: Vec<String> = listed.map(|name| name.to_string()).collect();
        listed.sort();
        assert_eq!(listed, ["new.txt", "sub"]);
        assert_eq!(fs::read_dir(&at).unwrap().count(), 1);
        assert_eq!(fs::read(at.join("old.txt")).unwrap(), b"other");
    }

    #[test]
    fn nothing_there_is_replaced_and_no_path_is_taken_for_a_name() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), b"a").unwrap();
        fs::write(dir.path().join("b.txt"), b"b").unwrap();
        let folder = Folder::open(dir.path()).unwrap();
        let taken = |result: io::Result<()>| {
            assert_eq!(result.unwrap_err().kind(), io::ErrorKind::AlreadyExists);
        };
        taken(folder.create_file(name("A.TXT")).map(drop));
        taken(folder.move_file(name("b.txt"), &folder, name("a.txt")));
        assert_eq!(fs::read(dir.path().join("a.txt")).unwrap(), b"a");
        for bad in ["", r"x\y.txt", "x/y.txt", r"..\y.txt"] {
            let error = folder.create_file(name(bad)).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidInput, "{bad:?}");
        }
        let missing = folder.remove_file(name("none"), false).unwrap_err();
        assert_eq!(missing.kind(), io::ErrorKind::NotFound);
        assert!(folder.folder(name("a.txt")).is_err(), "a file");
        assert!(folder.make_folder(name("a.txt")).is_err(), "a file");
    }

    #[test]
    fn files_go_also_when_they_are_read_only_or_open_elsewhere() {
        let dir = tempfile::tempdir().unwrap();
        let folder = Folder::open(dir.path()).unwrap();
        let path = dir.path().join("a.txt");
        fs::write(&path, b"a").unwrap();
        let mut permissions = fs::metadata(&path).unwrap().permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&path, permissions).unwrap();
        folder.remove_file(name("a.txt"), true).unwrap();
        assert!(!path.exists());

        fs::write(&path, b"a").unwrap();
        let reading = File::open(&path).unwrap();
        folder.remove_file(name("a.txt"), false).unwrap();
        drop(reading);
        assert!(!path.exists());
        // One nobody may delete meanwhile stays, and says so.
        fs::write(&path, b"a").unwrap();
        let alone = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ.0)
            .open(&path)
            .unwrap();
        let error = folder.remove_file(name("a.txt"), false).unwrap_err();
        assert_eq!(error.raw_os_error(), Some(32), "in use");
        drop(alone);
        assert!(path.exists());
    }

    /// A link is never gone through, not even one the open folder itself was made into.
    #[test]
    fn links_are_not_followed() {
        let dir = tempfile::tempdir().unwrap();
        let (top, kept) = (dir.path().join("top"), dir.path().join("kept"));
        fs::create_dir_all(top.join("inner")).unwrap();
        fs::create_dir(&kept).unwrap();
        fs::write(kept.join("a.txt"), b"a").unwrap();
        let junction = |at: &Path| {
            let made = std::process::Command::new("cmd")
                .args(["/c", "mklink", "/J"])
                .arg(at)
                .arg(&kept)
                .output()
                .unwrap();
            assert!(made.status.success());
        };
        junction(&top.join("link"));
        let folder = Folder::open_listed(&top).unwrap();
        assert!(folder.listed(name("link")).is_err());
        assert!(folder.folder(name("link")).is_err());
        assert!(folder.make_folder(name("link")).is_err());
        assert!(Folder::open_listed(&top.join("link")).is_err());
        assert!(
            Folder::open(&top.join("link")).is_ok(),
            "the one given may be"
        );
        assert!(folder.listed(name("inner")).is_ok());
        assert_eq!(fs::read(kept.join("a.txt")).unwrap(), b"a");
    }
}
