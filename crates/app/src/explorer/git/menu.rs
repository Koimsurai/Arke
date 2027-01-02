// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! The branch at the end of the status row, and its menu.
//!
//! - The corner says which branch it is and how many commits there are to take in (down) and to
//!   send (up). A click or F6 opens the menu above it, with the keyboard in it, until Esc, a
//!   click elsewhere, or something was chosen that is done elsewhere in the window.
//! - The arrows go through all of it from top to bottom, and typing goes to a branch, as in a
//!   list of files. Delete, or the button on its row, deletes a branch; the server's stays.
//! - While something is being done the corner says what, and the menu only offers to stop it.

use std::cell::RefCell;
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Instant, SystemTime};

use arke_core::vcs::{GitBranch, GitHead, GitPlace};
use arke_core::{DateSection, Entry, EntryKind, TypeAhead};
use arke_remote::hub::git::{GitStop, GitTask};
use gpui::{
    AnyElement, App, ClickEvent, Context, Div, Entity, FocusHandle, Focusable as _, KeyBinding,
    KeyDownEvent, MouseButton, MouseDownEvent, Pixels, ScrollStrategy, SharedString, Stateful,
    Subscription, UniformListScrollHandle, Window, actions, anchored, deferred, div, prelude::*,
    px, svg,
};

use super::super::{item_list, scrolled};
use super::{Explorer, GitCorner, Job};
use crate::a11y::A11yExt as _;
use crate::assets::Icon;
use crate::components::{Button, ButtonSize, ButtonVariant, IconButton, IconButtonSize, MenuRow};
use crate::keynav::step_around;
use crate::motion::Leaving;
use crate::text_input::{InputEvent, TextInput};
use crate::theme;

actions!(
    git_menu,
    [
        /// Up, Shift+Tab: the row before.
        GitUp,
        /// Down, Tab: the row after.
        GitDown,
        /// Enter, Space: does what the row says.
        GitGo,
        /// Delete: deletes the branch the keyboard is on.
        GitDelete,
        /// Escape: out of the menu.
        GitLeave
    ]
);

const CONTEXT: &str = "GitMenu";

pub(in crate::explorer) fn bind_keys(cx: &mut App) {
    let menu = Some(CONTEXT);
    cx.bind_keys([
        KeyBinding::new("up", GitUp, menu),
        KeyBinding::new("down", GitDown, menu),
        KeyBinding::new("shift-tab", GitUp, menu),
        KeyBinding::new("tab", GitDown, menu),
        KeyBinding::new("enter", GitGo, menu),
        KeyBinding::new("space", GitGo, menu),
        KeyBinding::new("delete", GitDelete, menu),
        KeyBinding::new("escape", GitLeave, menu),
    ]);
}

/// Branches shown at once; the half one says there is more.
const ROWS: f32 = 8.5;

fn width() -> Pixels {
    theme::width_for_text(286.)
}

/// What the keyboard can be on, from top to bottom.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Row {
    /// Asking the server what is new.
    Check,
    Branch(usize),
    /// Making a branch.
    New,
    Pull,
    Push,
    Sync,
    /// Stopping what is being done.
    Stop,
}

/// The menu while it is open.
pub(super) struct Menu {
    focus: FocusHandle,
    at: Option<Row>,
    /// The name of the branch being made.
    naming: Option<Naming>,
    scroll: UniformListScrollHandle,
    bar: crate::scrollbar::ScrollbarDrag,
    typed: RefCell<TypeAhead>,
}

struct Naming {
    name: Entity<TextInput>,
    _heard: Subscription,
    /// Why it can't be that name.
    refused: Option<SharedString>,
}

impl Explorer {
    /// The menu has the keyboard.
    pub(crate) fn git_menu_held(&self, window: &Window, cx: &App) -> bool {
        self.git.menu.as_ref().is_some_and(|menu| {
            menu.focus.contains_focused(window, cx)
                || menu
                    .naming
                    .as_ref()
                    .is_some_and(|naming| naming.name.focus_handle(cx).is_focused(window))
        })
    }

    /// Before each render: the menu goes once the keyboard went elsewhere or its corner is gone.
    pub(in crate::explorer) fn sync_git_menu(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.git.menu.is_some() && (!self.git_chip_shown() || !self.git_menu_held(window, cx)) {
            self.close_git_menu(window, cx);
        }
    }

    /// F6: the menu opens with the keyboard on the branch the folder is on.
    pub(crate) fn hold_git_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_git_menu(true, window, cx);
    }

    /// `keyboard`: the row the keys are on shows from the start.
    fn open_git_menu(&mut self, keyboard: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.git_chip_shown() {
            return;
        }
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        self.git.closing = None;
        self.git.menu = Some(Menu {
            focus,
            at: None,
            naming: None,
            scroll: UniformListScrollHandle::new(),
            bar: crate::scrollbar::ScrollbarDrag::default(),
            typed: RefCell::default(),
        });
        if keyboard {
            let start = self.git_start_row();
            self.go_to_git_row(start);
        }
        self.read_git_branches(cx);
        cx.notify();
    }

    /// Closes the menu; the keyboard goes back to the files if it was in it. `false` when it
    /// wasn't open.
    pub(super) fn close_git_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let held = self.git_menu_held(window, cx);
        let Some(menu) = self.git.menu.take() else {
            return false;
        };
        Leaving::start(self, menu, |this| &mut this.git.closing, cx);
        if held {
            window.focus(&self.list_focus, cx);
        }
        cx.notify();
        true
    }

    /// The branches were read: the row the keyboard is on follows its branch.
    pub(super) fn git_branches_read(
        &mut self,
        root: PathBuf,
        found: Rc<[GitBranch]>,
        cx: &mut Context<Self>,
    ) {
        let before = self.git_branches();
        if let Some(Row::Branch(at)) = self.git.menu.as_ref().and_then(|menu| menu.at) {
            let name = before.get(at).map(|branch| branch.name.as_str());
            let now = found
                .iter()
                .position(|branch| Some(branch.name.as_str()) == name);
            if let Some(menu) = &mut self.git.menu {
                menu.at = (!found.is_empty()).then(|| Row::Branch(now.unwrap_or(0)));
            }
        }
        self.git.branches = Some((root, found));
        cx.notify();
    }

    /// The rows the keyboard can be on now.
    fn git_rows(&self) -> Vec<Row> {
        if self.git.job.is_some() {
            return vec![Row::Stop];
        }
        let Some(place) = self.git_shown() else {
            return Vec::new();
        };
        let on_branch = matches!(place.head, GitHead::Branch(_));
        let mut rows = Vec::new();
        if place.has_server {
            rows.push(Row::Check);
        }
        rows.extend((0..self.git_branches().len()).map(Row::Branch));
        rows.push(Row::New);
        if place.has_server && on_branch {
            if place.ends.is_some() {
                rows.push(Row::Pull);
            }
            rows.extend([Row::Push, Row::Sync]);
        }
        rows
    }

    /// Where the keyboard starts: on the first branch, which is the one the folder is on.
    fn git_start_row(&self) -> Row {
        if self.git.job.is_some() {
            Row::Stop
        } else if self.git_branches().is_empty() {
            Row::New
        } else {
            Row::Branch(0)
        }
    }

    fn go_to_git_row(&mut self, row: Row) {
        let Some(menu) = &mut self.git.menu else {
            return;
        };
        menu.at = Some(row);
        if let Row::Branch(at) = row {
            menu.scroll.scroll_to_item(at, ScrollStrategy::Nearest);
        }
    }

    fn step_git_row(&mut self, forward: bool, cx: &mut Context<Self>) {
        let Some(menu) = &self.git.menu else {
            return;
        };
        if menu.naming.is_some() {
            return;
        }
        let rows = self.git_rows();
        let to = match menu
            .at
            .and_then(|at| rows.iter().position(|row| *row == at))
        {
            Some(at) => rows
                .get(step_around(Some(at), rows.len(), forward))
                .copied(),
            None if forward => Some(self.git_start_row()),
            None => rows.last().copied(),
        };
        if let Some(to) = to {
            self.go_to_git_row(to);
            cx.notify();
        }
    }

    /// Typing goes to a branch, as in a list of files.
    fn type_in_git_menu(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let Some(menu) = &self.git.menu else {
            return;
        };
        let Some(text) = crate::explorer::typed_text(event) else {
            return;
        };
        if menu.naming.is_some() || self.git.job.is_some() {
            return;
        }
        cx.stop_propagation();
        let branches: Vec<Entry> = self
            .git_branches()
            .iter()
            .map(|branch| Entry::new(branch.name.as_str(), EntryKind::File, 0, None, 0))
            .collect();
        let current = match menu.at {
            Some(Row::Branch(at)) => Some(at),
            _ => None,
        };
        let to = (menu.typed.borrow_mut()).input(text, Instant::now(), &branches, current);
        if let Some(to) = to {
            self.go_to_git_row(Row::Branch(to));
            cx.notify();
        }
    }

    /// Enter, or a click on `row`.
    fn take_git_row(&mut self, row: Row, window: &mut Window, cx: &mut Context<Self>) {
        // Fading out: it is nobody's any more.
        if self.git.menu.is_none() {
            return;
        }
        let task = match row {
            Row::Stop => {
                self.stop_git(window, cx);
                return;
            }
            Row::New => {
                self.name_git_branch(window, cx);
                return;
            }
            Row::Branch(at) => {
                let branches = self.git_branches();
                let Some(branch) = branches.get(at) else {
                    return;
                };
                if branch.current {
                    self.close_git_menu(window, cx);
                    return;
                }
                GitTask::Switch {
                    name: branch.name.clone(),
                    only_on: branch.only_on.clone(),
                }
            }
            Row::Check => GitTask::Check,
            Row::Pull => GitTask::Pull,
            Row::Push => GitTask::Push,
            Row::Sync => GitTask::Sync,
        };
        // What asking the server found is read in the menu; the rest shows in the window.
        if task != GitTask::Check {
            self.close_git_menu(window, cx);
        }
        self.run_git(task, window, cx);
    }

    /// The row for a new branch turns into the box for its name.
    fn name_git_branch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = cx.new(|cx| TextInput::new(t!("repo.name"), cx).key_stop());
        let heard = cx.subscribe_in(
            &name,
            window,
            |this, name, event: &InputEvent, window, cx| match event {
                InputEvent::Changed => {
                    let naming = this.git.menu.as_mut().and_then(|menu| menu.naming.as_mut());
                    if let Some(naming) = naming {
                        naming.refused = None;
                    }
                    cx.notify();
                }
                InputEvent::Confirm => {
                    let name = name.read(cx).committed_text().trim().to_owned();
                    if !name.is_empty() {
                        this.run_git(GitTask::Create { name }, window, cx);
                    }
                }
                InputEvent::Cancel => this.stop_naming_git_branch(window, cx),
            },
        );
        let focus = name.focus_handle(cx);
        if let Some(menu) = &mut self.git.menu {
            menu.at = Some(Row::New);
            menu.naming = Some(Naming {
                name,
                _heard: heard,
                refused: None,
            });
            window.focus(&focus, cx);
        }
        cx.notify();
    }

    fn stop_naming_git_branch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(menu) = &mut self.git.menu
            && menu.naming.take().is_some()
        {
            window.focus(&menu.focus, cx);
            cx.notify();
        }
    }

    /// Says under the box why the name in it won't do. `false` when no name is being typed.
    pub(super) fn git_name_refused(&mut self, stop: &GitStop) -> bool {
        let naming = self.git.menu.as_mut().and_then(|menu| menu.naming.as_mut());
        let Some(naming) = naming else {
            return false;
        };
        naming.refused = Some(stop.to_string().into());
        true
    }

    /// Deletes the branch listed at `at`, unless the folder is on it or it is only on a server.
    fn delete_git_branch(&mut self, at: usize, window: &Window, cx: &mut Context<Self>) {
        let branches = self.git_branches();
        let Some(branch) = branches.get(at).filter(|branch| can_delete(branch)) else {
            return;
        };
        if self.git.menu.is_some() {
            let task = GitTask::Delete {
                name: branch.name.clone(),
                unmerged: false,
            };
            self.run_git(task, window, cx);
        }
    }

    /// The branch at the end of the status row, and the menu above it while that is open.
    pub(in crate::explorer) fn render_git_chip(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let place = self.git_shown()?;
        let said = self.git.said.clone();
        let popup = if let Some(menu) = &self.git.menu {
            Some(crate::motion::appear(
                div().child(self.render_git_menu(menu, place, window, cx)),
                "git-menu-appear",
                0.,
                crate::motion::NUDGE,
            ))
        } else {
            self.git.closing.as_ref().map(|ghost| {
                crate::motion::leave(
                    div().child(self.render_git_menu(&ghost.value, place, window, cx)),
                    ghost.id("git-menu-leave"),
                    0.,
                    crate::motion::NUDGE,
                )
            })
        };
        Some(
            div()
                .id("git-corner")
                .a11y_announce_each(said.0, || said.1)
                .relative()
                .min_w_0()
                .child(self.render_git_branch_button(place, cx))
                .children(popup.map(|popup| {
                    div().absolute().bottom(theme::s_24()).right_0().child(
                        deferred(
                            anchored()
                                .anchor(gpui::Anchor::BottomRight)
                                .snap_to_window_with_margin(theme::s_8())
                                .child(popup),
                        )
                        .with_priority(1),
                    )
                }))
                .into_any_element(),
        )
    }

    /// The branch itself, how far it is from the server's, or what is being done to it.
    fn render_git_branch_button(
        &self,
        place: &GitPlace,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let open = self.git.menu.is_some();
        let doing = (self.git.job.as_ref()).filter(|job| job.root == place.root);
        let distance = self.git.distance().unwrap_or_default();
        let label = crate::a11y::active().then(|| {
            let mut parts = vec![t!("repo.on_branch", name = place.head.name()).into_owned()];
            parts.extend(doing.map(|job| doing_text(job).to_string()));
            if distance.behind > 0 {
                parts.push(tn!("repo.behind", distance.behind).into_owned());
            }
            if distance.ahead > 0 {
                parts.push(tn!("repo.ahead", distance.ahead).into_owned());
            }
            parts.join(", ")
        });
        div()
            .id("git-chip")
            .debug_selector(|| "git-chip".to_owned())
            .a11y_button(label.unwrap_or_default())
            .a11y_open_close(open, cx.entity().downgrade(), |this, window, cx| {
                if !this.close_git_menu(window, cx) {
                    this.hold_git_menu(window, cx);
                }
            })
            .h(theme::s_20())
            .min_w_0()
            .px(theme::s_6())
            .flex()
            .items_center()
            .gap(theme::s_6())
            .rounded(theme::r_4())
            .text_color(theme::text_muted())
            .cursor_pointer()
            .map(|d| {
                if open {
                    d.bg(theme::wash_strong())
                } else {
                    d.bg(theme::wash()).hover(|s| s.bg(theme::wash_strong()))
                }
            })
            .child(
                svg()
                    .path(Icon::Git.path())
                    .size(theme::scaled_px(15.))
                    .flex_none()
                    .text_color(theme::signal()),
            )
            .child(
                div()
                    .min_w_0()
                    .max_w(theme::width_for_text(160.))
                    .truncate()
                    .child(place.head.name().to_owned()),
            )
            .map(|d| match doing {
                Some(job) => d.child(
                    div()
                        .flex_none()
                        .text_color(theme::text_subtle())
                        .child(doing_text(job)),
                ),
                None => d
                    .children(count(Icon::ArrowUp, true, distance.behind))
                    .children(count(Icon::ArrowUp, false, distance.ahead)),
            })
            .on_hover(cx.listener(|this, on: &bool, _, cx| {
                this.git.on_chip = *on;
                // Read by the time the menu opens.
                if *on && this.git.menu.is_none() {
                    this.read_git_branches(cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, window, cx| {
                    // The files would take the keyboard with the press.
                    cx.stop_propagation();
                    window.prevent_default();
                    if !this.close_git_menu(window, cx) {
                        this.open_git_menu(false, window, cx);
                    }
                }),
            )
    }

    fn render_git_menu(
        &self,
        menu: &Menu,
        place: &GitPlace,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let line = || {
            div()
                .mx(theme::s_16())
                .my(theme::s_4())
                .h(px(1.))
                .bg(theme::line())
        };
        let server = place
            .has_server
            .then(|| self.render_git_server(menu, place, cx));
        let stop =
            (self.git.job.is_some() && !place.has_server).then(|| Self::render_git_stop(menu, cx));
        div()
            .id("git-menu")
            .debug_selector(|| "git-menu".to_owned())
            .a11y(gpui::Role::Menu, GitCorner::name(place))
            .key_context(CONTEXT)
            .track_focus(&menu.focus)
            .on_action(cx.listener(|this, _: &GitUp, _, cx| this.step_git_row(false, cx)))
            .on_action(cx.listener(|this, _: &GitDown, _, cx| this.step_git_row(true, cx)))
            .on_action(cx.listener(|this, _: &GitGo, window, cx| {
                let at = this.git.menu.as_ref().and_then(|menu| menu.at);
                if let Some(row) = at.filter(|row| this.git_rows().contains(row)) {
                    this.take_git_row(row, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &GitDelete, window, cx| {
                if let Some(Row::Branch(at)) = this.git.menu.as_ref().and_then(|menu| menu.at) {
                    this.delete_git_branch(at, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &GitLeave, window, cx| {
                this.close_git_menu(window, cx);
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                this.type_in_git_menu(event, cx);
            }))
            .occlude()
            .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, window, cx| {
                // On the corner the press closes it itself.
                if !this.git.on_chip {
                    this.close_git_menu(window, cx);
                }
            }))
            .w(width())
            .py(theme::s_6())
            .flex()
            .flex_col()
            .rounded(theme::r_12())
            .bg(theme::overlay())
            .shadow(theme::elev_3())
            .text_size(theme::fs_14())
            .text_color(theme::text())
            .child(self.render_git_header(menu, place, cx))
            .child(line())
            .child(self.render_git_branches(menu, cx))
            // Under rows that scroll, where the last one shown may be cut off.
            .when(self.git_branches().len() as f32 > ROWS, |d| {
                d.child(
                    div()
                        .debug_selector(|| "git-branches-end".to_owned())
                        .child(line().mt(gpui::Pixels::ZERO)),
                )
            })
            .child(self.render_new_git_branch(menu, window, cx))
            .children(server.map(|server| div().child(line()).child(server)))
            .children(stop)
            .into_any_element()
    }

    /// The project, and when its server was last asked: a click asks again.
    fn render_git_header(&self, menu: &Menu, place: &GitPlace, cx: &mut Context<Self>) -> Div {
        let checking = (self.git.job.as_ref()).is_some_and(|job| job.task == GitTask::Check);
        let when = match place.asked {
            _ if checking => t!("repo.checking"),
            Some(asked) => t!(
                "repo.checked",
                when = self.date_text(Some(asked), false).to_string()
            ),
            None => t!("repo.check"),
        };
        let check = place.has_server.then(|| {
            div()
                .id("git-check")
                .debug_selector(|| "git-check".to_owned())
                .a11y_menu_item(
                    format!("{}, {when}", t!("repo.check")),
                    self.git.job.is_none(),
                    false,
                    menu.at == Some(Row::Check),
                )
                .flex_none()
                .px(theme::s_6())
                .py(theme::s_2())
                .rounded(theme::r_4())
                .text_size(theme::fs_12())
                .text_color(theme::text_muted())
                .when(menu.at == Some(Row::Check), |d| d.bg(theme::wash_strong()))
                .when(self.git.job.is_none(), |d| {
                    d.cursor_pointer()
                        .hover(|s| s.bg(theme::wash()))
                        .tooltip(crate::workspace::tooltip(t!("repo.check")))
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.take_git_row(Row::Check, window, cx);
                        }))
                })
                .child(when.into_owned())
        });
        div()
            .pl(theme::s_16())
            .pr(theme::s_8())
            .h(theme::h_ctl_md())
            .flex()
            .items_center()
            .gap(theme::s_8())
            .child(
                svg()
                    .path(Icon::Git.path())
                    .size(theme::icon_lg())
                    .flex_none()
                    .text_color(theme::signal()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_weight(theme::FW_STRONG)
                    .child(GitCorner::name(place)),
            )
            .children(check)
    }

    fn render_git_branches(&self, menu: &Menu, cx: &mut Context<Self>) -> Div {
        let branches = self.git_branches();
        let count = branches.len();
        let (at, idle) = (menu.at, self.git.job.is_none());
        let rows = item_list(
            "git-branches",
            count,
            &menu.scroll,
            cx.processor(move |this, range: Range<usize>, _, cx| {
                range
                    .filter_map(|ix| {
                        let row = this.render_git_branch(ix, branches.get(ix)?, (at, idle), cx);
                        // A row is only as wide as its text by itself.
                        Some(div().w_full().child(row).into_any_element())
                    })
                    .collect()
            }),
        );
        scrolled(rows, &menu.scroll, &menu.bar)
            .flex_none()
            .h(theme::h_ctl_md() * (count as f32).min(ROWS))
    }

    fn render_git_branch(
        &self,
        ix: usize,
        branch: &GitBranch,
        (at, idle): (Option<Row>, bool),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lit = at == Some(Row::Branch(ix));
        let when = if branch.current {
            t!("repo.current").into_owned().into()
        } else {
            self.branch_date(branch.committed)
        };
        // One that is only on a server says which.
        let detail: SharedString = match &branch.only_on {
            Some(server) if when.is_empty() => server.clone().into(),
            Some(server) => format!("{server} · {when}").into(),
            None => when,
        };
        let group: SharedString = format!("git-branch-{ix}").into();
        let deletes = idle && can_delete(branch);
        let color = if branch.current {
            theme::signal()
        } else {
            theme::text_muted()
        };
        let label = if detail.is_empty() {
            branch.name.clone()
        } else {
            format!("{}, {detail}", branch.name)
        };
        let delete = deletes.then(|| {
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .right(theme::s_4())
                .flex()
                .items_center()
                .invisible()
                .group_hover(group.clone(), Styled::visible)
                .when(lit, Styled::visible)
                .child(
                    IconButton::new(("git-delete", ix), Icon::Trash, t!("repo.delete"))
                        .size(IconButtonSize::Compact)
                        .selector(format!("git-delete-{ix}"))
                        .tooltip(crate::workspace::tooltip(t!("repo.delete")))
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            cx.stop_propagation();
                            this.delete_git_branch(ix, window, cx);
                        })),
                )
        });
        MenuRow::new(("git-branch", ix), label)
            .label_element(div().truncate().child(branch.name.clone()))
            .selector(format!("git-branch-{ix}"))
            .icon_element(
                svg()
                    .path(Icon::GitBranch.path())
                    .size(theme::icon())
                    .text_color(if idle { color } else { theme::text_disabled() }),
            )
            .bold(branch.current)
            .highlighted(lit)
            .disabled(!idle)
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.take_git_row(Row::Branch(ix), window, cx);
            }))
            .child(
                div()
                    .flex_none()
                    .text_size(theme::fs_12())
                    .text_color(theme::text_muted())
                    .when(deletes, |d| {
                        d.group_hover(group.clone(), Styled::invisible)
                            .when(lit, Styled::invisible)
                    })
                    .child(detail),
            )
            .children(delete)
            .into_div()
            .group(group)
            .relative()
            .into_any_element()
    }

    /// The day of a branch's last commit, the last ones in words.
    fn branch_date(&self, time: Option<SystemTime>) -> SharedString {
        let shell = self.services.shell.as_ref();
        match crate::explorer::groups::day_buckets(shell).section(time) {
            DateSection::Today => t!("group.today").into_owned().into(),
            DateSection::Yesterday => t!("group.yesterday").into_owned().into(),
            DateSection::LastWeek => t!("group.last_week").into_owned().into(),
            _ => self.date_text(time, false),
        }
    }

    /// "New branch…", or the box for its name.
    fn render_new_git_branch(&self, menu: &Menu, window: &Window, cx: &mut Context<Self>) -> Div {
        let Some(naming) = &menu.naming else {
            let row = MenuRow::new("git-new", t!("repo.new"))
                .icon(Icon::Plus)
                .highlighted(menu.at == Some(Row::New))
                .disabled(self.git.job.is_some())
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.take_git_row(Row::New, window, cx);
                }));
            return div().child(row);
        };
        div()
            .px(theme::s_8())
            .py(theme::s_2())
            .flex()
            .flex_col()
            .gap(theme::s_4())
            .child(
                crate::components::field(&naming.name, window, cx)
                    .debug_selector(|| "git-name".to_owned())
                    .w_full(),
            )
            .children(naming.refused.clone().map(|refused| {
                crate::components::error_line(refused.clone())
                    .id("git-name-refused")
                    .a11y_live(gpui::Role::Alert, refused)
            }))
    }

    /// Taking in, sending, and both.
    fn render_git_server(&self, menu: &Menu, place: &GitPlace, cx: &mut Context<Self>) -> Div {
        let idle = self.git.job.is_none();
        let on_branch = matches!(place.head, GitHead::Branch(_));
        let distance = self.git.distance().unwrap_or_default();
        let row = |id,
                   text: std::borrow::Cow<'static, str>,
                   icon,
                   row: Row,
                   works: bool,
                   many: usize,
                   cx: &mut Context<Self>| {
            let text: SharedString = text.into_owned().into();
            let label = if many > 0 {
                format!("{text}, {}", arke_core::format::format_count(many)).into()
            } else {
                text.clone()
            };
            MenuRow::new(id, label)
                .label_element(div().truncate().child(text))
                .icon(icon)
                .highlighted(menu.at == Some(row))
                .disabled(!works)
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.take_git_row(row, window, cx);
                }))
                .when(many > 0, |d| {
                    d.child(
                        div()
                            .flex_none()
                            .text_size(theme::fs_12())
                            .text_color(theme::text_muted())
                            .child(arke_core::format::format_count(many)),
                    )
                })
        };
        let works = idle && on_branch;
        let pulls = works && place.ends.is_some();
        let pull = row(
            "git-pull",
            t!("repo.pull"),
            Icon::GitPull,
            Row::Pull,
            pulls,
            distance.behind,
            cx,
        );
        let push = row(
            "git-push",
            t!("repo.push"),
            Icon::GitPush,
            Row::Push,
            works,
            distance.ahead,
            cx,
        );
        let last = if idle {
            let button = Button::new("git-sync", t!("repo.sync"))
                .variant(ButtonVariant::Primary)
                .disabled(!on_branch)
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.take_git_row(Row::Sync, window, cx);
                }));
            let at = menu.at == Some(Row::Sync);
            last_row(button, t!("repo.sync").into_owned(), on_branch, at)
        } else {
            Self::render_git_stop(menu, cx)
        };
        div().child(pull).child(push).child(
            div()
                .px(theme::s_8())
                .pt(theme::s_6())
                .pb(theme::s_2())
                .child(last),
        )
    }

    /// The button that stops what is being done.
    fn render_git_stop(menu: &Menu, cx: &mut Context<Self>) -> Stateful<Div> {
        let button = Button::new("git-stop", t!("repo.stop")).on_click(cx.listener(
            |this, _: &ClickEvent, window, cx| {
                this.take_git_row(Row::Stop, window, cx);
            },
        ));
        let at = menu.at == Some(Row::Stop);
        last_row(button, t!("repo.stop").into_owned(), true, at)
    }
}

/// `button` as the last row of the menu, which keeps the keyboard itself: `at` when it is on it.
fn last_row(button: Button, label: String, enabled: bool, at: bool) -> Stateful<Div> {
    button
        .size(ButtonSize::Regular)
        .w_full()
        .into_div()
        .a11y_menu_item(label, enabled, false, at)
        .when(at, |d| d.shadow(theme::focus_ring()))
}

/// Whether `branch` can be deleted here.
const fn can_delete(branch: &GitBranch) -> bool {
    !branch.current && branch.only_on.is_none()
}

/// "↓ 2": commits to take in, or to send. Nothing without any.
fn count(arrow: Icon, down: bool, many: usize) -> Option<Div> {
    (many > 0).then(|| {
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap(theme::s_2())
            .child(
                svg()
                    .path(arrow.path())
                    .size(theme::icon_sm())
                    .text_color(theme::text_muted())
                    .when(down, |s| {
                        s.with_transformation(gpui::Transformation::rotate(gpui::radians(
                            std::f32::consts::PI,
                        )))
                    }),
            )
            .child(arke_core::format::format_count(many))
    })
}

/// What the corner says while `job` runs.
fn doing_text(job: &Job) -> SharedString {
    if job.run.is_stopped() {
        return t!("repo.stopping").into_owned().into();
    }
    match job.task {
        GitTask::Check => t!("repo.checking"),
        GitTask::Pull => t!("repo.pulling"),
        GitTask::Push => t!("repo.pushing"),
        GitTask::Sync => t!("repo.syncing"),
        GitTask::Switch { .. } | GitTask::Create { .. } => t!("repo.switching"),
        GitTask::Delete { .. } => t!("repo.deleting"),
    }
    .into_owned()
    .into()
}
