// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! A picker's window: opening it, its title row, and what happens in the pane under it. What is
//! chosen and the answer are `answer.rs`'s.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use arke_core::NavPage;
use gpui::{
    AnyElement, App, Bounds, Context, Entity, FocusHandle, Focusable, KeyBinding, Render,
    RenderImage, SharedString, Subscription, TitlebarOptions, Window, WindowBounds,
    WindowControlArea, WindowOptions, actions, div, img, prelude::*, px, size,
};

use super::answer::{Checking, List, Naming};
use super::{Answer, Mode, Outcome, Reply, Request, Start, filters};
use crate::a11y::A11yExt as _;
use crate::chrome::ChromeExt as _;
use crate::explorer::{Explorer, ExplorerEvent, Picking, Seen, Services, Takes, spawn_thread};
use crate::home::{HomeEvent, HomePage};
use crate::page_filter::FilterPage as _;
use crate::session_state::PickerPlace;
use crate::settings::SettingsStore;
use crate::theme::{self, UiFont as _};
use crate::workspace::{PickPlace, Sidebar};

actions!(
    picker,
    [
        /// Tab: the next of the window's stops.
        NextStop,
        /// Shift+Tab: the previous one.
        PrevStop,
        /// Esc: closes the list that is open, then the question, then the search, then the
        /// window.
        Leave,
    ]
);

const CONTEXT: &str = "Picker";

/// The window's size the first time, and the smallest one, at 100%.
const SIZE: (f32, f32) = (1020., 640.);
const MIN_SIZE: (f32, f32) = (620., 420.);
/// The widest the search box in the title row gets.
const SEARCH_W: f32 = 360.;

pub(crate) fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("tab", NextStop, Some(CONTEXT)),
        KeyBinding::new("shift-tab", PrevStop, Some(CONTEXT)),
        KeyBinding::new("escape", Leave, Some(CONTEXT)),
        KeyBinding::new("ctrl-w", CloseWindow, Some(CONTEXT)),
    ]);
}

actions!(
    picker,
    [
        /// Ctrl+W: closes the window, choosing nothing.
        CloseWindow
    ]
);

/// The parts of the window Tab goes through, in this order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stop {
    List,
    Strip,
    Search,
    Sidebar,
    Path,
}

const STOPS: [Stop; 5] = [
    Stop::List,
    Stop::Strip,
    Stop::Search,
    Stop::Sidebar,
    Stop::Path,
];

/// One picker.
pub(crate) struct Picker {
    pub(super) services: Services,
    pub(super) request: Request,
    pub(super) reply: Reply,
    pub(crate) view: Entity<Explorer>,
    sidebar: Entity<Sidebar>,
    /// The Home page, while it shows instead of the pane.
    pub(super) home: Option<(Entity<HomePage>, Subscription)>,
    /// The program's own name and icon, once looked up.
    program: Option<(SharedString, Option<Arc<RenderImage>>)>,
    /// What is chosen in the list, each with whether it is a folder.
    pub(super) chosen: Vec<(PathBuf, bool)>,
    seen: Option<Seen>,
    pub(super) types: Vec<filters::Type>,
    /// The one of `types` in use.
    pub(super) filter: usize,
    /// The value of each of the request's choices.
    pub(super) choices: Vec<String>,
    /// The name to save under, where that is asked.
    pub(super) naming: Option<Naming>,
    /// Looking whether the name is taken, or asking what to do about it.
    pub(super) checking: Checking,
    /// The list open over the strip.
    pub(super) list: Option<List>,
    /// What went wrong last.
    pub(super) said: Option<SharedString>,
    /// The window itself has the keyboard only while nothing in it does.
    focus: FocusHandle,
    pub(super) strip: super::answer::Strip,
    shown_title: SharedString,
    _subscriptions: Vec<Subscription>,
}

impl Focusable for Picker {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// Opens the window of `request`, which answers to `reply`; that stays with the caller when no
/// window can be opened.
pub(super) fn open(
    services: Services,
    request: Request,
    start: Start,
    reply: &mut Reply,
    gone: flume::Receiver<()>,
    cx: &mut App,
) -> Result<(), String> {
    let place = (SettingsStore::global(cx).read(cx).state.get())
        .picker_window
        .clone();
    let display = cx
        .active_window()
        .and_then(|handle| {
            let on = |_, window: &mut Window, cx: &mut App| window.display(cx).map(|d| d.id());
            handle.update(cx, on).ok().flatten()
        })
        .and_then(|id| cx.find_display(id))
        .or_else(|| crate::window_place::main_display(cx));
    let scaled = |(w, h): (f32, f32)| size(theme::scaled_px(w), theme::scaled_px(h));
    let min = scaled(MIN_SIZE);
    let wished = (place.as_ref()).map_or_else(|| scaled(SIZE), |p| size(px(p.width), px(p.height)));
    let room = display.as_ref().map(|d| d.visible_bounds().size);
    let fits = room.map_or(wished, |room| wished.min(&room)).max(&min);
    let bounds = Bounds::centered(display.as_ref().map(|d| d.id()), fits, cx);
    let title = title_of(&request);
    let preview = place.is_none_or(|p| p.preview);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        display_id: display.map(|d| d.id()),
        titlebar: Some(TitlebarOptions {
            title: Some(title),
            appears_transparent: true,
            ..Default::default()
        }),
        window_decorations: Some(crate::chrome::DECORATIONS),
        focus: true,
        app_id: crate::app_windows::window_app_id(),
        foreign_parent: request.parent.clone(),
        window_min_size: Some(min),
        is_minimizable: false,
        window_background: if theme::mica() {
            gpui::WindowBackgroundAppearance::MicaBackdrop
        } else {
            gpui::WindowBackgroundAppearance::Opaque
        },
        ..Default::default()
    };
    let mut made = None;
    std::mem::swap(&mut made, &mut reply.0);
    let kept = made.clone();
    let opened = cx.open_window(options, move |window, cx| {
        if let Some(hwnd) = crate::shell::window_ref(window) {
            crate::platform::sys::label_app_window(hwnd);
        }
        cx.new(|cx| Picker::new(services, request, start, Reply(made), preview, window, cx))
    });
    match opened {
        Ok(handle) => {
            // Nothing is waited for once the window is gone.
            cx.spawn(async move |cx| {
                let _ = gone.recv_async().await;
                let _ = handle.update(cx, |_, window, _| window.remove_window());
            })
            .detach();
            Ok(())
        }
        Err(err) => {
            reply.0 = kept;
            Err(format!("{err:#}"))
        }
    }
}

/// The window's title: the program's, else what it is for.
pub(super) fn title_of(request: &Request) -> SharedString {
    if let Some(title) = request.title.as_ref().filter(|t| !t.trim().is_empty()) {
        return title.clone().into();
    }
    match request.mode {
        Mode::Open { .. } => t!("picker.title_open"),
        Mode::Folder { .. } => t!("picker.title_folder"),
        Mode::Save { .. } => t!("picker.title_save"),
    }
    .into_owned()
    .into()
}

impl Picker {
    fn new(
        services: Services,
        request: Request,
        start: Start,
        reply: Reply,
        preview: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        crate::workspace::apply_theme(window, cx);
        let Start { folder, types } = start;
        let filter = request.filter.min(types.len().saturating_sub(1));
        let takes = match request.mode {
            Mode::Open { several } => Takes::Files { several },
            Mode::Folder { several, .. } => Takes::Folders { several },
            Mode::Save { .. } => Takes::Name,
        };
        let used = types.get(filter);
        let mut picking = Picking::new(takes, used.and_then(|t| t.only.clone()), preview);
        picking.pictures = used.is_some_and(|t| t.pictures);
        picking.side = theme::sidebar_full_width();
        let view = cx.new(|cx| {
            Explorer::picker(
                services.clone(),
                folder,
                picking,
                Instant::now(),
                window,
                cx,
            )
        });
        let open = super::open_folders(cx);
        let recent = (SettingsStore::global(cx).read(cx).state.get().picks.iter())
            .map(|pick| pick.folder.clone())
            .collect();
        let sidebar =
            cx.new(|cx| Sidebar::picker(services.clone(), view.clone(), open, recent, cx));
        let naming = Naming::new(&request.mode, window, cx);
        let focus = cx.focus_handle();
        let first = naming.as_ref().map_or_else(
            || view.focus_handle(cx),
            |naming| naming.input.focus_handle(cx),
        );
        window.focus(&first, cx);
        let mut subscriptions = vec![
            cx.subscribe_in(&view, window, Self::on_pane_event),
            cx.observe_in(&view, window, |this, _, _, cx| this.pane_changed(cx)),
            cx.subscribe_in(&sidebar, window, |this, _, place, window, cx| match place {
                PickPlace::Path(path) => this.go(path.clone(), window, cx),
                PickPlace::Home => this.show_home(true, window, cx),
            }),
            cx.observe_window_appearance(window, |_, window, cx| {
                crate::workspace::apply_theme(window, cx);
                window.refresh();
            }),
            cx.observe_window_bounds(window, |this, window, cx| this.keep_look(window, cx)),
            // A control that goes away with the keyboard on it leaves nothing focused, and then
            // the keys go nowhere.
            cx.on_focus_lost(window, |this, window, cx| {
                crate::workspace::focus_lost(window);
                this.focus_stop(Stop::List, true, window, cx);
            }),
        ];
        subscriptions.extend(crate::redraw::follow(crate::redraw::Stores::SETTINGS, cx));
        let choices = request.choices.iter().map(|c| c.value.clone()).collect();
        let this = Self {
            services,
            reply,
            view,
            sidebar,
            home: None,
            program: None,
            chosen: Vec::new(),
            seen: None,
            types,
            filter,
            choices,
            naming,
            checking: Checking::Idle,
            list: None,
            said: None,
            focus,
            strip: super::answer::Strip::new(cx),
            shown_title: title_of(&request),
            request,
            _subscriptions: subscriptions,
        };
        this.look_up_program(window, cx);
        this
    }

    /// Asks for the name and the icon of the program, which are drawn once known.
    fn look_up_program(&self, window: &Window, cx: &mut Context<Self>) {
        if self.request.app.is_empty() {
            return;
        }
        let (shell, app) = (Arc::clone(&self.services.shell), self.request.app.clone());
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "an icon's size in pixels"
        )]
        let px = (f32::from(theme::icon_lg()) * window.scale_factor()).ceil() as u32;
        let look = crate::ask::on_thread("picker-program", move || shell.program_look(&app, px));
        cx.spawn(async move |this, cx| {
            if let Some(look) = look.await.flatten() {
                let _ = this.update(cx, |this, cx| {
                    let icon = look.icon.and_then(crate::media::to_render_image);
                    this.program = Some((look.name.into(), icon));
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Remembers the window's size, and whether the preview is open.
    fn keep_look(&self, window: &Window, cx: &mut App) {
        let size = window.bounds().size;
        let preview = self.view.read(cx).picking().is_none_or(|p| p.preview);
        SettingsStore::global(cx).read(cx).state.change(|state| {
            let other = state.picker_window.take().map(|place| place.other);
            state.picker_window = Some(PickerPlace {
                width: f32::from(size.width),
                height: f32::from(size.height),
                preview,
                other: other.unwrap_or_default(),
            });
        });
    }

    /// Goes to `path`: into it, or to the file it is.
    pub(super) fn go(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.hide_home(cx);
        self.view.update(cx, |view, cx| view.pick_path(path, cx));
        self.focus_after_going(window, cx);
    }

    /// Where the keyboard is after another folder was opened: in the name to save under, else in
    /// the list.
    fn focus_after_going(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match &self.naming {
            Some(naming) => naming.focus(window, cx),
            None => self.focus_stop(Stop::List, true, window, cx),
        }
    }

    // ───────────────────────────── The pane ─────────────────────────────

    /// The pane was drawn anew or is about to be: what is chosen may be something else.
    fn pane_changed(&mut self, cx: &mut Context<Self>) {
        let seen = &mut self.seen;
        let (chosen, error) = self.view.update(cx, |view, _| {
            (view.picked_since(seen), view.take_pick_error())
        });
        if let Some(error) = error {
            self.said = Some(error.into());
        }
        if let Some(chosen) = chosen
            && chosen != self.chosen
        {
            self.chosen = chosen;
            self.chosen_changed(cx);
        }
        cx.notify();
    }

    fn on_pane_event(
        &mut self,
        _: &Entity<Explorer>,
        event: &ExplorerEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            ExplorerEvent::PickAccept => {
                self.pane_changed(cx);
                self.confirm(window, cx);
            }
            ExplorerEvent::PickCancel => self.leave(&Leave, window, cx),
            ExplorerEvent::Navigated { .. } => {
                self.hide_home(cx);
                self.drop_question(cx);
                self.said = None;
                if self.naming.is_some() {
                    self.focus_after_going(window, cx);
                }
                cx.notify();
            }
            ExplorerEvent::PageShown { page, .. } | ExplorerEvent::PageBack(page) => {
                if *page == NavPage::Home {
                    self.show_home(false, window, cx);
                }
            }
            ExplorerEvent::PageHidden { .. } => {
                self.hide_home(cx);
                self.focus_after_going(window, cx);
            }
            ExplorerEvent::OpenHome | ExplorerEvent::UpToHome(_) => {
                self.show_home(true, window, cx);
            }
            ExplorerEvent::PathFromHome(path) => self.go(path.clone(), window, cx),
            ExplorerEvent::StepStop(forward) => self.step(*forward, window, cx),
            // What only a window with tabs does.
            _ => {}
        }
    }

    // ───────────────────────────── Home ─────────────────────────────

    /// Shows Home instead of the pane. `step`: as a place gone to, which Back leaves.
    fn show_home(&mut self, step: bool, window: &mut Window, cx: &mut Context<Self>) {
        if step {
            self.view
                .update(cx, |view, _| view.enter_page(NavPage::Home, false));
        }
        self.view.update(cx, |view, cx| {
            view.clear_pick_search(cx);
        });
        self.drop_question(cx);
        self.said = None;
        if self.home.is_none() {
            let shell = Arc::clone(&self.services.shell);
            let places = Arc::clone(&self.view.read(cx).places);
            let favorites = crate::workspace::sidebar_favorites(&places, cx);
            let shares = (SettingsStore::global(cx).read(cx).state.get())
                .net_places
                .clone();
            let page = cx.new(|cx| {
                let mut page = HomePage::new(shell, places, favorites, shares, window, cx);
                page.set_picks();
                page
            });
            let events = cx.subscribe_in(&page, window, Self::on_home_event);
            self.home = Some((page, events));
        }
        self.sidebar
            .update(cx, |sidebar, cx| sidebar.set_pick_home(true, cx));
        self.focus_after_going(window, cx);
        cx.notify();
    }

    fn hide_home(&mut self, cx: &mut Context<Self>) {
        if self.home.take().is_some() {
            self.sidebar
                .update(cx, |sidebar, cx| sidebar.set_pick_home(false, cx));
            cx.notify();
        }
    }

    fn on_home_event(
        &mut self,
        _: &Entity<HomePage>,
        event: &HomeEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            HomeEvent::OpenFolder(path)
            | HomeEvent::OpenInNewTab { path, .. }
            | HomeEvent::Reveal(path) => self.go(path.clone(), window, cx),
            HomeEvent::Search { scope, text } => {
                self.hide_home(cx);
                let (scope, text) = (*scope, text.clone());
                self.view.update(cx, |view, cx| {
                    view.page_closed();
                    view.search_from_page(scope, text, window, cx);
                });
            }
            // Arranging Home is for Arke's own windows.
            HomeEvent::OpenRecycle
            | HomeEvent::Menu { .. }
            | HomeEvent::PartMenu { .. }
            | HomeEvent::RenameFavorite(_)
            | HomeEvent::MoveFavorite { .. }
            | HomeEvent::OpenSettings => {}
        }
    }

    // ───────────────────────────── Keys ─────────────────────────────

    /// Esc: what is over the rest goes first, and the window last.
    pub(super) fn leave(&mut self, _: &Leave, window: &mut Window, cx: &mut Context<Self>) {
        if self.list.take().is_some() {
            cx.notify();
        } else if self.checking.is_asking() {
            self.drop_question(cx);
            self.focus_after_going(window, cx);
        } else if !(self.view).update(cx, Explorer::clear_pick_search) {
            self.cancel(window);
        }
    }

    /// Closes the window with nothing chosen.
    pub(super) fn cancel(&mut self, window: &mut Window) {
        self.reply.send(Outcome::Cancelled);
        window.remove_window();
    }

    fn close(&mut self, _: &CloseWindow, window: &mut Window, _: &mut Context<Self>) {
        self.cancel(window);
    }

    /// The part of the window the keyboard is in.
    fn stop(&self, window: &Window, cx: &App) -> Stop {
        if self.strip.focus.contains_focused(window, cx) {
            Stop::Strip
        } else if self.sidebar.read(cx).has_keys(window, cx) {
            Stop::Sidebar
        } else {
            match self.view.read(cx).pick_part(window, cx) {
                crate::explorer::PanePart::Search => Stop::Search,
                crate::explorer::PanePart::Path => Stop::Path,
                crate::explorer::PanePart::List => Stop::List,
            }
        }
    }

    /// Tab, or back with Shift.
    fn step(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.list = None;
        let now = self.stop(window, cx);
        if now == Stop::Strip {
            if forward {
                window.focus_next(cx);
            } else {
                window.focus_prev(cx);
            }
            // Still in the strip, on its next control.
            if self.strip.holds_focus(window, cx) {
                return;
            }
        }
        let at = STOPS.iter().position(|stop| *stop == now).unwrap_or(0);
        let by = if forward { 1 } else { STOPS.len() - 1 };
        let mut next = STOPS[(at + by) % STOPS.len()];
        // Home has its own search box, which its Tab order holds.
        if next == Stop::Search && self.home.is_some() {
            next = if forward { Stop::Sidebar } else { Stop::Strip };
        }
        self.focus_stop(next, forward, window, cx);
    }

    fn focus_stop(
        &mut self,
        stop: Stop,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match stop {
            Stop::List => {
                let focus = match &self.home {
                    Some((home, _)) => {
                        home.update(cx, |home, cx| home.enter(forward, cx));
                        home.focus_handle(cx)
                    }
                    None => self.view.focus_handle(cx),
                };
                window.focus(&focus, cx);
            }
            Stop::Strip => self.enter_strip(forward, window, cx),
            Stop::Search => self.view.update(cx, |view, cx| {
                view.focus_filter(&crate::explorer::FocusFilter, window, cx);
            }),
            Stop::Sidebar => self
                .sidebar
                .update(cx, |sidebar, cx| sidebar.take_keys(window, cx)),
            Stop::Path => {
                let home = self.home.as_ref().map(|(home, _)| home.focus_handle(cx));
                self.view.update(cx, |view, cx| match home {
                    Some(home) => view.edit_path_on_home(home, window, cx),
                    None => view.focus_path_bar(&crate::explorer::FocusPathBar, window, cx),
                });
            }
        }
        cx.notify();
    }

    // ───────────────────────────── The answer ─────────────────────────────

    /// Gives the program `paths`, and closes the window.
    pub(super) fn finish(&mut self, paths: Vec<PathBuf>, window: &mut Window, cx: &mut App) {
        self.keep_look(window, cx);
        let app = self.request.app.clone();
        let folder_chosen =
            matches!(&self.request.mode, Mode::Folder { names, .. } if names.is_empty());
        let folder = match paths.first() {
            Some(path) if folder_chosen => Some(path.as_path()),
            Some(path) => path.parent(),
            None => None,
        };
        let store = SettingsStore::global(cx).read(cx);
        if let Some(folder) = folder.filter(|_| !app.is_empty()) {
            let on = store.settings.remember_folders;
            (store.state).change_if(|state| state.remember_pick(&app, folder, on));
        }
        if store.settings.home_recent_files && !folder_chosen {
            let (shell, files) = (Arc::clone(&self.services.shell), paths.clone());
            spawn_thread("picker-recent", move || shell.note_picked(&app, &files));
        }
        let ids = self.request.choices.iter().map(|c| c.id.clone());
        self.reply.send(Outcome::Chosen(Answer {
            paths,
            filter: (!self.types.is_empty()).then_some(self.filter),
            choices: ids.zip(self.choices.iter().cloned()).collect(),
        }));
        window.remove_window();
    }

    /// The folder that is chosen, or saved in, while nothing in it is.
    pub(super) fn here<'a>(&self, cx: &'a App) -> Option<&'a Path> {
        self.view.read(cx).pick_here()
    }

    // ───────────────────────────── Drawing ─────────────────────────────

    fn title_row(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let program = self.program.as_ref();
        let name = program.map(|(name, _)| name.clone());
        let icon = program.and_then(|(_, icon)| icon.clone());
        let room = window.viewport_size().width / 3.;
        let width = theme::scaled_px(SEARCH_W).min(room);
        let search = match &self.home {
            Some((home, _)) => {
                let search = home.read(cx).search_box();
                div().children(search).into_any_element()
            }
            None => (self.view).update(cx, |view, cx| view.render_pick_search(width, window, cx)),
        };
        let side = || div().flex_1().flex_basis(px(0.)).min_w_0().h_full();
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(theme::h_ctx())
            .child(
                side()
                    .id("picker-title")
                    .debug_selector(|| "picker-title".to_owned())
                    .caption_area(WindowControlArea::Drag)
                    .flex()
                    .items_center()
                    .gap(theme::s_8())
                    .pl(theme::s_16())
                    .pr(theme::s_12())
                    .children(icon.map(|icon| img(icon).size(theme::icon_lg()).flex_none()))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(theme::fs_14())
                            .font_weight(theme::FW_STRONG)
                            .child(self.shown_title.clone()),
                    )
                    .children(name.map(|name| {
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(theme::fs_13())
                            .text_color(theme::text_subtle())
                            .child(name)
                    })),
            )
            .child(div().flex_none().w(width).child(search))
            .child(
                side()
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .id("picker-drag")
                            .flex_1()
                            .h_full()
                            .caption_area(WindowControlArea::Drag),
                    )
                    .child(
                        div()
                            .pr(theme::s_8())
                            .child(crate::explorer::caption_close(window)),
                    ),
            )
            .into_any_element()
    }

    /// Home, under the row the pane has over its list.
    fn home_page(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (home, _) = self.home.as_ref()?;
        let focus = home.focus_handle(cx);
        let bar = (self.view).update(cx, |view, cx| view.render_pick_bar(Some(focus), window, cx));
        Some(
            div()
                .size_full()
                .flex()
                .flex_col()
                .child(bar)
                .child(div().flex_1().min_h_0().child(home.clone()))
                .into_any_element(),
        )
    }
}

impl Render for Picker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::a11y::sync(window);
        crate::redraw::drawing(cx.entity_id());
        let side = theme::sidebar_full_width();
        self.view
            .update(cx, |view, cx| view.set_pick_side(side, cx));
        let title = self.title_row(window, cx);
        let page = self.home_page(window, cx);
        let page = page.unwrap_or_else(|| self.view.clone().into_any_element());
        let strip = self.render_strip(window, cx);
        let edges = crate::chrome::resize_frame(window);
        div()
            .id("picker")
            .a11y(gpui::Role::Dialog, self.shown_title.clone())
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::leave))
            .on_action(cx.listener(Self::close))
            .on_action(cx.listener(|this, _: &NextStop, window, cx| this.step(true, window, cx)))
            .on_action(cx.listener(|this, _: &PrevStop, window, cx| this.step(false, window, cx)))
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme::frame())
            .ui_font()
            .text_size(theme::fs_14())
            .text_color(theme::text())
            .child(title)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(div().flex_none().w(side).child(self.sidebar.clone()))
                    .child(
                        // The paper, as in Arke's windows, with the strip at its bottom.
                        div()
                            .debug_selector(|| "picker-paper".to_owned())
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .mr(theme::paper_gap())
                            .mb(theme::paper_gap())
                            .rounded(theme::r_paper())
                            .bg(theme::paper())
                            .shadow(theme::elev_2())
                            .child(div().flex_1().min_h_0().child(page))
                            .child(strip),
                    ),
            )
            // Over everything, where the system does neither: a line around the window, which lies
            // over another one, maybe Arke's own, and the edges that resize it.
            .children(edges.is_some().then(|| {
                let line = div().absolute().inset_0();
                line.border_1().border_color(theme::line_strong())
            }))
            .children(edges)
    }
}
