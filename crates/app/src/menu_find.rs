// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! A box at the top of a menu that finds its rows by what is typed: the menu's "Tags"
//! (`explorer/menu/tags.rs`) and the list of workspaces (`workspace/sidebar/menu_find.rs`).
//!
//! A menu's windows never take the keyboard, so what is typed goes to a text box in the window the
//! menu is of, there under the menu but not to be seen ([`typed_box`]), which gives input methods
//! their place too; the box in the menu shows what is in it ([`shown_box`]).

use gpui::{
    App, Div, Entity, Keystroke, Pixels, Point, SharedString, Stateful, anchored, deferred, div,
    prelude::*, px,
};

use crate::a11y::A11yExt as _;
use crate::text_input::TextInput;
use crate::theme;

/// Whether `typed` is somewhere in `name`, in capitals or not.
pub(crate) fn name_has(name: &str, typed: &str) -> bool {
    name.to_lowercase().contains(&typed.trim().to_lowercase())
}

/// Whether the box has a use for `key` while it has the keyboard: typing (AltGr's too, which is
/// Ctrl+Alt), the keys that edit, and the ones that go along the rows.
pub(crate) fn box_takes(key: &Keystroke) -> bool {
    let mods = key.modifiers;
    let name = key.key.as_str();
    let function_key = (name.strip_prefix('f')).is_some_and(|n| n.parse::<u8>().is_ok());
    let edits = matches!(
        name,
        "a" | "c"
            | "v"
            | "x"
            | "y"
            | "z"
            | "left"
            | "right"
            | "home"
            | "end"
            | "backspace"
            | "delete"
            | "insert"
            | "space"
    );
    let alt_gr = mods.control && mods.alt && key.key_char.is_some();
    !mods.platform
        && !function_key
        && !matches!(name, "back" | "forward")
        && (alt_gr || (!mods.alt && (!mods.control || edits)))
}

/// The box as the menu shows it, with the text and caret of `find` or, with nothing typed, `hint`.
pub(crate) fn shown_box(find: Option<&Entity<TextInput>>, hint: &str, cx: &App) -> Div {
    let find = find.map(|find| find.read(cx));
    let text = find.map_or("", TextInput::text);
    let caret = find.map_or(0, |find| find.selection().end).min(text.len());
    let bar = div()
        .flex_none()
        .w(px(1.))
        .h(theme::s_16())
        .bg(theme::text());
    let part = |text: &str| div().flex_none().child(SharedString::from(text.to_owned()));
    let shown = if text.is_empty() {
        div()
            .child(bar)
            .child(part(hint).text_color(theme::text_subtle()))
    } else {
        let (before, after) = text.split_at(caret);
        div().child(part(before)).child(bar).child(part(after))
    };
    crate::components::field_frame(true)
        .h(theme::h_ctl_md())
        .mx(theme::s_8())
        .mb(theme::s_4())
        .child(
            shown
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .overflow_hidden()
                .whitespace_nowrap(),
        )
}

/// The box typed into: where the menu is (`at`, in its owner's window) and as wide, but never
/// seen, so an input method opens its window beside the box shown there. `words` is what a screen
/// reader is told of the row the keys are on, as the keyboard stays in the box.
pub(crate) fn typed_box(
    find: &Entity<TextInput>,
    at: Point<Pixels>,
    width: Pixels,
    words: impl FnOnce() -> Option<String>,
) -> Stateful<Div> {
    div()
        .id("menu-find")
        // Without a role it is no place for the words.
        .role(gpui::Role::Group)
        .a11y_announce(words)
        .child(deferred(
            anchored().position(at).child(
                div()
                    .opacity(0.)
                    .w(width)
                    .h(theme::h_ctl_md())
                    .flex()
                    .px(theme::s_16())
                    .child(find.clone()),
            ),
        ))
}
