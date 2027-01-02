// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! A pinned command that goes by more than one name.
//!
//! A command is pinned by its name (`pin_key`). A program may give its command in the registry
//! another name for files than for folders, though, with one verb for both: pinned on a file, it
//! stayed under "More options" on folders (#3410). So a row whose verb is a pinned command's is
//! that command, whatever it says there, and keeps saying it. The names learned that way are kept
//! (`Settings::menu_pin_names`), as the rows drawn before the menu is read have no verb.
//!
//! Only for a verb of the program's own (`own_verb`): "edit" is another program's command for
//! every type of file.

use std::collections::BTreeMap;

use super::windows_menu::{find_pinned, pin_key};
use super::{ContextMenu, MenuEntry, MenuItem};
use crate::settings::{Settings, SettingsStore};
use crate::shell::{Access, own_verb};

/// The other names of the pinned commands, as known when the menu was made.
#[derive(Default)]
pub(super) struct PinNames {
    pinned: Vec<String>,
    /// The pin key of the command that goes by another name, by that name.
    names: BTreeMap<String, String>,
    /// Programs' own verbs of pinned commands, each with the pin key.
    verbs: Vec<(String, String)>,
}

impl PinNames {
    pub(super) fn of(settings: &Settings) -> Self {
        let verb = |key: &String| {
            let verb = own_verb(settings.menu_pin_owners.get(key)?)?;
            Some((verb.to_owned(), key.clone()))
        };
        Self {
            pinned: settings.menu_pinned.clone(),
            names: settings.menu_pin_names.clone(),
            verbs: settings.menu_pinned.iter().filter_map(verb).collect(),
        }
    }

    pub(super) fn is_pinned(&self, key: &str) -> bool {
        self.pinned.iter().any(|pinned| pinned == key)
    }

    /// The pin key of the command called `name`: `name` itself but for another name of a pinned
    /// command.
    pub(super) fn key_of<'a>(&'a self, name: &'a str) -> &'a str {
        if self.is_pinned(name) {
            return name;
        }
        let key = self.names.get(name).filter(|key| self.is_pinned(key));
        key.map_or(name, String::as_str)
    }

    /// Whether `row`, of the pinned command `key`, says another name than the one it was pinned by.
    pub(super) fn is_other(&self, row: &MenuEntry, key: &str) -> bool {
        matches!(row, MenuEntry::Item(item) if pin_key(&[&item.label]) != key)
            && self.verbs.iter().any(|(_, of)| of == key)
    }

    /// Gives the rows of `rows` that are pinned commands under another name those commands' pin
    /// keys; one `hidden` by its own name stays apart. Returns the names not known before, each
    /// with its pin key.
    pub(super) fn apply(
        &self,
        rows: &mut [MenuEntry],
        hidden: impl Fn(&str) -> bool,
    ) -> Vec<(String, String)> {
        if self.verbs.is_empty() {
            return Vec::new();
        }
        let mut found: Vec<(usize, String, String)> = Vec::new();
        for (ix, row) in rows.iter().enumerate() {
            let MenuEntry::Item(MenuItem {
                pin: Some(name),
                verb,
                ..
            }) = row
            else {
                continue;
            };
            if self.is_pinned(name) || hidden(name) {
                continue;
            }
            let missing = |key: &&str| find_pinned(rows, key).is_none();
            let by_verb = || {
                let verb = verb.as_deref()?;
                let same = |(own, _): &&(String, String)| own.eq_ignore_ascii_case(verb);
                let mut keys = self.verbs.iter().filter(same).map(|(_, key)| key.as_str());
                keys.find(missing)
            };
            let by_name = Some(self.key_of(name)).filter(|key| key != name && missing(key));
            if let Some(key) = by_name.or_else(by_verb) {
                found.push((ix, name.clone(), key.to_owned()));
            }
        }
        for (ix, _, key) in &found {
            if let MenuEntry::Item(item) = &mut rows[*ix] {
                item.pin = Some(key.clone());
            }
        }
        let names = found.into_iter().map(|(_, name, key)| (name, key));
        names
            .filter(|(name, key)| self.names.get(name) != Some(key))
            .collect()
    }
}

impl ContextMenu {
    /// What pinned command `key` is called in menus of this kind of item, with its access key,
    /// where that is another name than the one it was pinned by.
    pub(super) fn name_here(&self, key: &str) -> Option<(&str, Option<Access>)> {
        self.recalled_items()
            .find(|(name, _)| *name != key && self.pin_names.key_of(name) == key)
    }

    /// `row`, the pinned command `key` before it is read, says what it is called here.
    pub(super) fn call_as_here(&self, row: &mut MenuEntry, key: &str) {
        if let MenuEntry::Item(item) = row
            && let Some((name, access)) = self.name_here(key)
        {
            item.label = name.to_owned().into();
            item.access = access;
        }
    }
}

/// Keeps the other names `learned` (name, pin key) of commands still pinned.
pub(super) fn note_pin_names(learned: Vec<(String, String)>, cx: &mut gpui::App) {
    if learned.is_empty() {
        return;
    }
    cx.defer(move |cx| {
        let settings = &SettingsStore::global(cx).read(cx).settings;
        let news: Vec<(String, String)> = learned
            .into_iter()
            .filter(|(name, key)| {
                settings.menu_pinned.contains(key) && settings.menu_pin_names.get(name) != Some(key)
            })
            .collect();
        if !news.is_empty() {
            SettingsStore::global(cx).update(cx, |store, cx| {
                store.update(|s| s.menu_pin_names.extend(news), cx);
            });
        }
    });
}
