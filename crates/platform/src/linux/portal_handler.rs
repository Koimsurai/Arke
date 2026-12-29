// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! Arke as the one who shows the desktop portal's file dialogs (`portal.rs` answers them): what
//! tells xdg-desktop-portal so, and putting back what was there before.
//!
//! - `arke.portal` in the user's data folder says that Arke can. Until 1.20.0 the portal reads
//!   the system's folder only ([`Support::SystemFolder`]): there a copy of it goes in
//!   [`SYSTEM_PORTALS`], which takes an administrator. No package of Arke's may bring that file:
//!   a desktop whose configuration says `default=*` takes the first of them by name.
//! - The session bus's activation file starts Arke for a dialog when none runs. It goes through a
//!   small script that takes all of this away again once Arke is no longer there: without it, a
//!   deleted Arke would leave every program without file dialogs.
//! - `portals.conf` chooses Arke, for file dialogs alone. The portal reads the first such file it
//!   finds and, until 1.21, no other. So Arke changes the user's when there is one that counts,
//!   and otherwise makes one that begins as the system's: with that one line alone, screen sharing
//!   and the rest would lose what the desktop chose for them. The line names Arke only; with a
//!   second name behind it 1.18 finds nobody, and with Arke's `.portal` gone all of them go on to
//!   the desktop's own.
//!
//! The portal reads all this when it starts ([`super::portal::restart`]).

use std::ffi::OsStr;
use std::io;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde::{Deserialize, Serialize};

use super::desktop_config::{Edits, exec_word, load, read_optional, save, value, write_atomically};

/// Where every xdg-desktop-portal looks for who can show dialogs.
pub const SYSTEM_PORTALS: &str = "/usr/share/xdg-desktop-portal/portals";

/// Arke's file in there, and in the user's own folder.
const PORTAL_FILE: &str = "arke.portal";

/// The portal's folder in each data and configuration folder.
const PORTAL_DIR: &str = "xdg-desktop-portal";

/// The group of `portals.conf` that says who shows what, and the key of the file dialogs.
const PREFERRED: &str = "[preferred]";
const FILE_CHOOSER: &str = "org.freedesktop.impl.portal.FileChooser";

/// Arke's name in it: that of [`PORTAL_FILE`].
const ARKE: &str = "arke";

/// The first line of the files Arke wrote: only such a file is Arke's to remove.
const MARK: &str = "# Written by Arke, which shows the file dialogs while \"Choose files in Arke\" \
                    is on; it removes this file when that is turned off.";

/// Environment variables with which a system says itself where the portal looks (NixOS, tests).
const FIXED_BY: [&str; 2] = ["XDG_DESKTOP_PORTAL_DIR", "NIX_XDG_DESKTOP_PORTAL_DIR"];

/// Where the registration goes: [`Places::user`] for this user; tests point it at a temp folder.
#[derive(Clone, Debug)]
pub struct Places {
    /// `$XDG_CONFIG_HOME`.
    pub config_home: PathBuf,
    /// `$XDG_DATA_HOME`.
    pub data_home: PathBuf,
    /// Where the portal's configuration may be besides `config_home`, in the order it looks.
    pub system_dirs: Vec<PathBuf>,
    /// The session's desktops, lowercase: `<desktop>-portals.conf` comes before `portals.conf`.
    pub desktops: Vec<String>,
    /// Arke's record of what it replaced.
    pub backup: PathBuf,
}

impl Places {
    /// This user's folders, with Arke's record at `backup`; `None` without a home folder.
    pub fn user(backup: PathBuf) -> Option<Self> {
        let config = super::xdg::config_dirs().into_iter().skip(1);
        let data = super::xdg::data_dirs().into_iter();
        Some(Self {
            config_home: super::xdg::config_home()?,
            data_home: super::xdg::data_home()?,
            system_dirs: (config.chain([PathBuf::from("/etc")]))
                .chain(data)
                .chain([PathBuf::from("/usr/share")])
                .collect(),
            desktops: super::xdg::current_desktops(),
            backup,
        })
    }

    /// The user's file that says Arke can show file dialogs.
    pub fn portal_file(&self) -> PathBuf {
        let dir = self.data_home.join(PORTAL_DIR).join("portals");
        dir.join(PORTAL_FILE)
    }

    /// What the bus starts for a dialog.
    fn script(&self) -> PathBuf {
        self.data_home.join(PORTAL_DIR).join("arke-portal.sh")
    }

    fn service_file(&self) -> PathBuf {
        let services = self.data_home.join("dbus-1").join("services");
        services.join(format!("{}.service", super::portal::NAME))
    }

    /// The portal's configuration files in one of its folders, in the order it takes them.
    fn configs(&self, dir: &Path) -> impl Iterator<Item = PathBuf> {
        let dir = dir.join(PORTAL_DIR);
        let own = self.desktops.iter().map(|d| format!("{d}-portals.conf"));
        (own.chain(["portals.conf".to_owned()]))
            .map(|name| dir.join(name))
            .collect::<Vec<_>>()
            .into_iter()
    }

    /// The user's configuration file that counts, if there is one.
    fn user_config(&self) -> Option<PathBuf> {
        self.configs(&self.config_home).find(|file| file.is_file())
    }

    /// The configuration in use without one of the user's.
    fn system_config(&self) -> io::Result<Option<String>> {
        let mut files = self.system_dirs.iter().flat_map(|dir| self.configs(dir));
        files
            .find_map(|file| read_optional(&file).transpose())
            .transpose()
    }
}

/// What Arke replaced, to put back.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Backup {
    /// The user's files Arke chose itself in, and who they named before.
    #[serde(default)]
    replaced: Vec<Replaced>,
    /// The files that weren't there, as Arke wrote them.
    #[serde(default)]
    made: Vec<Made>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Replaced {
    file: PathBuf,
    previous: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Made {
    file: PathBuf,
    text: String,
}

/// What [`register`] or [`unregister`] did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Changed {
    /// Files written or removed.
    pub files: usize,
    /// Whether the portal has to start again to know.
    pub portal: bool,
}

/// Makes the portal ask Arke for file dialogs, `exe arg` started for one while no Arke runs. A
/// registration that is there already writes nothing. Blocking file work.
pub fn register(places: &Places, exe: &Path, arg: &str) -> io::Result<Changed> {
    let mut changed = Changed::default();
    let mut backup = load::<Backup>(&places.backup)?.unwrap_or_default();
    let before = backup.clone();

    // Who can, before who does.
    if write_own(&places.portal_file(), &portal_text())? {
        changed.files += 1;
        changed.portal = true;
    }

    let mut edits = Edits::of(PREFERRED);
    let mut to_write = None;
    if let Some(file) = places.user_config() {
        let previous = value(edits.text(&file)?, PREFERRED, FILE_CHOOSER).map(str::to_owned);
        if previous.as_deref() != Some(ARKE) {
            let known = backup.replaced.iter().any(|r| r.file == file)
                || backup.made.iter().any(|m| m.file == file);
            if !known {
                let file = file.clone();
                backup.replaced.push(Replaced { file, previous });
            }
            edits.set(&file, FILE_CHOOSER, Some(ARKE))?;
        }
    } else {
        // For this desktop only: another one's own choices stay in use there.
        let file = (places.configs(&places.config_home).next())
            .ok_or_else(|| io::Error::other("no name for the configuration"))?;
        let system = places.system_config()?.unwrap_or_default();
        let text = super::desktop_config::with_value(&system, PREFERRED, FILE_CHOOSER, Some(ARKE));
        let text = format!("{MARK}\n{text}");
        backup.made.retain(|made| made.file != file);
        let made = Made { file, text };
        backup.made.push(made.clone());
        to_write = Some(made);
    }
    if backup != before {
        save(&places.backup, &backup)?;
    }

    // The script names the files to clean, so after they are known.
    let script = script_text(places, exe, arg, &backup);
    changed.files += usize::from(write_own(&places.script(), &script)?);
    changed.files += usize::from(write_own(&places.service_file(), &service_text(places))?);

    // Last: from here on the portal asks Arke.
    let mut chosen = edits.write()?;
    if let Some(Made { file, text }) = to_write {
        write_atomically(&file, &text)?;
        chosen += 1;
    }
    changed.files += chosen;
    changed.portal |= chosen > 0;
    Ok(changed)
}

/// Puts back what [`register`] replaced (by the record; a choice the user made since stays) and
/// takes Arke's files away, but the one in the system's folder ([`system_file`]). Blocking file
/// work.
pub fn unregister(places: &Places) -> io::Result<Changed> {
    let mut changed = Changed::default();
    let backup = load::<Backup>(&places.backup)?;
    let (replaced, made) = backup
        .as_ref()
        .map_or((&[][..], &[][..]), |b| (&b.replaced, &b.made));
    let mut edits = Edits::of(PREFERRED);
    for Made { file, text } in made {
        if read_optional(file)?.as_ref() == Some(text) {
            std::fs::remove_file(file)?;
            changed.files += 1;
            changed.portal = true;
        } else if value(edits.text(file)?, PREFERRED, FILE_CHOOSER) == Some(ARKE) {
            // The user's by now, but for the line.
            edits.set(file, FILE_CHOOSER, None)?;
        }
    }
    for Replaced { file, previous } in replaced {
        if value(edits.text(file)?, PREFERRED, FILE_CHOOSER) == Some(ARKE) {
            edits.set(file, FILE_CHOOSER, previous.as_deref())?;
        }
    }
    let restored = edits.write()?;
    changed.files += restored;
    changed.portal |= restored > 0;
    for file in [places.portal_file(), places.service_file(), places.script()] {
        if read_optional(&file)?.is_some_and(|text| is_ours(&text)) {
            std::fs::remove_file(&file)?;
            changed.files += 1;
            changed.portal = true;
        }
    }
    if backup.is_some() {
        std::fs::remove_file(&places.backup)?;
    }
    Ok(changed)
}

/// Whether the bus would start Arke for a dialog. Reads a file.
pub fn is_registered(places: &Places) -> bool {
    (read_optional(&places.service_file()).ok().flatten()).is_some_and(|text| is_ours(&text))
}

/// Arke's file in the system's folder, while it is there. Reads it.
pub fn system_file() -> Option<PathBuf> {
    let file = Path::new(SYSTEM_PORTALS).join(PORTAL_FILE);
    let ours = |text: String| is_ours(&text);
    (read_optional(&file).ok().flatten().is_some_and(ours)).then_some(file)
}

/// Writes the user's file that says Arke can, for a copy of it to go in the system's folder.
pub fn write_portal_file(places: &Places) -> io::Result<PathBuf> {
    let file = places.portal_file();
    write_own(&file, &portal_text())?;
    Ok(file)
}

/// How this system's portal can be told about Arke.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Support {
    /// By files of the user's.
    UserFolder,
    /// It reads who can only from the system's folder.
    SystemFolder,
    /// There is no portal.
    NoPortal,
    /// It chooses by itself and can't be told; its version, where it says one.
    TooOld(Option<String>),
    /// The system says itself what the portal has.
    Fixed,
}

/// Looks for the portal and asks its version. Runs a program: background thread.
pub fn support(places: &Places) -> Support {
    if FIXED_BY.iter().any(|name| std::env::var_os(name).is_some()) {
        return Support::Fixed;
    }
    let dirs = (places.system_dirs.iter()).map(|dir| dir.join("dbus-1").join("services"));
    let service = dirs
        .map(|dir| dir.join(format!("{}.service", super::portal::FRONTEND)))
        .find_map(|file| read_optional(&file).ok().flatten());
    let program = service.as_deref().and_then(|text| {
        let exec = value(text, "[D-BUS Service]", "Exec")?;
        exec.split_whitespace().next().map(PathBuf::from)
    });
    let Some(program) = program.filter(|program| program.is_file()) else {
        return Support::NoPortal;
    };
    let said = Command::new(program)
        .arg("--version")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output();
    let said = said.map(|out| String::from_utf8_lossy(&out.stdout).into_owned());
    by_version(said.unwrap_or_default().split_whitespace().last())
}

/// `portals.conf` came with 1.17, and the user's own folder with 1.20.1.
fn by_version(version: Option<&str>) -> Support {
    let mut parts = version
        .unwrap_or_default()
        .split('.')
        .map(str::parse::<u32>);
    let mut part = || parts.next().and_then(Result::ok);
    let parsed = part().zip(part()).map(|(a, b)| (a, b, part().unwrap_or(0)));
    match parsed {
        Some(v) if v >= (1, 20, 1) => Support::UserFolder,
        Some(v) if v >= (1, 17, 0) => Support::SystemFolder,
        _ => Support::TooOld(parsed.and(version).map(str::to_owned)),
    }
}

fn portal_text() -> String {
    format!(
        "{MARK}\n[portal]\nDBusName={}\nInterfaces={FILE_CHOOSER};\n",
        super::portal::NAME
    )
}

fn service_text(places: &Places) -> String {
    format!(
        "{MARK}\n[D-BUS Service]\nName={}\nExec=/bin/sh {}\n",
        super::portal::NAME,
        exec_word(places.script().as_os_str()),
    )
}

/// Starts Arke, or cleans up after one that is gone. A file of its own rather than words in the
/// activation file: the buses don't agree about `$` there.
fn script_text(places: &Places, exe: &Path, arg: &str, backup: &Backup) -> String {
    let word = |path: &Path| exec_word(path.as_os_str());
    let configs = (backup.replaced.iter().map(|r| &r.file))
        .chain(backup.made.iter().map(|m| &m.file))
        .map(|file| word(file))
        .collect::<Vec<_>>()
        .join(" ");
    format!(
        "{MARK}\n\
         arke={exe}\n\
         [ -x \"$arke\" ] && exec \"$arke\" {arg}\n\
         # Arke is gone: the desktop shows its own file dialogs again.\n\
         sed -i --follow-symlinks '/^{key}={ARKE}$/d' {configs}\n\
         rm -f {portal} {service} \"$0\"\n\
         systemctl --user try-restart xdg-desktop-portal.service\n",
        exe = word(exe),
        arg = exec_word(OsStr::new(arg)),
        key = FILE_CHOOSER.replace('.', "\\."),
        portal = word(&places.portal_file()),
        service = word(&places.service_file()),
    )
}

/// Writes a file that is all Arke's; whether it had to. Everyone may read it: the portal reads
/// the copy an administrator makes of one as the user.
fn write_own(file: &Path, text: &str) -> io::Result<bool> {
    if read_optional(file)?.as_deref() == Some(text) {
        return Ok(false);
    }
    write_atomically(file, text)?;
    std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o644))?;
    Ok(true)
}

fn is_ours(text: &str) -> bool {
    text.lines().next() == Some(MARK)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn places(root: &Path) -> Places {
        Places {
            config_home: root.join("config"),
            data_home: root.join("data"),
            system_dirs: vec![root.join("etc"), root.join("usr")],
            desktops: vec!["ubuntu".into(), "gnome".into()],
            backup: root.join("arke/file-dialogs.json"),
        }
    }

    fn put(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn read(path: &Path) -> String {
        std::fs::read_to_string(path).unwrap_or_default()
    }

    /// Every file under `root`, with its text.
    fn all(root: &Path) -> Vec<(PathBuf, String)> {
        let mut out = Vec::new();
        let mut dirs = vec![root.to_path_buf()];
        while let Some(dir) = dirs.pop() {
            for entry in std::fs::read_dir(dir).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    dirs.push(path);
                } else {
                    out.push((path.clone(), read(&path)));
                }
            }
        }
        out.sort();
        out
    }

    const EXE: &str = "/opt/my arke/arke";

    #[test]
    fn a_new_choice_keeps_what_the_system_chose_for_the_rest() {
        let root = tempfile::tempdir().unwrap();
        let places = places(root.path());
        put(
            &root
                .path()
                .join("usr/xdg-desktop-portal/gnome-portals.conf"),
            "[preferred]\ndefault=gnome;gtk;\norg.freedesktop.impl.portal.Secret=gnome-keyring;\n",
        );
        put(
            &root.path().join("usr/xdg-desktop-portal/portals.conf"),
            "[preferred]\ndefault=other\n",
        );
        let before = all(root.path());
        let changed = register(&places, Path::new(EXE), "--portal-service").unwrap();
        assert!(changed.portal);
        let made = (places.config_home).join("xdg-desktop-portal/ubuntu-portals.conf");
        assert_eq!(
            read(&made),
            format!(
                "{MARK}\n[preferred]\ndefault=gnome;gtk;\n\
                 org.freedesktop.impl.portal.Secret=gnome-keyring;\n{FILE_CHOOSER}=arke\n"
            )
        );
        assert!(is_registered(&places));
        // Again: nothing to do.
        let again = register(&places, Path::new(EXE), "--portal-service").unwrap();
        assert_eq!(again, Changed::default());
        // An Arke that moved: the portal needn't know.
        let moved = register(&places, Path::new("/usr/bin/arke"), "--portal-service").unwrap();
        assert!(moved.files == 1 && !moved.portal, "{moved:?}");

        assert!(unregister(&places).unwrap().portal);
        assert_eq!(all(root.path()), before);
        assert!(!is_registered(&places));
        assert_eq!(unregister(&places).unwrap(), Changed::default());
    }

    #[test]
    fn the_users_own_file_changes_in_one_line() {
        let root = tempfile::tempdir().unwrap();
        let places = places(root.path());
        let dir = places.config_home.join("xdg-desktop-portal");
        // The desktop's own comes first.
        put(&dir.join("portals.conf"), "[preferred]\ndefault=gtk\n");
        let text =
            "# mine\n[preferred]\ndefault=gnome\norg.freedesktop.impl.portal.FileChooser=kde\n";
        put(&dir.join("gnome-portals.conf"), text);
        let before = all(root.path());
        register(&places, Path::new(EXE), "--portal-service").unwrap();
        let changed = text.replace("FileChooser=kde", "FileChooser=arke");
        assert_eq!(read(&dir.join("gnome-portals.conf")), changed);
        unregister(&places).unwrap();
        assert_eq!(all(root.path()), before);
    }

    #[test]
    fn what_the_user_changed_since_stays() {
        let root = tempfile::tempdir().unwrap();
        let places = places(root.path());
        register(&places, Path::new(EXE), "--portal-service").unwrap();
        let made = (places.config_home).join("xdg-desktop-portal/ubuntu-portals.conf");
        // A line added to the file Arke made: it stays without Arke's.
        put(&made, &format!("{}default=kde\n", read(&made)));
        unregister(&places).unwrap();
        assert_eq!(read(&made), format!("{MARK}\n[preferred]\ndefault=kde\n"));

        // Another choice than Arke.
        register(&places, Path::new(EXE), "--portal-service").unwrap();
        let other = read(&made).replace("FileChooser=arke", "FileChooser=gtk");
        put(&made, &other);
        unregister(&places).unwrap();
        assert_eq!(read(&made), other);
    }

    /// The script the bus runs, run: with Arke there it is started, without it all goes.
    #[test]
    fn a_deleted_arke_leaves_nothing_behind() {
        let root = tempfile::tempdir().unwrap();
        let places = places(root.path());
        let exe = root.path().join("it's arke");
        put(&exe, "#!/bin/sh\necho \"started $1\"\n");
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        register(&places, &exe, "--portal-service").unwrap();
        let run = || {
            let mut sh = Command::new("/bin/sh");
            // No systemctl: the tests leave this session's portal alone.
            sh.arg(places.script()).env("PATH", root.path().join("bin"));
            sh.stderr(Stdio::null()).output().unwrap()
        };
        std::fs::create_dir(root.path().join("bin")).unwrap();
        for tool in ["sed", "rm"] {
            let found = ["/usr/bin", "/bin"].map(|dir| Path::new(dir).join(tool));
            let found = found.iter().find(|path| path.exists()).unwrap();
            std::os::unix::fs::symlink(found, root.path().join("bin").join(tool)).unwrap();
        }
        assert_eq!(run().stdout, b"started --portal-service\n");
        assert!(is_registered(&places));

        std::fs::remove_file(&exe).unwrap();
        run();
        assert!(!is_registered(&places));
        assert!(!places.portal_file().exists() && !places.script().exists());
        let made = (places.config_home).join("xdg-desktop-portal/ubuntu-portals.conf");
        assert_eq!(read(&made), format!("{MARK}\n[preferred]\n"));
    }

    #[test]
    fn versions_say_how_the_portal_is_told() {
        assert_eq!(by_version(Some("1.22.2")), Support::UserFolder);
        assert_eq!(by_version(Some("1.20.1")), Support::UserFolder);
        assert_eq!(by_version(Some("2.0")), Support::UserFolder);
        assert_eq!(by_version(Some("1.20.0")), Support::SystemFolder);
        assert_eq!(by_version(Some("1.18.4")), Support::SystemFolder);
        let old = Support::TooOld(Some("1.14.4".into()));
        assert_eq!(by_version(Some("1.14.4")), old);
        assert_eq!(by_version(Some("what?")), Support::TooOld(None));
        assert_eq!(by_version(None), Support::TooOld(None));
    }
}
