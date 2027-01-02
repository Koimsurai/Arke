// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! What a pane draws differently in a picker (`explorer/picking.rs`): one row over the list with
//! the buttons there is a use for there, and its search box, which the picker puts in its title
//! row. All of them are the parts of a tab's rows.

use std::path::Path;
use std::sync::Arc;

use arke_core::format::format_size;
use arke_core::path::JoinName as _;
use arke_core::{Entry, EntryKind};
use gpui::{
    AnyElement, ClickEvent, Context, FocusHandle, InteractiveElement as _, IntoElement as _,
    ObjectFit, ParentElement as _, Pixels, RenderImage, Styled as _, StyledImage as _, Window, div,
    img, prelude::FluentBuilder as _, px,
};

use super::super::picking::Takes;
use super::super::preview::PreviewPane;
use super::super::top_bar::path_compact_below;
use super::super::{Explorer, GoBack, GoForward, GoUp, ghost_button};
use super::cells::{entry_icon, folder_with_pictures};
use super::context_bar::{new_folder_button, preview_button};
use crate::a11y::A11yExt as _;
use crate::assets::Icon;
use crate::media::Thumbs;
use crate::theme;

impl Explorer {
    /// The picker's row: Back, Forward, Up, the path bar, a new folder where one is of use, the
    /// view and the preview. `home`: the picker shows Home over this pane, whose focus that is;
    /// the row is Home's then, with what acts on a folder left out.
    pub(crate) fn render_pick_bar(
        &mut self,
        home: Option<FocusHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let on_home = home.is_some();
        self.path_bar.home = home;
        let slot = self.path_bar.room();
        let compact = slot > px(0.) && slot < path_compact_below();
        let path = self.render_path_slot(compact, false, window, cx);
        // The list draws them with it; Home has no list.
        let overlays = if on_home {
            self.render_path_overlays(window, cx)
        } else {
            None
        };
        let (can_back, can_forward, _) = self.nav_state();
        let can_up = !on_home && self.can_go_up(cx);
        let makes_folders = (self.picking())
            .is_some_and(|picking| !matches!(picking.takes, Takes::Files { .. }))
            && self.folder_buttons().1;
        let row = div()
            .id("pick-row")
            .debug_selector(|| "pick-row".to_owned())
            .a11y(gpui::Role::Toolbar, t!("a11y.toolbar"))
            .flex()
            .flex_none()
            .items_center()
            .gap(theme::s_4())
            .h(theme::h_ctx())
            .px(theme::s_8())
            .child(ghost_button(
                "back",
                Icon::ArrowLeft,
                can_back,
                crate::commands::with_key(t!("nav.back"), "go_back", cx),
                cx.listener(|this, _: &ClickEvent, window, cx| this.go_back(&GoBack, window, cx)),
            ))
            .child(ghost_button(
                "forward",
                Icon::ArrowRight,
                can_forward,
                crate::commands::with_key(t!("nav.forward"), "go_forward", cx),
                cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.go_forward(&GoForward, window, cx);
                }),
            ))
            .child(ghost_button(
                "up",
                Icon::ArrowUp,
                can_up,
                crate::commands::with_key(t!("nav.up"), "go_up", cx),
                cx.listener(|this, _: &ClickEvent, window, cx| this.go_up(&GoUp, window, cx)),
            ))
            .child(div().flex().flex_1().min_w_0().h_full().child(path));
        let row = if on_home {
            row
        } else {
            row.children(makes_folders.then(|| new_folder_button(true, cx)))
                .child(self.render_view_options(false, window, cx))
                .child(preview_button(self.display.preview_pane, cx))
        };
        row.children(overlays).into_any_element()
    }

    /// The pane's search box, `width` wide, for the picker's title row.
    pub(crate) fn render_pick_search(
        &mut self,
        width: Pixels,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let state = self.search_box_state(window, cx);
        self.sync_search_placeholder(width, window, cx);
        self.render_search(state, width, window, cx)
    }

    // ───────────────────────────── The preview ─────────────────────────────

    /// Asks for what the preview draws while it isn't one item's: the folder listed, or the first
    /// of the items selected. Run while drawing, after the list asked for its own pictures.
    pub(in crate::explorer) fn sync_pick_preview(&mut self, cx: &mut Context<Self>) {
        let several = self.selection.len() > 1 && !self.search.mode;
        let idle = !self.preview_shown() || (!several && self.preview_target().is_some());
        let Some(picking) = &self.picking else {
            return;
        };
        let with_space = picking.takes.folders_only();
        let folder = self.current_path().filter(|_| !idle).map(Path::to_path_buf);
        let Some(folder) = folder else {
            return;
        };
        let items: Vec<(std::path::PathBuf, Entry)> = if several {
            let view = self.view();
            (view.iter().flat_map(|view| view.iter()))
                .filter(|entry| self.selection.contains(&entry.name))
                .take(STACK)
                .map(|entry| (folder.join_name(&*entry.name), entry.clone()))
                .collect()
        } else {
            let name = arke_core::path::shown_name(&folder);
            let entry = Entry::new(name.as_str(), EntryKind::Dir, 0, None, 0);
            vec![(folder.clone(), entry)]
        };
        let side = f32::from(picture_side());
        let px = crate::media::icon_source_px(side, self.measured.ui_scale);
        let readable = self.media_ok(&folder, cx);
        let keys: Vec<_> = (items.iter())
            .map(|(path, entry)| {
                let dir = path.parent().filter(|_| readable)?;
                if entry.is_dir_like() {
                    return crate::media::MediaKey::folder_pictures(dir, entry, px);
                }
                self.media.update(cx, |media, cx| {
                    media.shown_key(path.clone(), entry, Some(Thumbs::tiles(px)), cx)
                })
            })
            .collect();
        let view = cx.entity_id();
        let wanted = keys.iter().flatten().cloned().collect();
        self.media
            .update(cx, |media, cx| media.want_side(view, wanted, cx));
        let media = self.media.read(cx);
        let pictures = keys.iter().map(|key| media.get(key.as_ref()?));
        let shown = (items.into_iter().map(|(_, entry)| entry)).zip(pictures);
        let shown = shown.collect();
        let Some(picking) = &mut self.picking else {
            return;
        };
        picking.shown.items = shown;
        let asked = (picking.shown.free.as_ref()).is_some_and(|(of, _)| *of == folder);
        if with_space && !several && !asked {
            picking.shown.free = Some((folder.clone(), None));
            let shell = Arc::clone(&self.services.shell);
            let of = folder.clone();
            let space = crate::ask::on_thread("picker-space", move || {
                shell.disk_spaces(&[of]).first().map(|(_, (free, _))| *free)
            });
            cx.spawn(async move |this, cx| {
                let free = space.await.flatten();
                let _ = this.update(cx, |this, cx| {
                    let known = this.picking.as_mut().and_then(|p| p.shown.free.as_mut());
                    if let Some((_, space)) = known.filter(|(of, _)| *of == folder) {
                        *space = free;
                        cx.notify();
                    }
                });
            })
            .detach();
        }
    }

    /// The preview with nothing selected: the folder listed, which is what is chosen then, or
    /// saved in.
    pub(in crate::explorer) fn pick_folder_preview(
        &self,
        folder: &Path,
        pane: gpui::Div,
    ) -> AnyElement {
        let shown = self.picking.as_ref().map(|picking| &picking.shown);
        let picture = shown.and_then(|shown| match shown.items.as_slice() {
            [(entry, picture)] => Some(folder_picture(entry, picture.clone())),
            _ => None,
        });
        let mut rows = vec![(
            t!("col.location").into_owned(),
            (folder.parent()).map_or_else(
                || folder.to_string_lossy().into_owned(),
                |parent| self.path_label(parent),
            ),
        )];
        let free = shown.and_then(|shown| shown.free.as_ref());
        if let Some((_, Some(free))) = free.filter(|(of, _)| of == folder) {
            rows.push((t!("props.free").into_owned(), format_size(*free)));
        }
        pane.child(picture_area().children(picture))
            .child(
                div()
                    .font_weight(theme::FW_STRONG)
                    .text_size(theme::fs_15())
                    .child(self.path_label(folder)),
            )
            .child(
                div()
                    .text_size(theme::fs_12())
                    .text_color(theme::text_subtle())
                    .child(tn!("info.items", self.list_len()).into_owned()),
            )
            .child(PreviewPane::details_grid(rows))
            .into_any_element()
    }

    /// Over the summary of several items: the first of them, one on another.
    pub(in crate::explorer) fn pick_stack(&self) -> Option<AnyElement> {
        let items = &self.picking.as_ref()?.shown.items;
        if items.len() < 2 {
            return None;
        }
        let side = picture_side();
        let step = side * 0.3;
        #[expect(clippy::cast_precision_loss, reason = "a handful")]
        let last = (items.len() - 1) as f32;
        // The first is on top, in front of the others.
        let cards = items
            .iter()
            .enumerate()
            .rev()
            .map(|(ix, (entry, picture))| {
                #[expect(clippy::cast_precision_loss, reason = "a handful")]
                let at = ix as f32;
                div()
                    .absolute()
                    .left(step * at)
                    .top(theme::s_8() * at)
                    .size(side)
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(!entry.is_dir_like(), |d| {
                        d.rounded(theme::r_8())
                            .bg(theme::surface())
                            .shadow(theme::elev_2())
                            .overflow_hidden()
                    })
                    .child(match picture {
                        Some(picture) if !entry.is_dir_like() => img(Arc::clone(picture))
                            .size_full()
                            .object_fit(ObjectFit::Contain)
                            .into_any_element(),
                        None if !entry.is_dir_like() => entry_icon(entry, side / 2.),
                        picture => folder_picture(entry, picture.clone()),
                    })
            });
        Some(
            picture_area()
                .child(
                    div()
                        .relative()
                        .w(side + step * last)
                        .h(side + theme::s_8() * last)
                        .children(cards),
                )
                .into_any_element(),
        )
    }
}

/// The most items the stack shows.
const STACK: usize = 3;

/// How big a picture in the preview is.
fn picture_side() -> Pixels {
    theme::scaled_px(112.)
}

/// The folder `entry` drawn large, with the pictures in it once they are made.
fn folder_picture(entry: &Entry, pictures: Option<Arc<RenderImage>>) -> AnyElement {
    match pictures {
        Some(pictures) => folder_with_pictures(pictures, picture_side()),
        None => entry_icon(entry, picture_side()),
    }
}

/// What the pictures stand on, over the preview's texts.
fn picture_area() -> gpui::Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .w_full()
        .h(picture_side() + theme::s_24() * 3.)
        .rounded(theme::r_12())
        .border_1()
        .border_color(theme::line())
        .bg(theme::wash())
}
