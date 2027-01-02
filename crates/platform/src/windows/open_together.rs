// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! Several files opened by one call (#747): the Shell's default verb on all of them at once, as
//! File Explorer does for Enter on a selection. A player then gets the files as one playlist in
//! one window, and a program registered as single-instance gets them in the one it has, instead
//! of one window per file. The verb's own registration (`MultiSelectModel`: Player, Document or
//! Single) decides how they reach the program: Windows runs a `Single` verb once per file itself.
//!
//! The files may be in different folders, as search results are (#1979): the menu is the context
//! menu's for them (`menu::items_menu`), and the one verb still gets all of them. Files of one
//! folder are asked of that folder, as before.
//!
//! A verb takes a number of files at once, 15 unless its program says otherwise, and isn't in the
//! menu of more. File Explorer opens none of them then; here they go in a few calls.
//!
//! Asked with `CMF_DEFAULTONLY`, which keeps Windows from loading the context-menu extensions
//! it would otherwise ask for their items: only the file type's own verbs are read, as when
//! `ShellExecuteEx` opens one file.

use std::path::PathBuf;

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
};
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    CMF_DEFAULTONLY, CMINVOKECOMMANDINFOEX, IContextMenu, ILFree, SHParseDisplayName,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreatePopupMenu, DestroyMenu, GET_MENU_DEFAULT_ITEM_FLAGS, GetMenuDefaultItem, HMENU,
    SW_SHOWNORMAL,
};
use windows::core::{PCSTR, PCWSTR};

use crate::error::PlatformError;
use crate::types::WindowRef;

/// Not exported by the `windows` crate (see `menu.rs`).
const CMIC_MASK_UNICODE: u32 = 0x0000_4000;
use arke_core::wide;

/// Absolute PIDLs, freed on drop.
struct Pidls(Vec<*mut ITEMIDLIST>);

impl Drop for Pidls {
    fn drop(&mut self) {
        for &pidl in &self.0 {
            // SAFETY: each pidl was allocated by SHParseDisplayName and is freed once, here.
            unsafe { ILFree(Some(pidl.cast_const())) };
        }
    }
}

/// Runs the default verb of `files` as one command, whether they are in one folder or in
/// several (#1979), or as a few, each with as many of them as Windows takes at once. Fails, with
/// nothing started, when their type has no default verb or the Shell refuses them: the caller
/// opens them another way then. Returns once the verb has been handed to its program, with how
/// many of the files, from the first on, that was done for: all, unless the Shell refused a later
/// command. `owner`: the window they are opened from. Background thread: it runs the file types'
/// own Shell code.
pub fn open_together(files: &[PathBuf], owner: Option<WindowRef>) -> Result<usize, PlatformError> {
    debug_assert!(!arke_core::fs::is_ui_thread());
    if files.is_empty() {
        return Err(PlatformError::Unsupported);
    }
    // SAFETY: initializes STA on this dedicated background thread; the Shell needs COM.
    let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
    let result = invoke_default(files, owner);
    if com.is_ok() {
        // SAFETY: pairs with the successful CoInitializeEx above.
        unsafe { CoUninitialize() };
    }
    result
}

/// The absolute PIDLs of `files`, in their order.
fn parse(files: &[PathBuf]) -> Result<Pidls, PlatformError> {
    let mut pidls = Pidls(Vec::with_capacity(files.len()));
    for file in files {
        let name = wide(file.as_os_str());
        let mut pidl: *mut ITEMIDLIST = std::ptr::null_mut();
        // SAFETY: name is NUL-terminated; pidl is a valid out pointer, owned by `pidls` on success.
        unsafe { SHParseDisplayName(PCWSTR(name.as_ptr()), None, &raw mut pidl, 0, None) }
            .map_err(|source| PlatformError::Path {
                path: file.clone(),
                source: source.into(),
            })?;
        pidls.0.push(pidl);
    }
    Ok(pidls)
}

/// The default command of some files' menu.
struct Command {
    menu: IContextMenu,
    hmenu: HMENU,
    id: u32,
}

impl Drop for Command {
    fn drop(&mut self) {
        // Ignored: it fails only for a menu that is already gone.
        // SAFETY: created for this command and destroyed once, here.
        let _ = unsafe { DestroyMenu(self.hmenu) };
    }
}

impl Command {
    /// The default command of the one menu for all of `files`, the context menu's own
    /// (`menu::items_menu`); `Unsupported` when it has none. `pidls` are their absolute IDs and
    /// must outlive it.
    fn of(files: &[PathBuf], pidls: &[*mut ITEMIDLIST]) -> Result<Self, PlatformError> {
        if pidls.is_empty() {
            return Err(PlatformError::Unsupported);
        }
        let mut command = Self {
            menu: super::menu::items_menu(files, pidls, HWND::default())?,
            // SAFETY: creates an empty popup menu; destroyed on drop.
            hmenu: unsafe { CreatePopupMenu() }?,
            id: u32::MAX,
        };
        let (menu, hmenu) = (&command.menu, command.hmenu);
        // SAFETY: hmenu is valid; command IDs range over 1..=0x7FFF.
        unsafe { menu.QueryContextMenu(hmenu, 0, 1, 0x7FFF, CMF_DEFAULTONLY) }.ok()?;
        // SAFETY: hmenu is valid. The command's ID, not its position; -1 when there is no default.
        command.id = unsafe { GetMenuDefaultItem(hmenu, 0, GET_MENU_DEFAULT_ITEM_FLAGS(0)) };
        if command.id == u32::MAX {
            return Err(PlatformError::Unsupported);
        }
        Ok(command)
    }

    /// [`Self::of`], if it opens the files: what one of them alone would be opened with. Windows
    /// leaves a type's Open out of the menu of more files than its program says it takes (15 for
    /// most), and the next command in it, Print for a picture, is the default then.
    fn opening(files: &[PathBuf], pidls: &[*mut ITEMIDLIST]) -> Result<Self, PlatformError> {
        let all = Self::of(files, pidls)?;
        let verb = all.verb();
        let opens = verb
            .as_deref()
            .is_some_and(|v| v.eq_ignore_ascii_case("open"));
        if files.len() > 1 && !opens && Self::of(&files[..1], &pidls[..1])?.verb() != verb {
            return Err(PlatformError::Unsupported);
        }
        Ok(all)
    }

    fn verb(&self) -> Option<String> {
        super::menu::item_verb(&self.menu, self.id)
    }

    /// Runs it for `files`, those it was read for, where the context menu's commands run, from the
    /// window `owner`.
    fn run(&self, files: &[PathBuf], owner: Option<WindowRef>) -> Result<(), PlatformError> {
        let directory = super::menu::menu_directory(files, false);
        // MAKEINTRESOURCE: the offset of the command (IDs start at 1 in QueryContextMenu).
        let verb = self.id.saturating_sub(1) as usize;
        let info = CMINVOKECOMMANDINFOEX {
            cbSize: size_of::<CMINVOKECOMMANDINFOEX>() as u32,
            fMask: CMIC_MASK_UNICODE,
            hwnd: super::owner_window(owner),
            lpVerb: PCSTR(verb as *const u8),
            lpVerbW: PCWSTR(verb as *const u16),
            lpDirectoryW: directory
                .as_ref()
                .map_or(PCWSTR::null(), |folder| PCWSTR(folder.as_ptr())),
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        // SAFETY: info is fully initialized with a correct cbSize, so it may be passed as a
        // CMINVOKECOMMANDINFO; the verb is an offset, not a pointer.
        unsafe { self.menu.InvokeCommand((&raw const info).cast()) }?;
        Ok(())
    }
}

/// How many of `count` files to open with one command when all of them are too many: half as many
/// until `takes` says that its program takes that number. `None` when it doesn't even take two.
/// Pure.
fn call_size(count: usize, mut takes: impl FnMut(usize) -> bool) -> Option<usize> {
    if count <= 2 || !takes(2) {
        return None;
    }
    let mut size = count.div_ceil(2);
    while size > 2 && !takes(size) {
        size = size.div_ceil(2);
    }
    Some(size)
}

/// [`open_together`], with COM initialized on this thread.
fn invoke_default(files: &[PathBuf], owner: Option<WindowRef>) -> Result<usize, PlatformError> {
    let pidls = parse(files)?;
    let ids = pidls.0.as_slice();
    // For too many, the Shell has another default command, has none, or says that nothing opens the
    // type.
    let refused = match Command::opening(files, ids) {
        Ok(command) => return command.run(files, owner).map(|()| files.len()),
        Err(error) => error,
    };
    let takes = |count: usize| Command::opening(&files[..count], &ids[..count]).is_ok();
    let Some(size) = call_size(files.len(), takes) else {
        return Err(refused);
    };
    let mut opened = 0;
    for (files, ids) in files.chunks(size).zip(ids.chunks(size)) {
        match Command::opening(files, ids).and_then(|command| command.run(files, owner)) {
            Ok(()) => opened += files.len(),
            Err(error) if opened == 0 => return Err(error),
            Err(error) => {
                log::warn!("{} files opened, not the next: {error:?}", opened);
                break;
            }
        }
    }
    Ok(opened)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Text files in `folders` under a new temporary folder, one each, all with the same name, as
    /// search results often have.
    fn files_in(prefix: &str, folders: &[&str]) -> (tempfile::TempDir, Vec<PathBuf>) {
        let tmp_dir = crate::windows::long_tempdir(prefix);
        let files = folders
            .iter()
            .map(|folder| {
                let dir = tmp_dir.path().join(folder);
                std::fs::create_dir_all(&dir).unwrap();
                let file = dir.join("arke-item.txt");
                std::fs::write(&file, "x").unwrap();
                file
            })
            .collect();
        (tmp_dir, files)
    }

    /// The default command `files` would open with, read without running it.
    fn default_of(files: &[PathBuf]) -> Result<u32, PlatformError> {
        // SAFETY: initializes STA on this test's thread; paired below.
        let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let result = (|| {
            let pidls = parse(files)?;
            Command::opening(files, &pidls.0).map(|command| command.id)
        })();
        if com.is_ok() {
            // SAFETY: pairs with the successful CoInitializeEx above.
            unsafe { CoUninitialize() };
        }
        result
    }

    /// Nothing to open is refused before COM or the Shell is asked anything.
    #[test]
    fn no_files_is_unsupported() {
        assert!(matches!(
            open_together(&[], None),
            Err(PlatformError::Unsupported)
        ));
        assert!(matches!(
            Command::of(&[], &[]),
            Err(PlatformError::Unsupported)
        ));
    }

    /// More files than a program takes at once go to it in as few calls as halving finds, and a
    /// program that takes one at a time gets them so.
    #[test]
    fn too_many_files_go_in_a_few_calls() {
        let size = |count, most| call_size(count, |files| files <= most);
        assert_eq!(size(16, 15), Some(8));
        assert_eq!(size(24, 15), Some(12));
        assert_eq!(size(31, 15), Some(8));
        assert_eq!(size(1000, 15), Some(8));
        assert_eq!(size(101, 100), Some(51));
        assert_eq!(size(3, 2), Some(2));
        assert_eq!(size(24, 1), None);
        assert_eq!(size(2, 2), None, "both were asked for just now");
    }

    /// A file that isn't there is refused with its path, before anything is started.
    #[test]
    fn a_missing_file_names_its_path() {
        let (tmp_dir, mut files) = files_in("arke-together-missing-", &["a"]);
        let missing = tmp_dir.path().join("b").join("not-there.txt");
        files.push(missing.clone());
        // SAFETY: initializes STA on this test's thread; paired below.
        let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let parsed = parse(&files).map(|pidls| pidls.0.len());
        if com.is_ok() {
            // SAFETY: pairs with the successful CoInitializeEx above.
            unsafe { CoUninitialize() };
        }
        match parsed {
            Err(PlatformError::Path { path, .. }) => assert_eq!(path, missing),
            other => panic!("expected the missing path, got {other:?}"),
        }
    }

    /// Files of one folder get one menu with a default command, as before (#747).
    #[test]
    #[ignore = "reads this machine's file associations; run by hand"]
    fn files_of_one_folder_have_one_default_command() {
        let tmp_dir = crate::windows::long_tempdir("arke-together-one-");
        let files: Vec<PathBuf> = ["a.txt", "b.txt"]
            .iter()
            .map(|name| {
                let file = tmp_dir.path().join(name);
                std::fs::write(&file, "x").unwrap();
                file
            })
            .collect();
        default_of(&files).expect("a default command for both files");
    }

    /// #1979: files in different folders (search results) get one menu with a default command
    /// too, so the program gets all of them in one call instead of one call each.
    #[test]
    #[ignore = "reads this machine's file associations; run by hand"]
    fn files_in_different_folders_have_one_default_command() {
        let (_tmp_dir, files) = files_in("arke-together-folders-", &["a", "b", "c"]);
        default_of(&files).expect("a default command for files in three folders");
    }
}
