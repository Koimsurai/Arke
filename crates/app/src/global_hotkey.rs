// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! The keys that work in every program, set in Settings › Keyboard shortcuts: "Bring Arke forward
//! and search this PC" (#293), which opens a window for it when Arke runs in the background with
//! none, and "Show Arke's folder in the Open or Save window" (#1740). None is bound by default;
//! once the user records one, it is registered with the system.
//!
//! They are stored like every shortcut (`Settings::shortcuts`) and belong to the commands marked
//! `Command::global`; `commands.rs` doesn't bind them in the key map, since they aren't for Arke's
//! own windows. This module keeps the registrations in step with the settings, and remembers why a
//! key could not be registered for the settings row to say so.
//!
//! The system part (`platform/hotkey.rs`) sleeps until the key is pressed, so an unset or idle
//! hotkey costs nothing. Only Ctrl pressed twice (#799), which the system registers for nobody,
//! needs Arke's keyboard hook, from when it is chosen until it isn't.

use std::any::Any;
use std::collections::BTreeMap;
use std::rc::Rc;

use gpui::{App, Entity, Global};

use crate::platform::hotkey::{GlobalKey, HotkeyError};
use crate::settings::SettingsStore;

/// The command that brings Arke forward to search (`commands.rs`).
pub(crate) const SEARCH: &str = "global_search";
/// The command that shows Arke's folder in another program's Open or Save window.
pub(crate) const FILE_DIALOG: &str = "file_dialog_folder";

/// What registers a key with the system: [`SystemBackend`], or a fake in tests. The value it
/// returns gives the key back when dropped.
pub(crate) trait Backend {
    fn register(
        &self,
        key: &GlobalKey,
        presses: flume::Sender<()>,
    ) -> Result<Box<dyn Any>, HotkeyError>;
}

/// The operating system's global keys.
pub(crate) struct SystemBackend;

impl Backend for SystemBackend {
    #[cfg(windows)]
    fn register(
        &self,
        key: &GlobalKey,
        presses: flume::Sender<()>,
    ) -> Result<Box<dyn Any>, HotkeyError> {
        crate::platform::hotkey::register(key, presses)
    }

    #[cfg(not(windows))]
    fn register(&self, _: &GlobalKey, _: flume::Sender<()>) -> Result<Box<dyn Any>, HotkeyError> {
        Err(HotkeyError::Unsupported)
    }
}

/// A key registered (given back when this goes), or why it couldn't be.
type Registration = Result<Box<dyn Any>, HotkeyError>;

/// The key of each command that has one now (its stored spelling), with its registration or why
/// there is none. Changed through `cx.global_mut`, which tells the settings page that draws it.
#[derive(Default)]
pub(crate) struct State(BTreeMap<&'static str, (String, Registration)>);

impl Global for State {}

/// Why `chord` (a stored spelling) is not registered, when it was asked for and failed.
pub(crate) fn failure(chord: &str, cx: &App) -> Option<HotkeyError> {
    let State(keys) = cx.try_global::<State>()?;
    keys.values()
        .find(|(key, _)| key == chord)
        .and_then(|(_, registration)| registration.as_ref().err().cloned())
}

/// The commands with a key of this kind, each with where its presses go.
type Presses = Vec<(&'static str, flume::Sender<()>)>;

/// Keeps the registrations in step with the shortcut settings. Each press runs `on_press` with the
/// command's id. Once per process, UI thread.
pub(crate) fn follow(
    store: &Entity<SettingsStore>,
    backend: Rc<dyn Backend>,
    on_press: impl Fn(&'static str, &mut App) + 'static,
    cx: &mut App,
) {
    let on_press = Rc::new(on_press);
    let presses: Presses = crate::commands::COMMANDS
        .iter()
        .filter(|command| command.global)
        .map(|command| {
            let (tx, rx) = flume::bounded::<()>(4);
            let on_press = Rc::clone(&on_press);
            cx.spawn(async move |cx| {
                while rx.recv_async().await.is_ok() {
                    cx.update(|cx| on_press(command.id, cx));
                }
            })
            .detach();
            (command.id, tx)
        })
        .collect();
    cx.set_global(State::default());
    // Gives the keys back before Arke quits, rather than leaving it to the process's end.
    cx.on_app_quit(|cx| {
        if cx.has_global::<State>() {
            cx.global_mut::<State>().0.clear();
        }
        async {}
    })
    .detach();
    let follow_setting = move |store: &Entity<SettingsStore>, cx: &mut App| {
        sync(store, &*backend, &presses, cx);
    };
    follow_setting(store, cx);
    cx.observe(store, move |store, cx| follow_setting(&store, cx))
        .detach();
}

/// Registers, replaces or gives back the keys to match the settings.
fn sync(store: &Entity<SettingsStore>, backend: &dyn Backend, presses: &Presses, cx: &mut App) {
    let shortcuts = &store.read(cx).settings.shortcuts;
    let wanted: BTreeMap<&'static str, String> = presses
        .iter()
        .filter_map(|(id, _)| {
            let key = shortcuts.get(*id)?.first()?;
            Some((*id, crate::commands::canonical(key)?))
        })
        .collect();
    let State(keys) = cx.global::<State>();
    if keys.len() == wanted.len()
        && keys
            .iter()
            .all(|(id, (key, _))| wanted.get(id) == Some(key))
    {
        return;
    }
    // `global_mut` tells the settings page, which says why when a key isn't registered
    // (`redraw::Stores::HOTKEY`).
    let State(keys) = cx.global_mut::<State>();
    // The old keys go first, all of them: a new one may be a change of its modifiers only, or the
    // key another of these commands had until now.
    keys.retain(|id, (key, _)| wanted.get(id) == Some(key));
    for (id, tx) in presses {
        let Some(key) = wanted.get(id).filter(|_| !keys.contains_key(id)) else {
            continue;
        };
        let registration = GlobalKey::parse(key)
            .ok_or(HotkeyError::Unsupported)
            .and_then(|key| backend.register(&key, tx.clone()));
        match &registration {
            Ok(_) => log::info!("global hotkey: {key} registered for {id}"),
            Err(err) => log::warn!("global hotkey: {key} not registered for {id}: {err}"),
        }
        keys.insert(id, (key.clone(), registration));
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use gpui::TestAppContext;

    use super::*;

    /// What the fake system was asked for, and the channels to send presses on.
    #[derive(Default)]
    struct Fake {
        taken: RefCell<Vec<String>>,
        live: Rc<RefCell<BTreeMap<String, flume::Sender<()>>>>,
    }

    impl Fake {
        /// The keys registered now.
        fn keys(&self) -> Vec<String> {
            self.live.borrow().keys().cloned().collect()
        }

        fn press(&self, key: &str) {
            let sender = self.live.borrow().get(key).cloned();
            sender.expect("the key is registered").send(()).unwrap();
        }
    }

    /// Dropping it gives the fake key back.
    struct Held {
        live: Rc<RefCell<BTreeMap<String, flume::Sender<()>>>>,
        key: String,
    }

    impl Drop for Held {
        fn drop(&mut self) {
            self.live.borrow_mut().remove(&self.key);
        }
    }

    impl Backend for Rc<Fake> {
        fn register(
            &self,
            key: &GlobalKey,
            presses: flume::Sender<()>,
        ) -> Result<Box<dyn Any>, HotkeyError> {
            let key = match key {
                GlobalKey::Chord(chord) => format!("{}{}", u8::from(chord.ctrl), chord.key),
                GlobalKey::DoubleCtrl => "ctrl twice".to_owned(),
            };
            if self.taken.borrow().contains(&key) || self.live.borrow().contains_key(&key) {
                return Err(HotkeyError::Taken);
            }
            self.live.borrow_mut().insert(key.clone(), presses);
            Ok(Box::new(Held {
                live: Rc::clone(&self.live),
                key,
            }))
        }
    }

    /// Stores these keys in one change of the settings.
    fn set_keys(keys: &[(&str, Option<&str>)], cx: &mut TestAppContext) {
        cx.update(|cx| {
            SettingsStore::global(cx).update(cx, |store, cx| {
                store.update(
                    |s| {
                        for &(id, key) in keys {
                            match key {
                                Some(key) => {
                                    s.shortcuts.insert(id.to_owned(), vec![key.to_owned()]);
                                }
                                None => {
                                    s.shortcuts.remove(id);
                                }
                            }
                        }
                    },
                    cx,
                );
            });
        });
        cx.run_until_parked();
    }

    fn set_key(key: Option<&str>, cx: &mut TestAppContext) {
        set_keys(&[(SEARCH, key)], cx);
    }

    fn start(cx: &mut TestAppContext) -> (Rc<Fake>, Rc<RefCell<Vec<&'static str>>>) {
        let fake = Rc::new(Fake::default());
        let pressed = Rc::new(RefCell::new(Vec::new()));
        cx.update(|cx| {
            let store = SettingsStore::init(None, cx);
            let noted = Rc::clone(&pressed);
            follow(
                &store,
                Rc::new(Rc::clone(&fake)),
                move |command, _| noted.borrow_mut().push(command),
                cx,
            );
        });
        (fake, pressed)
    }

    #[gpui::test]
    fn no_key_is_registered_until_one_is_set(cx: &mut TestAppContext) {
        let (fake, _) = start(cx);
        assert!(fake.keys().is_empty(), "nothing by default");
        set_key(Some("ctrl-alt-f"), cx);
        assert_eq!(fake.keys(), ["1f"]);
        // Another key replaces it, clearing gives it back.
        set_key(Some("ctrl-alt-g"), cx);
        assert_eq!(fake.keys(), ["1g"]);
        set_key(None, cx);
        assert!(fake.keys().is_empty());
    }

    /// #799: Ctrl pressed twice is a key like the others.
    #[gpui::test]
    fn ctrl_twice_is_registered_and_given_back(cx: &mut TestAppContext) {
        let (fake, pressed) = start(cx);
        set_key(Some(crate::platform::hotkey::DOUBLE_CTRL), cx);
        assert_eq!(fake.keys(), ["ctrl twice"]);
        fake.press("ctrl twice");
        cx.run_until_parked();
        assert_eq!(*pressed.borrow(), [SEARCH]);
        set_key(Some("ctrl-alt-g"), cx);
        assert_eq!(fake.keys(), ["1g"]);
    }

    #[gpui::test]
    fn a_press_runs_the_handler(cx: &mut TestAppContext) {
        let (fake, pressed) = start(cx);
        set_key(Some("ctrl-alt-f"), cx);
        fake.press("1f");
        cx.run_until_parked();
        assert_eq!(*pressed.borrow(), [SEARCH]);
    }

    /// #1740: each command has a key of its own, and two of them can trade theirs.
    #[gpui::test]
    #[cfg_attr(not(windows), ignore = "only Windows has the second command")]
    fn each_key_runs_its_own_command(cx: &mut TestAppContext) {
        let (fake, pressed) = start(cx);
        set_keys(
            &[
                (SEARCH, Some("ctrl-alt-f")),
                (FILE_DIALOG, Some("ctrl-alt-g")),
            ],
            cx,
        );
        assert_eq!(fake.keys(), ["1f", "1g"]);
        fake.press("1g");
        cx.run_until_parked();
        fake.press("1f");
        cx.run_until_parked();
        assert_eq!(*pressed.borrow(), [FILE_DIALOG, SEARCH]);

        set_keys(
            &[
                (SEARCH, Some("ctrl-alt-g")),
                (FILE_DIALOG, Some("ctrl-alt-f")),
            ],
            cx,
        );
        assert_eq!(fake.keys(), ["1f", "1g"], "both were given back first");
        fake.press("1g");
        cx.run_until_parked();
        assert_eq!(pressed.borrow().last(), Some(&SEARCH));

        // Taking one key away leaves the other command's alone.
        set_keys(&[(FILE_DIALOG, None)], cx);
        assert_eq!(fake.keys(), ["1g"]);
    }

    #[gpui::test]
    fn a_key_another_program_has_is_reported_and_not_kept(cx: &mut TestAppContext) {
        let (fake, _) = start(cx);
        fake.taken.borrow_mut().push("1f".to_owned());
        set_key(Some("ctrl-alt-f"), cx);
        assert!(fake.keys().is_empty());
        cx.update(|cx| {
            assert_eq!(failure("ctrl-alt-f", cx), Some(HotkeyError::Taken));
            assert_eq!(failure("ctrl-alt-g", cx), None, "only the key that failed");
        });
        // A key that works clears the message.
        set_key(Some("ctrl-alt-g"), cx);
        cx.update(|cx| assert_eq!(failure("ctrl-alt-f", cx), None));
        assert_eq!(fake.keys(), ["1g"]);
    }

    #[gpui::test]
    fn a_key_without_control_alt_or_win_is_refused(cx: &mut TestAppContext) {
        let (fake, _) = start(cx);
        set_key(Some("shift-f"), cx);
        assert!(fake.keys().is_empty());
        cx.update(|cx| {
            assert_eq!(failure("shift-f", cx), Some(HotkeyError::Unsupported));
        });
    }
}
