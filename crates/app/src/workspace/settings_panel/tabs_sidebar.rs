//! Settings › Tabs and windows › Tabs, and Sidebar and Home: where the tabs go and what opening
//! and closing them does, and how the sidebar behaves and which of its sections show. The
//! sections and the Recycle Bin among the favorites are also changed from the sidebar's own menus
//! (#323); this is a second place for the same settings. Home follows the sidebar: it hides the
//! favorites and the network when the sidebar does (#539, #584).

use std::borrow::Cow;

use gpui::{AnyElement, Context, div, prelude::*};
use rust_i18n::t;

use super::rows::{card, choice, set, switch, wrapping_card};
use super::{Page, SettingsPanel};
use crate::assets::Icon;
use crate::settings::{LastTabAction, NewTabAction, SidebarSection, TabLayout};
use crate::theme;

/// Side or top.
pub(super) fn tab_layout_options() -> [(TabLayout, Cow<'static, str>); 2] {
    [
        (TabLayout::Vertical, t!("settings.tabs_side")),
        (TabLayout::Horizontal, t!("settings.tabs_top")),
    ]
}

pub(super) fn tab_layout(p: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
    card(
        Icon::TabsSide,
        t!("settings.tabs"),
        None,
        choice(
            "tabs",
            &tab_layout_options(),
            p.s.tab_layout,
            |st, v| st.tab_layout = v,
            p.ui,
        ),
    )
}

pub(super) fn one_tab_per_folder(p: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
    card(
        Icon::TabOpen,
        t!("settings.one_tab_per_folder"),
        None,
        switch("one-tab-per-folder", p.s.one_tab_per_folder, |st| {
            st.one_tab_per_folder = !st.one_tab_per_folder;
        }),
    )
}

/// What Ctrl+T does (#90).
pub(super) fn new_tab_options() -> [(NewTabAction, Cow<'static, str>); 3] {
    [
        (NewTabAction::GoToFolder, t!("settings.new_tab_box")),
        (NewTabAction::Home, t!("settings.new_tab_home")),
        (NewTabAction::CurrentFolder, t!("settings.new_tab_here")),
    ]
}

pub(super) fn new_tab(p: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
    card(
        Icon::TabNew,
        t!("settings.new_tab"),
        None,
        choice(
            "new-tab",
            &new_tab_options(),
            p.s.new_tab,
            |st, v| st.new_tab = v,
            p.ui,
        ),
    )
}

/// What closing the last tab does (#253, #255).
pub(super) fn last_tab_options() -> [(LastTabAction, Cow<'static, str>); 2] {
    [
        (LastTabAction::CloseWindow, t!("settings.last_tab_close")),
        (LastTabAction::Home, t!("settings.last_tab_home")),
    ]
}

pub(super) fn last_tab(p: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
    card(
        Icon::Close,
        t!("settings.last_tab"),
        None,
        choice(
            "last-tab",
            &last_tab_options(),
            p.s.last_tab,
            |st, v| st.last_tab = v,
            p.ui,
        ),
    )
}

/// Also on the right-click menu of the collapsed sidebar; off by default.
pub(super) fn sidebar_peek(p: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
    card(
        Icon::Sidebar,
        t!("settings.sidebar_peek"),
        None,
        switch("sidebar-peek", p.s.sidebar_peek, |st| {
            st.sidebar_peek = !st.sidebar_peek;
        }),
    )
}

pub(super) fn sidebar_follow(p: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
    card(
        Icon::Subfolders,
        t!("settings.sidebar_follow"),
        None,
        switch("sidebar-follow", p.s.sidebar_follow, |st| {
            st.sidebar_follow = !st.sidebar_follow;
        }),
    )
}

/// The sections that can be hidden, in the order the menu of the sidebar's empty space lists
/// them (`sidebar/sections.rs`), each with its name there.
fn sections_shown() -> [(SidebarSection, Cow<'static, str>); 5] {
    [
        (SidebarSection::Home, t!("home.title")),
        (SidebarSection::Favorites, t!("sidebar.favorites")),
        (SidebarSection::Shelf, t!("shelf.title")),
        (SidebarSection::ThisPc, t!("sidebar.this_pc")),
        (SidebarSection::Network, t!("sidebar.network")),
    ]
}

/// The hidden sections in words: "All shown", or the ones shown.
pub(super) fn sections_words(hidden: &[SidebarSection]) -> Cow<'static, str> {
    if hidden.is_empty() {
        return t!("settings.sidebar_sections_all");
    }
    Cow::Owned(
        sections_shown()
            .into_iter()
            .filter(|(section, _)| !hidden.contains(section))
            .map(|(_, name)| name.into_owned())
            .collect::<Vec<_>>()
            .join(&*t!("settings.reset_names_separator")),
    )
}

/// Element ids of the sections' check boxes (they must be `'static`).
const SECTION_IDS: [&str; 5] = [
    "sidebar-section-home",
    "sidebar-section-favorites",
    "sidebar-section-shelf",
    "sidebar-section-this-pc",
    "sidebar-section-network",
];

/// "Sections shown": a check box per section the sidebar can hide (#323).
pub(super) fn sections(p: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
    let boxes = sections_shown()
        .into_iter()
        .zip(SECTION_IDS)
        .map(|((section, name), id)| {
            crate::components::Checkbox::new(id, name.into_owned(), !p.s.is_hidden(section))
                .key_stop()
                .on_toggle(move |shown, _, cx| set(cx, |st| st.set_hidden(section, !shown)))
        });
    wrapping_card(
        "sidebar-sections",
        Icon::ViewList,
        t!("settings.sidebar_sections"),
        None,
        div()
            .flex()
            .flex_wrap()
            .justify_end()
            .gap_x(theme::s_16())
            .gap_y(theme::s_6())
            .children(boxes)
            .into_any_element(),
    )
}

/// The Recycle Bin at the end of the favorites; its page's pin button and the sidebar's menus
/// change it too (#308).
pub(super) fn recycle_pinned(p: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
    card(
        Icon::Trash,
        t!("settings.recycle_pinned"),
        None,
        switch("recycle-pinned", p.s.recycle_pinned, |st| {
            st.recycle_pinned = !st.recycle_pinned;
        }),
    )
}
