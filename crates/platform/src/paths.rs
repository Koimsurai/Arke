// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! Where Arke keeps its files: the one place that reads the variables naming the user's folders
//! for programs, and adds Arke's own folder to them.
//!
//! - **Roaming**: what the user would want on another PC: settings, saved workspaces, the shelf,
//!   folder views, search history, trusted host keys. `%APPDATA%\Arke` on Windows,
//!   `$XDG_CONFIG_HOME/arke` (`~/.config/arke`) elsewhere.
//! - **Local**: what belongs to this PC: the log, recycle bin usage records.
//!   `%LOCALAPPDATA%\Arke` on Windows, `$XDG_STATE_HOME/arke` (`~/.local/state/arke`) elsewhere.
//! - **Cache**: what Arke rebuilds: the search index, thumbnails, menu pictures, downloaded
//!   updates, elsewhere than on Windows downloads from remote places. The local folder on Windows,
//!   `$XDG_CACHE_HOME/arke` (`~/.cache/arke`) elsewhere.
//! - **Temp**: files for other programs, and on Windows downloads from remote places
//!   (`%TEMP%\Arke`). On Linux, where every user has the same temp folder, in a folder there that
//!   only this one may enter (`/tmp/arke-<uid>`).
//!
//! The variables are read on every call, never cached, so a process started with them pointing at
//! a temp profile (the live checks and the crash log test do this) keeps all of its files there.
//! Every function gives `None` when the variable isn't set (elsewhere than on Windows: when
//! neither it nor `$HOME` is, as the XDG spec falls back to `$HOME`), and does no file system
//! access after the first call (see below), so it is safe to call from any thread. Callers that
//! must stay out of the real profile in tests (`cfg!(test)`) check that themselves.
//!
//! **Portable mode** (#345): when a file named `portable` or a folder named `data` sits next to
//! Arke's executable, every file above (the roaming, local and cache ones) goes in that `data`
//! folder instead, side by side, and the variables are not looked at. That is found once per
//! process (a look at two names in the executable's folder, on the first call), since it doesn't
//! move while it runs. [`portable_dir`] says whether it is on; what else portable mode turns off
//! is the app's to decide.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// The folder name under each root.
#[cfg(windows)]
pub const APP_DIR: &str = "Arke";
/// The folder name under each root.
#[cfg(not(windows))]
pub const APP_DIR: &str = "arke";

/// The roaming root itself (`%APPDATA%`, `$XDG_CONFIG_HOME`), for what lives outside Arke's
/// folder, like the Start menu shortcuts.
pub fn roaming_root() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        std::env::var_os("APPDATA").map(PathBuf::from)
    }
    #[cfg(not(windows))]
    {
        xdg_root("XDG_CONFIG_HOME", ".config")
    }
}

/// The local root itself (`%LOCALAPPDATA%`, `$XDG_STATE_HOME`), for what lives outside Arke's
/// folder, like other programs' install folders.
pub(crate) fn local_root() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
    }
    #[cfg(not(windows))]
    {
        xdg_root("XDG_STATE_HOME", ".local/state")
    }
}

/// The cache root itself: the local root on Windows, `$XDG_CACHE_HOME` elsewhere.
fn cache_root() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        local_root()
    }
    #[cfg(not(windows))]
    {
        xdg_root("XDG_CACHE_HOME", ".cache")
    }
}

/// An XDG base directory: `$var`, or `fallback` in the home folder when it isn't set.
#[cfg(not(windows))]
fn xdg_root(var: &str, fallback: &str) -> Option<PathBuf> {
    xdg_root_of(std::env::var_os(var), std::env::var_os("HOME"), fallback)
}

/// [`xdg_root`] from the values read. A relative `value` counts as unset, as the spec says.
#[cfg(not(windows))]
fn xdg_root_of(
    value: Option<std::ffi::OsString>,
    home: Option<std::ffi::OsString>,
    fallback: &str,
) -> Option<PathBuf> {
    value
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .or_else(|| {
            home.filter(|home| !home.is_empty())
                .map(|home| PathBuf::from(home).join(fallback))
        })
}

/// The user's home folder: `%USERPROFILE%` on Windows, `$HOME` elsewhere. The root of the system
/// drive (or of the file system) when the variable isn't set.
pub fn home() -> PathBuf {
    #[cfg(windows)]
    let (var, root) = ("USERPROFILE", "C:\\");
    #[cfg(not(windows))]
    let (var, root) = ("HOME", "/");
    std::env::var_os(var).map_or_else(|| PathBuf::from(root), PathBuf::from)
}

/// This program's exe, for starting it again or naming it to the system: where it is now, when it
/// was renamed or moved on its drive while it runs (Windows, `windows/own_exe.rs`), else the path
/// it was started from. Elsewhere the system follows the move itself.
///
/// # Errors
/// As `std::env::current_exe`.
pub fn own_exe() -> std::io::Result<PathBuf> {
    #[cfg(windows)]
    {
        crate::windows::own_exe::path()
    }
    #[cfg(not(windows))]
    {
        std::env::current_exe()
    }
}

/// The folder next to `arke.exe` that holds everything in portable mode.
pub const PORTABLE_DATA_DIR: &str = "data";

/// Names of the marker file that turns portable mode on without a `data` folder (the second for
/// a file Explorer shows without its extension).
const PORTABLE_MARKERS: [&str; 2] = ["portable", "portable.txt"];

/// The `data` folder next to `arke.exe` when this copy is portable, `None` otherwise. Found on
/// the first call.
pub fn portable_dir() -> Option<&'static Path> {
    static PORTABLE: OnceLock<Option<PathBuf>> = OnceLock::new();
    PORTABLE
        .get_or_init(|| {
            let exe = std::env::current_exe().ok()?;
            detect_portable(exe.parent()?)
        })
        .as_deref()
}

/// Whether this copy of Arke keeps its files next to its exe.
pub fn is_portable() -> bool {
    portable_dir().is_some()
}

/// `exe_dir\data` when `exe_dir` has a `data` folder or a `portable` marker file.
pub fn detect_portable(exe_dir: &Path) -> Option<PathBuf> {
    let data = exe_dir.join(PORTABLE_DATA_DIR);
    let marked = data.is_dir() || PORTABLE_MARKERS.iter().any(|m| exe_dir.join(m).is_file());
    marked.then_some(data)
}

/// Arke's roaming folder, or the portable `data` folder.
pub(crate) fn roaming_dir() -> Option<PathBuf> {
    roaming_dir_in(portable_dir())
}

/// Arke's local folder, or the portable `data` folder.
pub fn local_dir() -> Option<PathBuf> {
    local_dir_in(portable_dir())
}

/// Every folder Arke keeps its own files in (roaming, local, cache; one `data` folder when
/// portable), each once: what Arke writes there while it runs is left out of the search index.
pub fn own_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    for dir in [roaming_dir(), local_dir(), cache_dir()]
        .into_iter()
        .flatten()
    {
        if !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    dirs
}

/// Arke's cache folder, or the portable `data` folder.
fn cache_dir() -> Option<PathBuf> {
    match portable_dir() {
        Some(data) => Some(data.to_path_buf()),
        None => cache_root().map(|root| root.join(APP_DIR)),
    }
}

fn roaming_dir_in(portable: Option<&Path>) -> Option<PathBuf> {
    match portable {
        Some(data) => Some(data.to_path_buf()),
        None => roaming_root().map(|root| root.join(APP_DIR)),
    }
}

fn local_dir_in(portable: Option<&Path>) -> Option<PathBuf> {
    match portable {
        Some(data) => Some(data.to_path_buf()),
        None => local_root().map(|root| root.join(APP_DIR)),
    }
}

/// `<name>` in the roaming folder: a file next to the settings.
pub fn roaming_file(name: &str) -> Option<PathBuf> {
    roaming_dir().map(|dir| dir.join(name))
}

/// `<name>` in the local folder.
pub(crate) fn local_file(name: &str) -> Option<PathBuf> {
    local_dir().map(|dir| dir.join(name))
}

/// `<name>` in the cache folder.
fn cache_file(name: &str) -> Option<PathBuf> {
    cache_dir().map(|dir| dir.join(name))
}

/// `settings.json` in the roaming folder.
pub fn settings_file() -> Option<PathBuf> {
    roaming_file("settings.json")
}

/// `known_hosts` in the roaming folder: the SFTP host keys the user trusted.
pub fn known_hosts_file() -> Option<PathBuf> {
    roaming_file("known_hosts")
}

/// `arke.log` in the local folder.
pub fn log_file() -> Option<PathBuf> {
    local_file("arke.log")
}

/// `index.bin` in the cache folder: the search index kept between runs.
pub fn index_cache_file() -> Option<PathBuf> {
    cache_file("index.bin")
}

/// `menu-icons.bin` in the cache folder: the pinned menu commands' pictures.
pub fn menu_icons_file() -> Option<PathBuf> {
    cache_file("menu-icons.bin")
}

/// `menu-learned.json` in the cache folder: what the menu hosts learned of this PC's menus.
pub fn menu_learned_file() -> Option<PathBuf> {
    cache_file("menu-learned.json")
}

/// `menu-rows.json` in the cache folder: what other programs' items in the context menu were last.
pub fn menu_rows_file() -> Option<PathBuf> {
    cache_file("menu-rows.json")
}

/// `menu-warm` in the cache folder: the empty files a menu host warms up with, there only while it
/// does.
pub fn menu_warm_dir() -> Option<PathBuf> {
    cache_file("menu-warm")
}

/// `thumbs` in the cache folder: the thumbnail disk cache.
pub fn thumbs_dir() -> Option<PathBuf> {
    cache_file("thumbs")
}

/// `updates` in the cache folder: downloaded updates.
pub fn updates_dir() -> Option<PathBuf> {
    cache_file("updates")
}

/// `bin-usage` in the local folder: the recycle bin usage records.
#[cfg_attr(
    all(not(windows), not(test)),
    expect(dead_code, reason = "the usage records are Windows' Recycle Bin's")
)]
pub(crate) fn bin_usage_dir() -> Option<PathBuf> {
    local_file("bin-usage")
}

/// `opened` in the local folder: the copies of files opened from servers. What is saved in them
/// may not be on the server yet, so they aren't in a folder that others clean up.
pub fn opened_dir() -> Option<PathBuf> {
    local_file("opened")
}

/// `remote`, where remote files are downloaded to: in Arke's temp folder on Windows, in the cache
/// folder elsewhere. Always has a value (the temp folder falls back to the Windows folder; without
/// a home folder it is in [`own_temp_path`]).
pub fn remote_cache_dir() -> PathBuf {
    #[cfg(windows)]
    {
        std::env::temp_dir().join(APP_DIR).join("remote")
    }
    #[cfg(not(windows))]
    {
        cache_file("remote").unwrap_or_else(|| own_temp_path().join("remote"))
    }
}

/// Makes `dir`, a folder of Arke's in the user's own folders, one that other users can't look
/// into, also when it was there. On Windows, whose user folders are closed to others, it does
/// nothing.
///
/// # Errors
/// When it can't be made or closed.
pub fn close_to_others(dir: &Path) -> std::io::Result<()> {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::PermissionsExt as _;
        if dir.starts_with(own_temp_path()) {
            own_temp_dir()?;
        }
        std::fs::create_dir_all(dir)?;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = dir;
        Ok(())
    }
}

/// Where [`own_temp_dir`] is. Not looked at: only for telling whether something is in it.
pub fn own_temp_path() -> PathBuf {
    let temp = std::env::temp_dir();
    #[cfg(target_os = "linux")]
    {
        crate::linux::instance::own_temp_in(&temp)
    }
    #[cfg(not(target_os = "linux"))]
    {
        temp
    }
}

/// The folder for temporary files Arke makes for other programs: the temp folder, which is the
/// user's own on Windows. On Linux all users share it, so a folder in it that only this one may
/// enter, made and checked on each call (the system may have cleared it away since).
///
/// # Errors
/// On Linux, when it can't be made or is someone else's.
pub fn own_temp_dir() -> std::io::Result<PathBuf> {
    let dir = own_temp_path();
    #[cfg(target_os = "linux")]
    crate::linux::instance::make_own_dir(&dir)?;
    Ok(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The files sit under the right root, with the names other code and the uninstaller know.
    /// Nothing is written, and the assertions hold for any value of the variables, so no test
    /// changes the process's environment.
    #[test]
    fn files_sit_under_their_roots() {
        if let Some(dir) = roaming_dir() {
            assert_eq!(dir.file_name().and_then(|n| n.to_str()), Some(APP_DIR));
            assert_eq!(settings_file(), Some(dir.join("settings.json")));
            assert_eq!(known_hosts_file(), Some(dir.join("known_hosts")));
            assert_eq!(roaming_file("shelf.json"), Some(dir.join("shelf.json")));
        } else {
            assert_eq!(settings_file(), None);
        }
        if let Some(dir) = local_dir() {
            assert_eq!(log_file(), Some(dir.join("arke.log")));
            assert_eq!(bin_usage_dir(), Some(dir.join("bin-usage")));
            assert_eq!(opened_dir(), Some(dir.join("opened")));
        } else {
            assert_eq!(log_file(), None);
        }
        if let Some(dir) = cache_dir() {
            assert_eq!(dir.file_name().and_then(|n| n.to_str()), Some(APP_DIR));
            assert_eq!(index_cache_file(), Some(dir.join("index.bin")));
            assert_eq!(menu_icons_file(), Some(dir.join("menu-icons.bin")));
            assert_eq!(menu_learned_file(), Some(dir.join("menu-learned.json")));
            assert_eq!(menu_rows_file(), Some(dir.join("menu-rows.json")));
            assert_eq!(menu_warm_dir(), Some(dir.join("menu-warm")));
            assert_eq!(thumbs_dir(), Some(dir.join("thumbs")));
            assert_eq!(updates_dir(), Some(dir.join("updates")));
        } else {
            assert_eq!(index_cache_file(), None);
        }
        // Windows keeps the cache with the local files.
        if cfg!(windows) {
            assert_eq!(cache_dir(), local_dir());
        }
    }

    /// Portable mode is a `data` folder or a marker file next to the exe; nothing is created.
    #[test]
    fn portable_is_a_data_folder_or_a_marker_next_to_the_exe() {
        let exe_dir = tempfile::tempdir().unwrap();
        let dir = exe_dir.path();
        assert_eq!(detect_portable(dir), None, "a plain folder");
        // A marker file turns it on without the folder, which is not made here.
        std::fs::write(dir.join("portable"), "").unwrap();
        assert_eq!(detect_portable(dir), Some(dir.join("data")));
        assert!(!dir.join("data").exists());
        std::fs::remove_file(dir.join("portable")).unwrap();
        std::fs::write(dir.join("portable.txt"), "").unwrap();
        assert_eq!(detect_portable(dir), Some(dir.join("data")));
        std::fs::remove_file(dir.join("portable.txt")).unwrap();
        // So does the folder; a file named like it does not.
        std::fs::create_dir(dir.join("data")).unwrap();
        assert_eq!(detect_portable(dir), Some(dir.join("data")));
        // A folder named like the marker is not the marker file.
        let other = tempfile::tempdir().unwrap();
        std::fs::create_dir(other.path().join("portable")).unwrap();
        assert_eq!(detect_portable(other.path()), None);
    }

    /// Both roots become the one `data` folder, whatever the variables say.
    #[test]
    fn portable_replaces_both_roots() {
        let data = Path::new(r"D:\tool\data");
        assert_eq!(roaming_dir_in(Some(data)), Some(data.to_path_buf()));
        assert_eq!(local_dir_in(Some(data)), Some(data.to_path_buf()));
        assert_eq!(
            roaming_dir_in(None),
            roaming_root().map(|r| r.join(APP_DIR))
        );
        assert_eq!(local_dir_in(None), local_root().map(|r| r.join(APP_DIR)));
    }

    #[test]
    fn remote_downloads_go_to_a_folder_of_the_users_own() {
        let dir = remote_cache_dir();
        if cfg!(windows) {
            assert_eq!(dir, std::env::temp_dir().join(APP_DIR).join("remote"));
        } else {
            assert!(!dir.starts_with(std::env::temp_dir().join(APP_DIR)));
            assert_eq!(dir.file_name().and_then(|n| n.to_str()), Some("remote"));
        }
    }

    /// What Arke leaves for other programs is out of other users' reach.
    #[cfg(target_os = "linux")]
    #[test]
    fn other_users_cant_look_into_arkes_folders() {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = |dir: &Path| std::fs::metadata(dir).unwrap().permissions().mode() & 0o777;
        let temp = own_temp_dir().unwrap();
        assert_eq!(temp, own_temp_path());
        assert_ne!(temp, std::env::temp_dir());
        assert_eq!(mode(&temp), 0o700);

        let home = tempfile::tempdir().unwrap();
        let cache = home.path().join("cache/remote");
        close_to_others(&cache).unwrap();
        assert_eq!(mode(&cache), 0o700);
        // Also one that was open.
        std::fs::set_permissions(&cache, std::fs::Permissions::from_mode(0o755)).unwrap();
        close_to_others(&cache).unwrap();
        assert_eq!(mode(&cache), 0o700);
    }

    /// An XDG variable wins when it is an absolute path; otherwise the folder is in the home
    /// folder, and without one there is none.
    #[cfg(not(windows))]
    #[test]
    fn xdg_roots_fall_back_to_the_home_folder() {
        let os = |s: &str| Some(std::ffi::OsString::from(s));
        assert_eq!(
            xdg_root_of(os("/srv/conf"), os("/home/me"), ".config"),
            Some(PathBuf::from("/srv/conf"))
        );
        assert_eq!(
            xdg_root_of(None, os("/home/me"), ".config"),
            Some(PathBuf::from("/home/me/.config"))
        );
        assert_eq!(
            xdg_root_of(os("conf"), os("/home/me"), ".local/state"),
            Some(PathBuf::from("/home/me/.local/state")),
            "a relative value is ignored"
        );
        assert_eq!(xdg_root_of(None, os(""), ".cache"), None);
        assert_eq!(xdg_root_of(None, None, ".cache"), None);
    }
}
