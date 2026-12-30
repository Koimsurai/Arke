// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! How the rename page looks: the boxes above stand over the names they are about, the ones the
//! items have on the left and the new ones on the right.

use std::ops::Range;

use gpui::{
    AnyElement, App, ClickEvent, Context, DispatchPhase, Div, FontWeight, HighlightStyle,
    KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Role,
    SharedString, StyledText, Window, canvas, div, prelude::*, px,
};

use super::menus::{self, Kind};
use super::rules::{self, Insert, Lacks, Look, Made, Mode, Outcome};
use super::used::UsedRenames;
use super::{Field, NameDown, NameUp, PAGE, Page, PageLeave, PageNext, PagePrev};
use crate::a11y::{A11yExt as _, label_scope};
use crate::assets::Icon;
use crate::components::{
    Button, ButtonVariant, IconButton, IconButtonSize, Segmented, Toggle, dropdown,
    dropdown_button, field_frame, segment,
};
use crate::explorer::view::decor::{Decoration, Marks};
use crate::explorer::view::name_text::{NamePlace, NameText};
use crate::explorer::{Explorer, RenameFile, item_list, scrolled, text_width};
use crate::keynav::{list_step, step_around};
use crate::media::{ItemPicture, MediaKey};
use crate::theme;
use crate::workspace::tooltip;

use arke_core::thumbs::THUMBNAIL_SIZE;

/// Between the page's edge and what is on it.
fn side() -> Pixels {
    theme::s_20()
}

/// Between the two columns; the arrow is in the middle of it.
fn gap() -> Pixels {
    theme::scaled_px(28.)
}

/// The room before the text in a box, and before the new names below it: they start where it does.
fn text_inset() -> Pixels {
    theme::s_12()
}

fn row_height() -> Pixels {
    theme::scaled_px(38.)
}

/// How wide a picture in a row is at most.
fn picture_side() -> Pixels {
    theme::scaled_px(36.)
}

/// Two columns of the same width with the gap between them.
fn columns(left: impl IntoElement, between: Option<AnyElement>, right: impl IntoElement) -> Div {
    let column = || div().flex().flex_1().items_center().min_w_0();
    div()
        .flex()
        .w_full()
        .items_center()
        .child(column().child(left))
        .child(
            div()
                .flex()
                .flex_none()
                .w(gap())
                .justify_center()
                .children(between),
        )
        .child(column().child(right))
}

/// How much of the page's top row there is room for.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Room {
    title: bool,
    /// The words beside the clock.
    used: bool,
}

impl Explorer {
    /// The page, while it is open.
    pub(in crate::explorer) fn render_batch_rename(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let page = self.rename_page.as_ref()?;
        let head = self.render_rename_head(page, window, cx);
        let boxes = self.render_rename_boxes(page, window, cx);
        let names = Self::render_rename_names(page, window, cx);
        let foot = Self::render_rename_foot(page, cx);
        let picking = page.picking.is_some().then(|| Self::follow_picking(cx));
        Some(
            div()
                .id("batch-rename")
                .debug_selector(|| "batch-rename".to_owned())
                .a11y(Role::Region, t!("menu.batch_rename"))
                .key_context(PAGE)
                .track_focus(&self.list_focus)
                .on_action(cx.listener(|this, _: &PageNext, window, cx| {
                    this.step_rename_page(true, window, cx);
                }))
                .on_action(cx.listener(|this, _: &PagePrev, window, cx| {
                    this.step_rename_page(false, window, cx);
                }))
                .on_action(cx.listener(|this, _: &NameUp, window, cx| {
                    if !this.step_new_name(false, window, cx) {
                        cx.propagate();
                    }
                }))
                .on_action(cx.listener(|this, _: &NameDown, window, cx| {
                    if !this.step_new_name(true, window, cx) {
                        cx.propagate();
                    }
                }))
                .on_action(cx.listener(|this, _: &PageLeave, window, cx| {
                    this.close_batch_rename(window, cx);
                }))
                // The key of Rename, on a name of the list.
                .on_action(cx.listener(|this, _: &RenameFile, window, cx| {
                    let at = this
                        .rename_page
                        .as_ref()
                        .filter(|page| page.list.is_focused(window))
                        .map(|page| page.at);
                    if let Some(at) = at {
                        this.edit_new_name(at, window, cx);
                    }
                }))
                .capture_any_mouse_down(cx.listener(|this, _: &MouseDownEvent, _, _| {
                    if let Some(page) = this.rename_page.as_mut() {
                        page.shut = None;
                    }
                }))
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .child(head)
                .child(boxes)
                .child(names)
                .child(foot)
                .children(picking)
                .into_any_element(),
        )
    }

    /// The width of one of the two columns.
    fn rename_column(&self) -> Pixels {
        ((self.measured.paper_width - side() * 2. - gap()) / 2.).max(Pixels::ZERO)
    }

    /// The width of a menu under a box.
    fn rename_menu_width(&self) -> Pixels {
        self.rename_column().min(theme::width_for_text(300.))
    }

    fn render_rename_head(&self, page: &Page, window: &Window, cx: &mut Context<Self>) -> Div {
        let words = |text: &str, size, weight| text_width(window, text, size, weight).ceil();
        let title = t!("menu.batch_rename");
        let used = t!("rename_many.used");
        let segment_w = Mode::ALL
            .iter()
            .map(|mode| {
                let label = menus::mode_label(*mode);
                words(&label, theme::fs_14(), FontWeight::NORMAL) + theme::s_12() * 2.
            })
            .fold(theme::scaled_px(84.), Pixels::max);
        let has_used = !UsedRenames::all(cx).is_empty();
        let clock = if has_used {
            theme::s_24() + theme::s_16()
        } else {
            Pixels::ZERO
        };
        let free = self.measured.paper_width
            - side() * 2.
            - segment_w * 4.
            - theme::s_16() * 2.
            - clock
            - words(&title, theme::fs_15(), theme::FW_STRONG);
        let room = Room {
            title: free >= Pixels::ZERO,
            used: free >= words(&used, theme::fs_14(), FontWeight::NORMAL) + theme::s_12(),
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(theme::s_16())
            .h(theme::scaled_px(56.))
            .px(side())
            .when(room.title, |d| {
                d.child(
                    div()
                        .flex_none()
                        .text_size(theme::fs_15())
                        .font_weight(theme::FW_STRONG)
                        .child(title.into_owned()),
                )
            })
            .children(has_used.then(|| self.render_used_button(page, room.used, cx)))
            .child(div().flex_1())
            .child(Self::render_modes(page, segment_w, window, cx))
    }

    /// What brings back what the page was set to before.
    fn render_used_button(&self, page: &Page, words: bool, cx: &mut Context<Self>) -> Div {
        let open = page
            .menu
            .as_ref()
            .is_some_and(|menu| menu.kind == Kind::Used);
        let label = t!("rename_many.used").into_owned();
        let press = cx.listener(|this, event: &ClickEvent, window, cx| {
            this.toggle_rename_menu(Kind::Used, event.is_keyboard(), window, cx);
        });
        let button = if words {
            Button::new("rename-used", label)
                .variant(ButtonVariant::Quiet)
                .icon(Icon::History)
                .key_stop()
                .on_click(press)
                .into_div()
        } else {
            IconButton::new("rename-used", Icon::History, label.clone())
                .quiet()
                .key_stop()
                .on_click(press)
                .into_div()
                .when(!open, |d| d.tooltip(tooltip(label)))
        };
        let menu = self.render_rename_menu(
            Kind::Used,
            theme::width_for_text(286.),
            theme::h_ctl() + theme::s_2(),
            cx,
        );
        div()
            .relative()
            .flex_none()
            .child(
                button
                    .when(open, |d| d.bg(theme::wash_strong()))
                    .a11y_open_close(open, cx.weak_entity(), |this, window, cx| {
                        this.toggle_rename_menu(Kind::Used, true, window, cx);
                    }),
            )
            .children(menu)
    }

    /// The ways to rename: one Tab stop, the arrows pick, as in a Windows radio group.
    fn render_modes(
        page: &Page,
        segment_w: Pixels,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let chosen = page.rules.mode;
        let ringed = page.modes.is_focused(window) && window.last_input_was_keyboard();
        Segmented::new()
            .children(Mode::ALL.iter().enumerate().map(|(at, mode)| {
                let mode = *mode;
                let label = menus::mode_label(mode);
                segment(
                    div()
                        .id(("rename-mode", at))
                        .debug_selector(move || format!("rename-mode-{at}")),
                    mode == chosen,
                    theme::text_muted(),
                )
                .a11y(Role::RadioButton, label.clone())
                .aria_toggled(crate::a11y::toggled(mode == chosen))
                .h(theme::h_ctl_md())
                .w(segment_w)
                .min_w_0()
                .px(theme::s_4())
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .child(div().min_w_0().truncate().child(label))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.set_rename_mode(mode, true, window, cx);
                }))
            }))
            .into_div()
            .id("rename-modes")
            .a11y(Role::RadioGroup, t!("menu.batch_rename"))
            .track_focus(&page.modes)
            .when(ringed, |d| d.shadow(theme::focus_ring()))
            .min_w_0()
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let Some(page) = &this.rename_page else {
                    return;
                };
                if event.keystroke.modifiers.modified() {
                    return;
                }
                let count = Mode::ALL.len();
                let at = Mode::ALL.iter().position(|mode| *mode == page.rules.mode);
                let to = match event.keystroke.key.as_str() {
                    "left" | "up" => step_around(at, count, false),
                    "right" | "down" => step_around(at, count, true),
                    "home" => 0,
                    "end" => count - 1,
                    _ => return,
                };
                cx.stop_propagation();
                this.set_rename_mode(Mode::ALL[to], false, window, cx);
            }))
            .into_any_element()
    }

    /// The two boxes (or dropdowns) of the way chosen, over the names they are about.
    fn render_rename_boxes(&self, page: &Page, window: &Window, cx: &mut Context<Self>) -> Div {
        let (left, right) = match page.rules.mode {
            Mode::Name => (Field::Name, Field::Number),
            Mode::Replace => (Field::Find, Field::To),
            Mode::Add => (Field::Before, Field::After),
            Mode::Case => {
                return Self::over_names(columns(
                    self.render_letters(Kind::Stem, page, cx),
                    None,
                    self.render_letters(Kind::Extension, page, cx),
                ));
            }
        };
        Self::over_names(columns(
            self.render_rename_box(left, page, window, cx),
            None,
            self.render_rename_box(right, page, window, cx),
        ))
    }

    /// `boxes` with the line between them and the names.
    fn over_names(boxes: Div) -> Div {
        div().flex_none().px(side()).child(
            div()
                .py(theme::s_12())
                .border_b_1()
                .border_color(theme::line())
                .child(boxes),
        )
    }

    fn render_rename_box(
        &self,
        field: Field,
        page: &Page,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        use gpui::Focusable as _;
        let input = page.boxes.of(field);
        let at = field as usize;
        let menu = self.render_rename_menu(
            Kind::Insert(field),
            self.rename_menu_width(),
            theme::h_ctl() + theme::s_2(),
            cx,
        );
        let open = page
            .menu
            .as_ref()
            .is_some_and(|menu| menu.kind == Kind::Insert(field));
        let frame = field_frame(input.focus_handle(cx).is_focused(window) || open)
            .debug_selector(move || format!("rename-box-{at}"))
            .w_full()
            .pl(text_inset())
            .pr(theme::s_4())
            .gap(theme::s_6())
            .when(field == Field::Number, |d| {
                d.child(
                    div()
                        .flex_none()
                        .text_size(theme::fs_12())
                        .text_color(theme::text_muted())
                        .child(t!("rename_many.numbers_from").into_owned()),
                )
            })
            .child(label_scope(if field == Field::Number {
                t!("rename_many.numbers_from").into_owned().into()
            } else {
                field.placeholder()
            }))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .child(input.clone()),
            )
            .when(field == Field::Find, |d| {
                d.child(Self::render_find_options(page, cx))
            })
            .when(!field.inserts().is_empty(), |d| {
                let label = t!("rename_many.insert").into_owned();
                d.child(
                    IconButton::new(("rename-insert", at), Icon::Plus, label.clone())
                        .selector(format!("rename-insert-{at}"))
                        .size(IconButtonSize::Small)
                        .quiet()
                        .selected(open)
                        .key_stop()
                        .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                            this.toggle_rename_menu(
                                Kind::Insert(field),
                                event.is_keyboard(),
                                window,
                                cx,
                            );
                        }))
                        .into_div()
                        // Not over its own menu.
                        .when(!open, |d| d.tooltip(tooltip(label)))
                        .a11y_open_close(open, cx.weak_entity(), move |this, window, cx| {
                            this.toggle_rename_menu(Kind::Insert(field), true, window, cx);
                        }),
                )
            });
        div()
            .relative()
            .w_full()
            .min_w_0()
            .child(frame)
            .children(menu)
    }

    /// How what is looked for is meant.
    fn render_find_options(page: &Page, cx: &Context<Self>) -> Div {
        let this = cx.weak_entity();
        let case = t!("rename_many.match_case").into_owned();
        let regex = t!("rename_many.regex").into_owned();
        div()
            .flex()
            .flex_none()
            .gap(theme::s_2())
            .child(
                Toggle::sign("rename-case", "Aa", case.clone(), page.rules.match_case)
                    .key_stop()
                    .tooltip(tooltip(case))
                    .on_toggle({
                        let this = this.clone();
                        move |on, _, cx| {
                            let _ = this.update(cx, |this, cx| {
                                this.change_rename_rules(|rules| rules.match_case = on, cx);
                            });
                        }
                    }),
            )
            .child(
                Toggle::sign("rename-regex", ".*", regex.clone(), page.rules.regex)
                    .key_stop()
                    .tooltip(tooltip(regex))
                    .on_toggle(move |on, _, cx| {
                        let _ = this.update(cx, |this, cx| {
                            this.change_rename_rules(|rules| rules.regex = on, cx);
                        });
                    }),
            )
    }

    /// What becomes of the case of the names, or of the extensions.
    fn render_letters(&self, kind: Kind, page: &Page, cx: &mut Context<Self>) -> Div {
        let open = page.menu.as_ref().is_some_and(|menu| menu.kind == kind);
        let (id, name, value) = if kind == Kind::Stem {
            (
                "rename-stem",
                t!("rename_many.name"),
                menus::stem_label(page.rules.stem),
            )
        } else {
            (
                "rename-ext",
                t!("rename_many.extension"),
                menus::ext_label(page.rules.ext),
            )
        };
        let menu = self.render_rename_menu(
            kind,
            self.rename_column(),
            theme::h_ctl() + theme::s_2(),
            cx,
        );
        div()
            .relative()
            .w_full()
            .min_w_0()
            .child(label_scope(name.into_owned().into()))
            .child(
                dropdown_button(id, value, None, open)
                    .w_full()
                    .min_w_0()
                    .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                        this.toggle_rename_menu(kind, event.is_keyboard(), window, cx);
                    }))
                    .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                        let stroke = &event.keystroke;
                        if dropdown::opens(stroke) {
                            this.toggle_rename_menu(kind, true, window, cx);
                        } else if stroke.modifiers.modified()
                            || !this.letters_key(kind, &stroke.key, cx)
                        {
                            return;
                        }
                        cx.stop_propagation();
                    }))
                    .a11y_open_close(open, cx.weak_entity(), move |this, window, cx| {
                        this.toggle_rename_menu(kind, true, window, cx);
                    }),
            )
            .children(menu)
    }

    /// The names: one Tab stop, along which the arrows go; Enter and F2 type a new one.
    fn render_rename_names(page: &Page, window: &Window, cx: &mut Context<Self>) -> Div {
        let count = page.items.len();
        let list = item_list(
            "rename-names",
            count,
            &page.scroll,
            cx.processor(|this, range: Range<usize>, window, cx| {
                this.render_rename_rows(range, window, cx)
            }),
        )
        .px(side())
        .py(theme::s_4());
        let ringed = page.list.is_focused(window) && window.last_input_was_keyboard();
        div().flex().flex_1().min_h_0().child(
            div()
                .id("rename-list")
                .debug_selector(|| "rename-list".to_owned())
                .a11y_lazy(Role::ListBox, || t!("rename_many.new_names").into_owned())
                .aria_size_of_set(count)
                .track_focus(&page.list)
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                    this.rename_list_key(event, window, cx);
                }))
                .when(ringed, |d| d.shadow(theme::focus_ring()))
                .flex()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .child(scrolled(list, &page.scroll, &page.bar)),
        )
    }

    fn rename_list_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(page) = self.rename_page.as_mut() else {
            return;
        };
        // While a name is typed the keys are its box's.
        if !page.list.is_focused(window) {
            return;
        }
        let stroke = &event.keystroke;
        if let Some(to) = list_step(stroke, page.at, page.items.len()) {
            page.at = to;
            page.scroll
                .scroll_to_item(to, gpui::ScrollStrategy::Nearest);
            cx.notify();
        } else if stroke.key == "enter" && !stroke.modifiers.modified() {
            let at = page.at;
            self.edit_new_name(at, window, cx);
        } else {
            return;
        }
        cx.stop_propagation();
    }

    fn render_rename_rows(
        &mut self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let images = self.rename_pictures(&range, cx);
        let marks = Marks::plain(images, Vec::new(), None);
        range
            .enumerate()
            .filter_map(|(k, ix)| {
                let page = self.rename_page.as_ref()?;
                self.render_rename_row(page, (k, ix), &marks, window, cx)
            })
            .collect()
    }

    /// The pictures of the rows in `range`, with those of a page before and after coming next.
    fn rename_pictures(
        &mut self,
        range: &Range<usize>,
        cx: &mut Context<Self>,
    ) -> Vec<Option<ItemPicture>> {
        let Some(page) = self.rename_page.as_ref() else {
            return Vec::new();
        };
        let (dir, entries) = (page.dir.clone(), std::sync::Arc::clone(&page.entries));
        let thumb_px = page.pictures.then_some(THUMBNAIL_SIZE);
        let allowed = self.media_ok(&dir, cx);
        let px_of =
            |side: Pixels| crate::media::icon_source_px(f32::from(side), self.measured.ui_scale);
        let (icon_px, own_px) = (px_of(theme::icon_lg()), px_of(theme::icon_lg()));
        let key = |ix: usize| {
            let entry = entries.get(ix)?;
            let key = if allowed {
                MediaKey::sized(&dir, entry, thumb_px)
            } else {
                MediaKey::unread(&dir, entry, false)
            };
            key.map(|key| key.with_icon_sizes(icon_px, own_px))
        };
        let keys: Vec<_> = range.clone().map(key).collect();
        let near = crate::explorer::pages_beside(range, entries.len()).filter_map(key);
        let view = cx.entity_id();
        self.media
            .update(cx, |media, cx| media.pictures(view, &keys, near, cx))
    }

    fn render_rename_row(
        &self,
        page: &Page,
        (k, ix): (usize, usize),
        marks: &Marks,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (entry, item, made) = (
            page.entries.get(ix)?,
            page.items.get(ix)?,
            page.made.get(ix)?,
        );
        let name: SharedString = item.name.to_string().into();
        let icon = theme::icon_lg();
        let slot = if page.pictures { picture_side() } else { icon };
        let visual = Decoration::of(k, entry, name.clone(), marks).visual(
            entry,
            picture_side(),
            icon,
            self.measured.ui_scale,
        );
        let renames = made.renames();
        let here = page.at == ix && page.list.is_focused(window);
        let old = div()
            .flex()
            .w_full()
            .min_w_0()
            .items_center()
            .gap(theme::s_12())
            .child(
                div()
                    .flex()
                    .flex_none()
                    .w(slot)
                    .justify_center()
                    .child(visual),
            )
            .child(Self::render_old_name(page, ix, name.clone(), made, cx));
        let arrow = renames.then(|| {
            crate::assets::tinted(Icon::ArrowRight, theme::icon_sm(), theme::text_subtle())
                .into_any_element()
        });
        Some(
            div()
                .id(("rename-row", ix))
                .debug_selector(move || format!("rename-row-{ix}"))
                .a11y_item(ix, false, here, || format!("{name}, {}", spoken(made)))
                .h(row_height())
                .w_full()
                .flex()
                .items_center()
                .child(columns(
                    old,
                    arrow,
                    Self::render_new_name(page, ix, made, here, window, cx),
                ))
                .into_any_element(),
        )
    }

    /// The name an item has. Part of it can be selected to look for it.
    fn render_old_name(
        page: &Page,
        ix: usize,
        name: SharedString,
        made: &Made,
        cx: &Context<Self>,
    ) -> Div {
        let text = NameText::new(name, made.found.clone(), theme::found_wash());
        let old = div().min_w_0().truncate().text_color(theme::text_muted());
        if page.rules.mode != Mode::Replace {
            return old.child(text);
        }
        let place = match &page.picking {
            Some(picking) if picking.at == ix => picking.place.clone(),
            _ => NamePlace::default(),
        };
        old.cursor_text()
            .debug_selector(move || format!("rename-old-{ix}"))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener({
                    let place = place.clone();
                    move |this, event: &MouseDownEvent, _, cx| {
                        this.press_old_name(ix, place.clone(), event, cx);
                    }
                }),
            )
            .child(text.placed_in(place))
    }

    /// The name an item gets, or why it stays as it is; a click types it.
    fn render_new_name(
        page: &Page,
        ix: usize,
        made: &Made,
        here: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if let Some(cell) = page.cell.as_ref().filter(|cell| cell.at == ix) {
            return Self::render_cell(cell, page, made, window, cx);
        }
        let note = |text: String, color| {
            div()
                .flex_none()
                .text_size(theme::fs_12())
                .text_color(color)
                .child(text)
        };
        let quiet = |text: String| {
            div()
                .min_w_0()
                .truncate()
                .text_color(theme::text_subtle())
                .child(text)
        };
        let (shown, after) = match &made.outcome {
            Outcome::Renamed => (
                div().min_w_0().truncate().child(looks(made)),
                made.numbered
                    .then(|| note(t!("rename_many.numbered").into_owned(), theme::text_muted())),
            ),
            Outcome::Same => (quiet(t!("rename_many.same").into_owned()), None),
            Outcome::Lacks(lacks) => (quiet(lacks_text(*lacks)), None),
            Outcome::Invalid(why) => (
                div().min_w_0().truncate().child(looks(made)),
                Some(note(why.to_string(), theme::danger())),
            ),
        };
        div()
            .id(("rename-new", ix))
            .debug_selector(move || format!("rename-new-{ix}"))
            .w_full()
            .min_w_0()
            .h(theme::h_ctl_md())
            .flex()
            .items_center()
            .gap(theme::s_12())
            // As a box's text, its line included.
            .pl(text_inset() + px(1.))
            .rounded(theme::r_8())
            .cursor_text()
            .hover(|s| s.bg(theme::wash()))
            .when(here, |d| d.bg(theme::wash()))
            .child(shown)
            .children(after)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.edit_new_name(ix, window, cx);
            }))
            .into_any_element()
    }

    /// The box a new name is typed in: the extension stays behind it.
    fn render_cell(
        cell: &super::Cell,
        page: &Page,
        made: &Made,
        window: &Window,
        cx: &App,
    ) -> AnyElement {
        let is_dir = page.items.get(cell.at).is_some_and(|item| item.is_dir);
        let ext = page
            .items
            .get(cell.at)
            .map_or("", |item| rules::split(&item.name, is_dir).1)
            .to_owned();
        let text = cell.input.read(cx).text().to_owned();
        let typed = text_width(window, &text, theme::fs_14(), FontWeight::NORMAL).ceil();
        let why = match &made.outcome {
            Outcome::Invalid(why) => Some((why.to_string(), theme::danger())),
            _ if made.numbered => {
                Some((t!("rename_many.numbered").into_owned(), theme::text_muted()))
            }
            _ => None,
        };
        field_frame(true)
            .debug_selector(|| "rename-cell".to_owned())
            .w_full()
            .h(theme::h_ctl_md())
            .pl(text_inset())
            .child(label_scope(t!("rename_many.new_name").into_owned().into()))
            .child(
                div()
                    .flex()
                    .min_w_0()
                    .overflow_hidden()
                    // Room for the caret after the last letter.
                    .w(typed + theme::s_4())
                    .child(cell.input.clone()),
            )
            .child(
                div()
                    .flex_none()
                    .text_color(theme::text_subtle())
                    .child(ext),
            )
            .children(why.map(|(text, color)| {
                div()
                    .min_w_0()
                    .truncate()
                    .pl(theme::s_12())
                    .text_size(theme::fs_12())
                    .text_color(color)
                    .child(text)
            }))
            .into_any_element()
    }

    /// What is left alone, and the buttons.
    fn render_rename_foot(page: &Page, cx: &mut Context<Self>) -> Div {
        let sum = page.sum;
        let said = if page.bad_pattern {
            t!("rename_many.bad_pattern").into_owned()
        } else {
            let left = (sum.left > 0).then(|| tn!("rename_many.left", sum.left).into_owned());
            let numbered = (sum.numbered > 0)
                .then(|| tn!("rename_many.were_numbered", sum.numbered).into_owned());
            let parts: Vec<String> = left.into_iter().chain(numbered).collect();
            parts.join(" · ")
        };
        let button_w = theme::scaled_px(96.);
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(theme::s_8())
            .h(theme::scaled_px(50.))
            .px(side())
            .border_t_1()
            .border_color(theme::line())
            .child(
                div()
                    .id("rename-said")
                    .debug_selector(|| "rename-said".to_owned())
                    .a11y_live(Role::Status, said.clone())
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(theme::fs_12())
                    .text_color(if page.bad_pattern {
                        theme::danger()
                    } else {
                        theme::text_muted()
                    })
                    .child(said),
            )
            .child(
                Button::new("rename-cancel", t!("confirm.cancel").into_owned())
                    .key_stop()
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.close_batch_rename(window, cx);
                    }))
                    .min_w(button_w),
            )
            .child(
                Button::new("rename-go", tn!("rename_many.go", sum.renamed).into_owned())
                    .variant(ButtonVariant::Primary)
                    .key_stop()
                    .track_focus(&page.go)
                    .disabled(!page.ready())
                    .on_click(cx.listener(|this, _, window, cx| this.run_batch_rename(window, cx)))
                    .min_w(button_w),
            )
    }

    /// Follows the pointer over the whole window while part of a name is selected.
    fn follow_picking(cx: &Context<Self>) -> AnyElement {
        let this = cx.weak_entity();
        canvas(
            |_, _, _| (),
            move |_, (), window, _| {
                let on_move = this.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase != DispatchPhase::Bubble {
                        return;
                    }
                    let _ = on_move.update(cx, |this, cx| {
                        if event.pressed_button == Some(MouseButton::Left) {
                            this.pick_to(event.position.x, cx);
                        } else {
                            // Released where no event reached the window.
                            this.stop_picking(window, cx);
                        }
                    });
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble && event.button == MouseButton::Left {
                        let _ = this.update(cx, |this, cx| this.stop_picking(window, cx));
                    }
                });
            },
        )
        .absolute()
        .size_0()
        .into_any_element()
    }
}

/// The new name, what is new of it in the accent and the extension it keeps in grey.
fn looks(made: &Made) -> StyledText {
    let colors = made.looks.iter().map(|(range, look)| {
        let mut style = HighlightStyle::default();
        match look {
            Look::Changed => style.color = Some(theme::signal().into()),
            Look::Extension => style.fade_out = Some(theme::subtle_fade()),
        }
        (range.clone(), style)
    });
    StyledText::new(made.name.clone()).with_highlights(colors)
}

/// Why an item isn't renamed: something of its own that goes into the name isn't there.
fn lacks_text(lacks: Lacks) -> String {
    match lacks {
        Lacks::Unread(_) => t!("rename_many.reading_taken"),
        Lacks::None(Insert::Taken) => t!("rename_many.no_taken"),
        Lacks::None(Insert::Folder) => t!("rename_many.no_folder"),
        Lacks::None(Insert::Modified | Insert::Original) => t!("rename_many.no_modified"),
    }
    .into_owned()
}

/// What a screen reader reads after the name an item has.
fn spoken(made: &Made) -> String {
    match &made.outcome {
        Outcome::Renamed if made.numbered => {
            format!("{}, {}", made.name, t!("rename_many.numbered"))
        }
        Outcome::Renamed => made.name.clone(),
        Outcome::Same => t!("rename_many.same").into_owned(),
        Outcome::Lacks(lacks) => lacks_text(*lacks),
        Outcome::Invalid(why) => format!("{}, {why}", made.name),
    }
}
