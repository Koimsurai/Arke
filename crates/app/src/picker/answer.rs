// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! The strip under a picker's list: what is chosen, the name to save under, the type of files,
//! what else the program asks, and the buttons that answer.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use arke_core::format::format_size;
use arke_core::path::{JoinName as _, shown_name};
use arke_core::site::off_disk;
use gpui::{
    AnyElement, App, ClickEvent, Context, Entity, FocusHandle, Focusable as _, KeyDownEvent,
    MouseDownEvent, SharedString, Subscription, Window, anchored, deferred, div, point, prelude::*,
    px,
};

use super::window::Leave;
use super::{Choice, Mode, Picker, names};
use crate::a11y::A11yExt as _;
use crate::components::{
    Button, Checkbox, DialogButtons, Dropdown, DropdownOption, Link, click_away, dropdown,
    dropdown_button, field,
};
use crate::explorer::path_icon;
use crate::folder_icon::folder_icon;
use crate::text_input::{InputEvent, TextInput};
use crate::theme;

/// The name to save under.
pub(super) struct Naming {
    pub(super) input: Entity<TextInput>,
    /// The name the program gave.
    own: String,
    /// The user wrote or picked the name there is: it isn't selected again to be typed over.
    edited: bool,
    /// What a name without an extension gets, as the program says.
    extension: Option<String>,
    _events: Subscription,
}

impl Naming {
    pub(super) fn new(mode: &Mode, window: &Window, cx: &mut Context<Picker>) -> Option<Self> {
        let Mode::Save {
            name, extension, ..
        } = mode
        else {
            return None;
        };
        let own = name.clone();
        let input = cx.new(|cx| {
            let mut input = TextInput::new("", cx).key_stop();
            input.set_text(own.clone(), cx);
            input.select_range(0..names::stem_len(&own, extension.as_deref()), cx);
            input
        });
        let events =
            cx.subscribe_in(
                &input,
                window,
                |this, _, event: &InputEvent, window, cx| match event {
                    InputEvent::Confirm => this.confirm(window, cx),
                    InputEvent::Cancel => this.leave(&Leave, window, cx),
                    InputEvent::Changed => {
                        if let Some(naming) = &mut this.naming {
                            naming.edited = true;
                        }
                        this.said = None;
                        this.drop_question(cx);
                        cx.notify();
                    }
                },
            );
        Some(Self {
            input,
            own,
            edited: false,
            extension: extension.clone(),
            _events: events,
        })
    }

    /// Puts the keyboard in the name: over all of it but the extension, or after it once the
    /// user changed it.
    pub(super) fn focus(&self, window: &mut Window, cx: &mut App) {
        let edited = self.edited;
        let extension = self.extension.clone();
        self.input.update(cx, |input, cx| {
            let end = input.text().len();
            let start = if edited { end } else { 0 };
            let end = if edited {
                end
            } else {
                names::stem_len(input.text(), extension.as_deref())
            };
            input.select_range(start..end, cx);
        });
        window.focus(&self.input.focus_handle(cx), cx);
    }

    /// Writes `name` in the box.
    fn set(&mut self, name: String, edited: bool, cx: &mut App) {
        self.edited = edited;
        self.input.update(cx, |input, cx| input.set_text(name, cx));
    }
}

/// The name to save under, once the button was pressed.
#[derive(Default)]
pub(super) enum Checking {
    #[default]
    Idle,
    /// Looking whether it is taken.
    Looking(#[expect(dead_code, reason = "dropped, it stops")] gpui::Task<()>),
    /// It is, by this file: what to do?
    Asking(PathBuf),
}

impl Checking {
    pub(super) const fn is_asking(&self) -> bool {
        matches!(self, Self::Asking(_))
    }
}

/// A list open over the strip.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct List {
    of: ListOf,
    /// The option the arrow keys are on.
    at: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ListOf {
    Types,
    Choice(usize),
}

/// Where the keyboard is in the strip.
pub(super) struct Strip {
    pub(super) focus: FocusHandle,
    /// Before the first control: Tab goes on from here.
    start: FocusHandle,
    cancel: FocusHandle,
    ok: FocusHandle,
    keep: FocusHandle,
}

impl Strip {
    pub(super) fn new(cx: &mut Context<Picker>) -> Self {
        Self {
            focus: cx.focus_handle(),
            start: cx.focus_handle().tab_stop(true),
            cancel: cx.focus_handle(),
            ok: cx.focus_handle(),
            keep: cx.focus_handle(),
        }
    }

    /// One of the strip's controls has the keyboard.
    pub(super) fn holds_focus(&self, window: &Window, cx: &App) -> bool {
        self.focus.contains_focused(window, cx) && !self.start.is_focused(window)
    }
}

/// What the button that answers does now.
#[derive(Debug, PartialEq, Eq)]
enum Act {
    Nothing,
    /// Goes into this folder first.
    Enter(PathBuf),
    /// Gives these.
    Give(Vec<PathBuf>),
    /// Saves under the name written, in this folder.
    SaveIn(PathBuf),
}

/// Stands for a name in a text, to draw it apart from the rest.
const NAME: &str = "\u{1}";

/// What the strip says: what is chosen, or what is to be.
#[derive(Default)]
struct Status {
    icon: Option<AnyElement>,
    /// Before, and after, the name.
    around: [SharedString; 2],
    /// What is chosen, or the folder saved in.
    name: SharedString,
    size: Option<String>,
}

impl Status {
    fn hint(text: std::borrow::Cow<'_, str>) -> Self {
        Self {
            around: [text.into_owned().into(), SharedString::default()],
            ..Self::default()
        }
    }

    fn text(name: std::borrow::Cow<'_, str>) -> Self {
        Self {
            name: name.into_owned().into(),
            ..Self::default()
        }
    }

    fn of(icon: AnyElement, name: String) -> Self {
        Self {
            icon: Some(icon),
            name: name.into(),
            ..Self::default()
        }
    }

    /// `name` in `text`, where that has [`NAME`].
    fn around(icon: AnyElement, text: &str, name: String) -> Self {
        let (before, after) = text.split_once(NAME).unwrap_or((text, ""));
        Self {
            around: [before.trim(), after.trim()].map(|part| part.to_owned().into()),
            ..Self::of(icon, name)
        }
    }

    fn spoken(&self) -> String {
        let size = self.size.as_deref().unwrap_or_default();
        let [before, after] = &self.around;
        let parts = [before, self.name.as_ref(), after, size];
        let parts: Vec<&str> = parts.into_iter().filter(|part| !part.is_empty()).collect();
        parts.join(" ")
    }
}

/// What was at the name written.
enum Found {
    Nothing,
    File,
    Folder,
    /// A whole path was written, to something in this folder with this name.
    Path(PathBuf, String),
    /// Nothing is where the path written leads.
    Nowhere,
}

impl Picker {
    /// Puts the keyboard on the first or the last control.
    pub(super) fn enter_strip(&self, forward: bool, window: &mut Window, cx: &mut App) {
        if forward {
            window.focus(&self.strip.start, cx);
            window.focus_next(cx);
        } else if self.checking.is_asking() {
            window.focus(&self.strip.keep, cx);
        } else if self.act(cx) == Act::Nothing {
            window.focus(&self.strip.cancel, cx);
        } else {
            window.focus(&self.strip.ok, cx);
        }
    }

    fn act(&self, cx: &App) -> Act {
        let home = self.home.is_some();
        let chosen: &[(PathBuf, bool)] = if home { &[] } else { &self.chosen };
        // Nothing but what is really on the disk can be given to a program.
        if chosen.iter().any(|(path, _)| off_disk(path)) {
            return Act::Nothing;
        }
        let here = self.here(cx).filter(|_| !home);
        let named = self
            .naming
            .as_ref()
            .is_some_and(|n| !n.input.read(cx).text().trim().is_empty());
        let only_folder = match chosen {
            [(path, true)] => Some(path),
            _ => None,
        };
        match (&self.request.mode, only_folder, here) {
            (Mode::Open { .. } | Mode::Save { .. }, Some(folder), _) => Act::Enter(folder.clone()),
            (Mode::Open { .. }, None, _) => {
                let files = chosen.iter().filter(|(_, folder)| !folder);
                let files: Vec<_> = files.map(|(path, _)| path.clone()).collect();
                if files.is_empty() {
                    Act::Nothing
                } else {
                    Act::Give(files)
                }
            }
            (Mode::Folder { .. }, _, here) => {
                let folders: Vec<_> = chosen.iter().map(|(path, _)| path.clone()).collect();
                match here {
                    _ if !folders.is_empty() => Act::Give(folders),
                    Some(here) => Act::Give(vec![here.to_path_buf()]),
                    None => Act::Nothing,
                }
            }
            (Mode::Save { .. }, None, Some(here)) if named => Act::SaveIn(here.to_path_buf()),
            (Mode::Save { .. }, None, _) => Act::Nothing,
        }
    }

    /// Something else is selected in the list.
    pub(super) fn chosen_changed(&mut self, cx: &mut Context<Self>) {
        self.said = None;
        self.drop_question(cx);
        if let Some(naming) = &mut self.naming
            && let [(path, false)] = self.chosen.as_slice()
        {
            naming.set(shown_name(path), true, cx);
        }
    }

    /// The name isn't asked about any more, nor looked up.
    pub(super) fn drop_question(&mut self, cx: &mut Context<Self>) {
        self.checking = Checking::Idle;
        cx.notify();
    }

    /// The button that answers, or Enter.
    pub(super) fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match &self.checking {
            Checking::Idle => {}
            Checking::Looking(_) => return,
            Checking::Asking(_) => return self.keep_both(window, cx),
        }
        self.said = None;
        match self.act(cx) {
            Act::Nothing => {}
            Act::Enter(folder) => self.go(folder, window, cx),
            Act::Give(paths) => match (&self.request.mode, paths.as_slice()) {
                (Mode::Folder { names, .. }, [folder]) if !names.is_empty() => {
                    let (folder, names) = (folder.clone(), names.clone());
                    self.give_free(folder, names, window, cx);
                }
                _ => self.finish(paths, window, cx),
            },
            Act::SaveIn(folder) => self.save_in(folder, window, cx),
        }
        cx.notify();
    }

    /// The extension files get now.
    fn extension(&self) -> Option<&str> {
        let own = self.naming.as_ref().and_then(|n| n.extension.as_deref());
        own.or_else(|| self.types.get(self.filter)?.extension.as_deref())
    }

    /// Saves under the name written, in `folder`, once it is known whether that is taken.
    fn save_in(&mut self, folder: PathBuf, window: &Window, cx: &mut Context<Self>) {
        let Some(naming) = &self.naming else {
            return;
        };
        let text = naming.input.read(cx).text().to_owned();
        let is_path = text.contains(std::path::is_separator);
        let name = names::completed(&text, self.extension());
        if !is_path && let Some(why) = names::refused(&name) {
            self.said = Some(why.to_string().into());
            return;
        }
        let fs = Arc::clone(&self.services.fs);
        let shell = Arc::clone(&self.services.shell);
        let to = folder.join_name(&name);
        let place = to.clone();
        let looked = crate::ask::on_thread("picker-name", move || {
            let is_folder = |path: &Path| fs.stat(path).is_ok_and(|entry| entry.is_dir_like());
            if !is_path {
                return match fs.stat(&place) {
                    Ok(entry) if entry.is_dir_like() => Found::Folder,
                    Ok(_) => Found::File,
                    Err(_) => Found::Nothing,
                };
            }
            let path = arke_core::path::resolve_input(&folder, &shell.expand_env(&text));
            let Some(path) = path.filter(|path| !off_disk(path)) else {
                return Found::Nowhere;
            };
            if is_folder(&path) {
                return Found::Path(path, String::new());
            }
            match arke_core::path::folder_and_name(&path) {
                Some((folder, name)) if is_folder(&folder) => Found::Path(folder, name),
                _ => Found::Nowhere,
            }
        });
        let ask = matches!(
            self.request.mode,
            Mode::Save {
                confirm_replace: true,
                ..
            }
        );
        self.checking = Checking::Looking(cx.spawn_in(window, async move |this, cx| {
            let found = looked.await.unwrap_or(Found::Nowhere);
            let _ = this.update_in(cx, |this, window, cx| {
                this.checking = Checking::Idle;
                match found {
                    Found::File if ask => {
                        this.checking = Checking::Asking(to);
                        window.focus(&this.strip.keep, cx);
                    }
                    Found::File | Found::Nothing => this.finish(vec![to], window, cx),
                    Found::Folder => this.go(to, window, cx),
                    Found::Path(folder, name) => {
                        if !name.is_empty()
                            && let Some(naming) = &mut this.naming
                        {
                            naming.set(name, true, cx);
                        }
                        this.go(folder, window, cx);
                    }
                    Found::Nowhere => {
                        let naming = this.naming.as_ref();
                        let text = naming.map(|n| n.input.read(cx).text().to_owned());
                        let text = t!("picker.not_found", path = text.unwrap_or_default());
                        this.said = Some(text.into_owned().into());
                    }
                }
                cx.notify();
            });
        }));
    }

    /// The name is taken: gives one with a number.
    fn keep_both(&mut self, window: &Window, cx: &mut Context<Self>) {
        if let Checking::Asking(path) = &self.checking
            && let (Some(folder), Some(name)) = (path.parent(), path.file_name())
        {
            let (folder, names) = (folder.to_path_buf(), vec![PathBuf::from(name)]);
            self.give_free(folder, names, window, cx);
        }
    }

    fn replace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Checking::Asking(path) = std::mem::take(&mut self.checking) {
            self.finish(vec![path], window, cx);
        }
    }

    /// Gives `names` in `folder`, each with a number where it is taken.
    fn give_free(
        &mut self,
        folder: PathBuf,
        names: Vec<PathBuf>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let fs = Arc::clone(&self.services.fs);
        let free = crate::ask::on_thread("picker-names", move || {
            names::free(&*fs, &folder, &names).map_err(|err| err.to_string())
        });
        self.checking = Checking::Looking(cx.spawn_in(window, async move |this, cx| {
            let free = free.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.checking = Checking::Idle;
                match free {
                    Some(Ok(paths)) => this.finish(paths, window, cx),
                    Some(Err(err)) => this.said = Some(err.into()),
                    None => {}
                }
                cx.notify();
            });
        }));
    }

    /// Another type was chosen.
    fn set_type(&mut self, ix: usize, cx: &mut Context<Self>) {
        let before = self.extension().map(str::to_owned);
        self.filter = ix;
        let Some(of) = self.types.get(ix) else {
            return;
        };
        let (only, to) = (of.only.clone(), of.extension.clone());
        if let Some(naming) = &mut self.naming {
            let name = naming.input.read(cx).text().to_owned();
            let new = names::retyped(&name, before.as_deref(), to.as_deref());
            if to.is_some() {
                // The type says it from now on.
                naming.extension = None;
            }
            if new != name {
                let edited = naming.edited;
                naming.set(new, edited, cx);
            }
        }
        self.view
            .update(cx, |view, cx| view.set_pick_filter(only, cx));
        cx.notify();
    }

    // ───────────────────────────── The lists ─────────────────────────────

    /// The options of `of`: their texts, and the one in use.
    fn options(&self, of: ListOf) -> (Vec<SharedString>, usize) {
        match of {
            ListOf::Types => {
                let names = self.types.iter().map(|t| t.name.clone().into());
                (names.collect(), self.filter)
            }
            ListOf::Choice(ix) => {
                let Some(choice) = self.request.choices.get(ix) else {
                    return (Vec::new(), 0);
                };
                let now = choice.options.iter().position(|(id, _)| {
                    // One the program didn't list is as if none was chosen.
                    self.choices.get(ix) == Some(id)
                });
                let names = choice.options.iter().map(|(_, name)| name.clone().into());
                (names.collect(), now.unwrap_or(0))
            }
        }
    }

    fn pick_option(&mut self, of: ListOf, ix: usize, cx: &mut Context<Self>) {
        self.list = None;
        match of {
            ListOf::Types => self.set_type(ix, cx),
            ListOf::Choice(choice) => {
                let option = (self.request.choices.get(choice)).and_then(|c| c.options.get(ix));
                if let (Some((id, _)), Some(value)) = (option, self.choices.get_mut(choice)) {
                    value.clone_from(id);
                }
            }
        }
        cx.notify();
    }

    /// The button of `of`, with its list over it while that is open.
    fn list_button(&self, of: ListOf, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let (options, now) = self.options(of);
        let count = options.len();
        let open = self.list.filter(|list| list.of == of);
        let value = options.get(now).cloned().unwrap_or_default();
        let selector = match of {
            ListOf::Types => "picker-type",
            ListOf::Choice(_) => "picker-choice",
        };
        let button = dropdown_button(selector, value, None, open.is_some())
            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                match this.list.filter(|list| list.of == of) {
                    Some(list) if event.is_keyboard() => this.pick_option(of, list.at, cx),
                    Some(_) => this.list = None,
                    None => this.list = Some(List { of, at: now }),
                }
                cx.notify();
            }))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                let stroke = &event.keystroke;
                if dropdown::opens(stroke) {
                    this.list = Some(List { of, at: now });
                } else if stroke.modifiers.modified() {
                    return;
                } else if let Some(list) = this.list.as_mut().filter(|list| list.of == of) {
                    let Some(at) = dropdown::step(list.at, count, &stroke.key) else {
                        return;
                    };
                    list.at = at;
                } else {
                    // Closed, the arrows change the choice itself.
                    match dropdown::step(now, count, &stroke.key) {
                        Some(to) if to != now => this.pick_option(of, to, cx),
                        Some(_) => {}
                        None => return,
                    }
                }
                cx.stop_propagation();
                cx.notify();
            }));
        let button = button.max_w(theme::scaled_px(TYPE_W)).w_full();
        let list = open.map(|list| {
            let close = cx.listener(|this, _: &MouseDownEvent, _, cx| {
                this.list = None;
                cx.notify();
            });
            let rows = options.into_iter().enumerate().map(|(ix, name)| {
                DropdownOption::new(("picker-option", ix), name)
                    .selector(format!("picker-option-{ix}"))
                    .selected(ix == now)
                    .highlighted(ix == list.at)
                    .position(ix, count)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.pick_option(of, ix, cx);
                    }))
            });
            let rows = rows.collect::<Vec<_>>();
            div()
                .child(
                    click_away("picker-list-away", window.viewport_size(), close).with_priority(1),
                )
                .child(
                    // Over the button: the strip is at the window's bottom.
                    div().absolute().top_0().right_0().child(
                        deferred(
                            anchored()
                                .anchor(gpui::Anchor::BottomRight)
                                .offset(point(px(0.), -theme::s_4()))
                                .snap_to_window_with_margin(theme::s_8())
                                .child(
                                    Dropdown::new("picker-list", count)
                                        .min_w(dropdown::min_w())
                                        .max_w(theme::scaled_px(TYPE_W * 2.))
                                        .max_h(dropdown::max_h())
                                        .children(rows),
                                ),
                        )
                        .with_priority(2),
                    ),
                )
        });
        div()
            .relative()
            .flex_grow(1.)
            .child(button)
            .children(list)
            .into_any_element()
    }

    fn choice(
        &self,
        ix: usize,
        choice: &Choice,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let label = SharedString::from(choice.label.clone());
        let el = div()
            .id(("picker-choice", ix))
            .flex()
            .flex_none()
            .items_center();
        if choice.options.is_empty() {
            let on = self.choices.get(ix).is_some_and(|value| value == "true");
            return el
                .child(
                    Checkbox::new("picker-check", label, on)
                        .key_stop()
                        .on_toggle({
                            let this = cx.weak_entity();
                            move |on, _, cx| {
                                let _ = this.update(cx, |this, cx| {
                                    if let Some(value) = this.choices.get_mut(ix) {
                                        *value = on.to_string();
                                    }
                                    cx.notify();
                                });
                            }
                        }),
                )
                .into_any_element();
        }
        el.gap(theme::s_8())
            .child(crate::a11y::label_scope(label.clone()))
            .child(div().text_color(theme::text_muted()).child(label))
            .child(self.list_button(ListOf::Choice(ix), window, cx))
            .into_any_element()
    }

    // ───────────────────────────── Drawing ─────────────────────────────

    /// What the strip says: what is chosen, or what is to be.
    fn status(&self, cx: &App) -> Status {
        let side = theme::icon();
        let act = self.act(cx);
        let name = |path: &Path| self.view.read(cx).path_label(path);
        let folder = |path: &Path| {
            let media = &self.view.read(cx).media;
            folder_icon(media, Rc::from(path), side).into_any_element()
        };
        match (&self.request.mode, act) {
            (Mode::Open { .. }, Act::Give(files)) => {
                let totals = self.view.read(cx).selection_totals();
                Status {
                    size: totals.and_then(|totals| totals.size).map(format_size),
                    ..match files.as_slice() {
                        [file] => Status::of(path_icon(file, side), shown_name(file)),
                        files => Status::text(tn!("preview.selected", files.len())),
                    }
                }
            }
            (Mode::Open { .. }, Act::Enter(path)) => Status::of(folder(&path), name(&path)),
            (Mode::Open { several: true }, _) => Status::hint(t!("picker.choose_files")),
            (Mode::Open { .. }, _) => Status::hint(t!("picker.choose_file")),
            (Mode::Folder { names, .. }, Act::Give(folders)) => match folders.as_slice() {
                [path] => {
                    let text = if names.is_empty() {
                        t!("picker.will_choose", name = NAME)
                    } else {
                        t!("picker.save_in", name = NAME)
                    };
                    // Its picture is at the strip's start.
                    Status {
                        icon: None,
                        ..Status::around(folder(path), &text, name(path))
                    }
                }
                folders => Status::text(tn!("preview.selected", folders.len())),
            },
            (Mode::Save { .. }, _) if self.here(cx).is_some() && self.home.is_none() => {
                let here = self.here(cx).unwrap_or_else(|| Path::new(""));
                Status::around(folder(here), &t!("picker.save_in", name = NAME), name(here))
            }
            _ => Status::hint(t!("picker.choose_folder")),
        }
    }

    /// The text of the button that answers.
    fn accept_text(&self, act: &Act) -> SharedString {
        let entering = matches!(act, Act::Enter(_)) && self.naming.is_some();
        if let Some(own) = self.request.accept.as_ref().filter(|_| !entering) {
            return own.clone().into();
        }
        match &self.request.mode {
            _ if entering => t!("picker.open"),
            Mode::Open { .. } => t!("picker.open"),
            Mode::Folder { names, .. } if names.is_empty() => t!("picker.choose"),
            Mode::Folder { .. } | Mode::Save { .. } => t!("picker.save"),
        }
        .into_owned()
        .into()
    }

    /// The name's row: the box, the way back to the program's name, the type.
    fn name_row(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let naming = self.naming.as_ref()?;
        let own = naming.own.clone();
        let differs = !own.is_empty() && naming.edited && naming.input.read(cx).text() != own;
        let from_list = matches!(self.chosen.as_slice(), [(_, false)]);
        let label = t!("picker.name").into_owned();
        Some(
            div()
                .flex()
                .items_center()
                .gap(theme::s_8())
                .child(crate::a11y::label_scope(label.into()))
                .child(
                    field(&naming.input, window, cx)
                        .debug_selector(|| "picker-name".to_owned())
                        .flex_1()
                        .min_w_0(),
                )
                .children((differs && from_list).then(|| {
                    let text = t!("picker.restore_name", name = own).into_owned();
                    Link::new("picker-restore", text).on_click(cx.listener(
                        move |this, _: &ClickEvent, window, cx| {
                            if let Some(naming) = &mut this.naming {
                                naming.set(own.clone(), false, cx);
                                naming.focus(window, cx);
                            }
                            cx.notify();
                        },
                    ))
                }))
                .children(self.type_list(window, cx))
                .into_any_element(),
        )
    }

    /// The picture at the strip's start: the file to be, by its name's type, or the folder.
    fn picture(&self, cx: &App) -> Option<AnyElement> {
        let picture = if let Some(naming) = &self.naming {
            path_icon(
                Path::new(&naming.input.read(cx).text()),
                theme::scaled_px(FILE_SIDE),
            )
        } else {
            let Mode::Folder { .. } = &self.request.mode else {
                return None;
            };
            let Act::Give(folders) = self.act(cx) else {
                return None;
            };
            let [folder] = folders.as_slice() else {
                return None;
            };
            let media = &self.view.read(cx).media;
            let side = theme::scaled_px(FOLDER_SIDE);
            folder_icon(media, Rc::from(folder.as_path()), side).into_any_element()
        };
        let place = div().debug_selector(|| "picker-picture".to_owned());
        Some(place.flex_none().child(picture).into_any_element())
    }

    fn type_list(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        // Of one type there is nothing to choose; its name still says what is asked for.
        (!self.types.is_empty()).then(|| {
            div()
                .flex()
                .flex_none()
                // As wide as the two buttons under it.
                .when(self.naming.is_some(), |d| {
                    d.min_w(theme::scaled_px(BUTTON_W) * 2. + theme::s_8())
                })
                .child(crate::a11y::label_scope(t!("picker.type").into_owned().into()))
                .child(self.list_button(ListOf::Types, window, cx))
                .into_any_element()
        })
    }

    /// The question about a name that is taken, in place of the strip's last row.
    fn question(&self, path: &Path, cx: &mut Context<Self>) -> AnyElement {
        let text = t!("picker.exists", name = shown_name(path)).into_owned();
        div()
            .debug_selector(|| "picker-question".to_owned())
            .flex()
            .items_center()
            .gap(theme::s_12())
            .child(
                div()
                    .id("picker-exists")
                    .a11y_live(gpui::Role::Alert, text.clone())
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_weight(theme::FW_STRONG)
                    .child(text),
            )
            .child(
                DialogButtons::new(
                    Button::new("picker-back", t!("picker.back").into_owned()).on_click(
                        cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.leave(&Leave, window, cx);
                        }),
                    ),
                    Button::new("picker-keep", t!("conflict.keep_both").into_owned())
                        .track_focus(&self.strip.keep)
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.keep_both(window, cx);
                        })),
                )
                .between(
                    Button::new("picker-replace", t!("conflict.replace").into_owned()).on_click(
                        cx.listener(|this, _: &ClickEvent, window, cx| this.replace(window, cx)),
                    ),
                )
                // The strip's rows have their gap already.
                .mt(-theme::s_8())
                .flex_none(),
            )
            .into_any_element()
    }

    /// The strip's last row: what is chosen, what else the program asks, and the buttons.
    fn answer_row(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let act = self.act(cx);
        let failed = self.said.is_some();
        let status = match &self.said {
            Some(said) => Status::hint(said.as_ref().into()),
            None => self.status(cx),
        };
        let spoken = status.spoken();
        let role = if failed {
            gpui::Role::Alert
        } else {
            gpui::Role::Status
        };
        let choices = self.request.choices.iter().enumerate();
        let choices: Vec<_> = choices
            .map(|(ix, choice)| self.choice(ix, choice, window, cx))
            .collect();
        let mut choices = Some(choices);
        div()
            .flex()
            .items_center()
            .gap(theme::s_12())
            // Under the name they are part of what is saved.
            .when(self.naming.is_some(), |d| {
                d.children(choices.take().into_iter().flatten())
            })
            .child(
                div()
                    .id("picker-status")
                    .debug_selector(|| "picker-status".to_owned())
                    .a11y_live(role, spoken)
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap(theme::s_8())
                    .text_color(if failed {
                        theme::danger()
                    } else {
                        theme::text_muted()
                    })
                    .children({
                        let [before, after] = status.around;
                        let part = |text: SharedString| {
                            (!text.is_empty()).then(|| div().min_w_0().truncate().child(text))
                        };
                        let name = part(status.name).map(|name| {
                            name.font_weight(theme::FW_STRONG).text_color(theme::text())
                        });
                        let size = part(status.size.unwrap_or_default().into())
                            .map(|size| size.flex_none().text_size(theme::fs_13()));
                        let icon = status.icon.map(|icon| div().flex_none().child(icon));
                        // Before the picture of a folder comes what is done with it.
                        [part(before), icon, name, part(after), size]
                            .into_iter()
                            .flatten()
                    }),
            )
            .when(self.naming.is_none(), |d| {
                d.children(choices.take().into_iter().flatten())
            })
            .children((self.naming.is_none()).then(|| self.type_list(window, cx)).flatten())
            .child(
                DialogButtons::new(
                    Button::new("picker-cancel", t!("confirm.cancel").into_owned())
                        .min_w(theme::scaled_px(BUTTON_W))
                        .track_focus(&self.strip.cancel)
                        .on_click(cx.listener(|this, _: &ClickEvent, window, _| {
                            this.cancel(window);
                        })),
                    Button::new("picker-ok", self.accept_text(&act))
                        .min_w(theme::scaled_px(BUTTON_W))
                        .track_focus(&self.strip.ok)
                        .disabled(act == Act::Nothing)
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.confirm(window, cx);
                        })),
                )
                // The strip's rows have their gap already.
                .mt(-theme::s_8())
                .flex_none(),
            )
            .into_any_element()
    }

    pub(super) fn render_strip(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let last = match &self.checking {
            Checking::Asking(path) => self.question(path, cx),
            _ => self.answer_row(window, cx),
        };
        div()
            .debug_selector(|| "picker-strip".to_owned())
            .track_focus(&self.strip.focus)
            .flex()
            .flex_none()
            .items_center()
            .gap(theme::s_12())
            .m(theme::s_6())
            .p(theme::s_8())
            .pl(theme::s_12())
            .rounded(theme::r_paper())
            .bg(theme::surface())
            .shadow(theme::elev_float())
            .children(self.picture(cx))
            .child(
                div()
                    .child(div().track_focus(&self.strip.start))
                    .flex()
                    .flex_1()
                    .flex_col()
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(theme::s_8())
                            .children(self.name_row(window, cx))
                            .child(last),
                    ),
            )
            .into_any_element()
    }
}

/// The widest the button of a list is, at 100%.
const TYPE_W: f32 = 220.;

/// The least the strip's buttons are wide, at 100%.
const BUTTON_W: f32 = 92.;

/// How big the pictures at the strip's start are, at 100%: the file's beside two rows, the
/// folder's beside one.
const FILE_SIDE: f32 = 56.;
const FOLDER_SIDE: f32 = 32.;
