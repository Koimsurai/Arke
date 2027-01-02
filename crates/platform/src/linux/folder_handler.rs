// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! Arke as the desktop's file manager: the app that opens folders (`inode/directory`) in the
//! user's `mimeapps.list`, and the session bus's activation file for
//! `org.freedesktop.FileManager1`, which starts Arke when a program asks the file manager to show
//! something while none runs (`file_manager_service.rs` answers it). What was there before is kept
//! in a record of Arke's and put back when Arke stops being the file manager; an entry the user
//! changed since is left as it is, and every other line of the files stays as it was.
//!
//! The XDG MIME Applications spec reads the user's `$desktop-mimeapps.list` files before their
//! `mimeapps.list`, which comes before every system-wide one. So the default goes in the first of
//! the desktop's own files that names one for folders (the one that counts), else in
//! `mimeapps.list`.

use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::desktop_config::{Edits, exec_word, load, read_optional, save, value, write_atomically};

/// The types folders go by: the standard one, and the older name some programs still ask for.
pub const FOLDER_TYPES: [&str; 2] = [super::mime::DIRECTORY, "x-directory/normal"];

/// The group of `mimeapps.list` that holds the defaults.
const DEFAULTS: &str = "[Default Applications]";

/// The first line of an activation file Arke wrote: only such a file is Arke's to remove.
const MARK: &str = "# Written by Arke, which answers for the file manager while \"Open folders in \
                    Arke\" is on; it removes this file when that is turned off.";

/// Where the registration goes: [`Places::user`] for this user; tests point it at a temp folder.
#[derive(Clone, Debug)]
pub struct Places {
    /// `$XDG_CONFIG_HOME`, where the user's `mimeapps.list` files are.
    pub config_home: PathBuf,
    /// The session's desktops, lowercase (`xdg::current_desktops`): their own `mimeapps.list`
    /// files come first.
    pub desktops: Vec<String>,
    /// `$XDG_DATA_HOME/dbus-1/services`, where the session bus looks for the user's activation
    /// files first.
    pub services: PathBuf,
    /// Arke's record of what it replaced.
    pub backup: PathBuf,
}

impl Places {
    /// This user's folders, with Arke's record at `backup`; `None` without a home folder.
    pub fn user(backup: PathBuf) -> Option<Self> {
        Some(Self {
            config_home: super::xdg::config_home()?,
            desktops: super::xdg::current_desktops(),
            services: super::xdg::data_home()?.join("dbus-1").join("services"),
            backup,
        })
    }

    /// The activation file for the file manager's bus name.
    pub fn service_file(&self) -> PathBuf {
        self.services
            .join(format!("{}.service", super::file_manager_service::NAME))
    }

    /// The file whose default for `mime` counts: the first of the desktops' own lists that names
    /// one, else `mimeapps.list`. Reads them.
    fn counting_list(&self, mime: &str) -> io::Result<PathBuf> {
        for desktop in &self.desktops {
            let list = self.config_home.join(format!("{desktop}-mimeapps.list"));
            if read_optional(&list)?
                .as_deref()
                .and_then(|text| default_value(text, mime))
                .and_then(first_id)
                .is_some()
            {
                return Ok(list);
            }
        }
        Ok(self.config_home.join("mimeapps.list"))
    }
}

/// What Arke replaced, to put back.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Backup {
    /// The folder defaults Arke wrote over.
    #[serde(default)]
    defaults: Vec<Replaced>,
    /// The text of another activation file that was where Arke put its own.
    #[serde(default)]
    service: Option<String>,
}

/// One default Arke wrote over.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Replaced {
    /// The `mimeapps.list` it is in.
    file: PathBuf,
    /// The type.
    mime: String,
    /// Its value before (`org.gnome.Nautilus.desktop;`); `None` when there was none.
    previous: Option<String>,
}

/// What [`register`] or [`unregister`] did, for the log.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Changed {
    /// Files written or removed.
    pub files: usize,
    /// Defaults left as they are because the user chose another app since.
    pub left_alone: usize,
}

/// Makes the app `desktop_id` open folders, and installs the activation file that starts
/// `exe arg` to answer for the file manager. What it replaces goes in the record first; a
/// registration that is there already writes nothing. Blocking file work.
pub fn register(places: &Places, desktop_id: &str, exe: &Path, arg: &str) -> io::Result<Changed> {
    let mut backup = load::<Backup>(&places.backup)?.unwrap_or_default();
    let before = backup.clone();
    let mut edits = Edits::of(DEFAULTS);
    for mime in FOLDER_TYPES {
        let file = places.counting_list(mime)?;
        let text = edits.text(&file)?;
        let current = default_value(text, mime).map(str::to_owned);
        if current.as_deref().and_then(first_id) == Some(desktop_id) {
            continue;
        }
        // The first value Arke replaced is the one to put back, however often it registers.
        if !backup
            .defaults
            .iter()
            .any(|r| r.file == file && r.mime == mime)
        {
            backup.defaults.push(Replaced {
                file: file.clone(),
                mime: mime.to_owned(),
                previous: current.clone(),
            });
        }
        let value = ours_first(current.as_deref(), desktop_id);
        edits.set(&file, mime, Some(&value))?;
    }
    let service = places.service_file();
    let ours = service_text(exe, arg);
    let found = read_optional(&service)?;
    let write_service = found.as_deref() != Some(ours.as_str());
    if let Some(text) = found.filter(|t| !is_ours(t))
        && backup.service.is_none()
    {
        backup.service = Some(text);
    }
    if backup != before {
        save(&places.backup, &backup)?;
    }
    let mut changed = Changed {
        files: edits.write()?,
        left_alone: 0,
    };
    if write_service {
        write_atomically(&service, &ours)?;
        changed.files += 1;
    }
    Ok(changed)
}

/// Puts back what [`register`] replaced (by the record; a default the user changed since stays),
/// removes Arke's activation file, and the record. Without a record only Arke's activation file
/// goes, if it is there. Blocking file work.
pub fn unregister(places: &Places, desktop_id: &str) -> io::Result<Changed> {
    let backup = load::<Backup>(&places.backup)?;
    let mut changed = Changed::default();
    let mut edits = Edits::of(DEFAULTS);
    for replaced in backup.iter().flat_map(|b| &b.defaults) {
        let text = edits.text(&replaced.file)?;
        if default_value(text, &replaced.mime).and_then(first_id) == Some(desktop_id) {
            edits.set(&replaced.file, &replaced.mime, replaced.previous.as_deref())?;
        } else {
            changed.left_alone += 1;
        }
    }
    changed.files += edits.write()?;
    let service = places.service_file();
    if read_optional(&service)?.is_some_and(|text| is_ours(&text)) {
        match backup.as_ref().and_then(|b| b.service.as_deref()) {
            Some(previous) => write_atomically(&service, previous)?,
            None => std::fs::remove_file(&service)?,
        }
        changed.files += 1;
    }
    if backup.is_some() {
        std::fs::remove_file(&places.backup)?;
    }
    Ok(changed)
}

/// The app that opens folders by the user's own lists (the one that counts), as its desktop file
/// id; `None` when they name none, and the system's lists decide. Reads them.
pub fn user_default(places: &Places) -> Option<String> {
    let mime = FOLDER_TYPES[0];
    let file = places.counting_list(mime).ok()?;
    let text = read_optional(&file).ok()??;
    default_value(&text, mime)
        .and_then(first_id)
        .map(str::to_owned)
}

/// Whether the activation file for the file manager is Arke's. Reads it.
pub fn service_is_ours(places: &Places) -> bool {
    read_optional(&places.service_file())
        .ok()
        .flatten()
        .is_some_and(|text| is_ours(&text))
}

/// The default for `mime` in the `mimeapps.list` text `text`.
fn default_value<'t>(text: &'t str, mime: &str) -> Option<&'t str> {
    value(text, DEFAULTS, mime)
}

/// The first desktop file id of a value (`a.desktop;b.desktop;`).
fn first_id(value: &str) -> Option<&str> {
    value.split(';').map(str::trim).find(|id| !id.is_empty())
}

/// `id` first, then the ids of `current` but `id`, so the apps chosen before still open folders
/// when `id` is no longer installed.
fn ours_first(current: Option<&str>, id: &str) -> String {
    let mut out = format!("{id};");
    let others = current
        .into_iter()
        .flat_map(|v| v.split(';'))
        .map(str::trim)
        .filter(|other| !other.is_empty() && *other != id);
    for other in others {
        out.push_str(other);
        out.push(';');
    }
    out
}

/// The activation file that starts `exe arg` for the file manager's bus name.
fn service_text(exe: &Path, arg: &str) -> String {
    format!(
        "{MARK}\n[D-BUS Service]\nName={}\nExec={} {}\n",
        super::file_manager_service::NAME,
        exec_word(exe.as_os_str()),
        exec_word(OsStr::new(arg)),
    )
}

/// Whether the activation file text `text` is one Arke wrote.
fn is_ours(text: &str) -> bool {
    text.lines().next() == Some(MARK)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ARKE: &str = "io.github.koimsurai.Arke.desktop";

    fn with_default(text: &str, mime: &str, value: Option<&str>) -> String {
        super::super::desktop_config::with_value(text, DEFAULTS, mime, value)
    }

    fn places(root: &Path, desktops: &[&str]) -> Places {
        Places {
            config_home: root.join("config"),
            desktops: desktops.iter().map(|d| (*d).to_owned()).collect(),
            services: root.join("data/dbus-1/services"),
            backup: root.join("arke/folder-handler.json"),
        }
    }

    fn put(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn read(path: &Path) -> String {
        std::fs::read_to_string(path).unwrap_or_default()
    }

    #[test]
    fn defaults_read_the_last_value_of_their_group_only() {
        let text = "[Added Associations]\ninode/directory=x.desktop;\n\
                    [Default Applications]\n# inode/directory=c.desktop\n\
                    inode/directory = a.desktop;\ninode/directory=b.desktop;\n";
        assert_eq!(default_value(text, "inode/directory"), Some("b.desktop;"));
        assert_eq!(default_value(text, "text/plain"), None);
        assert_eq!(first_id(" ;a.desktop;b.desktop;"), Some("a.desktop"));
        assert_eq!(first_id(""), None);
    }

    #[test]
    fn arke_goes_first_and_the_apps_before_stay_behind_it() {
        assert_eq!(ours_first(None, ARKE), format!("{ARKE};"));
        assert_eq!(
            ours_first(Some(&format!("a.desktop;{ARKE};b.desktop")), ARKE),
            format!("{ARKE};a.desktop;b.desktop;")
        );
    }

    #[test]
    fn setting_a_default_keeps_every_other_line() {
        let text = "# mine\n[Default Applications]\ntext/plain=gedit.desktop;\n\n\
                    [Added Associations]\nimage/png=eog.desktop;\n";
        let set = with_default(text, "inode/directory", Some("arke.desktop;"));
        assert_eq!(
            set,
            "# mine\n[Default Applications]\ntext/plain=gedit.desktop;\n\
             inode/directory=arke.desktop;\n\n[Added Associations]\nimage/png=eog.desktop;\n"
        );
        // Replaced in place, and taken out again.
        let replaced = with_default(&set, "inode/directory", Some("b.desktop;"));
        assert!(replaced.contains("text/plain=gedit.desktop;\ninode/directory=b.desktop;\n"));
        assert_eq!(with_default(&set, "inode/directory", None), text);
    }

    #[test]
    fn a_missing_group_is_added_and_a_key_given_twice_is_left_once() {
        assert_eq!(
            with_default("", "inode/directory", Some("a;")),
            "[Default Applications]\ninode/directory=a;\n"
        );
        assert_eq!(
            with_default("[Added Associations]\nx=y;", "inode/directory", Some("a;")),
            "[Added Associations]\nx=y;\n\n[Default Applications]\ninode/directory=a;\n"
        );
        assert_eq!(
            with_default(
                "[Default Applications]\ninode/directory=a;\nx=y;\ninode/directory=b;\n",
                "inode/directory",
                Some("c;")
            ),
            "[Default Applications]\ninode/directory=c;\nx=y;\n"
        );
        // Nothing to take out, nothing added.
        assert_eq!(with_default("", "inode/directory", None), "");
    }

    #[test]
    fn registering_writes_where_it_counts_and_turning_off_puts_it_back() {
        let dir = tempfile::tempdir().unwrap();
        let places = places(dir.path(), &["gnome"]);
        let list = places.config_home.join("mimeapps.list");
        let before = "[Default Applications]\ninode/directory=org.gnome.Nautilus.desktop;\n\
                      text/plain=gedit.desktop;\n";
        put(&list, before);
        let exe = Path::new("/opt/arke/arke");
        let done = register(&places, ARKE, exe, "--file-manager-service").unwrap();
        assert_eq!(done.files, 2);
        let text = read(&list);
        assert_eq!(
            default_value(&text, "inode/directory"),
            Some(format!("{ARKE};org.gnome.Nautilus.desktop;").as_str())
        );
        assert_eq!(
            default_value(&text, "x-directory/normal"),
            Some(format!("{ARKE};").as_str())
        );
        assert_eq!(default_value(&text, "text/plain"), Some("gedit.desktop;"));
        assert_eq!(user_default(&places).as_deref(), Some(ARKE));
        assert!(service_is_ours(&places));
        assert!(
            read(&places.service_file()).contains("Exec=/opt/arke/arke --file-manager-service\n")
        );
        // Again: nothing to write, and the record still holds the first values.
        assert_eq!(
            register(&places, ARKE, exe, "--file-manager-service")
                .unwrap()
                .files,
            0
        );
        let done = unregister(&places, ARKE).unwrap();
        assert_eq!((done.files, done.left_alone), (2, 0));
        assert_eq!(read(&list), before);
        assert!(!places.service_file().exists());
        assert!(!places.backup.exists());
    }

    #[test]
    fn the_desktops_own_list_wins_when_it_names_a_default() {
        let dir = tempfile::tempdir().unwrap();
        let places = places(dir.path(), &["x-cinnamon", "gnome"]);
        let own = places.config_home.join("gnome-mimeapps.list");
        let general = places.config_home.join("mimeapps.list");
        put(
            &own,
            "[Default Applications]\ninode/directory=nemo.desktop;\n",
        );
        put(
            &general,
            "[Default Applications]\ninode/directory=thunar.desktop;\n",
        );
        register(&places, ARKE, Path::new("/a"), "--s").unwrap();
        assert_eq!(
            default_value(&read(&own), "inode/directory"),
            Some(format!("{ARKE};nemo.desktop;").as_str())
        );
        // The general list stays for folders; the older type goes there, where nothing set it.
        let text = read(&general);
        assert_eq!(
            default_value(&text, "inode/directory"),
            Some("thunar.desktop;")
        );
        assert_eq!(
            default_value(&text, "x-directory/normal"),
            Some(format!("{ARKE};").as_str())
        );
        assert_eq!(user_default(&places).as_deref(), Some(ARKE));
        unregister(&places, ARKE).unwrap();
        assert_eq!(
            read(&own),
            "[Default Applications]\ninode/directory=nemo.desktop;\n"
        );
        assert_eq!(
            read(&general),
            "[Default Applications]\ninode/directory=thunar.desktop;\n"
        );
    }

    #[test]
    fn a_default_the_user_changed_since_stays() {
        let dir = tempfile::tempdir().unwrap();
        let places = places(dir.path(), &[]);
        let list = places.config_home.join("mimeapps.list");
        register(&places, ARKE, Path::new("/a"), "--s").unwrap();
        let text = with_default(&read(&list), "inode/directory", Some("dolphin.desktop;"));
        put(&list, &text);
        let done = unregister(&places, ARKE).unwrap();
        assert_eq!(done.left_alone, 1);
        let text = read(&list);
        assert_eq!(
            default_value(&text, "inode/directory"),
            Some("dolphin.desktop;")
        );
        // Arke's own entry for the other type had nothing before it: it goes.
        assert_eq!(default_value(&text, "x-directory/normal"), None);
    }

    #[test]
    fn another_activation_file_is_kept_and_put_back() {
        let dir = tempfile::tempdir().unwrap();
        let places = places(dir.path(), &[]);
        let theirs = "[D-BUS Service]\nName=org.freedesktop.FileManager1\nExec=/usr/bin/nemo\n";
        put(&places.service_file(), theirs);
        register(&places, ARKE, Path::new("/a"), "--s").unwrap();
        assert!(service_is_ours(&places));
        unregister(&places, ARKE).unwrap();
        assert_eq!(read(&places.service_file()), theirs);
        // Without a record, only Arke's own file goes.
        assert_eq!(unregister(&places, ARKE).unwrap().files, 0);
        assert_eq!(read(&places.service_file()), theirs);
    }

    #[test]
    fn exec_words_are_quoted_when_the_bus_would_split_them() {
        assert_eq!(exec_word(OsStr::new("/usr/bin/arke")), "/usr/bin/arke");
        assert_eq!(
            exec_word(OsStr::new("/home/a b/it's/arke")),
            r"'/home/a b/it'\''s/arke'"
        );
        assert_eq!(exec_word(OsStr::new("")), "''");
    }
}
