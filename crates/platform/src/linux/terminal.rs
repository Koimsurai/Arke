// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! The user's terminal, and how to start it in a folder or running a program: each terminal
//! takes these its own way.

use std::borrow::Cow;
use std::collections::HashSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// A terminal found on this machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Terminal {
    program: PathBuf,
    style: Style,
}

/// How a terminal is told its folder and the program to run.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Style {
    /// Its folder: the argument that comes before it (`--working-directory=`, or `--workdir` as
    /// its own word when the text ends with a space); `None` when it starts in the current one.
    dir: Option<Cow<'static, str>>,
    /// What comes before the program to run (`--`, `-e`); nothing when the program follows.
    run: Option<Cow<'static, str>>,
}

/// Terminals by program name, the order the desktops' own come in when none says otherwise: those
/// whose desktop entry doesn't say how they are told ([`declared`]).
static KNOWN: [(&str, Style); 13] = [
    ("xdg-terminal-exec", style(Some("--dir="), None)),
    ("ptyxis", style(Some("--working-directory="), Some("--"))),
    ("kgx", style(Some("--working-directory="), Some("-e"))),
    (
        "gnome-terminal",
        style(Some("--working-directory="), Some("--")),
    ),
    ("konsole", style(Some("--workdir "), Some("-e"))),
    (
        "xfce4-terminal",
        style(Some("--working-directory="), Some("-x")),
    ),
    (
        "mate-terminal",
        style(Some("--working-directory="), Some("-x")),
    ),
    (
        "lxterminal",
        style(Some("--working-directory="), Some("-e")),
    ),
    ("x-terminal-emulator", style(None, Some("-e"))),
    ("kitty", style(Some("--directory="), None)),
    ("alacritty", style(Some("--working-directory "), Some("-e"))),
    ("foot", style(Some("--working-directory="), None)),
    ("wezterm", style(Some("start --cwd "), Some("--"))),
];

/// The terminal taken last, when there is no other: it comes with X.
const LAST: &str = "xterm";

/// How a terminal nothing is known of is told: by the flag nearly all of them take.
const UNKNOWN: Style = style(None, Some("-e"));

const fn style(dir: Option<&'static str>, run: Option<&'static str>) -> Style {
    const fn text(word: Option<&'static str>) -> Option<Cow<'static, str>> {
        match word {
            Some(word) => Some(Cow::Borrowed(word)),
            None => None,
        }
    }
    Style {
        dir: text(dir),
        run: text(run),
    }
}

/// The terminals whose desktop entries say how they are told their folder and program, by the
/// default terminal specification `xdg-terminal-exec` goes by (Ghostty's do, #2965): the name of
/// the program of each and its way. Reads every entry in the `applications` folders `dirs`, the
/// most important first.
fn declared(dirs: &[PathBuf]) -> Vec<(String, Style)> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for dir in dirs {
        let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|e| e == "desktop"))
            .collect();
        entries.sort();
        for path in entries {
            // The same entry in a more important folder stands for this one.
            if seen.insert(path.file_name().map(ToOwned::to_owned))
                && let Ok(text) = std::fs::read_to_string(&path)
            {
                out.extend(way_of(&text));
            }
        }
    }
    out
}

/// The program and the way of the terminal whose desktop entry `text` is; `None` for another app,
/// or a terminal that doesn't say.
fn way_of(text: &str) -> Option<(String, Style)> {
    let groups = super::file_actions::groups(text);
    let (_, fields) = groups.iter().find(|(name, _)| *name == "Desktop Entry")?;
    let get = |key: &str| {
        let value = fields.iter().find(|(k, _)| *k == key)?.1;
        Some(super::apps::unescape(value))
    };
    // The keys lose their `X-` when the specification is final.
    let argument = |key: &str| get(&format!("X-{key}")).or_else(|| get(key));
    let is_terminal = get("Categories")?
        .split(';')
        .any(|category| category == "TerminalEmulator");
    // What a Flatpak's entry runs is `flatpak`.
    if !is_terminal || get("Hidden").is_some_and(|v| v == "true") || get("X-Flatpak").is_some() {
        return None;
    }
    let run = argument("TerminalArgExec")?;
    let dir = argument("TerminalArgDir").filter(|dir| !dir.is_empty());
    // The program alone: what else the entry starts it with is for the application menu. Ghostty's
    // has it use the window that is open, and forget the folder.
    let program = super::apps::split_exec(&get("Exec")?)?.into_iter().next()?;
    let style = Style {
        // One that doesn't end with a `=` is a word of its own.
        dir: dir.map(|dir| if dir.ends_with('=') { dir } else { dir + " " }.into()),
        run: Some(run).filter(|run| !run.is_empty()).map(Cow::Owned),
    };
    Some((program, style))
}

impl Terminal {
    /// The user's terminal: `$TERMINAL`, `xdg-terminal-exec` (the coming standard), the
    /// desktop's own, the Debian family's `x-terminal-emulator`, then any known one installed, or
    /// one whose desktop entry says how it is told.
    pub fn find() -> Option<Self> {
        let declared = || {
            let dirs: Vec<PathBuf> = super::xdg::data_dirs()
                .into_iter()
                .map(|dir| dir.join("applications"))
                .collect();
            declared(&dirs)
        };
        let named = |name: &str| {
            let program = super::apps::find_program(name)?;
            let file = Path::new(name).file_name()?;
            let known = KNOWN.iter().find(|(n, _)| *n == file);
            let style = known.map(|(_, style)| style.clone()).or_else(|| {
                declared()
                    .into_iter()
                    .find(|(program, _)| Path::new(program).file_name() == Some(file))
                    .map(|(_, style)| style)
            });
            Some(Self {
                program,
                style: style.unwrap_or(UNKNOWN),
            })
        };
        if let Some(terminal) = std::env::var("TERMINAL").ok().and_then(|t| named(t.trim())) {
            return Some(terminal);
        }
        let desktops = super::xdg::current_desktops();
        let own: &[&str] = if desktops.iter().any(|d| d == "kde") {
            &["konsole"]
        } else if desktops.iter().any(|d| d == "xfce") {
            &["xfce4-terminal"]
        } else if desktops.iter().any(|d| d == "mate") {
            &["mate-terminal"]
        } else if desktops.iter().any(|d| d == "lxqt" || d == "lxde") {
            &["qterminal", "lxterminal"]
        } else {
            &["ptyxis", "kgx", "gnome-terminal"]
        };
        ["xdg-terminal-exec"]
            .iter()
            .chain(own)
            .chain(["x-terminal-emulator"].iter())
            .chain(KNOWN.iter().map(|(n, _)| n))
            .find_map(|n| named(n))
            .or_else(|| {
                declared().into_iter().find_map(|(program, style)| {
                    let program = super::apps::find_program(&program)?;
                    Some(Self { program, style })
                })
            })
            .or_else(|| named(LAST))
    }

    /// The command line that opens a terminal in `dir`, running `program` when there is one
    /// (else the user's shell). Start it in `dir` too: terminals without a folder flag go by
    /// that.
    pub fn command(&self, dir: &Path, program: &[OsString]) -> Vec<OsString> {
        let mut line = vec![self.program.clone().into_os_string()];
        if let Some(flag) = self.style.dir.as_deref() {
            // `start --cwd `: words, then the folder on its own.
            if let Some(words) = flag.strip_suffix(' ') {
                line.extend(words.split(' ').map(OsString::from));
                line.push(dir.as_os_str().to_owned());
            } else {
                let mut arg = OsString::from(flag);
                arg.push(dir.as_os_str());
                line.push(arg);
            }
        }
        if !program.is_empty() {
            if let Some(run) = self.style.run.as_deref() {
                line.push(run.into());
            }
            line.extend(program.iter().cloned());
        }
        line
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::path::{Path, PathBuf};

    use super::{KNOWN, Terminal, UNKNOWN, declared, style};

    fn terminal(name: &str) -> Terminal {
        let known = KNOWN.iter().find(|(n, _)| *n == name);
        Terminal {
            program: PathBuf::from("/usr/bin").join(name),
            style: known.map_or(UNKNOWN, |(_, style)| style.clone()),
        }
    }

    /// #2965: Ghostty's own entry says how it is told, and so may any other terminal's.
    #[test]
    fn a_terminals_entry_says_how_it_is_told() {
        const GHOSTTY: &str = "[Desktop Entry]\nName=Ghostty\nType=Application\n\
            Exec=/usr/bin/ghostty --gtk-single-instance=true\n\
            Categories=System;TerminalEmulator;\nX-TerminalArgExec=-e\n\
            X-TerminalArgDir=--working-directory=\n\n\
            [Desktop Action new-window]\nExec=/usr/bin/ghostty --other\n";
        let (user, system) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let write = |dir: &tempfile::TempDir, name: &str, text: &str| {
            std::fs::write(dir.path().join(name), text).unwrap();
        };
        write(&system, "a.desktop", GHOSTTY);
        // Nothing before the program, and the folder as a word of its own.
        let other = GHOSTTY
            .replace("ghostty", "other")
            .replace("ArgExec=-e", "ArgExec=")
            .replace("--working-directory=", "--cwd");
        write(&system, "b.desktop", &other);
        let editor = GHOSTTY.replace("TerminalEmulator", "TextEditor");
        write(&system, "c.desktop", &editor);
        write(
            &system,
            "d.desktop",
            &GHOSTTY.replace("X-TerminalArgExec=-e\n", ""),
        );
        let dirs = [user.path().to_path_buf(), system.path().to_path_buf()];
        let ghostty = (
            "/usr/bin/ghostty".to_owned(),
            style(Some("--working-directory="), Some("-e")),
        );
        let other = ("/usr/bin/other".to_owned(), style(Some("--cwd "), None));
        assert_eq!(declared(&dirs), [ghostty.clone(), other.clone()]);
        // Hidden by the user's own copy.
        write(&user, "b.desktop", "[Desktop Entry]\nHidden=true\n");
        assert_eq!(declared(&dirs), [ghostty]);
        let line = Terminal {
            program: other.0.into(),
            style: other.1,
        }
        .command(Path::new("/tmp/a b"), &["vim".into()]);
        assert_eq!(line, ["/usr/bin/other", "--cwd", "/tmp/a b", "vim"]);
    }

    fn line(name: &str, program: &[&str]) -> Vec<String> {
        let program: Vec<OsString> = program.iter().map(OsString::from).collect();
        terminal(name)
            .command(Path::new("/home/me/a b"), &program)
            .into_iter()
            .map(|a| a.into_string().unwrap())
            .collect()
    }

    #[test]
    fn each_terminal_is_told_its_way() {
        assert_eq!(
            line("gnome-terminal", &["vim", "x"]),
            [
                "/usr/bin/gnome-terminal",
                "--working-directory=/home/me/a b",
                "--",
                "vim",
                "x"
            ]
        );
        assert_eq!(
            line("konsole", &[]),
            ["/usr/bin/konsole", "--workdir", "/home/me/a b"]
        );
        assert_eq!(
            line("wezterm", &["htop"]),
            [
                "/usr/bin/wezterm",
                "start",
                "--cwd",
                "/home/me/a b",
                "--",
                "htop"
            ]
        );
        assert_eq!(
            line("kitty", &["htop"]),
            ["/usr/bin/kitty", "--directory=/home/me/a b", "htop"]
        );
        assert_eq!(line("xterm", &["htop"]), ["/usr/bin/xterm", "-e", "htop"]);
    }
}
