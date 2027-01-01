// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! The system's own C libraries, loaded at run time by those who need one: libarchive
//! (`archive/libarchive.rs`) and SQLite (`vcs/sqlite.rs`). Arke starts without them, and a system
//! that has none goes without what they read.

/// A loaded library. Never unloaded: its functions live for the rest of the process.
#[cfg(windows)]
pub(crate) struct Library(windows::Win32::Foundation::HMODULE);

#[cfg(windows)]
impl Library {
    /// Loads the DLL called `file` from System32.
    pub(crate) fn load(file: &str) -> Option<Self> {
        use windows::Win32::System::LibraryLoader::{LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
        let file = windows::core::HSTRING::from(file);
        // SAFETY: a plain load restricted to System32 (no current-directory or PATH search, so no
        // planted copy).
        unsafe { LoadLibraryExW(&file, None, LOAD_LIBRARY_SEARCH_SYSTEM32) }
            .ok()
            .map(Self)
    }

    /// The address of the function `name`.
    pub(crate) fn find(&self, name: &std::ffi::CStr) -> Option<*const ()> {
        use windows::Win32::System::LibraryLoader::GetProcAddress;
        // SAFETY: the name ends with a NUL and the module is loaded.
        let found = unsafe { GetProcAddress(self.0, windows::core::PCSTR(name.as_ptr().cast())) }?;
        Some(found as *const ())
    }
}

/// A loaded library. Never closed: its functions live for the rest of the process.
#[cfg(unix)]
pub(crate) struct Library(*mut std::ffi::c_void);

#[cfg(unix)]
impl Library {
    /// Loads the library with the versioned name `file` from where the system keeps them.
    pub(crate) fn load(file: &str) -> Option<Self> {
        let file = std::ffi::CString::new(file).ok()?;
        // SAFETY: a plain load of a system library by its versioned name, which ends with a NUL.
        let library = unsafe { libc::dlopen(file.as_ptr(), libc::RTLD_NOW) };
        (!library.is_null()).then_some(Self(library))
    }

    /// The address of the function `name`.
    pub(crate) fn find(&self, name: &std::ffi::CStr) -> Option<*const ()> {
        // SAFETY: the name ends with a NUL and the library is loaded.
        let found = unsafe { libc::dlsym(self.0, name.as_ptr()) };
        (!found.is_null()).then_some(found.cast_const().cast())
    }
}

/// A browser has none.
#[cfg(not(any(windows, unix)))]
pub(crate) struct Library;

#[cfg(not(any(windows, unix)))]
impl Library {
    pub(crate) fn load(_file: &str) -> Option<Self> {
        None
    }

    #[expect(clippy::unused_self, reason = "called as where there are libraries")]
    pub(crate) fn find(&self, _name: &std::ffi::CStr) -> Option<*const ()> {
        None
    }
}

/// Declares a struct of the functions used of the library `from` a file, each with its signature
/// in the library's public headers, and its `load`: `None` where the library, or one of the
/// functions, isn't there. Only for libraries with a stable C API: x64 and ARM64 each have one C
/// calling convention, so `extern "C"` is the DLL's too.
macro_rules! library_api {
    (
        $(#[$about:meta])*
        $vis:vis struct $api:ident from $file:expr;
        $($(#[$attr:meta])* $field:ident: fn($($arg:ty),*) -> $ret:ty = $symbol:literal;)*
    ) => {
        $(#[$about])*
        $vis struct $api {
            $($(#[$attr])* $field: unsafe extern "C" fn($($arg),*) -> $ret,)*
        }

        impl $api {
            fn load() -> Option<Self> {
                let library = $crate::library::Library::load($file)?;
                Some(Self {
                    $($(#[$attr])* $field: {
                        let found = library.find($symbol)?;
                        // SAFETY: the signature is the one in the library's public headers.
                        unsafe {
                            std::mem::transmute::<
                                *const (),
                                unsafe extern "C" fn($($arg),*) -> $ret,
                            >(found)
                        }
                    },)*
                })
            }
        }
    };
}
pub(crate) use library_api;
