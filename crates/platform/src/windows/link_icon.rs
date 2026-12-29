// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! Where a shortcut's icon (`.lnk`, `.url`) is taken from. The shell reads the one the shortcut
//! names or its target's, wherever that is; one on another computer isn't asked for only because
//! the shortcut is shown, and the ordinary icon of what it points to stands for it. A shortcut's
//! own file is all that is read to tell.

use std::io::Read as _;
use std::path::{Path, PathBuf};

use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, WIN32_FIND_DATAW};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree, IPersistFile, STGM_READ,
};
use windows::Win32::UI::Shell::{
    IShellLinkW, SHGetNameFromIDList, SIGDN_DESKTOPABSOLUTEPARSING, ShellLink,
};
use windows::core::{Interface as _, PCWSTR};

use arke_core::path::JoinName as _;
use arke_core::wide;

use crate::windows::openinfolder::Pidl;
use crate::windows::{is_within_reach, shell_new, text};

/// Where to take an icon from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum LinkIcon {
    /// The shell's for the shortcut.
    Shell,
    /// The one at this index of this file.
    File(PathBuf, i32),
    /// An ordinary folder's.
    Folder,
    /// The one of files of this type (no dot).
    Type(String),
}

/// A shortcut to a shortcut to a shortcut...: how many are followed.
const HOPS: u32 = 4;

/// `SLGP_RAWPATH`: the path as written, its environment variables not expanded.
const RAW_PATH: u32 = 4;

/// A `.url`, a `desktop.ini` and an `autorun.inf` are a few lines; no more of one is read.
const MAX_FILE: u64 = 64 * 1024;

/// Where the icon of the file at `path` is taken from. COM must be initialized on this thread.
pub(crate) fn of(path: &Path) -> LinkIcon {
    follow(path, HOPS)
}

fn follow(path: &Path, hops: u32) -> LinkIcon {
    let is = |ext: &str| {
        path.extension()
            .is_some_and(|e| e.eq_ignore_ascii_case(ext))
    };
    if is("url") {
        return url_icon(path).unwrap_or_else(|| LinkIcon::Type("url".into()));
    }
    if !is("lnk") {
        return LinkIcon::Shell;
    }
    let Some(dir) = path.parent() else {
        return LinkIcon::Shell;
    };
    // One the shell can't read either.
    let Ok(link) = Link::read(path) else {
        return LinkIcon::Shell;
    };
    link.icon_in(dir, |target, folder| {
        if folder {
            if named_elsewhere(target, "desktop.ini") {
                LinkIcon::Folder
            } else {
                LinkIcon::Shell
            }
        } else if let Some(left) = hops.checked_sub(1) {
            follow(target, left)
        } else {
            LinkIcon::Type("lnk".into())
        }
    })
}

/// Whether the file `ini` (`desktop.ini`, `autorun.inf`) of the folder or drive `dir` names an
/// icon for it that is on another computer. The shell isn't asked where the icon is: it looks for
/// the file before it answers. One whose text can't be told counts as naming one.
pub(crate) fn named_elsewhere(dir: &Path, ini: &str) -> bool {
    let Some(bytes) = start_of(&dir.join_name(ini)) else {
        return false;
    };
    let whole = u64::try_from(bytes.len()).is_ok_and(|len| len < MAX_FILE);
    let icons = arke_core::url_shortcut::icons_named(&bytes, &|b| text::decode(b, 0));
    let Some(icons) = icons.filter(|_| whole) else {
        return true;
    };
    icons.iter().any(|icon| {
        let file = shell_new::expand(icon.trim_start_matches(['@', '"', ' ', '\t']));
        !is_within_reach(Path::new(file.trim()), dir)
    })
}

/// The first [`MAX_FILE`] bytes of the file at `path`.
fn start_of(path: &Path) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    let file = std::fs::File::open(path).ok()?;
    file.take(MAX_FILE).read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

/// The icon the Internet shortcut at `path` names, if it is one to read.
fn url_icon(path: &Path) -> Option<LinkIcon> {
    let bytes = start_of(path)?;
    let spec = arke_core::url_shortcut::icon_of(&bytes, &|b| text::decode(b, 0))?;
    let dir = path.parent()?;
    let file = dir.join(shell_new::expand(&spec.file).trim());
    is_within_reach(&file, dir).then_some(LinkIcon::File(file, spec.index))
}

/// What a `.lnk` file says about its icon.
#[derive(Debug, Default)]
struct Link {
    /// The icon it names (environment variables expanded).
    icon: Option<(PathBuf, i32)>,
    /// The file or folder it points to.
    target: Option<PathBuf>,
    /// Whether that was a folder when the shortcut was made.
    folder: bool,
    /// What else it calls that: the path as written (environment variables expanded) and the
    /// shell's name for the item.
    names: Vec<PathBuf>,
    /// Whether it has an item whose name can't be told.
    unnamed: bool,
}

impl Link {
    /// Reads the shortcut at `path`; its target isn't looked for.
    fn read(path: &Path) -> windows::core::Result<Self> {
        // SAFETY: COM is initialized on this thread (the caller's word). ShellLink is built in.
        let link: IShellLinkW =
            unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) }?;
        let file: IPersistFile = link.cast()?;
        let path = wide(path.as_os_str());
        // SAFETY: a plain call on a valid object; path is NUL-terminated and outlives it.
        unsafe { file.Load(PCWSTR(path.as_ptr()), STGM_READ) }?;

        let mut buf = vec![0u16; 32_768];
        let mut index = 0;
        // SAFETY: a plain call on a valid link; buf and index are valid for it.
        let location = unsafe { link.GetIconLocation(&mut buf, &raw mut index) };
        let icon = location.ok().and_then(|()| text_in(&buf)).map(|file| {
            let file = shell_new::expand(file.trim().trim_matches('"'));
            (PathBuf::from(file), index)
        });

        buf.fill(0);
        let mut data = WIN32_FIND_DATAW::default();
        // SAFETY: a plain call on a valid link; buf and data are valid for it.
        let pointed = unsafe { link.GetPath(&mut buf, &raw mut data, 0) };
        let target = pointed.ok().and_then(|()| text_in(&buf)).map(PathBuf::from);
        let folder = match data.dwFileAttributes {
            0 => target.as_ref().is_some_and(|t| t.extension().is_none()),
            attributes => attributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0,
        };

        buf.fill(0);
        // SAFETY: as above; the data isn't asked for.
        let written = unsafe { link.GetPath(&mut buf, std::ptr::null_mut(), RAW_PATH) };
        let written = written.ok().and_then(|()| text_in(&buf));
        let mut names: Vec<PathBuf> = written
            .map(|path| PathBuf::from(shell_new::expand(path.trim())))
            .into_iter()
            .collect();
        let mut unnamed = false;
        // SAFETY: a plain call on a valid link; the list it returns is the caller's.
        if let Ok(item) = unsafe { link.GetIDList() }
            && !item.is_null()
        {
            let name = item_name(&Pidl(item));
            unnamed = name.is_none();
            names.extend(name);
        }
        Ok(Self {
            icon: icon.filter(|(file, _)| !file.as_os_str().is_empty()),
            target,
            folder,
            names,
            unnamed,
        })
    }

    /// Where the icon of this shortcut, which is in the folder `dir`, is taken from. `of_target`
    /// tells it of the target (and whether that is a folder) when its icon is the target's.
    fn icon_in(&self, dir: &Path, of_target: impl FnOnce(&Path, bool) -> LinkIcon) -> LinkIcon {
        // A drive the user connected isn't another computer's name in a file: a shortcut to a
        // program on one keeps the program's icon.
        let reached = |file: &Path| arke_core::path::is_within_reach(file, dir, |_| None);
        // A web address, too, may be a folder of a server, and the shell's name for an item may
        // have a path further in it.
        let whole = |name: &Path| {
            let text = name.to_string_lossy().replace('/', r"\");
            !text.chars().skip(1).collect::<String>().contains(r"\\")
        };
        let target = !self.unnamed
            && self.target.as_deref().is_none_or(reached)
            && (self.names.iter()).all(|name| reached(name) && whole(name));
        match &self.icon {
            Some((file, _)) if !reached(file) => self.plain(),
            Some((file, index)) if !target => LinkIcon::File(file.clone(), *index),
            Some(_) => LinkIcon::Shell,
            None if !target => self.plain(),
            None => (self.target.as_deref())
                .map_or(LinkIcon::Shell, |target| of_target(target, self.folder)),
        }
    }

    /// The ordinary icon for what this shortcut points to, by its name.
    fn plain(&self) -> LinkIcon {
        if self.folder {
            return LinkIcon::Folder;
        }
        let ext = self.target.as_deref().and_then(Path::extension);
        LinkIcon::Type(ext.map_or_else(|| "lnk".into(), |ext| ext.to_string_lossy().into_owned()))
    }
}

/// The text a call wrote in `buf`, up to its NUL; `None` when it is empty.
fn text_in(buf: &[u16]) -> Option<String> {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    (end > 0).then(|| String::from_utf16_lossy(&buf[..end]))
}

/// The shell's name for `item`; `None` when it has none.
fn item_name(item: &Pidl) -> Option<PathBuf> {
    // SAFETY: item is a valid list for as long as it is borrowed.
    let name = unsafe { SHGetNameFromIDList(item.0, SIGDN_DESKTOPABSOLUTEPARSING) }.ok()?;
    // SAFETY: a NUL-terminated string the call allocated.
    let text = unsafe { name.to_string() }.ok();
    // SAFETY: allocated for this caller; not used after this.
    unsafe { CoTaskMemFree(Some(name.0.cast_const().cast())) };
    text.map(PathBuf::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DIR: &str = r"C:\made";

    fn link(icon: Option<&str>, target: &str) -> Link {
        Link {
            icon: icon.map(|file| (PathBuf::from(file), 2)),
            target: Some(PathBuf::from(target)),
            folder: false,
            names: vec![PathBuf::from(target)],
            unnamed: false,
        }
    }

    fn icon_of(link: &Link) -> LinkIcon {
        link.icon_in(Path::new(DIR), |_, _| LinkIcon::Shell)
    }

    #[test]
    fn a_shortcut_to_another_computer_has_the_ordinary_icon() {
        let exe = LinkIcon::Type("exe".into());
        let there = r"\\nas\tools\app.exe";
        assert_eq!(icon_of(&link(None, there)), exe);
        assert_eq!(icon_of(&link(Some(r"\\nas\a.ico"), there)), exe);
        assert_eq!(icon_of(&link(Some("//nas/a.ico"), r"C:\app.exe")), exe);
        // Its own icon is here: the target isn't needed for it.
        let own = LinkIcon::File(PathBuf::from(r"C:\a.ico"), 2);
        assert_eq!(icon_of(&link(Some(r"C:\a.ico"), there)), own);
        let folder = Link {
            folder: true,
            ..link(None, r"\\nas\tools")
        };
        assert_eq!(icon_of(&folder), LinkIcon::Folder);
        // Its other names count as much as the path, and so does an item that has none.
        for name in [
            there,
            "https://nas/tools",
            r"::{21EC2020}\\\nas\tools\app.cpl",
        ] {
            let link = Link {
                names: vec![PathBuf::from(r"C:\app.exe"), PathBuf::from(name)],
                ..link(None, r"C:\app.exe")
            };
            assert_eq!(icon_of(&link), exe, "{name}");
        }
        let unnamed = Link {
            unnamed: true,
            ..link(None, r"C:\app.exe")
        };
        assert_eq!(icon_of(&unnamed), exe);
    }

    #[test]
    fn other_shortcuts_have_the_shells_icon() {
        for (icon, target) in [
            (None, r"C:\app.exe"),
            (Some(r"D:\a.ico"), r"C:\app.exe"),
            (Some("shell32.dll"), r"C:\app.exe"),
            (None, r"Z:\app.exe"),
            (Some(r"Z:\a.ico"), r"Z:\app.exe"),
        ] {
            let link = link(icon, target);
            assert_eq!(icon_of(&link), LinkIcon::Shell, "{icon:?} {target}");
        }
        let app = Link {
            target: None,
            names: vec![PathBuf::from(r"::{4234D49B}\App!App")],
            ..Link::default()
        };
        assert_eq!(icon_of(&app), LinkIcon::Shell);
        // One on the server itself.
        let link = link(None, r"\\nas\tools\app.exe");
        let there = link.icon_in(Path::new(r"\\NAS\public"), |_, _| LinkIcon::Shell);
        assert_eq!(there, LinkIcon::Shell);
    }

    /// Real files, written by the shell itself; the server's name leads nowhere.
    #[test]
    fn shortcuts_are_read_from_their_files() {
        let _com = crate::windows::fileops::Com::init().unwrap();
        let dir = crate::windows::long_tempdir("arke-link-");
        let make = |name: &str, target: &str, icon: Option<&str>| {
            // SAFETY: COM is initialized on this thread. ShellLink is built in.
            let link: IShellLinkW =
                unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) }.unwrap();
            let target = wide(target);
            // SAFETY: a plain call on a valid link; target is NUL-terminated.
            unsafe { link.SetPath(PCWSTR(target.as_ptr())) }.unwrap();
            if let Some(icon) = icon {
                let icon = wide(icon);
                // SAFETY: as above, with icon.
                unsafe { link.SetIconLocation(PCWSTR(icon.as_ptr()), 0) }.unwrap();
            }
            let path = dir.path().join(name);
            let wide_path = wide(path.as_os_str());
            let file: IPersistFile = link.cast().unwrap();
            // SAFETY: a plain call on a valid object; the path is NUL-terminated.
            unsafe { file.Save(PCWSTR(wide_path.as_ptr()), true) }.unwrap();
            path
        };
        let windir = std::env::var("windir").unwrap_or_else(|_| r"C:\Windows".into());
        let notepad = format!(r"{windir}\System32\notepad.exe");
        let plain = make("plain.lnk", &notepad, None);
        assert_eq!(of(&plain), LinkIcon::Shell);
        let there = make("there.lnk", &notepad, Some(r"\\arke.invalid\s\a.ico"));
        assert_eq!(of(&there), LinkIcon::Type("exe".into()));
        // By way of another shortcut, or a folder that names its own icon.
        let to_link = make("to-link.lnk", there.to_str().unwrap(), None);
        assert!(!matches!(of(&to_link), LinkIcon::File(..)), "{to_link:?}");
        let to_folder = |name: &str, icon: &str| {
            let folder = dir.path().join(name);
            std::fs::create_dir(&folder).unwrap();
            let ini = format!("[.ShellClassInfo]\r\nIconResource={icon},0\r\n");
            std::fs::write(folder.join("desktop.ini"), ini).unwrap();
            make(&format!("{name}.lnk"), folder.to_str().unwrap(), None)
        };
        let near = to_folder("near", "own.ico");
        assert_eq!(of(&near), LinkIcon::Shell);
        let far = to_folder("far", r"\\arke.invalid\s\a.ico");
        assert_eq!(of(&far), LinkIcon::Folder);
        for link in [&plain, &there, &to_link, &near, &far] {
            let icon = crate::windows::icons::file_icon(link, 32);
            assert!(icon.is_some(), "{link:?}");
        }
    }

    #[test]
    fn a_folder_or_drive_names_an_icon_elsewhere() {
        let dir = crate::windows::long_tempdir("arke-ini-");
        let named = |bytes: &[u8]| {
            std::fs::write(dir.path().join("autorun.inf"), bytes).unwrap();
            named_elsewhere(dir.path(), "autorun.inf")
        };
        assert!(!named_elsewhere(dir.path(), "desktop.ini"), "there is none");
        for text in [
            "",
            "[autorun]\r\nicon=setup.exe,1\r\nlabel=\\\\nas\r\n",
            "[autorun]\r\nIcon=%SystemRoot%\\system32\\shell32.dll,4\r\n",
        ] {
            assert!(!named(text.as_bytes()), "{text}");
        }
        for icon in [
            r"icon=\\arke.invalid\s\a.ico",
            r"ICON = //arke.invalid/s/a.ico,2",
            "DefaultIcon=\"\\\\arke.invalid\\s\\a.ico\"",
            r"IconFile=@\\arke.invalid\s\a.dll",
        ] {
            let text = format!("[AutoRun]\r\n{icon}\r\n");
            assert!(named(text.as_bytes()), "{icon}");
            let mut utf16 = vec![0xFF, 0xFE];
            utf16.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
            assert!(named(&utf16), "{icon} in UTF-16");
        }
        let long = vec![b'\n'; usize::try_from(MAX_FILE).unwrap() + 1];
        assert!(named(&long), "more than is read");
    }

    #[test]
    fn an_internet_shortcut_names_its_icon() {
        let dir = crate::windows::long_tempdir("arke-url-");
        let write = |name: &str, icon: &str| {
            let path = dir.path().join(name);
            let text = format!("[InternetShortcut]\r\nURL=https://a.example/\r\n{icon}\r\n");
            std::fs::write(&path, text).unwrap();
            path
        };
        let own = write("own.url", "IconFile=own.ico\r\nIconIndex=1");
        let file = dir.path().join("own.ico");
        assert_eq!(of(&own), LinkIcon::File(file, 1));
        for icon in ["", r"IconFile=\\arke.invalid\s\a.ico"] {
            let link = write("other.url", icon);
            assert_eq!(of(&link), LinkIcon::Type("url".into()), "{icon}");
            let shown = crate::windows::icons::file_icon(&link, 32);
            assert_eq!(shown, crate::windows::system_icons::of_type("url", 32));
        }
    }
}
