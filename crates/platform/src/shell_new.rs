//! "New" in a folder's menu: the file types programs register for it, read the way File Explorer
//! and Files read them (#735). Each type is a `ShellNew` key, under its extension
//! (`HKCR\.txt\ShellNew`) or under the extension's own class
//! (`HKCR\.docx\Word.Document.12\ShellNew`), which says what a new file starts as: nothing (`NullFile`), a copy of a template
//! (`FileName`), some bytes (`Data`), or a command run on it (`Command`, the shortcut wizard).
//!
//! Only the reading is here, over [`ClassesSource`], so it is the same against the real registry
//! (`windows::shell_new`) and against a fake one in tests. Making the file stays the app's.

use std::path::PathBuf;

/// What a new file of a type starts as.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NewFill {
    /// Empty (`NullFile`).
    Empty,
    /// A copy of this template (`FileName`), where the system keeps it.
    Template(PathBuf),
    /// These bytes (`Data`).
    Data(Vec<u8>),
    /// Empty, then this command line runs with the new file's path for `%1` (`Command`), as the
    /// shortcut wizard is started.
    Command(String),
}

/// A file type under "New".
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewType {
    /// Its extension, `.docx`, lowercased.
    pub ext: String,
    /// What the menu calls it ("Microsoft Word Document"), in the system's language.
    pub label: String,
    /// The new file's name without the extension, when the type gives one (`ItemName`).
    pub item_name: Option<String>,
    /// What the new file starts as.
    pub fill: NewFill,
    /// Renamed once it is made; not when the type says so (`Config\DontRename`, the shortcut).
    pub rename: bool,
}

/// The file types under "New", sorted by name, and the shortcut (`.lnk`), which the menu shows
/// on its own row.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NewTypes {
    /// The file types.
    pub types: Vec<NewType>,
    /// "Shortcut".
    pub shortcut: Option<NewType>,
}

/// A registry value as the scan needs it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RegData {
    /// A string (`REG_SZ`, `REG_EXPAND_SZ` unexpanded), possibly empty.
    Text(String),
    /// Anything else, as stored.
    Bytes(Vec<u8>),
}

/// Read-only access to `HKEY_CLASSES_ROOT` and the names the system gives, for [`scan`].
pub trait ClassesSource {
    /// Names of the subkeys of `key` (`""` is the root).
    fn subkeys(&self, key: &str) -> Vec<String>;
    /// Value `name` of `key` (`""` is the key's default value); `None` when it isn't there.
    fn value(&self, key: &str, name: &str) -> Option<RegData>;
    /// The system's name for files of type `ext` (no dot), as File Explorer's Type column has
    /// it; `None` when nothing registered the type.
    fn type_name(&self, ext: &str) -> Option<String>;
    /// `@file.dll,-123` read from the file's strings; any other text as it is.
    fn indirect(&self, text: &str) -> String;
    /// Where the template `file` (`FileName`) is: itself when it is a full path, else the first
    /// of the user's, everyone's and the system's template folders that has it.
    fn template(&self, file: &str) -> Option<PathBuf>;
}

/// Extensions File Explorer leaves out of "New" or makes in its own way: the shortcut has its
/// own row, an Internet shortcut and a library have wizards of their own.
const LEFT_OUT: [&str; 2] = [".url", ".library-ms"];

/// Every file type registered for "New", and the shortcut. Reads every extension's key once,
/// so it belongs on a background thread and is kept (the app reads it again only now and then).
pub fn scan(src: &impl ClassesSource) -> NewTypes {
    let mut out = NewTypes::default();
    for key in src.subkeys("") {
        if key.len() < 2 || !key.starts_with('.') {
            continue;
        }
        let ext = key.to_lowercase();
        if LEFT_OUT.contains(&ext.as_str()) {
            continue;
        }
        let Some(at) = shell_new_key(src, &key) else {
            continue;
        };
        let Some(found) = read_type(src, &ext, &at) else {
            continue;
        };
        if ext == ".lnk" {
            out.shortcut = Some(found);
        } else {
            out.types.push(found);
        }
    }
    out.types.sort_by(|a, b| {
        a.label
            .to_lowercase()
            .cmp(&b.label.to_lowercase())
            .then_with(|| a.ext.cmp(&b.ext))
    });
    out
}

/// The `ShellNew` key of extension key `key`: its class's own first, as File Explorer looks.
fn shell_new_key(src: &impl ClassesSource, key: &str) -> Option<String> {
    let subs = src.subkeys(key);
    let named = |name: &str| subs.iter().find(|s| s.eq_ignore_ascii_case(name)).cloned();
    if let Some(RegData::Text(class)) = src.value(key, "")
        && !class.trim().is_empty()
        && let Some(class_key) = named(class.trim())
    {
        let at = format!(r"{key}\{class_key}");
        if let Some(new) = src
            .subkeys(&at)
            .into_iter()
            .find(|s| s.eq_ignore_ascii_case("ShellNew"))
        {
            return Some(format!(r"{at}\{new}"));
        }
    }
    named("ShellNew").map(|new| format!(r"{key}\{new}"))
}

/// A non-empty string value.
fn text(src: &impl ClassesSource, key: &str, name: &str) -> Option<String> {
    match src.value(key, name)? {
        RegData::Text(t) if !t.trim().is_empty() => Some(t.trim().to_owned()),
        _ => None,
    }
}

/// The type a `ShellNew` key at `at` registers for `ext`; `None` when it makes nothing Arke can
/// make (only a COM handler, a template that isn't there, a folder type) or has no name.
fn read_type(src: &impl ClassesSource, ext: &str, at: &str) -> Option<NewType> {
    let config = src
        .subkeys(at)
        .into_iter()
        .find(|s| s.eq_ignore_ascii_case("Config"))
        .map(|c| format!(r"{at}\{c}"));
    let flag = |name: &str| {
        config
            .as_ref()
            .is_some_and(|c| src.value(c, name).is_some())
    };
    // A briefcase-like type makes a folder, which this can't.
    if flag("IsFolder") {
        return None;
    }
    // The command first: the shortcut has both it and `NullFile`, and runs its wizard.
    let fill = if let Some(command) = text(src, at, "Command") {
        NewFill::Command(command)
    } else if let Some(data) = src.value(at, "Data") {
        NewFill::Data(match data {
            RegData::Text(t) => t.into_bytes(),
            RegData::Bytes(b) => b,
        })
    } else if let Some(file) = text(src, at, "FileName") {
        NewFill::Template(src.template(&file)?)
    } else if src.value(at, "NullFile").is_some() {
        NewFill::Empty
    } else {
        return None;
    };
    let label = text(src, at, "MenuText")
        .map(|t| src.indirect(&t).replace('&', ""))
        .filter(|t| !t.trim().is_empty())
        .or_else(|| src.type_name(ext.trim_start_matches('.')))
        .map(|t| t.trim().to_owned())
        .filter(|t| !t.is_empty())?;
    let item_name = text(src, at, "ItemName")
        .map(|t| src.indirect(&t))
        .map(|t| t.trim().to_owned())
        .filter(|t| !t.is_empty());
    Some(NewType {
        ext: ext.to_owned(),
        label,
        item_name,
        fill,
        rename: !flag("DontRename"),
    })
}

/// `command` with the new file's path for `%1` and `%L` (as File Explorer puts it in, without
/// quotes of its own: a command that needs them has them around `%1`).
pub fn command_for(command: &str, path: &std::path::Path) -> String {
    let path = path.to_string_lossy();
    let mut out = String::with_capacity(command.len() + path.len());
    let mut chars = command.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '%'
            && let Some(&next) = chars.peek()
            && matches!(next, '1' | 'l' | 'L')
        {
            chars.next();
            out.push_str(&path);
        } else {
            out.push(c);
        }
    }
    out
}

/// The new file's name for a type: its own (`ItemName`), else `default` (the app's "New
/// <type>"), with what a file name can't hold taken out.
pub fn file_stem(kind: &NewType, default: &str) -> String {
    let name = kind.item_name.as_deref().unwrap_or(default);
    let cleaned: String = name
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '-',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    let cleaned = cleaned.trim().trim_end_matches('.').trim().to_owned();
    if cleaned.is_empty() {
        default.to_owned()
    } else {
        cleaned
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::path::Path;

    use super::*;

    /// A key's subkeys and values.
    type Node = (Vec<String>, Vec<(String, RegData)>);

    /// An in-memory `HKEY_CLASSES_ROOT`: keys (any case) with their subkeys and values.
    #[derive(Default)]
    struct Fake {
        keys: HashMap<String, Node>,
        names: HashMap<String, String>,
        templates: Vec<String>,
    }

    impl Fake {
        fn key(&mut self, path: &str) -> &mut Node {
            // Every parent lists it.
            let mut parent = String::new();
            for part in path.split('\\') {
                let entry = self.keys.entry(parent.to_lowercase()).or_default();
                if !entry.0.iter().any(|s| s.eq_ignore_ascii_case(part)) {
                    entry.0.push(part.to_owned());
                }
                parent = if parent.is_empty() {
                    part.to_owned()
                } else {
                    format!(r"{parent}\{part}")
                };
            }
            self.keys.entry(path.to_lowercase()).or_default()
        }

        fn set(&mut self, path: &str, name: &str, data: RegData) -> &mut Self {
            self.key(path).1.push((name.to_owned(), data));
            self
        }

        fn text(&mut self, path: &str, name: &str, value: &str) -> &mut Self {
            self.set(path, name, RegData::Text(value.to_owned()))
        }
    }

    impl ClassesSource for Fake {
        fn subkeys(&self, key: &str) -> Vec<String> {
            self.keys
                .get(&key.to_lowercase())
                .map_or_else(Vec::new, |k| k.0.clone())
        }

        fn value(&self, key: &str, name: &str) -> Option<RegData> {
            let (_, values) = self.keys.get(&key.to_lowercase())?;
            values
                .iter()
                .find(|(n, _)| n.eq_ignore_ascii_case(name))
                .map(|(_, d)| d.clone())
        }

        fn type_name(&self, ext: &str) -> Option<String> {
            self.names.get(ext).cloned()
        }

        fn indirect(&self, text: &str) -> String {
            match text {
                "@shell32.dll,-30397" => "New Shortcut".to_owned(),
                "@shell32.dll,-30318" => "Shortcut".to_owned(),
                other => other.to_owned(),
            }
        }

        fn template(&self, file: &str) -> Option<PathBuf> {
            self.templates
                .iter()
                .any(|t| t.eq_ignore_ascii_case(file))
                .then(|| Path::new(r"C:\Windows\ShellNew").join(file))
        }
    }

    /// The kinds of registration Windows and common programs make, as on a real machine.
    fn machine() -> Fake {
        let mut f = Fake::default();
        f.text(".txt", "", "txtfile")
            .text(r".txt\ShellNew", "NullFile", "")
            .text(r".txt\ShellNew", "ItemName", "@notepad.exe,-470");
        // Word: under the extension's class, with a template.
        f.text(".docx", "", "Word.Document.12").text(
            r".docx\Word.Document.12\ShellNew",
            "FileName",
            "winword12.docx",
        );
        f.templates.push("winword12.docx".into());
        // A zip: its bytes.
        f.text(".zip", "", "CompressedFolder").set(
            r".zip\CompressedFolder\ShellNew",
            "Data",
            RegData::Bytes(vec![0x50, 0x4b, 0x05, 0x06, 0, 0]),
        );
        // A text-typed `Data`.
        f.text(r".rtf\ShellNew", "Data", "{\\rtf1}");
        // The shortcut: its wizard, and no renaming.
        f.text(r".lnk\ShellNew", "NullFile", "")
            .text(
                r".lnk\ShellNew",
                "Command",
                r"%SystemRoot%\system32\rundll32.exe appwiz.cpl,NewLinkHere %1",
            )
            .text(r".lnk\ShellNew", "MenuText", "@shell32.dll,-30318")
            .text(r".lnk\ShellNew", "ItemName", "@shell32.dll,-30397")
            .text(r".lnk\ShellNew\Config", "DontRename", "");
        // Left out: a handler alone, a missing template, a folder type, no name, a wizard type.
        f.text(
            r".contact\ShellNew",
            "Handler",
            "{11111111-2222-3333-4444-555555555555}",
        );
        f.text(r".gone\ShellNew", "FileName", "missing.gone");
        f.text(r".bfc\ShellNew", "NullFile", "")
            .text(r".bfc\ShellNew\Config", "IsFolder", "");
        f.text(r".noname\ShellNew", "NullFile", "");
        f.text(r".url\ShellNew", "NullFile", "");
        // Not an extension at all.
        f.text(r"Folder\ShellNew", "NullFile", "");
        for (ext, name) in [
            ("txt", "Text Document"),
            ("docx", "Microsoft Word Document"),
            ("zip", "Compressed (zipped) Folder"),
            ("rtf", "Rich Text Format"),
            ("contact", "Contact File"),
            ("gone", "Gone"),
            ("bfc", "Briefcase"),
            ("url", "Internet Shortcut"),
        ] {
            f.names.insert(ext.into(), name.into());
        }
        f
    }

    #[test]
    fn reads_each_kind_of_registration() {
        let found = scan(&machine());
        let types: Vec<(&str, &str, &NewFill)> = found
            .types
            .iter()
            .map(|t| (t.ext.as_str(), t.label.as_str(), &t.fill))
            .collect();
        assert_eq!(
            types,
            [
                (
                    ".zip",
                    "Compressed (zipped) Folder",
                    &NewFill::Data(vec![0x50, 0x4b, 0x05, 0x06, 0, 0])
                ),
                (
                    ".docx",
                    "Microsoft Word Document",
                    &NewFill::Template(PathBuf::from(r"C:\Windows\ShellNew\winword12.docx"))
                ),
                (
                    ".rtf",
                    "Rich Text Format",
                    &NewFill::Data(b"{\\rtf1}".to_vec())
                ),
                (".txt", "Text Document", &NewFill::Empty),
            ]
        );
        assert!(found.types.iter().all(|t| t.rename));
        assert_eq!(
            found
                .types
                .iter()
                .find(|t| t.ext == ".txt")
                .map(|t| t.item_name.clone()),
            Some(Some("@notepad.exe,-470".to_owned()))
        );
    }

    #[test]
    fn the_shortcut_runs_its_wizard_and_is_not_renamed() {
        let shortcut = scan(&machine()).shortcut.expect("the shortcut");
        assert_eq!(shortcut.label, "Shortcut");
        assert_eq!(shortcut.item_name.as_deref(), Some("New Shortcut"));
        assert!(!shortcut.rename);
        let NewFill::Command(command) = &shortcut.fill else {
            panic!("a command: {shortcut:?}");
        };
        assert_eq!(
            command_for(command, Path::new(r"C:\a b\New Shortcut.lnk")),
            r"%SystemRoot%\system32\rundll32.exe appwiz.cpl,NewLinkHere C:\a b\New Shortcut.lnk"
        );
    }

    #[test]
    fn an_empty_registry_has_nothing() {
        assert_eq!(scan(&Fake::default()), NewTypes::default());
    }

    #[test]
    fn a_name_keeps_out_what_a_file_name_cant_hold() {
        let kind = |item: Option<&str>| NewType {
            ext: ".x".into(),
            label: "X".into(),
            item_name: item.map(Into::into),
            fill: NewFill::Empty,
            rename: true,
        };
        assert_eq!(file_stem(&kind(None), "New JPEG/JFIF"), "New JPEG-JFIF");
        assert_eq!(
            file_stem(&kind(Some("Report: draft.")), "x"),
            "Report- draft"
        );
        assert_eq!(file_stem(&kind(Some("  ")), "New X"), "New X");
        assert_eq!(
            command_for(r#""C:\t.exe" "%1" %l"#, Path::new(r"C:\f.x")),
            r#""C:\t.exe" "C:\f.x" C:\f.x"#
        );
        assert_eq!(command_for("run %2 100%", Path::new("p")), "run %2 100%");
    }
}
