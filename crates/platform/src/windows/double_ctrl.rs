// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! Ctrl pressed twice as a key that works in every program (#799). Windows registers no such key
//! (`hotkey.rs`), so the keyboard hook Arke has for Win+E (`e_hook.rs`) looks for it, and only
//! while the user chose it.
//!
//! Both presses go on to Windows and the program in front as always: Arke only learns of them. It
//! counts when the same Ctrl key goes down, up, down and up with no other key pressed, no mouse
//! button clicked and none of the other modifiers held, each press within the system's double-click
//! time of the one before. It is the second release that counts, so a tap followed by Ctrl+C is
//! still Ctrl+C.

use std::cell::Cell;
use std::sync::Arc;

use parking_lot::Mutex;
use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;

use super::e_hook::{KeyEvent, Runner, runner};

const VK_LCONTROL: u16 = 0xA2;
const VK_RCONTROL: u16 = 0xA3;
/// Shift, Alt and the two Windows keys.
const OTHER_MODIFIERS: [u16; 4] = [0x10, 0x12, 0x5B, 0x5C];
/// The left, right and middle mouse buttons.
const BUTTONS: [u16; 3] = [0x01, 0x02, 0x04];

/// How far a double press has come, with the Ctrl key it is made with and when that went down (the
/// tick count).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Taps {
    #[default]
    None,
    Down(u16, u32),
    Up(u16, u32),
    DownAgain(u16, u32),
}

impl Taps {
    /// Follows one key event at `now`; true when it ends a double press. The presses may be `gap`
    /// milliseconds apart. `held` answers whether another modifier or a mouse button is held,
    /// `clicked` whether a button was pressed since it was last asked.
    fn follow(
        &mut self,
        event: KeyEvent,
        now: u32,
        gap: impl Fn() -> u32,
        held: impl FnOnce() -> bool,
        clicked: impl FnOnce() -> bool,
    ) -> bool {
        let vk = event.vk;
        if vk != VK_LCONTROL && vk != VK_RCONTROL {
            // A letter typed just before may still be let go during the first press.
            if event.down {
                *self = Self::None;
            }
            return false;
        }
        let in_time = |at: u32| now.wrapping_sub(at) <= gap();
        let was = std::mem::take(self);
        *self = match (was, event.down) {
            // Held down, it repeats.
            (Self::Down(key, _) | Self::DownAgain(key, _), true) if key == vk => was,
            (Self::Up(key, at), true) if key == vk && in_time(at) => Self::DownAgain(vk, now),
            (_, true) => {
                // Clicks before the first press are no part of it.
                clicked();
                if held() {
                    Self::None
                } else {
                    Self::Down(vk, now)
                }
            }
            (Self::Down(key, at), false) if key == vk && in_time(at) => Self::Up(vk, at),
            (Self::DownAgain(key, at), false) if key == vk && in_time(at) => {
                return !clicked() && !held();
            }
            (_, false) => Self::None,
        };
        false
    }
}

/// Where the presses go while the user has the key.
static TARGET: Mutex<Option<flume::Sender<()>>> = Mutex::new(None);

thread_local! {
    /// Of the hook's thread, where Windows calls it.
    static TAPS: Cell<Taps> = const { Cell::new(Taps::None) };
}

/// One key event the hook got at `now`.
pub(super) fn note(event: KeyEvent, now: u32) {
    let Some(tx) = TARGET.lock().clone() else {
        return;
    };
    let mut taps = TAPS.get();
    let double = taps.follow(
        event,
        now,
        || u32::try_from(super::double_click_time().as_millis()).unwrap_or(u32::MAX),
        || {
            let mut keys = OTHER_MODIFIERS.into_iter().chain(BUTTONS);
            keys.any(|vk| key_state(vk) < 0)
        },
        // Each is asked, which is what makes the next answer be about what comes after.
        || BUTTONS.map(|vk| key_state(vk) & 1 != 0).contains(&true),
    );
    TAPS.set(taps);
    if double {
        let _ = tx.try_send(());
    }
}

/// Negative while the key or button is held; the lowest bit says it was pressed since the last
/// time this was asked.
fn key_state(vk: u16) -> i16 {
    // SAFETY: plain Win32 call.
    unsafe { GetAsyncKeyState(i32::from(vk)) }
}

/// The key while the user has it. Dropping it leaves the hook to Win+E, or ends it.
pub struct DoubleCtrl {
    _hook: Arc<Runner>,
}

impl DoubleCtrl {
    /// Has the hook look for the double press; each one sends `()` on `tx` (a full channel drops
    /// it). From the UI thread, as dropping it.
    ///
    /// # Errors
    /// When Windows refuses the hook.
    pub fn start(tx: flume::Sender<()>) -> Result<Self, String> {
        let hook = runner().ok_or("the keyboard hook's thread did not start")?;
        hook.installed()?;
        *TARGET.lock() = Some(tx);
        Ok(Self { _hook: hook })
    }
}

impl Drop for DoubleCtrl {
    fn drop(&mut self) {
        *TARGET.lock() = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const C: u16 = 0x43;
    const GAP: u32 = 500;

    /// The times at which a double press was seen in `events` (when, key, down).
    fn seen(events: &[(u32, u16, bool)], held: bool, clicked: bool) -> Vec<u32> {
        let mut taps = Taps::default();
        let mut asked = false;
        events
            .iter()
            .filter(|&&(at, vk, down)| {
                let event = KeyEvent {
                    vk,
                    down,
                    time: at,
                    injected: false,
                };
                taps.follow(
                    event,
                    at,
                    || GAP,
                    || held,
                    // The first question only clears what was before.
                    || std::mem::replace(&mut asked, true) && clicked,
                )
            })
            .map(|(at, ..)| *at)
            .collect()
    }

    /// Ctrl pressed at `first` and at `second`, each for 60 ms.
    fn twice(key: u16, first: u32, second: u32) -> [(u32, u16, bool); 4] {
        [
            (first, key, true),
            (first + 60, key, false),
            (second, key, true),
            (second + 60, key, false),
        ]
    }

    #[test]
    fn two_quick_presses_count_at_the_second_release() {
        for key in [VK_LCONTROL, VK_RCONTROL] {
            assert_eq!(seen(&twice(key, 1000, 1200), false, false), [1260]);
        }
        // Also as the tick count wraps.
        let start = u32::MAX - 100;
        let wrapped = [
            (start, VK_LCONTROL, true),
            (start + 60, VK_LCONTROL, false),
            (100, VK_LCONTROL, true),
            (160, VK_LCONTROL, false),
        ];
        assert_eq!(seen(&wrapped, false, false), [160]);
    }

    #[test]
    fn slow_presses_and_long_ones_do_not_count() {
        assert!(seen(&twice(VK_LCONTROL, 1000, 1501), false, false).is_empty());
        // The second one held, repeating, as for zooming with the wheel.
        let held = [
            (1000, VK_LCONTROL, true),
            (1060, VK_LCONTROL, false),
            (1200, VK_LCONTROL, true),
            (1600, VK_LCONTROL, true),
            (1701, VK_LCONTROL, false),
        ];
        assert!(seen(&held, false, false).is_empty());
        // One that came too late starts another double press.
        let mut three = twice(VK_LCONTROL, 1000, 1600).to_vec();
        three.extend([(1800, VK_LCONTROL, true), (1860, VK_LCONTROL, false)]);
        assert_eq!(seen(&three, false, false), [1860]);
    }

    #[test]
    fn another_key_in_between_cancels() {
        // A tap, then Ctrl+C: also when C comes up before Ctrl.
        let copy = [
            (1000, VK_LCONTROL, true),
            (1060, VK_LCONTROL, false),
            (1200, VK_LCONTROL, true),
            (1230, C, true),
            (1260, C, false),
            (1290, VK_LCONTROL, false),
        ];
        assert!(seen(&copy, false, false).is_empty());
        let between = [
            (1000, VK_LCONTROL, true),
            (1060, VK_LCONTROL, false),
            (1100, C, true),
            (1130, C, false),
            (1200, VK_LCONTROL, true),
            (1260, VK_LCONTROL, false),
        ];
        assert!(seen(&between, false, false).is_empty());
        // Ctrl+C twice.
        let copies: Vec<_> = [1000, 1300]
            .into_iter()
            .flat_map(|at| {
                [
                    (at, VK_LCONTROL, true),
                    (at + 30, C, true),
                    (at + 60, C, false),
                    (at + 90, VK_LCONTROL, false),
                ]
            })
            .collect();
        assert!(seen(&copies, false, false).is_empty());
        // A key let go during the first press was typed before it.
        let mut typed = vec![(990, C, true)];
        typed.extend(twice(VK_LCONTROL, 1000, 1200));
        typed.insert(2, (1020, C, false));
        assert_eq!(seen(&typed, false, false), [1260]);
    }

    #[test]
    fn the_two_ctrl_keys_are_not_one() {
        let mixed = [
            (1000, VK_LCONTROL, true),
            (1060, VK_LCONTROL, false),
            (1200, VK_RCONTROL, true),
            (1260, VK_RCONTROL, false),
        ];
        assert!(seen(&mixed, false, false).is_empty());
    }

    #[test]
    fn held_modifiers_and_clicks_cancel() {
        let events = twice(VK_LCONTROL, 1000, 1200);
        assert!(seen(&events, true, false).is_empty(), "with Shift held");
        assert!(seen(&events, false, true).is_empty(), "a Ctrl+click");
    }
}
