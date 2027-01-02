// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! Display formatting: file sizes, counts, type labels and hex.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU8, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, OnceLock};

use crate::entry::{Entry, EntryKind};
use parking_lot::Mutex;
use rust_i18n::t;

/// How numbers are written: the decimal separator and how thousands are set apart, from the
/// user's regional format as dates are (#3114).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NumberStyle {
    /// Before the decimals.
    decimal: char,
    /// Between groups of digits (`\0`: nothing).
    group: char,
    /// Digits in the last group; 0 for no groups.
    last: u8,
    /// Digits in each group before that one; 0 for a single group.
    others: u8,
}

/// `1,234.5`
impl Default for NumberStyle {
    fn default() -> Self {
        Self::PLAIN
    }
}

impl NumberStyle {
    /// `1,234.5`
    const PLAIN: Self = Self {
        decimal: '.',
        group: ',',
        last: 3,
        others: 3,
    };

    /// The style of the regional settings: the separators, and the sizes of the groups from the
    /// right as Windows keeps them (`3;0` is 1,234,567, `3;2;0` is 12,34,567 and `0` no groups).
    #[must_use]
    pub fn of_region(decimal: &str, group: &str, sizes: &str) -> Self {
        let mut sizes = sizes
            .split(';')
            .map(|n| n.trim().parse::<u8>().ok().filter(|n| *n < 10).unwrap_or(0));
        let last = sizes.next().unwrap_or(0);
        // A 0 at the end repeats the group before it.
        let others = match (sizes.next(), sizes.next()) {
            (None, _) => 0,
            (Some(0), _) => last,
            (Some(n), _) => n,
        };
        Self {
            decimal: decimal.chars().next().unwrap_or(Self::PLAIN.decimal),
            group: group.chars().next().unwrap_or('\0'),
            last,
            others,
        }
    }

    const fn packed(self) -> u64 {
        self.decimal as u64
            | (self.group as u64) << 21
            | (self.last as u64) << 42
            | (self.others as u64) << 46
    }

    fn unpacked(bits: u64) -> Self {
        let char_at = |shift: u32| {
            u32::try_from((bits >> shift) & 0x1F_FFFF)
                .ok()
                .and_then(char::from_u32)
                .unwrap_or('\0')
        };
        Self {
            decimal: char_at(0),
            group: char_at(21),
            last: (bits >> 42 & 0xF) as u8,
            others: (bits >> 46 & 0xF) as u8,
        }
    }

    /// Whether a separator goes before the last `left` digits of a number.
    fn splits(self, left: usize) -> bool {
        let (last, others) = (usize::from(self.last), usize::from(self.others));
        last > 0
            && (left == last || left > last && others > 0 && (left - last).is_multiple_of(others))
    }

    fn whole(self, n: u64) -> String {
        let digits = n.to_string();
        let mut out = String::with_capacity(digits.len() * 2);
        for (i, digit) in digits.chars().enumerate() {
            if i > 0 && self.group != '\0' && self.splits(digits.len() - i) {
                out.push(self.group);
            }
            out.push(digit);
        }
        out
    }

    fn decimals(self, value: f64, decimals: usize) -> String {
        let text = format!("{value:.decimals$}");
        if self.decimal == '.' {
            text
        } else {
            text.replace('.', self.decimal.encode_utf8(&mut [0; 4]))
        }
    }
}

/// The [`NumberStyle`] numbers are shown in. Process-wide; packed so that every row can read it.
static NUMBERS: AtomicU64 = AtomicU64::new(NumberStyle::PLAIN.packed());

/// Switches how numbers are written; returns whether it changed.
pub fn set_number_style(style: NumberStyle) -> bool {
    NUMBERS.swap(style.packed(), Ordering::Relaxed) != style.packed()
}

fn numbers() -> NumberStyle {
    NumberStyle::unpacked(NUMBERS.load(Ordering::Relaxed))
}

/// `value` with this many decimals, for people to read.
pub fn format_decimals(value: f64, decimals: usize) -> String {
    numbers().decimals(value, decimals)
}

/// The units sizes are shown in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum SizeUnits {
    /// 1 KB is 1024 bytes, as Windows has it.
    #[default]
    Kb1024,
    /// 1 KB is 1000 bytes, as disks are sold.
    Kb1000,
    /// 1 KiB is 1024 bytes (IEC 80000-13, #2506).
    Kib,
}

impl SizeUnits {
    /// Bytes in the first unit above bytes, and each unit in the next.
    pub const fn step(self) -> u32 {
        match self {
            Self::Kb1024 | Self::Kib => 1024,
            Self::Kb1000 => 1000,
        }
    }

    const fn names(self) -> [&'static str; 6] {
        match self {
            Self::Kb1024 | Self::Kb1000 => ["B", "KB", "MB", "GB", "TB", "PB"],
            Self::Kib => ["B", "KiB", "MiB", "GiB", "TiB", "PiB"],
        }
    }
}

/// The [`SizeUnits`] sizes are shown in. Process-wide.
static SIZE_UNITS: AtomicU8 = AtomicU8::new(SizeUnits::Kb1024 as u8);

/// Switches the units; returns whether they changed.
pub fn set_size_units(units: SizeUnits) -> bool {
    SIZE_UNITS.swap(units as u8, Ordering::Relaxed) != units as u8
}

fn size_units() -> SizeUnits {
    let now = SIZE_UNITS.load(Ordering::Relaxed);
    [SizeUnits::Kb1000, SizeUnits::Kib]
        .into_iter()
        .find(|units| *units as u8 == now)
        .unwrap_or_default()
}

/// File size with one decimal below 10, in the units of the setting.
pub fn format_size(bytes: u64) -> String {
    format_size_in(bytes, size_units())
}

/// The Size column shows every size in KB, as File Explorer does (#1049). Process-wide.
static KB_COLUMN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Turns the all-KB Size column on or off; returns whether it changed.
pub fn set_kb_column(on: bool) -> bool {
    KB_COLUMN.swap(on, std::sync::atomic::Ordering::Relaxed) != on
}

/// A size for the Size column: like [`format_size`], or while the all-KB setting is on, whole KB
/// rounded up with thousands separators (`1,234 KB`; a file with content is never `0 KB`).
pub fn format_size_column(bytes: u64) -> String {
    if !KB_COLUMN.load(std::sync::atomic::Ordering::Relaxed) {
        return format_size(bytes);
    }
    format_kb(bytes, size_units())
}

/// `bytes` in whole KB, rounded up, with thousands separators.
fn format_kb(bytes: u64, units: SizeUnits) -> String {
    let mut out = numbers().whole(bytes.div_ceil(u64::from(units.step())));
    out.push(' ');
    out.push_str(units.names()[1]);
    out
}

/// [`format_size`] in `units`, whatever the setting.
pub fn format_size_in(bytes: u64, units: SizeUnits) -> String {
    let (step, names) = (f64::from(units.step()), units.names());
    if (bytes as f64) < step {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64;
    let mut unit = 0;
    // By the number as it is shown: 1,048,575 bytes are 1.0 MB, not 1024 KB (#3113).
    while value.round() >= step && unit < names.len() - 1 {
        value /= step;
        unit += 1;
    }
    let decimals = usize::from((value * 10.0).round() < 100.0);
    format!("{} {}", format_decimals(value, decimals), names[unit])
}

/// Integer with thousands separators, for the item count in the status bar.
pub fn format_count(n: usize) -> String {
    numbers().whole(n as u64)
}

/// `bytes` as lowercase hex, two digits per byte (`[0x0f, 0xa0]` is `"0fa0"`).
///
/// Hashes and raw data are written this way in files Arke keeps (cache folder names, device keys,
/// backups) and compared with `.sha256` files, so the form must not change.
pub fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(char::from(DIGITS[usize::from(b >> 4)]));
        out.push(char::from(DIGITS[usize::from(b & 0x0f)]));
    }
    out
}

/// The bytes [`hex`] wrote (either case is read), or `None` for an odd length or anything that
/// is not a hex digit.
pub fn from_hex(text: &str) -> Option<Vec<u8>> {
    fn digit(c: u8) -> Option<u8> {
        char::from(c)
            .to_digit(16)
            .and_then(|d| u8::try_from(d).ok())
    }
    // A digit left over: an odd length.
    let (pairs, []) = text.as_bytes().as_chunks::<2>() else {
        return None;
    };
    pairs
        .iter()
        .map(|&[high, low]| Some((digit(high)? << 4) | digit(low)?))
        .collect()
}

/// Text for the Type column: the name Windows has for the type (as File Explorer shows it, so
/// sorting agrees with it and names the user customised appear), once the background lookup
/// ([`start_type_names`]) has answered. Until then, and for extensions Windows has no name for,
/// the built-in name. When Arke's language is not Windows' display language ([`set_windows_language`])
/// extensions in the built-in table keep the built-in, translated name.
pub fn type_label(entry: &Entry) -> String {
    match entry.kind {
        EntryKind::Dir => return t!("type.folder").into_owned(),
        EntryKind::Link { is_dir: true } => return t!("type.folder_link").into_owned(),
        _ => {}
    }
    // Go's text files, whose `.mod` Windows may call a video (#1607).
    if crate::filetype::is_go_module_file(&entry.name) {
        return t!("type.text").into_owned();
    }
    let ext = entry.extension();
    if ext.is_empty() {
        return t!("type.file").into_owned();
    }
    let known = known_type(ext);
    if (known.is_none() || windows_names_apply())
        && let Some(name) = system_type_name(ext)
    {
        return name.to_string();
    }
    if let Some(key) = known {
        return t!(key).into_owned();
    }
    t!("type.ext_file", ext = ext.to_uppercase()).into_owned()
}

/// Type names Windows gave, per extension (`None`: it has no usable one), for one UI language.
#[derive(Default)]
struct SystemNames {
    locale: String,
    names: HashMap<String, Option<Arc<str>>>,
    /// Extensions already sent to the lookup thread.
    asked: HashSet<String>,
}

impl SystemNames {
    /// Forgets the names when the UI language changed since they were stored.
    fn follow_language(&mut self) {
        let locale = rust_i18n::locale();
        if *locale != *self.locale {
            self.locale = locale.to_string();
            self.names.clear();
            self.asked.clear();
            NAMES_VERSION.fetch_add(1, Ordering::Relaxed);
            self.ask_known();
        }
    }

    /// Asks the lookup thread for every extension of the built-in table, so the names are there
    /// before the first list needs them. Only when Windows' names are used for them.
    fn ask_known(&mut self) {
        let Some(ask) = ASK.get() else { return };
        let windows = WINDOWS_LANGUAGE.lock().clone();
        self.ask_known_to(ask, windows.as_deref());
    }

    /// [`Self::ask_known`] with the channel and Windows' language given.
    fn ask_known_to(&mut self, ask: &flume::Sender<String>, windows: Option<&str>) {
        if !names_apply(&self.locale, windows) {
            return;
        }
        for ext in KNOWN_EXTENSIONS {
            if self.asked.insert((*ext).to_owned()) {
                let _ = ask.send((*ext).to_owned());
            }
        }
    }
}

/// The language Windows shows its names in, as one of Arke's locales; `None` when it is none of
/// them (Arke then keeps its own names for the built-in table).
static WINDOWS_LANGUAGE: Mutex<Option<String>> = Mutex::new(None);

/// Tells the type names which language Windows' own names are in. Windows' names replace the
/// built-in ones only when Arke's UI language is the same, so a Traditional Chinese UI on an
/// English Windows keeps reading Chinese.
pub fn set_windows_language(language: Option<&str>) {
    *WINDOWS_LANGUAGE.lock() = language.map(str::to_owned);
    let mut state = SYSTEM_NAMES.lock();
    state.follow_language();
    state.ask_known();
    drop(state);
    NAMES_VERSION.fetch_add(1, Ordering::Relaxed);
}

/// Whether Windows' names are used for the built-in table: the UI language is Windows' language.
fn names_apply(ui: &str, windows: Option<&str>) -> bool {
    windows == Some(ui)
}

fn windows_names_apply() -> bool {
    names_apply(&rust_i18n::locale(), WINDOWS_LANGUAGE.lock().as_deref())
}

static SYSTEM_NAMES: LazyLock<Mutex<SystemNames>> = LazyLock::new(Mutex::default);
/// Requests to the lookup thread; unset until [`start_type_names`].
static ASK: OnceLock<flume::Sender<String>> = OnceLock::new();
/// Bumped whenever a name arrives or the language changes; texts cached under an older one are
/// stale.
static NAMES_VERSION: AtomicU32 = AtomicU32::new(0);

/// Version of the known system type names (see [`type_label`]).
pub fn type_names_version() -> u32 {
    NAMES_VERSION.load(Ordering::Relaxed)
}

/// Tells the type names the UI language changed, so [`type_names_version`] moves now and views
/// sorted by type are ordered again at once, not when a type text is next asked for.
pub fn language_changed() {
    SYSTEM_NAMES.lock().follow_language();
}

/// The name for `ext` if Windows gave one; otherwise asks the lookup thread (once) and `None`.
fn system_type_name(ext: &str) -> Option<Arc<str>> {
    let mut state = SYSTEM_NAMES.lock();
    state.follow_language();
    if let Some(known) = state.names.get(ext) {
        return known.clone();
    }
    if let Some(ask) = ASK.get()
        && state.asked.insert(ext.to_owned())
    {
        let _ = ask.send(ext.to_owned());
    }
    drop(state);
    None
}

/// Records what Windows said the type name of `ext` is (`raw`, `None`: nothing). Names that are
/// not friendly (see [`friendly_type_name`]) count as none. Public for the tests of other crates.
pub fn set_type_name(ext: &str, raw: Option<&str>) {
    let name = raw.and_then(|raw| friendly_type_name(ext, raw));
    let mut state = SYSTEM_NAMES.lock();
    state.follow_language();
    state.names.insert(ext.to_owned(), name.map(Arc::from));
    drop(state);
    NAMES_VERSION.fetch_add(1, Ordering::Relaxed);
}

/// `raw` as a type name, unless it is no name: Windows answers with the registered ProgID
/// ("Word.Document.12", no spaces and a dot) when the program is not installed, or with the
/// extension itself.
pub fn friendly_type_name(ext: &str, raw: &str) -> Option<String> {
    let raw = raw.trim();
    let progid_like = !raw.contains(char::is_whitespace) && raw.contains('.');
    let is_ext = raw.eq_ignore_ascii_case(ext) || raw.eq_ignore_ascii_case(&format!(".{ext}"));
    (!raw.is_empty() && !progid_like && !is_ext).then(|| raw.to_owned())
}

/// Starts the thread that asks `source` for the type name of each extension [`type_label`] needs
/// (Windows' friendly name; it never touches a file), so the UI thread never waits for it.
/// `changed` runs after names arrived.
pub fn start_type_names(
    source: impl Fn(&str) -> Option<String> + Send + 'static,
    changed: impl Fn() + Send + 'static,
) {
    let (tx, rx) = flume::unbounded::<String>();
    if ASK.set(tx).is_err() {
        return;
    }
    {
        let mut state = SYSTEM_NAMES.lock();
        state.follow_language();
        state.ask_known();
    }
    let spawned = std::thread::Builder::new()
        .name("type-names".into())
        .spawn(move || {
            while let Ok(ext) = rx.recv() {
                set_type_name(&ext, source(&ext).as_deref());
                while let Ok(ext) = rx.try_recv() {
                    set_type_name(&ext, source(&ext).as_deref());
                }
                changed();
            }
        });
    if let Err(e) = spawned {
        log::warn!("type name thread: {e}");
    }
}

/// Every extension [`known_type`] has a name for (a test keeps the two in step); these are looked
/// up in the background at startup.
const KNOWN_EXTENSIONS: &[&str] = &[
    "txt", "log", "md", "exe", "msi", "dll", "lnk", "url", "bat", "cmd", "ps1", "zip", "7z", "rar",
    "jpg", "jpeg", "png", "gif", "webp", "svg", "ico", "mp3", "wav", "flac", "mp4", "mkv", "mov",
    "pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "csv", "json", "xml", "html", "htm", "rs",
    "py", "js", "ts", "toml", "yaml", "yml", "iso",
];

/// Translation key for an extension (`type.*` in `locales/core.yml`).
fn known_type(ext: &str) -> Option<&'static str> {
    Some(match ext {
        "txt" | "log" => "type.text",
        "md" => "type.markdown",
        "exe" => "type.exe",
        "msi" => "type.msi",
        "dll" => "type.dll",
        "lnk" => "type.lnk",
        "url" => "type.url",
        "bat" | "cmd" => "type.batch",
        "ps1" => "type.ps1",
        "zip" => "type.zip",
        "7z" => "type.7z",
        "rar" => "type.rar",
        "jpg" | "jpeg" => "type.jpeg",
        "png" => "type.png",
        "gif" => "type.gif",
        "webp" => "type.webp",
        "svg" => "type.svg",
        "ico" => "type.ico",
        "mp3" => "type.mp3",
        "wav" => "type.wav",
        "flac" => "type.flac",
        "mp4" => "type.mp4",
        "mkv" => "type.mkv",
        "mov" => "type.mov",
        "pdf" => "type.pdf",
        "doc" | "docx" => "type.word",
        "xls" | "xlsx" => "type.excel",
        "ppt" | "pptx" => "type.powerpoint",
        "csv" => "type.csv",
        "json" => "type.json",
        "xml" => "type.xml",
        "html" | "htm" => "type.html",
        "rs" => "type.rust",
        "py" => "type.python",
        "js" => "type.javascript",
        "ts" => "type.typescript",
        "toml" => "type.toml",
        "yaml" | "yml" => "type.yaml",
        "iso" => "type.iso",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str) -> Entry {
        Entry::new(name, EntryKind::File, 1, None, 0)
    }

    /// Switching language moves the version at once (views re-sort by the new texts), not only
    /// when a text is next asked for.
    #[test]
    fn language_switch_moves_the_names_version() {
        rust_i18n::set_locale("en");
        language_changed();
        let before = type_names_version();
        language_changed();
        assert_eq!(
            type_names_version(),
            before,
            "same language: nothing changes"
        );
        rust_i18n::set_locale("zh-TW");
        language_changed();
        assert_ne!(type_names_version(), before);
        rust_i18n::set_locale("en");
    }

    #[test]
    fn friendly_names_reject_progids_and_the_extension() {
        let ok = |raw| friendly_type_name("dwg", raw);
        assert_eq!(ok("AutoCAD Drawing").as_deref(), Some("AutoCAD Drawing"));
        assert_eq!(
            ok(" Word 97-2003.doc ").as_deref(),
            Some("Word 97-2003.doc")
        );
        assert_eq!(ok("Word.Document.12"), None, "a ProgID");
        assert_eq!(ok("DWG"), None);
        assert_eq!(ok(".dwg"), None);
        assert_eq!(ok(""), None);
    }

    /// Built-in names win; others show Windows' name once known, else the built-in "XYZ File".
    #[test]
    fn type_label_decides_between_table_windows_and_fallback() {
        rust_i18n::set_locale("en");
        assert_eq!(type_label(&file("a.dwg")), "DWG File");
        set_type_name("dwg", Some("AutoCAD Drawing"));
        set_type_name("txt", Some("Something Else"));
        assert_eq!(type_label(&file("a.dwg")), "AutoCAD Drawing");
        assert_eq!(
            type_label(&file("a.txt")),
            "Text Document",
            "built-in table while Windows' language is unknown"
        );
        set_type_name("qqq", Some("Qqq.Document.3"));
        assert_eq!(type_label(&file("a.qqq")), "QQQ File", "ProgID rejected");
        set_type_name("rrr", None);
        assert_eq!(type_label(&file("a.rrr")), "RRR File");
    }

    /// Windows' name wins for the built-in table only when the UI language is Windows' language.
    #[test]
    fn windows_names_replace_built_in_ones_only_in_its_language() {
        rust_i18n::set_locale("en");
        language_changed();
        set_type_name("iso", Some("Disc Image File"));
        set_windows_language(Some("en"));
        assert_eq!(type_label(&file("a.iso")), "Disc Image File");
        set_windows_language(Some("zh-TW"));
        assert_eq!(type_label(&file("a.iso")), "Disc Image", "other language");
        set_windows_language(None);
        assert_eq!(type_label(&file("a.iso")), "Disc Image", "unknown language");
        assert!(names_apply("en", Some("en")));
        assert!(!names_apply("zh-TW", Some("en")));
        assert!(!names_apply("en", None));
    }

    /// Asking for the built-in table happens once per language, only when Windows' names apply,
    /// and a language change starts over (the cache is per UI language).
    #[test]
    fn known_extensions_are_asked_once_per_language() {
        let (tx, rx) = flume::unbounded::<String>();
        let mut state = SystemNames {
            locale: "en".into(),
            ..SystemNames::default()
        };
        state.ask_known_to(&tx, Some("zh-TW"));
        assert_eq!(rx.try_iter().count(), 0, "languages differ: nothing asked");
        state.ask_known_to(&tx, Some("en"));
        assert_eq!(rx.try_iter().count(), KNOWN_EXTENSIONS.len());
        state.ask_known_to(&tx, Some("en"));
        assert_eq!(rx.try_iter().count(), 0, "already asked");
        state.asked.clear();
        state.ask_known_to(&tx, Some("en"));
        assert_eq!(
            rx.try_iter().count(),
            KNOWN_EXTENSIONS.len(),
            "new language"
        );
    }

    #[test]
    fn known_extension_list_matches_the_table() {
        for ext in KNOWN_EXTENSIONS {
            assert!(known_type(ext).is_some(), "{ext}");
        }
        let unique: HashSet<_> = KNOWN_EXTENSIONS.iter().collect();
        assert_eq!(unique.len(), KNOWN_EXTENSIONS.len());
    }

    /// The lookup runs on its own thread, once per extension; the label shows the built-in name
    /// until the answer arrives.
    #[test]
    fn names_are_looked_up_off_the_calling_thread() {
        rust_i18n::set_locale("en");
        let caller = std::thread::current().id();
        let (asked_tx, asked_rx) = flume::unbounded::<(String, bool)>();
        let (changed_tx, changed_rx) = flume::unbounded::<()>();
        start_type_names(
            move |ext| {
                let _ = asked_tx.send((ext.to_owned(), std::thread::current().id() != caller));
                Some("AutoCAD Drawing".to_owned())
            },
            move || {
                let _ = changed_tx.send(());
            },
        );
        let before = type_names_version();
        assert_eq!(type_label(&file("a.dwg")), "DWG File");
        changed_rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap();
        assert_eq!(type_label(&file("c.dwg")), "AutoCAD Drawing");
        assert_ne!(type_names_version(), before);
        // Other tests may have made the built-in table asked too; only dwg is of interest.
        let asked: Vec<_> = asked_rx
            .try_iter()
            .filter(|(ext, _)| ext == "dwg")
            .collect();
        assert_eq!(asked, [("dwg".to_owned(), true)]);
    }

    #[test]
    fn sizes() {
        // Base 1000: the same byte count gives a larger number.
        let decimal = |bytes| format_size_in(bytes, SizeUnits::Kb1000);
        assert_eq!(decimal(999), "999 B");
        assert_eq!(decimal(1000), "1.0 KB");
        assert_eq!(decimal(1536), "1.5 KB");
        assert_eq!(decimal(50 * 1024 * 1024), "52 MB");
        assert_eq!(format_size_in(1536, SizeUnits::Kb1024), "1.5 KB");
        // The same numbers as Windows', named for what they are.
        let named = |bytes| format_size_in(bytes, SizeUnits::Kib);
        assert_eq!(named(1023), "1023 B");
        assert_eq!(named(1536), "1.5 KiB");
        assert_eq!(named(50 * 1024 * 1024), "50 MiB");
        assert_eq!(named(u64::MAX), "16384 PiB");
        assert_eq!(format_size(0), "0 B");
        assert_eq!(format_size(1023), "1023 B");
        assert_eq!(format_size(1536), "1.5 KB");
        assert_eq!(format_size(50 * 1024 * 1024), "50 MB");
    }

    /// #3113: a size that rounds up to the next unit is shown in it.
    #[test]
    fn sizes_just_below_the_next_unit() {
        let size = |bytes| format_size_in(bytes, SizeUnits::Kb1024);
        assert_eq!(size(1_048_575), "1.0 MB");
        assert_eq!(size(1_073_741_823), "1.0 GB");
        assert_eq!(size(1024 * 1023), "1023 KB");
        assert_eq!(size(1024 * 1023 + 511), "1023 KB");
        assert_eq!(size(1024 * 1023 + 512), "1.0 MB");
        assert_eq!(size(10 * 1024 - 1), "10 KB");
        assert_eq!(size(9 * 1024 + 900), "9.9 KB");
        assert_eq!(format_size_in(999_499, SizeUnits::Kb1000), "999 KB");
        assert_eq!(format_size_in(999_500, SizeUnits::Kb1000), "1.0 MB");
        assert!(size(u64::MAX).ends_with(" PB"));
    }

    /// #3114: numbers as the regional settings have them.
    #[test]
    fn numbers_follow_the_region() {
        let german = NumberStyle::of_region(",", ".", "3;0");
        for style in [
            NumberStyle::PLAIN,
            german,
            NumberStyle::of_region("\u{66b}", "\u{202f}", "3;2;0"),
        ] {
            assert_eq!(NumberStyle::unpacked(style.packed()), style);
        }
        assert_eq!(NumberStyle::of_region(".", ",", "3;0"), NumberStyle::PLAIN);
        let whole = |group, sizes| NumberStyle::of_region(".", group, sizes).whole(12_345_678);
        assert_eq!(whole(",", "3;2;0"), "1,23,45,678");
        assert_eq!(whole("\u{a0}", "3;0"), "12\u{a0}345\u{a0}678");
        assert_eq!(whole(",", "3"), "12345,678");
        assert_eq!(whole(",", "0;0"), "12345678");
        assert_eq!(whole("", "3;0"), "12345678");

        assert!(set_number_style(german));
        assert!(!set_number_style(german));
        assert_eq!(format_size(1536), "1,5 KB");
        assert_eq!(format_count(1_234_567), "1.234.567");
        assert_eq!(format_kb(1_500_000, SizeUnits::Kb1000), "1.500 KB");
        assert_eq!(format_decimals(12.34, 1), "12,3");
        set_number_style(NumberStyle::PLAIN);
    }

    #[test]
    fn kb_column_rounds_up_like_file_explorer() {
        let kb = |bytes| format_kb(bytes, SizeUnits::Kb1024);
        assert_eq!(kb(0), "0 KB");
        assert_eq!(kb(1), "1 KB");
        assert_eq!(kb(1024), "1 KB");
        assert_eq!(kb(1025), "2 KB");
        assert_eq!(kb(50 * 1024 * 1024), "51,200 KB");
        assert_eq!(format_kb(1_500_000, SizeUnits::Kb1000), "1,500 KB");
        assert_eq!(format_kb(1025, SizeUnits::Kib), "2 KiB");
    }

    #[test]
    fn counts() {
        assert_eq!(format_count(5), "5");
        assert_eq!(format_count(50000), "50,000");
        assert_eq!(format_count(1234567), "1,234,567");
    }

    #[test]
    fn hex_round_trips() {
        let bytes = [0u8, 1, 15, 16, 127, 128, 254, 255];
        assert_eq!(hex(&bytes), "00010f107f80feff");
        assert_eq!(hex(&[]), "");
        assert_eq!(from_hex(&hex(&bytes)).as_deref(), Some(&bytes[..]));
        assert_eq!(from_hex("ABcd").as_deref(), Some(&[0xab, 0xcd][..]));
        assert_eq!(from_hex("").as_deref(), Some(&[][..]));
        assert_eq!(from_hex("abc"), None);
        assert_eq!(from_hex("zz"), None);
        // `u8::from_str_radix` would take a sign.
        assert_eq!(from_hex("+f"), None);
    }
}
