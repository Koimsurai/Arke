// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! System DLLs: where the delay-loaded ones come from ([`load_delayed`]), and which optional ones
//! are there ([`system_dll`]).
//!
//! A few Windows components are missing on stripped installs (a "debloat" script that deleted
//! `cldapi.dll`, for one). Arke delay-loads them (see `build.rs`), and a delayed load that fails
//! is an exception that kills the process. Every entry point of such a DLL asks [`system_dll`]
//! first and turns its feature off when the answer is no.

use std::collections::HashMap;
use std::ffi::{CStr, OsString, c_char, c_void};
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use std::sync::OnceLock;

use parking_lot::Mutex;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::System::LibraryLoader::{
    GetModuleHandleW, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows::core::{HSTRING, PCWSTR};

/// Loads the system's own `name` (`cldapi.dll`). Asked for by its full path: by the name alone,
/// Windows may answer with a module of that name which is loaded already.
fn load_system(name: &str) -> Option<HMODULE> {
    static FOLDER: OnceLock<PathBuf> = OnceLock::new();
    let folder = FOLDER.get_or_init(|| {
        let mut buf = [0u16; 512];
        // SAFETY: `buf` is a valid place to write, and its length goes with it.
        let len = unsafe { GetSystemDirectoryW(Some(&mut buf)) } as usize;
        PathBuf::from(OsString::from_wide(buf.get(..len).unwrap_or_default()))
    });
    let path = HSTRING::from(folder.join(name).as_path());
    // SAFETY: loads a DLL of the system by its full path; nothing is called in it.
    unsafe { LoadLibraryExW(&path, None, LOAD_LIBRARY_SEARCH_SYSTEM32) }.ok()
}

/// What the linker's delay-load helper tells of the DLL it is about to load (`DelayLoadInfo` of
/// `delayimp.h`, up to the last field read here).
#[repr(C)]
pub struct DelayLoad {
    size: u32,
    descriptor: *const c_void,
    slot: *const c_void,
    dll: *const c_char,
}

/// The helper is about to load the DLL (`dliNotePreLoadLibrary`).
const ABOUT_TO_LOAD: u32 = 1;

/// The common controls come from the folder the program's manifest names (version 6), which the
/// plain load finds; the one in the system folder is version 5.
const BY_MANIFEST: &str = "comctl32.dll";

/// Where the linker's delay-load helper looks for a function to ask before it loads a DLL.
/// `/INCLUDE` in `crates/app/build.rs` keeps it in `arke.exe`.
#[unsafe(no_mangle)]
#[used]
pub static __pfnDliNotifyHook2: unsafe extern "system" fn(u32, *const DelayLoad) -> *mut c_void =
    load_delayed;

/// Loads a delay-loaded DLL from the system folder, whatever else has its name; null leaves the
/// load to the helper. Only Arke's own delay-loaded DLLs come through here: what a shell
/// extension loads is found as always.
///
/// One that isn't there ends as a function that isn't there (this program's module, which has
/// none by the name), rather than as a search for the name elsewhere.
unsafe extern "system" fn load_delayed(note: u32, info: *const DelayLoad) -> *mut c_void {
    if note != ABOUT_TO_LOAD {
        return std::ptr::null_mut();
    }
    // SAFETY: with this note the helper passes its own structure, valid during the call.
    let dll = unsafe { (*info).dll };
    // SAFETY: the DLL's name in the import table, NUL-terminated and there as long as the program.
    let name = unsafe { CStr::from_ptr(dll) };
    let Ok(name) = name.to_str() else {
        return std::ptr::null_mut();
    };
    if name.eq_ignore_ascii_case(BY_MANIFEST) {
        return std::ptr::null_mut();
    }
    load_system(name)
        .or_else(|| {
            // SAFETY: no name asks for the module the process was started from.
            unsafe { GetModuleHandleW(PCWSTR::null()) }.ok()
        })
        .map_or(std::ptr::null_mut(), |module| module.0)
}

/// What was found for each DLL asked about, by lower-case name.
static FOUND: OnceLock<Mutex<HashMap<String, bool>>> = OnceLock::new();

#[cfg(test)]
thread_local! {
    /// DLL names this thread's tests pretend are missing.
    static PRETEND_MISSING: std::cell::RefCell<Vec<String>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// Whether `name` (`cldapi.dll`) can be loaded from the system folder. Looked up once per DLL and
/// remembered, so later calls cost a lock and a hash lookup. A DLL that is found stays loaded,
/// which is where a delayed load would have put it anyway. A missing one is logged once.
pub(crate) fn system_dll(name: &str) -> bool {
    #[cfg(test)]
    if PRETEND_MISSING.with(|missing| {
        missing
            .borrow()
            .iter()
            .any(|m| m.eq_ignore_ascii_case(name))
    }) {
        return false;
    }
    let key = name.to_ascii_lowercase();
    let mut found = FOUND.get_or_init(Mutex::default).lock();
    if let Some(&known) = found.get(&key) {
        return known;
    }
    let present = load_system(name).is_some();
    if !present {
        log::info!("{name} is missing from this Windows; the features that need it are off");
    }
    found.insert(key, present);
    present
}

/// Makes [`system_dll`] answer no for `names` on this thread until the guard is dropped.
#[cfg(test)]
pub(crate) fn pretend_missing(names: &[&str]) -> impl Drop {
    struct Restore(Vec<String>);
    impl Drop for Restore {
        fn drop(&mut self) {
            PRETEND_MISSING.with(|missing| *missing.borrow_mut() = std::mem::take(&mut self.0));
        }
    }
    let before = PRETEND_MISSING.with(|missing| {
        std::mem::replace(
            &mut *missing.borrow_mut(),
            names.iter().map(|n| (*n).to_owned()).collect(),
        )
    });
    Restore(before)
}

/// Whether `name` is loaded in this process right now.
#[cfg(test)]
pub(crate) fn is_loaded(name: &str) -> bool {
    // SAFETY: only looks the module up; nothing is loaded or called.
    unsafe { GetModuleHandleW(&HSTRING::from(name)) }.is_ok()
}

/// For a test that pretends `names` are missing: they must not be loaded yet (else the test
/// would pass by accident; nextest gives each test its own process), and afterwards the
/// gated code must not have loaded them, which is what a delayed load would do.
#[cfg(test)]
pub(crate) fn assert_not_loaded(names: &[&str], when: &str) {
    for name in names {
        assert!(
            !is_loaded(name),
            "{name} is loaded {when}: something in this process loaded it (run the test alone, \
             as nextest does)"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_a_system_dll_and_not_a_made_up_one() {
        assert!(system_dll("kernel32.dll"));
        assert!(system_dll("KERNEL32.DLL"));
        assert!(!system_dll("arke-no-such-component.dll"));
        // The remembered answers don't change.
        assert!(system_dll("kernel32.dll"));
        assert!(!system_dll("arke-no-such-component.dll"));
    }

    /// The full path of a loaded module.
    fn path_of(module: HMODULE) -> PathBuf {
        use windows::Win32::System::LibraryLoader::GetModuleFileNameW;
        let mut buf = [0u16; 1024];
        // SAFETY: `module` is loaded and `buf` is a valid place to write.
        let len = unsafe { GetModuleFileNameW(Some(module), &mut buf) } as usize;
        PathBuf::from(OsString::from_wide(&buf[..len]))
    }

    /// Another DLL of the same name, loaded first, isn't taken for the system's.
    #[test]
    fn a_delayed_load_takes_the_systems_own() {
        let system = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32");
        let dir = tempfile::tempdir().unwrap();
        // Any other DLL under the name; it is only looked at, never called.
        let other = dir.path().join("version.dll");
        std::fs::copy(system.join("winmm.dll"), &other).unwrap();
        // SAFETY: a copy of a system DLL, loaded by its full path; nothing is called in it.
        let loaded =
            unsafe { LoadLibraryExW(&HSTRING::from(other.as_path()), None, <_>::default()) };
        assert!(is_loaded("version.dll"));

        let ask = |name: &CStr| {
            let info = DelayLoad {
                size: 0,
                descriptor: std::ptr::null(),
                slot: std::ptr::null(),
                dll: name.as_ptr(),
            };
            // SAFETY: `info` and the name in it outlive the call, as the helper's own do.
            HMODULE(unsafe { __pfnDliNotifyHook2(ABOUT_TO_LOAD, &raw const info) })
        };
        let same = |a: PathBuf, b: PathBuf| {
            assert_eq!(
                a.to_string_lossy().to_lowercase(),
                b.to_string_lossy().to_lowercase()
            );
        };
        same(path_of(ask(c"version.dll")), system.join("version.dll"));
        // The manifest says which common controls, and nothing is looked for elsewhere.
        assert!(ask(c"COMCTL32.dll").is_invalid());
        same(
            path_of(ask(c"arke-no-such-component.dll")),
            std::env::current_exe().unwrap(),
        );

        // SAFETY: loaded above, and nothing of it is in use.
        unsafe { windows::Win32::Foundation::FreeLibrary(loaded.unwrap()) }.unwrap();
    }

    #[test]
    fn a_test_can_pretend_a_dll_is_missing() {
        {
            let _guard = pretend_missing(&["kernel32.dll"]);
            assert!(!system_dll("kernel32.dll"));
            assert!(system_dll("user32.dll"));
        }
        assert!(system_dll("kernel32.dll"));
    }
}
