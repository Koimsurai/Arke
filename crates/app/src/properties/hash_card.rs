// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! The checksum card: a button for each kind, the values under them, and a box for the value the
//! file should have. With several files, a list of theirs across the window's whole width.

use std::ops::Range;

use arke_core::checksum::Algorithm;
use gpui::{AnyElement, App, ClickEvent, Context, FocusHandle, Role, Window, div, prelude::*, svg};

use super::cards::{CardRow, LABEL_W, ROW_H, card, field, link, text_value, wide};
use super::hashes::{HashFile, Verdict, place};
use super::{EST_GAP, EST_LINE, Properties, sc};
use crate::a11y::A11yExt as _;
use crate::assets::Icon;
use crate::components::{Button, IconButton, IconButtonSize};
use crate::explorer::{item_list, scrolled};
use crate::keynav::KeyStop as _;
use crate::theme;

/// About how many digits of a value fit on a line of the card in two columns.
const DIGITS_A_LINE: usize = 24;
/// The part of the screen's height the list of several files takes at most.
const LIST_SHARE: f32 = 1. / 3.;

/// How tall a line of the list of several files is.
fn line_h() -> gpui::Pixels {
    theme::h_row()
}

impl Properties {
    /// The card, when any file of the window has checksums to ask for, and its height.
    pub(super) fn hash_card(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<(AnyElement, f32)> {
        if self.hashes.files.is_empty() {
            return None;
        }
        let rows = if self.lists_hashes() {
            self.hash_list_rows(window, cx)
        } else {
            self.hash_rows(window, cx)
        };
        let (element, height) = card(Icon::Compare, t!("props.hashes").into_owned(), rows);
        let show = self.reveal_hashes(window, cx);
        let element = div().relative().child(element).children(show);
        Some((element.into_any_element(), height))
    }

    /// Opened from "Checksums" in the menu: the keyboard is on the first button, and a window too
    /// short to show all of itself is scrolled to the card, once.
    fn reveal_hashes(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.show_hashes.take() {
            return None;
        }
        window.focus(&self.hashes.buttons[0], cx);
        Some(self.scrolled_to())
    }

    /// Over something of the card that is to be in sight: a window too short to show all of itself
    /// is scrolled to it.
    fn scrolled_to(&self) -> AnyElement {
        let scroll = self.scroll.clone();
        let see = move |bounds: gpui::Bounds<gpui::Pixels>, window: &mut Window, _: &mut App| {
            let view = scroll.bounds();
            let shift = crate::keynav::shift_to_show(bounds, view, theme::s_16());
            if shift != gpui::px(0.) {
                let offset = scroll.offset();
                scroll.set_offset(gpui::point(offset.x, (offset.y + shift).min(gpui::px(0.))));
                window.on_next_frame(|window, _| window.refresh());
            }
        };
        let layer = gpui::canvas(see, |_, (), _, _| {}).absolute().inset_0();
        layer.into_any_element()
    }

    /// `algorithm`'s button. Greyed out while its values are known or on their way.
    fn hash_button(&self, algorithm: Algorithm, cx: &mut Context<Self>) -> Button {
        let id = match algorithm {
            Algorithm::Sha256 => "props-hash-sha256",
            Algorithm::Sha1 => "props-hash-sha1",
            Algorithm::Md5 => "props-hash-md5",
            Algorithm::Crc32 => "props-hash-crc32",
        };
        Button::new(id, algorithm.name())
            .in_row()
            .key_stop()
            .track_focus(&self.hashes.buttons[place(algorithm)])
            .disabled(!self.hashes.can_ask(algorithm))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.press_hash(algorithm, window, cx);
            }))
    }

    /// One file: the buttons two by two, a row for each value asked for, and the box.
    fn hash_rows(&self, window: &Window, cx: &mut Context<Self>) -> Vec<CardRow> {
        let mut pairs = div().flex().flex_col().gap(theme::s_8());
        for pair in Algorithm::ALL.chunks(2) {
            let mut line = div().flex().gap(theme::s_8());
            for algorithm in pair {
                line = line.child(self.hash_button(*algorithm, cx).flex_1().min_w_0());
            }
            pairs = pairs.child(line);
        }
        let mut rows = vec![field(
            t!("props.hash_calculate").into_owned(),
            pairs.into_any_element(),
            ROW_H + 34.,
        )];
        for algorithm in Algorithm::ALL {
            if self.hashes.is_asked(algorithm)
                && let Some(file) = self.hashes.files.first()
            {
                rows.push(self.hash_value_row(file, algorithm, cx));
            }
        }
        let mut compare = self.compare_row(window, cx);
        if self.hashes.shows_box() {
            // The values above it push it down, out of a short window.
            let row = div().relative().child(compare.element);
            compare.element = row.child(self.scrolled_to()).into_any_element();
        }
        rows.push(compare);
        rows
    }

    /// A value with its Copy button, or how far it is with Cancel.
    fn hash_value_row(
        &self,
        file: &HashFile,
        algorithm: Algorithm,
        cx: &mut Context<Self>,
    ) -> CardRow {
        let focus = &self.hashes.controls[self.control_of(algorithm)];
        let line = div().flex().items_center().gap(theme::s_8());
        let mut lines = 1;
        let line = match file.value(algorithm) {
            Some(Ok(value)) => {
                if self.columns.get() > 1 {
                    lines = value.len().div_ceil(DIGITS_A_LINE);
                }
                let copy = value.clone();
                line.child(
                    div()
                        .id("props-hash-value")
                        .debug_selector(|| "props-hash-value".to_owned())
                        .a11y_row_text(value.clone().into())
                        .flex_1()
                        .min_w_0()
                        .font_family(theme::mono_font())
                        .text_size(theme::fs_12())
                        .text_color(theme::text())
                        .child(value.clone()),
                )
                .child(copy_button(
                    algorithm,
                    focus,
                    move |this, _| {
                        this.copy_text(copy.clone());
                    },
                    cx,
                ))
            }
            Some(Err(error)) => line
                .child(text_value("props-hash-error", error.clone()))
                .child(retry_link(algorithm, focus, cx)),
            None => {
                let run = self.hashes.run.as_ref();
                let at = run.filter(|run| run.algorithm == algorithm);
                let text = at.map_or_else(
                    || t!("props.hash_waiting").into_owned(),
                    |run| format!("{}%", run.percent),
                );
                line.child(text_value("props-hash-progress", text))
                    .child(cancel_link(algorithm, focus, cx))
            }
        };
        let height = ROW_H + lines.saturating_sub(1) as f32 * EST_LINE;
        let row = field(algorithm.name().to_owned(), line.into_any_element(), height);
        CardRow {
            // The rows' values and controls have the same ids: this one keeps them apart.
            element: div()
                .id(("props-hash-row", place(algorithm)))
                .child(row.element)
                .into_any_element(),
            height: row.height,
        }
    }

    /// The box for the value the file should have, and under it whether it has.
    fn compare_row(&self, window: &Window, cx: &mut Context<Self>) -> CardRow {
        let input = &self.hashes.input;
        let row = field(
            t!("props.hash_compare").into_owned(),
            crate::components::field(input, window, cx)
                .debug_selector(|| "props-hash-compare".to_owned())
                .text_size(theme::fs_13())
                .into_any_element(),
            ROW_H + 8.,
        );
        let Some(verdict) = self.hashes.verdict() else {
            return row;
        };
        let (icon, color, text) = match verdict {
            Verdict::Same => (Icon::CheckFill, theme::synced(), t!("props.hash_same")),
            Verdict::Different => (Icon::CrossFill, theme::danger(), t!("props.hash_different")),
            Verdict::Unknown => (Icon::Info, theme::text_muted(), t!("props.hash_unknown")),
        };
        let role = match verdict {
            Verdict::Different => Role::Alert,
            Verdict::Same | Verdict::Unknown => Role::Status,
        };
        let line = div()
            .id("props-hash-verdict")
            .debug_selector(|| "props-hash-verdict".to_owned())
            .a11y_live(role, text.clone().into_owned())
            // Under the box: past the labels.
            .pl(theme::s_16() + LABEL_W + theme::s_16())
            .pr(theme::s_16())
            .pb(theme::s_12())
            .flex()
            .items_center()
            .gap(theme::s_8())
            .text_size(theme::fs_13())
            .text_color(color)
            .child(
                svg()
                    .path(icon.path())
                    .flex_none()
                    .size(theme::icon())
                    .text_color(color),
            )
            .child(div().min_w_0().child(text.into_owned()));
        CardRow {
            element: div()
                .flex()
                .flex_col()
                .child(row.element)
                .child(line)
                .into_any_element(),
            height: row.height + EST_LINE + EST_GAP,
        }
    }

    /// Several files: the buttons in a line, and once one is pressed the files with their values
    /// and what is done with them.
    fn hash_list_rows(&self, window: &Window, cx: &mut Context<Self>) -> Vec<CardRow> {
        let mut line = div().flex().flex_wrap().gap(theme::s_8());
        for algorithm in Algorithm::ALL {
            line = line.child(self.hash_button(algorithm, cx));
        }
        let label = t!("props.hash_calculate").into_owned();
        let mut rows = vec![field(label, line.into_any_element(), ROW_H)];
        if let Some(algorithm) = self.hashes.listed() {
            rows.push(self.hash_list(algorithm, window, cx));
            rows.push(self.hash_list_foot(algorithm, cx));
        }
        rows
    }

    fn hash_list(&self, algorithm: Algorithm, window: &Window, cx: &mut Context<Self>) -> CardRow {
        let count = self.hashes.files.len();
        // A share of the screen rather than of the window, which grows with what it shows.
        let screen = window
            .display(cx)
            .or_else(|| crate::window_place::main_display(cx))
            .map_or_else(
                || window.viewport_size().height,
                |d| d.visible_bounds().size.height,
            );
        let height = (line_h() * count as f32).min(screen * LIST_SHARE);
        let list = item_list(
            "props-hash-lines",
            count,
            &self.hashes.scroll,
            cx.processor(move |this: &mut Self, range: Range<usize>, window, _| {
                this.hash_lines(algorithm, range, window)
            }),
        );
        let element = div()
            .id("props-hash-list")
            .debug_selector(|| "props-hash-list".to_owned())
            .a11y_list(|| algorithm.name().to_owned(), count)
            .track_focus(&self.hashes.list_focus.clone().tab_stop(true))
            .key_stop()
            .on_key_down(cx.listener(|this, event, _, cx| this.hash_list_key(event, cx)))
            .h(height)
            .flex()
            .flex_col()
            .child(scrolled(list, &self.hashes.scroll, &self.hashes.scrollbar))
            .into_any_element();
        CardRow {
            element,
            height: f32::from(height) / sc(1.),
        }
    }

    /// The lines in view: a file's name, its value, and that another file has the same.
    fn hash_lines(
        &self,
        algorithm: Algorithm,
        range: Range<usize>,
        window: &Window,
    ) -> Vec<AnyElement> {
        let hashes = &self.hashes;
        let counts = hashes.counts(algorithm);
        // Every line keeps room for the mark once one has it, so the values stay in a column.
        let marks = counts.values().any(|n| *n > 1);
        let focused = hashes.list_focus.is_focused(window);
        let run = hashes.run.as_ref();
        range
            .filter_map(|ix| {
                let file = hashes.files.get(ix)?;
                let at = run.filter(|run| run.file == ix);
                let value = file.value(algorithm);
                let same = matches!(value, Some(Ok(v)) if counts.get(v.as_str()) > Some(&1));
                let (text, known) = match value {
                    Some(Ok(value)) => (value.clone(), true),
                    Some(Err(error)) => (error.clone(), false),
                    None if file.online_only => (t!("cloud.online_only").into_owned(), false),
                    None => (
                        at.map_or_else(String::new, |r| format!("{}%", r.percent)),
                        false,
                    ),
                };
                let mark = t!("props.hash_mark_same").into_owned();
                let spoken = [
                    text.clone(),
                    if same { mark.clone() } else { String::new() },
                ];
                let cursor = focused && hashes.cursor == ix;
                let color = match value {
                    Some(Ok(_)) => theme::text(),
                    Some(Err(_)) => theme::danger(),
                    None => theme::text_muted(),
                };
                let line = div()
                    .id(("props-hash-line", ix))
                    .debug_selector(move || format!("props-hash-line-{ix}"))
                    .a11y_item(ix, false, cursor, || {
                        crate::a11y::item_label(&file.label, &spoken)
                    })
                    .w_full()
                    .h(line_h())
                    .px(theme::s_16())
                    .flex()
                    .items_center()
                    .gap(theme::s_16())
                    .text_size(theme::fs_13())
                    .when(ix > 0, |d| d.border_t_1().border_color(theme::line()))
                    .when(cursor, |d| d.bg(theme::selection()))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(file.label.clone()),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(theme::fs_12())
                            .text_color(color)
                            .when(known, |d| d.flex_none().font_family(theme::mono_font()))
                            .child(text),
                    )
                    .when(marks, |d| {
                        d.child(
                            div()
                                .flex_none()
                                .text_color(theme::synced())
                                .when(!same, |d| d.opacity(0.))
                                .child(mark),
                        )
                    });
                Some(line.into_any_element())
            })
            .collect()
    }

    /// Under the list: how far it is with Cancel, then Copy all.
    fn hash_list_foot(&self, algorithm: Algorithm, cx: &mut Context<Self>) -> CardRow {
        let focus = &self.hashes.controls[self.control_of(algorithm)];
        let foot = div()
            .w_full()
            .flex()
            .items_center()
            .justify_end()
            .gap(theme::s_12());
        let foot = if self.hashes.is_pending(algorithm) {
            let (done, total) = self.hashes.progress(algorithm);
            let text = t!(
                "props.hash_progress",
                done = arke_core::format::format_count(done),
                total = arke_core::format::format_count(total)
            );
            foot.child(text_value("props-hash-progress", text.into_owned()))
                .child(cancel_link(algorithm, focus, cx))
        } else if self.hashes.counts(algorithm).is_empty() {
            // None could be read: there is nothing to copy.
            foot.child(retry_link(algorithm, focus, cx))
        } else {
            let copy = Button::new(
                "props-hash-copy-all",
                t!("props.hash_copy_all").into_owned(),
            );
            foot.child(
                copy.icon(Icon::Copy)
                    .in_row()
                    .key_stop()
                    .track_focus(focus)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, _| {
                        this.copy_text(this.hashes.text(algorithm));
                    })),
            )
        };
        wide(foot.into_any_element(), ROW_H)
    }
}

/// Cancel, while `algorithm` is being worked out.
fn cancel_link(
    algorithm: Algorithm,
    focus: &FocusHandle,
    cx: &mut Context<Properties>,
) -> AnyElement {
    link(
        "props-hash-cancel",
        t!("props.cancel").into_owned(),
        Some(focus),
        cx.listener(move |this, _: &ClickEvent, window, cx| {
            this.cancel_hash(algorithm, window, cx);
        }),
    )
}

/// Retry, where `algorithm` couldn't be worked out: the keyboard is there as Cancel goes.
fn retry_link(
    algorithm: Algorithm,
    focus: &FocusHandle,
    cx: &mut Context<Properties>,
) -> AnyElement {
    link(
        "props-hash-retry",
        t!("toast.retry").into_owned(),
        Some(focus),
        cx.listener(move |this, _: &ClickEvent, window, cx| {
            this.press_hash(algorithm, window, cx);
        }),
    )
}

/// Copy, as its icon, after the value of `algorithm`.
fn copy_button(
    algorithm: Algorithm,
    focus: &FocusHandle,
    copy: impl Fn(&Properties, &ClickEvent) + 'static,
    cx: &mut Context<Properties>,
) -> AnyElement {
    let label = t!("props.hash_copy").into_owned();
    // Read with the row's label, as the text buttons are.
    let spoken = format!("{}, {label}", algorithm.name());
    IconButton::new("props-hash-copy", Icon::Copy, spoken)
        .size(IconButtonSize::Medium)
        .quiet()
        .key_stop()
        .tooltip(crate::workspace::tooltip(label))
        .on_click(cx.listener(move |this, event: &ClickEvent, _, _| copy(this, event)))
        .into_div()
        .track_focus(&focus.clone().tab_stop(true))
        .into_any_element()
}
