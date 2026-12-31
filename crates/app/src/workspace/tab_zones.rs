// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! What a tab dragged over the panes (or the page) can be let go on: the side it goes beside the
//! folder shown, and the rest, where it gets a window of its own (#2113). A maximized window has no
//! outside to drag a tab to, so this is the way there; it is the same in any other. Both show once
//! the pointer is over them, so a tab moved along its list covers no files.

use gpui::{AnyElement, Context, Div, Pixels, SharedString, Stateful, Window, div, prelude::*, px};

use super::{DraggedTab, Tab, Workspace};
use crate::explorer::Explorer;
use crate::theme;

/// The group both zones are in: the pointer over either shows both.
const ZONES: &str = "tab-drop-zones";

/// The side a dragged tab goes to beside the folder shown.
#[derive(Clone, Copy)]
struct Beside {
    to_right: bool,
    /// The room of the shared preview at the panes' right end.
    reserve: Pixels,
    width: Pixels,
}

impl Workspace {
    /// While a tab is dragged: the places on the panes it can be let go on.
    pub(super) fn render_tab_drop_zones(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let from = self.tab_drag.tab?;
        let title = self.tabs.get(from)?.view().read(cx).tab_title();
        let beside = self.beside_zone(from, cx);
        // The only tab of a window has nothing to leave, and a page alone goes nowhere.
        let own_window = self.tabs.len() > 1 && self.moves_out(from, cx);
        if beside.is_none() && !own_window {
            return None;
        }
        // As far as the paper goes, over whatever is drawn there.
        self.sidebar_is_rail();
        Some(
            div()
                .group(ZONES)
                .absolute()
                .top(Self::top_rows_height(cx))
                .bottom(theme::paper_gap())
                .left(theme::sidebar_width())
                .right(theme::paper_gap())
                .children(own_window.then(|| Self::window_zone(&title, beside, cx)))
                .children(beside.map(|beside| self.split_zone(&title, beside, cx)))
                .into_any_element(),
        )
    }

    /// The side tab `from` can go to: with one folder shown the right half (Arc's split gesture);
    /// with the tabs on top and the window split, the side the tab isn't on. `None` where the split
    /// would show nothing of it: in a window too narrow for two folders, or with a page that takes
    /// the whole width.
    fn beside_zone(&self, from: usize, cx: &Context<Self>) -> Option<Beside> {
        let into = self.active;
        if self.too_narrow()
            || self.tabs.get(from).is_none_or(Tab::is_split)
            || !self.can_be_beside(from)
        {
            return None;
        }
        if Self::horizontal_tabs(cx) {
            // The last tab of the window has nothing to go beside.
            if self.tabs.len() < 2 {
                return None;
            }
        } else if from == into || self.tabs[into].is_split() {
            return None;
        }
        // Exactly the paper the tab goes to (#3097): beside the preview, not over it. With one
        // side, the one it would open, whose preview follows the tab dropped there.
        let to_right = self.sides.is_none() || !self.is_right(from);
        let reserve = if self.sides.is_none() {
            let dropped = self.tabs[from].view();
            self.preview_beside([self.active_view(), dropped], 1, self.drawn_ratio(), cx)
                .map_or(px(0.), crate::explorer::SharedPreview::reserve)
        } else {
            self.preview_reserve()
        };
        let share = if to_right {
            1. - self.drawn_ratio()
        } else {
            self.drawn_ratio()
        };
        Some(Beside {
            to_right,
            reserve,
            width: (self.panes_width_hint() - reserve) * share - theme::paper_gap(),
        })
    }

    /// The zone that puts the tab `title` beside the folder shown.
    fn split_zone(&self, title: &str, beside: Beside, cx: &Context<Self>) -> Stateful<Div> {
        let Beside {
            to_right,
            reserve,
            width,
        } = beside;
        let into = self.active;
        zone("split-drop-zone", t!("split.drop_here", name = title))
            .map(|zone| {
                if to_right {
                    zone.right(reserve)
                } else {
                    zone.left_0()
                }
            })
            .w(width)
            .on_drop(cx.listener(move |this, _: &DraggedTab, window, cx| {
                let Some(from) = this.let_go_on_zone(window) else {
                    return;
                };
                if Self::horizontal_tabs(cx) {
                    this.move_to_side(from, to_right, None, cx);
                    this.focus_active(window, cx);
                } else {
                    this.merge_tabs(from, into, window, cx);
                }
            }))
    }

    /// The tab let go on a zone, where it is by now (it may have moved along its list). `None` with
    /// another window over this one there: it was let go on that one (`render_tab_drop_watch`).
    fn let_go_on_zone(&mut self, window: &Window) -> Option<usize> {
        let owner = Explorer::owner_from(window);
        if self.services.shell.covered_at_cursor(owner) {
            return None;
        }
        self.tab_drag.tab.take()
    }

    /// The zone that opens the tab `title` in a window of its own: all that `beside` leaves.
    fn window_zone(title: &str, beside: Option<Beside>, cx: &Context<Self>) -> Stateful<Div> {
        let taken = beside.map_or(px(0.), |beside| beside.width + theme::paper_gap());
        let (left, right) = match beside {
            Some(Beside {
                to_right: true,
                reserve,
                ..
            }) => (px(0.), reserve + taken),
            Some(Beside { reserve, .. }) => (taken, reserve),
            None => (px(0.), px(0.)),
        };
        zone(
            "window-drop-zone",
            t!("tabs.drop_window_here", name = title),
        )
        .left(left)
        .right(right)
        .on_drop(
            cx.listener(|this, _: &DraggedTab, window: &mut Window, cx| {
                let Some(from) = this.let_go_on_zone(window) else {
                    return;
                };
                let screen = window.bounds().origin + window.mouse_position();
                this.tear_off(from, None, screen, window, cx);
            }),
        )
    }
}

/// A place a tab is let go on, saying `label` in its middle: outlined in the accent, and lit while
/// the tab is over it.
fn zone(id: &'static str, label: impl Into<SharedString>) -> Stateful<Div> {
    div()
        .id(id)
        .debug_selector(move || id.to_owned())
        .absolute()
        .top_0()
        .bottom_0()
        .flex()
        .items_center()
        .justify_center()
        .p(theme::s_16())
        .rounded(theme::r_paper())
        .border_2()
        .border_color(theme::signal_line())
        .bg(theme::signal_tint())
        .opacity(0.)
        .group_drag_over::<DraggedTab>(ZONES, |s| s.opacity(1.))
        .drag_over::<DraggedTab>(|s, _, _, _| {
            s.border_color(theme::signal()).bg(theme::signal_wash())
        })
        .child(
            div()
                .max_w_full()
                .px(theme::s_16())
                .py(theme::s_8())
                .rounded(theme::r_8())
                .bg(theme::overlay())
                .border_1()
                .border_color(theme::line())
                .shadow(theme::elev_float())
                .text_color(theme::text())
                .font_weight(theme::FW_STRONG)
                .child(label.into()),
        )
}
