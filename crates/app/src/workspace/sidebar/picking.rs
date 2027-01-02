// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! The sidebar of the window another program asked for files through (`crate::picker`, #2109).
//!
//! The places are the ones of Arke's windows, drawn by the same rows. Over them are the folders
//! open in Arke, and those chosen from lately. There is no window with tabs behind it, so what
//! only such a window does (menus, drags, tabs) does nothing here, and what is folded or expanded
//! is this window's alone.

use std::cell::Cell;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use arke_core::path::same;
use gpui::{
    AnyElement, App, ClickEvent, Context, Entity, EventEmitter, Focusable as _, Pixels,
    SharedString, Stateful, WeakEntity, Window, div, prelude::*, px,
};

use super::foot::noting;
use super::layout::scrolling_over;
use super::sections::{section_label, section_rule};
use super::{Sidebar, SidebarEvent, SidebarProps};
use crate::a11y::A11yExt as _;
use crate::assets::Icon;
use crate::explorer::{Explorer, Services, TypedList as _};
use crate::layout::Item;
use crate::settings::{SettingsStore, SidebarSection};
use crate::theme;
use crate::workspace::sidebar_keys::{
    NavRow, Open, SidebarDown, SidebarLeave, SidebarOpen, SidebarToggle, SidebarUp,
};

/// The places a picker lists, whatever the user arranged for Arke's windows.
const PLACES: [Item; 4] = [Item::Home, Item::Favorites, Item::ThisPc, Item::Network];

/// How many of the folders chosen from lately show even where the places leave no room: with two,
/// it is clear that there are more than the last one.
const RECENT_MIN: usize = 2;

/// Something that folds in the sidebar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Fold {
    Section(SidebarSection),
    /// A group of favorites, by its name.
    Group(String),
}

/// What was folded or opened in this picker, over what the settings remember.
#[derive(Default)]
pub(super) struct Folds(Vec<(Fold, bool)>);

impl Folds {
    /// Whether `fold` is folded; `None`: as the settings have it.
    pub(super) fn of(&self, fold: &Fold) -> Option<bool> {
        (self.0.iter().find(|entry| entry.0 == *fold)).map(|entry| entry.1)
    }

    pub(super) fn toggle(&mut self, fold: Fold, cx: &mut App) {
        if let Some(entry) = self.0.iter_mut().find(|entry| entry.0 == fold) {
            entry.1 = !entry.1;
            return;
        }
        let settings = &SettingsStore::global(cx).read(cx).settings;
        let folded = match &fold {
            Fold::Section(section) => settings.is_collapsed(*section),
            Fold::Group(name) => (settings.favorite_groups.iter())
                .any(|group| group.name == *name && group.collapsed),
        };
        self.0.push((fold, !folded));
    }
}

/// A folder over the places, as its row has it.
struct Row {
    path: Rc<Path>,
    name: SharedString,
    /// The folder it is in, told where another row has the same name.
    of: Option<SharedString>,
}

/// What only a picker's sidebar has.
#[derive(Default)]
pub(in crate::workspace) struct PickSide {
    pub(super) folds: Folds,
    /// The folders open in Arke, the one used last first.
    open: Vec<Row>,
    /// Those chosen from lately, without the ones above and the favorites.
    recent: Vec<Row>,
    /// How many of `recent` fit, and what that was counted for: the sidebar's height, and how
    /// many places there were. Not the height of the places, so a drive expanded doesn't push
    /// the rows above it away.
    fit: Cell<(usize, Option<(Pixels, usize)>)>,
    /// How tall the sidebar and what is over the places are, as drawn last.
    height: Rc<Cell<Pixels>>,
    above: Rc<Cell<Pixels>>,
}

/// A place chosen in a picker's sidebar.
pub(crate) enum PickPlace {
    Path(PathBuf),
    Home,
}

impl EventEmitter<PickPlace> for Sidebar {}

impl Sidebar {
    /// The sidebar of a picker whose pane is `view`: `open` are the folders open in Arke, `recent`
    /// those chosen from lately, both in the order they are shown in.
    pub(crate) fn picker(
        services: Services,
        view: Entity<Explorer>,
        open: Vec<PathBuf>,
        recent: Vec<PathBuf>,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut this = Self::new(WeakEntity::new_invalid(), services, cx);
        let favorites = &SettingsStore::global(cx).read(cx).settings.pinned;
        this.pick = Some(PickSide::new(open, recent, favorites));
        cx.subscribe_self(|this: &mut Self, event: &SidebarEvent, cx| match event {
            SidebarEvent::Open { path, .. } | SidebarEvent::OpenMiddle { path, .. } => {
                cx.emit(PickPlace::Path(path.clone()));
            }
            SidebarEvent::OpenHome { .. } => cx.emit(PickPlace::Home),
            SidebarEvent::ToggleFolder { path, favorite } => {
                this.toggle_expand(path.clone(), *favorite, cx);
            }
            _ => {}
        })
        .detach();
        this.set_props(
            SidebarProps {
                view: Some(view),
                ..SidebarProps::default()
            },
            cx,
        );
        this.check_pinned_leaves(cx);
        this
    }

    /// Home shows in the picker, or a folder again.
    pub(crate) fn set_pick_home(&mut self, home_open: bool, cx: &mut Context<Self>) {
        let props = SidebarProps {
            home_open,
            ..self.props.clone()
        };
        self.set_props(props, cx);
    }

    /// The picker's sidebar: the folders over the places, then the places, which scroll.
    #[expect(
        clippy::too_many_lines,
        reason = "one column: the card, the folders chosen lately, the places, and their keys"
    )]
    pub(super) fn render_pick_side(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let (Some(pick), Some(view)) = (&self.pick, self.props.view.clone()) else {
            return div().into_any_element();
        };
        self.keys
            .focused
            .set(self.focus.contains_focused(window, cx));
        if let Some((row, part)) = self.keys.start_frame() {
            self.reveal_row(row, part);
        }
        let current = self.here(cx);
        let places = Arc::clone(&view.read(cx).places);
        self.places_glide.target(current.as_ref());
        self.here_row.set(None);

        pick.count(places.len(), &self.places_scroll);
        let (fit, _) = pick.fit.get();
        // Those among the places have their row there.
        let is_place = |row: &&Row| (places.iter()).any(|place| same(&place.path, &row.path));
        let recent = pick.recent.iter().filter(|row| !is_place(row));
        let recent: Vec<&Row> = recent.take(fit).collect();
        let is_here = |row: &Row| current.as_deref() == Some(&*row.path);
        // One row of the current folder is enough: not its twin among the places too.
        let shown_above = (pick.open.iter().chain(recent.iter().copied())).any(is_here);
        let card = (!pick.open.is_empty()).then(|| {
            div()
                .debug_selector(|| "pick-open".to_owned())
                .flex()
                .flex_col()
                .gap(theme::s_2())
                .p(theme::s_2())
                .rounded(theme::r_8())
                .border_1()
                .border_color(theme::line())
                .bg(theme::tray())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .h(theme::h_row_side())
                        .px(theme::s_8())
                        .gap(theme::s_8())
                        .text_size(theme::fs_14())
                        .font_weight(theme::FW_STRONG)
                        .child(crate::brand::drawn_mark(theme::icon()))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .child(t!("picker.open_in_arke").into_owned()),
                        ),
                )
                .children(
                    (pick.open.iter().enumerate())
                        .map(|(ix, row)| self.pick_row(("pick-open", ix), row, is_here(row), cx)),
                )
        });
        let lately = (!recent.is_empty()).then(|| {
            div()
                .debug_selector(|| "pick-recent".to_owned())
                .flex()
                .flex_col()
                .gap(theme::s_2())
                .child(section_label(
                    "pick-recent",
                    Icon::Clock,
                    t!("picker.recent").into_owned(),
                ))
                .children(
                    (recent.iter().enumerate())
                        .map(|(ix, row)| self.pick_row(("pick-recent", ix), row, is_here(row), cx)),
                )
        });
        let parted = card.is_some() || lately.is_some();
        let above = Rc::clone(&pick.above);
        let height = Rc::clone(&pick.height);

        let marked = current.as_deref().filter(|_| !shown_above);
        let items = self.place_rows(&PLACES, false, marked, &places, cx);
        self.reveal_here();
        let settings = &SettingsStore::global(cx).read(cx).settings;
        if !self.is_collapsed(SidebarSection::ThisPc, settings)
            && !settings.is_hidden(SidebarSection::ThisPc)
        {
            self.schedule_follow(current.as_ref(), &places, cx);
        }
        let places_area = scrolling_over(
            Some(self.places_glide.layer(self.places_scroll.clone())),
            div()
                .id("sidebar-places")
                .flex()
                .flex_col()
                .gap(theme::s_2()),
            items,
            &self.places_scroll,
            div().flex_initial().min_h(theme::h_row_side() * 2.),
        )
        .relative()
        .child(
            crate::scrollbar::scrollbar(self.places_scroll.clone(), Rc::clone(&self.places_bar))
                .right(-theme::s_8()),
        );
        if self.frame_wanted.take() {
            window.request_animation_frame();
        }
        div()
            .id("sidebar")
            .a11y(gpui::Role::Tree, t!("a11y.sidebar"))
            .key_context("Sidebar")
            .when(self.keys.focused.get(), |d| d.track_focus(&self.focus))
            .on_action(cx.listener(|this, _: &SidebarUp, _, cx| this.cursor_up(cx)))
            .on_action(cx.listener(|this, _: &SidebarDown, _, cx| this.cursor_down(cx)))
            .on_action(cx.listener(Self::cursor_first))
            .on_action(cx.listener(Self::cursor_last))
            .on_action(cx.listener(Self::cursor_in))
            .on_action(cx.listener(Self::cursor_out))
            .on_action(crate::press_guard::once(
                cx.listener(|this, _: &SidebarOpen, _, cx| this.open_cursor_row(cx)),
            ))
            .on_action(cx.listener(|this, _: &SidebarToggle, window, cx| {
                if !this.type_space(window, cx) {
                    this.open_cursor_row(cx);
                }
            }))
            .on_key_down(cx.listener(Self::on_key_down))
            .on_action(cx.listener(|this, _: &SidebarLeave, window, cx| {
                if let Some(view) = &this.props.view {
                    window.focus(&view.focus_handle(cx), cx);
                }
            }))
            .size_full()
            .relative()
            .child(noting(move |bounds, _| height.set(bounds.size.height)))
            .flex()
            .flex_col()
            .pl(theme::s_12())
            .pr(theme::s_8())
            .pb(theme::s_8())
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_none()
                    .flex_col()
                    .gap(theme::s_4())
                    .child(noting(move |bounds, _| above.set(bounds.size.height)))
                    .children(card)
                    .children(lately)
                    .when(parted, |d| d.child(section_rule("pick-places"))),
            )
            .child(places_area)
            .children(self.render_typing(self.keys.focused.get(), cx))
            .into_any_element()
    }

    /// Goes to the place the cursor is on.
    fn open_cursor_row(&mut self, cx: &mut Context<Self>) {
        if let Some(row) = self.cursor_row() {
            self.open_row(row.open, cx);
        }
    }

    /// The row of a folder over the places.
    fn pick_row(
        &self,
        id: (&'static str, usize),
        row: &Row,
        here: bool,
        cx: &Context<Self>,
    ) -> Stateful<gpui::Div> {
        let (list, ix) = id;
        let path = Rc::clone(&row.path);
        let open = Rc::clone(&row.path);
        let spoken = match &row.of {
            Some(of) => crate::a11y::item_label(&row.name, std::slice::from_ref(of)),
            None => row.name.to_string(),
        };
        let view = self.props.view.as_ref();
        let icon = view.map(|view| {
            crate::folder_icon::folder_icon(
                &view.read(cx).media,
                Rc::clone(&row.path),
                theme::icon(),
            )
        });
        let el = div()
            .id(id)
            .debug_selector(move || format!("{list}-{ix}"))
            .a11y(gpui::Role::TreeItem, spoken)
            .aria_level(1)
            .when(here, |d| d.aria_selected(true).bg(theme::selection()))
            .when(!here, |d| d.hover(|s| s.bg(theme::wash())))
            .flex()
            .flex_none()
            .items_center()
            .h(theme::h_row_side())
            .px(theme::s_8())
            .gap(theme::s_8())
            .rounded(theme::r_8())
            .cursor_pointer()
            .children(icon)
            .child(div().min_w_0().truncate().child(row.name.clone()))
            .when_some(row.of.clone(), |d, of| {
                d.child(
                    div()
                        .min_w_0()
                        .flex_shrink(2.)
                        .truncate()
                        .text_size(theme::fs_12())
                        .text_color(theme::text_subtle())
                        .child(of),
                )
            })
            .tooltip(crate::workspace::tooltip(path.display().to_string()))
            .on_click(cx.listener(move |_, e: &ClickEvent, _, cx| {
                if e.click_count() <= 1 {
                    cx.emit(PickPlace::Path(path.to_path_buf()));
                }
            }));
        let called = self.keys.name_of_row(&row.name);
        self.nav_row(
            el,
            SharedString::from(format!("{list}-{ix}")),
            here,
            move || NavRow {
                name: called,
                depth: 1,
                expanded: None,
                open: Open::Folder(open),
                expand: None,
                menu: None,
                pin: None,
                section: None,
            },
        )
    }
}

impl PickSide {
    fn new(open: Vec<PathBuf>, recent: Vec<PathBuf>, favorites: &[PathBuf]) -> Self {
        let mut seen = HashSet::new();
        let open: Vec<PathBuf> = open
            .into_iter()
            .filter(|path| seen.insert(arke_core::path::key(path)))
            .collect();
        seen.extend(favorites.iter().map(|path| arke_core::path::key(path)));
        let recent: Vec<PathBuf> = recent
            .into_iter()
            .filter(|path| seen.insert(arke_core::path::key(path)))
            .collect();
        let count = open.len();
        let all: Vec<PathBuf> = open.into_iter().chain(recent).collect();
        let mut rows: Vec<Row> = crate::place_names::told_apart(&all)
            .into_iter()
            .zip(&all)
            .map(|((name, of), path)| Row {
                path: Rc::from(path.as_path()),
                name: name.into(),
                of: of.map(Into::into),
            })
            .collect();
        let recent = rows.split_off(count);
        Self {
            open: rows,
            recent,
            fit: Cell::new((RECENT_MIN, None)),
            ..Self::default()
        }
    }

    /// Counts how many of the recent folders fit over the `places`, from what the last frame drew,
    /// where that isn't what they were counted for.
    fn count(&self, places: usize, scroll: &gpui::ScrollHandle) {
        let (shown, counted) = self.fit.get();
        let (height, drawn) = (self.height.get(), scroll.bounds().size.height);
        let now = Some((height, places));
        if height <= px(0.) || drawn <= px(0.) || counted == now {
            return;
        }
        let shown = shown.min(self.recent.len());
        let below = drawn + scroll.max_offset().y;
        let free = height - self.above.get() - below - theme::s_8();
        self.fit.set((
            fitting(shown, free, theme::h_row_side() + theme::s_2()),
            now,
        ));
    }
}

/// How many rows of `pitch` there is room for, with `shown` of them drawn and `free` left over
/// (less than nothing where they take too much).
fn fitting(shown: usize, free: Pixels, pitch: Pixels) -> usize {
    let more = (free / pitch).floor();
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss,
        reason = "a count of rows on a screen, brought up to at least two"
    )]
    let rows = (shown as f32 + more).max(RECENT_MIN as f32) as usize;
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(rows: &[Row]) -> Vec<(&str, Option<&str>)> {
        rows.iter()
            .map(|row| (row.name.as_ref(), row.of.as_ref().map(AsRef::as_ref)))
            .collect()
    }

    /// A folder is listed once, where it comes first, and one named like another says where it is.
    #[test]
    fn each_folder_is_listed_once_and_told_apart() {
        let p = |path: &str| PathBuf::from(path);
        let side = PickSide::new(
            vec![p("/w/site/art"), p("/w/plan"), p("/w/site/art")],
            vec![
                p("/w/plan"),
                p("/w/offer/art"),
                p("/home/docs"),
                p("/w/new"),
            ],
            &[p("/home/docs")],
        );
        assert_eq!(names(&side.open), [("art", Some("site")), ("plan", None)]);
        assert_eq!(names(&side.recent), [("art", Some("offer")), ("new", None)]);
    }

    #[test]
    fn as_many_recent_folders_show_as_fit() {
        assert_eq!(fitting(2, px(100.), px(30.)), 5);
        assert_eq!(fitting(5, px(-40.), px(30.)), 3);
        assert_eq!(fitting(2, px(-400.), px(30.)), RECENT_MIN);
    }
}
