// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! What the rename page was set to the last times, to do the same again. Kept on this computer, in
//! a file next to the settings (`json_store.rs`).
//!
//! Only what makes sense for other items: not a name typed for these ones, unless it has something
//! of each item's own in it.

use std::path::PathBuf;
use std::time::Duration;

use gpui::{App, AppContext as _, Context, Entity, Global, SharedString};
use serde::Serialize;

use super::rules::{Letters, Mode, Rules};
use super::token;
use crate::json_store::{self, JsonFile, JsonStore, Parsed};

/// Written into the file so a later format can tell old files apart.
const FILE_VERSION: u32 = 1;

/// How many are kept: what the menu shows at a glance.
const KEPT: usize = 8;

#[derive(Serialize)]
pub(crate) struct StoredFile {
    version: u32,
    items: Vec<Rules>,
}

/// The renames done last, the newest first.
#[derive(Default)]
pub(crate) struct UsedRenames {
    items: Vec<Rules>,
    file: JsonFile<StoredFile>,
}

struct GlobalUsed(Entity<UsedRenames>);

impl Global for GlobalUsed {}

impl JsonStore for UsedRenames {
    const NAME: &'static str = "used-renames";
    const SAVE_DELAY: Option<Duration> = Some(Duration::from_millis(500));
    type Read = Vec<Rules>;
    type Written = StoredFile;

    fn parse(mut file: serde_json::Map<String, serde_json::Value>) -> Parsed<Vec<Rules>> {
        json_store::entries(&mut file, "items")
    }

    fn file(&mut self) -> &mut JsonFile<StoredFile> {
        &mut self.file
    }

    fn to_write(&self) -> StoredFile {
        StoredFile {
            version: FILE_VERSION,
            items: self.items.clone(),
        }
    }

    /// Those of before go after what was used while the file was being read.
    fn was_read(&mut self, read: Vec<Rules>, cx: &mut Context<Self>) {
        for rules in read {
            if self.items.len() < KEPT && !self.items.contains(&rules) {
                self.items.push(rules);
            }
        }
        json_store::loaded(self, cx);
    }
}

/// `%APPDATA%\Arke\used_renames.json`, next to the settings (string work only).
pub(crate) fn default_path() -> Option<PathBuf> {
    crate::paths::roaming_file("used_renames.json")
}

impl UsedRenames {
    /// Creates the app-wide list and reads the file in the background. `path` is `None` to keep it
    /// in memory only (tests, benchmarks).
    pub(crate) fn init(path: Option<PathBuf>, cx: &mut App) -> Entity<Self> {
        let store = cx.new(|_| Self::default());
        cx.set_global(GlobalUsed(store.clone()));
        json_store::open(&store, path, cx);
        store
    }

    /// The app-wide list; created in memory only if nothing set it up (GPUI tests).
    pub(super) fn global(cx: &mut App) -> Entity<Self> {
        match cx.try_global::<GlobalUsed>() {
            Some(used) => used.0.clone(),
            None => Self::init(None, cx),
        }
    }

    /// Them, the newest first.
    pub(super) fn all(cx: &App) -> &[Rules] {
        cx.try_global::<GlobalUsed>()
            .map_or(&[], |used| &used.0.read(cx).items)
    }

    /// `rules` were just used.
    pub(super) fn remember(rules: Rules, cx: &mut App) {
        if rules.mode == Mode::Name && !rules.has_inserts() {
            return;
        }
        let rules = only_its_mode(rules);
        Self::global(cx).update(cx, |used, cx| {
            let label = label(&rules);
            used.items
                .retain(|other| other.mode != rules.mode || self::label(other) != label);
            used.items.insert(0, rules);
            used.items.truncate(KEPT);
            json_store::changed(used, cx);
        });
    }
}

/// `rules` without what the boxes of the other modes hold.
fn only_its_mode(rules: Rules) -> Rules {
    let start = Rules {
        mode: rules.mode,
        number: "001".to_owned(),
        stem: Letters::Lower,
        ..Rules::default()
    };
    match rules.mode {
        Mode::Name => Rules {
            name: rules.name,
            number: rules.number,
            ..start
        },
        Mode::Replace => Rules {
            find: rules.find,
            match_case: rules.match_case,
            regex: rules.regex,
            to: rules.to,
            ..start
        },
        Mode::Add => Rules {
            before: rules.before,
            after: rules.after,
            ..start
        },
        Mode::Case => Rules {
            stem: rules.stem,
            ext: rules.ext,
            ..start
        },
    }
}

/// `text` with what is put in it by its label.
fn in_words(text: &str) -> String {
    text.chars()
        .map(|c| token(c).map_or_else(|| c.to_string(), |label| label.to_string()))
        .collect()
}

/// What a row of the menu says of `rules`.
pub(super) fn label(rules: &Rules) -> SharedString {
    let text = match rules.mode {
        Mode::Name => [in_words(&rules.name), rules.number.clone()]
            .join(" ")
            .trim()
            .to_owned(),
        Mode::Replace if rules.to.is_empty() => {
            t!("rename_many.taken_out", text = rules.find).into_owned()
        }
        Mode::Replace => format!("{} → {}", rules.find, in_words(&rules.to)),
        Mode::Add => format!(
            "{} … {}",
            in_words(&rules.before).trim(),
            in_words(&rules.after).trim()
        )
        .trim()
        .to_owned(),
        Mode::Case => {
            let ext = (rules.ext != Letters::Keep).then(|| super::menus::ext_label(rules.ext));
            let stem = (rules.stem != Letters::Keep).then(|| super::menus::stem_label(rules.stem));
            let parts: Vec<_> = stem.into_iter().chain(ext).collect();
            parts.join(" · ")
        }
    };
    text.into()
}

#[cfg(test)]
mod tests {
    use super::super::rules::Insert;
    use super::*;
    use gpui::TestAppContext;

    fn replace(find: &str, to: &str) -> Rules {
        Rules {
            mode: Mode::Replace,
            find: find.into(),
            to: to.into(),
            name: "Trip".into(),
            ..Rules::default()
        }
    }

    #[gpui::test]
    fn the_newest_is_first_and_the_same_only_once(cx: &mut TestAppContext) {
        cx.update(|cx| {
            UsedRenames::init(None, cx);
            UsedRenames::remember(replace("draft", "final"), cx);
            UsedRenames::remember(replace("_copy", ""), cx);
            UsedRenames::remember(
                Rules {
                    match_case: true,
                    ..replace("draft", "final")
                },
                cx,
            );
            let used = UsedRenames::all(cx);
            let labels: Vec<_> = used.iter().map(label).collect();
            assert_eq!(labels[0], "draft → final");
            assert_eq!(labels.len(), 2);
            assert!(used[0].match_case, "as it was used last");
            assert_eq!(used[0].name, "", "of its own boxes only");
        });
    }

    /// A name is for the items it was typed for, unless each puts something of its own in it.
    #[gpui::test]
    fn a_plain_name_isnt_remembered(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let name = |name: String| Rules {
                name,
                number: "01".into(),
                ..Rules::default()
            };
            UsedRenames::init(None, cx);
            UsedRenames::remember(name("Trip".into()), cx);
            assert!(UsedRenames::all(cx).is_empty());
            UsedRenames::remember(name(format!("{} Trip", Insert::Folder.mark())), cx);
            let folder = token(Insert::Folder.mark()).unwrap();
            assert_eq!(label(&UsedRenames::all(cx)[0]), format!("{folder} Trip 01"));
        });
    }

    #[test]
    fn what_was_used_is_read_back() {
        let file = StoredFile {
            version: FILE_VERSION,
            items: vec![replace("a", "b")],
        };
        let json = serde_json::to_vec(&file).unwrap();
        let object = json_store::object(&json, std::path::Path::new("used.json")).unwrap();
        let read = UsedRenames::parse(object);
        assert!(read.whole);
        assert_eq!(read.value, file.items);
    }
}
